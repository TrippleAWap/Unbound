//! Packs a prefab and the assets it references into an avatar bundle, as the SDK's upload
//! build does with `BuildPipeline.BuildAssetBundles`: objects are collected by following PPtrs
//! from the root GameObject, renumbered into the bundle and written with the player type trees.
//!
//! The objects come from a [`Source`] (e.g. `import::project::Project` for a `.unitypackage`).
//! Classes the source gives in their build form ([`PASSTHROUGH`]) are copied; scripts are
//! packed when [`TypeTrees`] has their tree. Everything else (shaders until their build step is
//! wired in, animator controllers, clips, Avatar assets, scripts without trees) is left
//! out: references to it become null and a component that is left out is removed from its
//! GameObject. Each such case is reported in [`Packed::warnings`].

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use unity_assets::value::{Object, Value};

use crate::assetbundle::{AssetBundleBuilder, builtin, class};
use crate::typetrees::TypeTrees;

/// GUID of `Library/unity default resources` in project files.
pub const DEFAULT_RESOURCES_GUID: &str = "0000000000000000e000000000000000";
/// GUID of `Resources/unity_builtin_extra` in project files.
pub const BUILTIN_EXTRA_GUID: &str = "0000000000000000f000000000000000";

/// Classes a [`Source`] provides in their build form: GameObject, Transform, Material,
/// MeshRenderer, Texture2D (imported by the source), MeshFilter, Mesh, Animator,
/// SkinnedMeshRenderer.
pub const PASSTHROUGH: &[i32] = &[1, 4, 21, 23, 28, 33, 43, 95, 137];

/// An object as a [`Source`] provides it.
#[derive(Debug, Clone)]
pub enum Loaded {
    /// A built-in class. PPtrs use `m_FileID` 0 for the same asset, otherwise a file index
    /// that [`Source::guid`] resolves.
    Object {
        /// Unity ClassID.
        class_id: i32,
        /// The object, typed by the class's tree in the packer's [`TypeTrees`].
        value: Value,
    },
    /// A MonoBehaviour typed by its script's tree ([`TypeTrees::script`]).
    Script {
        /// Script class name.
        script: String,
        /// The object.
        value: Value,
    },
    /// The object exists but can't be packed; the reason is reported.
    Unsupported(String),
}

/// Where the packer reads objects from.
pub trait Source {
    /// Object `path_id` of the asset `guid`; `Ok(None)` when there is no such object.
    fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String>;
    /// The GUID a non-zero PPtr `m_FileID` refers to.
    fn guid(&self, file_id: i64) -> Option<String>;
}

/// Packing options.
#[derive(Debug, Clone, Default)]
pub struct PackOptions {
    /// Written to every `PipelineManager.blueprintId` (the avatar ID the upload reserved);
    /// `None` keeps the prefab's.
    pub blueprint_id: Option<String>,
    /// Adds `VRCTestMarker` to the root, as the SDK's Build & Test does.
    pub test_marker: bool,
}

/// A packed bundle.
#[derive(Debug, Clone)]
pub struct Packed {
    /// The `.vrca` bytes.
    pub bytes: Vec<u8>,
    /// Objects written (without the AssetBundle and MonoScripts).
    pub objects: usize,
    /// What was left out and why, with counts.
    pub warnings: Vec<String>,
}

/// Visits every PPtr in a value.
pub fn pptrs_mut(v: &mut Value, f: &mut dyn FnMut(&mut Object)) {
    match v {
        Value::Object(o) if o.type_name.starts_with("PPtr<") => f(o),
        Value::Object(o) => o.fields.iter_mut().for_each(|(_, x)| pptrs_mut(x, f)),
        Value::Array(a) => a.iter_mut().for_each(|x| pptrs_mut(x, f)),
        Value::Map(m) => m.iter_mut().for_each(|(k, x)| {
            pptrs_mut(k, f);
            pptrs_mut(x, f);
        }),
        _ => {}
    }
}

fn get_pptr(o: &Object) -> (i64, i64) {
    let int = |n: &str| match o.fields.iter().find(|(k, _)| k == n).map(|(_, v)| v) {
        Some(&Value::Int(i)) => i,
        Some(&Value::UInt(u)) => u as i64,
        _ => 0,
    };
    (int("m_FileID"), int("m_PathID"))
}

fn set_pptr(o: &mut Object, file_id: i64, path_id: i64) {
    for (k, v) in &mut o.fields {
        match k.as_str() {
            "m_FileID" => *v = Value::Int(file_id),
            "m_PathID" => *v = Value::Int(path_id),
            _ => {}
        }
    }
}

/// What Unity's build changes or fills in on objects as the project stores them.
fn build_fixups(class_id: i32, v: &mut Value) -> Result<(), String> {
    let e = |r: unity_assets::Result<()>| r.map_err(|e| e.to_string());
    match class_id {
        // Recomputed when the mesh is serialized (stale in VRCFury-made meshes).
        class::MESH => crate::mesh::update_bones_aabb(v)?,
        // Prefabs don't store lightmap data; a build writes "no lightmap".
        class::MESH_RENDERER | SKINNED_MESH_RENDERER => {
            for f in ["m_LightmapIndex", "m_LightmapIndexDynamic"] {
                e(v.set(f, Value::UInt(65535)))?;
            }
            for f in ["m_LightmapTilingOffset", "m_LightmapTilingOffsetDynamic"] {
                e(v.set(
                    f,
                    crate::assetbundle::floats(&["x", "y", "z", "w"], &[1.0, 1.0, 0.0, 0.0]),
                ))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// ClassID of SkinnedMeshRenderer.
const SKINNED_MESH_RENDERER: i32 = 137;

fn has_references(v: &mut Value) -> bool {
    let mut any = false;
    pptrs_mut(v, &mut |o| any |= get_pptr(o) != (0, 0));
    any
}

enum Kind {
    Class(i32),
    Script(String),
}

/// Packs the prefab whose root GameObject is `root` (`guid`, file ID) into a bundle.
pub fn pack(
    trees: &TypeTrees,
    source: &mut dyn Source,
    root: (&str, i64),
    opts: &PackOptions,
) -> Result<Packed, String> {
    let mut b = AssetBundleBuilder::new(trees);
    let mut warnings: BTreeMap<String, usize> = BTreeMap::new();
    let mut warn = |w: String| *warnings.entry(w).or_default() += 1;

    let mut ids: HashMap<(String, i64), i64> = HashMap::new();
    let mut queue: VecDeque<(String, i64, i64)> = VecDeque::new();
    let root_id = b.alloc();
    ids.insert((root.0.to_owned(), root.1), root_id);
    queue.push_back((root.0.to_owned(), root.1, root_id));

    let mut packed: Vec<(i64, Kind, Value)> = Vec::new();
    let mut dropped: HashSet<i64> = HashSet::new();
    let mut written = 0;
    while let Some((guid, path_id, id)) = queue.pop_front() {
        let (kind, mut value) = match source.load(&guid, path_id)? {
            Some(Loaded::Object { class_id, value }) if PASSTHROUGH.contains(&class_id) => {
                (Kind::Class(class_id), value)
            }
            Some(Loaded::Object { class_id, .. }) => {
                warn(format!("class {class_id} is not packed yet"));
                dropped.insert(id);
                continue;
            }
            Some(Loaded::Script { script, mut value }) => {
                if trees.script(&script).is_none() {
                    return Err(format!("source returned script {script} without a tree"));
                }
                // The builder points it at the bundle's own MonoScript.
                value
                    .set("m_Script", crate::assetbundle::pptr(0, 0))
                    .map_err(|e| e.to_string())?;
                (Kind::Script(script), value)
            }
            Some(Loaded::Unsupported(why)) => {
                warn(why);
                dropped.insert(id);
                continue;
            }
            None => {
                warn(format!("missing object {guid}:{path_id}"));
                dropped.insert(id);
                continue;
            }
        };
        let src: &dyn Source = source;
        pptrs_mut(&mut value, &mut |o| {
            let (file_id, pid) = get_pptr(o);
            if pid == 0 {
                set_pptr(o, 0, 0);
                return;
            }
            let target = if file_id == 0 {
                Some(guid.clone())
            } else {
                src.guid(file_id)
            };
            match target.as_deref() {
                Some(DEFAULT_RESOURCES_GUID) | Some(BUILTIN_EXTRA_GUID) => {
                    let file = if target.as_deref() == Some(DEFAULT_RESOURCES_GUID) {
                        builtin::DEFAULT_RESOURCES
                    } else {
                        builtin::BUILTIN_EXTRA
                    };
                    let ext = b.external(file, pid);
                    if let Value::Object(e) = ext {
                        let (f, p) = get_pptr(&e);
                        set_pptr(o, f, p);
                    }
                }
                Some(t) => {
                    let next = &mut || {
                        let n = b.alloc();
                        queue.push_back((t.to_owned(), pid, n));
                        n
                    };
                    let n = *ids.entry((t.to_owned(), pid)).or_insert_with(next);
                    set_pptr(o, 0, n);
                }
                None => {
                    warn(format!("unresolved file ID {file_id}"));
                    set_pptr(o, 0, 0);
                }
            }
        });
        if let Kind::Class(c) = kind {
            build_fixups(c, &mut value)?;
        }
        // Nothing in it can change after this (no references): write it now.
        if let Kind::Class(c) = kind
            && !has_references(&mut value)
        {
            b.add_serialized(id, c, &value)?;
            written += 1;
            continue;
        }
        packed.push((id, kind, value));
    }

    // References to objects left out become null; components left out leave their GameObject.
    let mut blueprint: Option<String> = None;
    for (_, kind, value) in &mut packed {
        pptrs_mut(value, &mut |o| {
            let (f, p) = get_pptr(o);
            if f == 0 && dropped.contains(&p) {
                set_pptr(o, 0, 0);
            }
        });
        if matches!(kind, Kind::Class(class::GAME_OBJECT))
            && let Some(Value::Array(cs)) = value.get_mut("m_Component")
        {
            cs.retain(|c| {
                c.get("component")
                    .and_then(|p| match p {
                        Value::Object(o) => Some(get_pptr(o).1 != 0),
                        _ => None,
                    })
                    .unwrap_or(false)
            });
        }
        if let Kind::Script(s) = kind
            && s == "PipelineManager"
        {
            match &opts.blueprint_id {
                Some(id) => value
                    .set("blueprintId", Value::String(id.clone()))
                    .map_err(|e| e.to_string())?,
                None => {
                    if blueprint.is_none() {
                        blueprint = value
                            .get("blueprintId")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                    }
                }
            }
        }
    }
    let blueprint = opts.blueprint_id.clone().or(blueprint).unwrap_or_default();
    // The SDK saves the avatar as `prefab-id-v1_<id>_<digits>.prefab`, and saving a prefab
    // names its root after the file.
    let stem = crate::slice::sdk_prefab_name(&blueprint);
    let (asset_path, bundle_name) = crate::slice::names_for(&stem);
    if let Some((_, _, go)) = packed.iter_mut().find(|(id, _, _)| *id == root_id) {
        go.set("m_Name", Value::String(stem))
            .map_err(|e| e.to_string())?;
    }

    if opts.test_marker {
        let marker = b.alloc();
        let mut tm = b.new_script_value("VRCTestMarker")?;
        let e = |r: unity_assets::Result<()>| r.map_err(|e| e.to_string());
        e(tm.set("m_GameObject", crate::assetbundle::pptr(0, root_id)))?;
        e(tm.set("m_Enabled", Value::UInt(1)))?;
        let (_, _, go) = packed
            .iter_mut()
            .find(|(id, _, _)| *id == root_id)
            .ok_or("root GameObject was not packed")?;
        if let Some(Value::Array(cs)) = go.get_mut("m_Component") {
            cs.push(Value::Object(Object {
                type_name: "ComponentPair".into(),
                fields: vec![("component".into(), crate::assetbundle::pptr(0, marker))],
            }));
        }
        packed.push((marker, Kind::Script("VRCTestMarker".into()), tm));
    }

    let objects = written + packed.len();
    for (id, kind, value) in packed {
        match kind {
            Kind::Class(c) => b.add(id, c, value),
            Kind::Script(s) => b.add_script(id, &s, value),
        }
    }
    let bytes = b.build(&bundle_name, &asset_path, root_id)?;
    Ok(Packed {
        bytes,
        objects,
        warnings: warnings
            .into_iter()
            .map(|(w, n)| if n > 1 { format!("{w} (x{n})") } else { w })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assetbundle::pptr;
    use unity_assets::LoadOptions;
    use unity_assets::bundle::UnityFsBundle;
    use unity_assets::serialized::SerializedFile;
    use unity_assets::value::ReadLimits;
    use unity_assets::write::default_value;

    /// Two assets: a prefab (GameObject, Transform, MeshFilter, an unsupported component) and
    /// a mesh asset (file index 1).
    struct Fake {
        trees: TypeTrees,
    }

    impl Source for Fake {
        fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
            let new = |c: i32| default_value(self.trees.class(c).unwrap());
            let set = |v: &mut Value, k: &str, x: Value| v.set(k, x).unwrap();
            let component = |id: i64| {
                Value::Object(Object {
                    type_name: "ComponentPair".into(),
                    fields: vec![("component".into(), pptr(0, id))],
                })
            };
            Ok(Some(match (guid, path_id) {
                ("prefab", 10) => {
                    let mut go = new(1);
                    set(&mut go, "m_Name", Value::String("Root".into()));
                    let cs = [11, 12, 13].map(component).to_vec();
                    set(&mut go, "m_Component", Value::Array(cs));
                    Loaded::Object {
                        class_id: 1,
                        value: go,
                    }
                }
                ("prefab", 11) => {
                    let mut t = new(4);
                    set(&mut t, "m_GameObject", pptr(0, 10));
                    Loaded::Object {
                        class_id: 4,
                        value: t,
                    }
                }
                ("prefab", 12) => {
                    let mut mf = new(33);
                    set(&mut mf, "m_GameObject", pptr(0, 10));
                    set(&mut mf, "m_Mesh", pptr(1, 4300000));
                    Loaded::Object {
                        class_id: 33,
                        value: mf,
                    }
                }
                ("prefab", 13) => Loaded::Unsupported("no tree".into()),
                ("mesh", 4300000) => {
                    let mut m = new(43);
                    set(&mut m, "m_Name", Value::String("Body".into()));
                    Loaded::Object {
                        class_id: 43,
                        value: m,
                    }
                }
                _ => return Ok(None),
            }))
        }

        fn guid(&self, file_id: i64) -> Option<String> {
            (file_id == 1).then(|| "mesh".into())
        }
    }

    #[test]
    fn packs_the_referenced_graph() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut src = Fake {
            trees: trees.clone(),
        };
        let packed = pack(&trees, &mut src, ("prefab", 10), &PackOptions::default()).unwrap();
        assert_eq!(packed.objects, 4);
        assert_eq!(packed.warnings, ["no tree"]);
        let b = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
        let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
        let limits = ReadLimits::default();
        let read = |class: i32| {
            let o = f.objects.iter().find(|o| o.class_id == class).unwrap();
            (o.path_id, f.read_value(o, &limits).unwrap())
        };
        let (go_id, go) = read(1);
        let (mesh_id, mesh) = read(43);
        let (_, mf) = read(33);
        assert_eq!(mesh.get("m_Name").unwrap().as_str(), Some("Body"));
        let target = |v: &Value| {
            let Value::Object(o) = v else { panic!() };
            get_pptr(o)
        };
        assert_eq!(target(mf.get("m_Mesh").unwrap()), (0, mesh_id));
        assert_eq!(target(mf.get("m_GameObject").unwrap()), (0, go_id));
        // The unsupported component left its GameObject.
        let Some(Value::Array(cs)) = go.get("m_Component") else {
            panic!()
        };
        assert_eq!(cs.len(), 2);
    }
}
