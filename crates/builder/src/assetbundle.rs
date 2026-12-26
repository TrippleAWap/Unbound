//! Assembles objects into a Unity AssetBundle (one SerializedFile inside a UnityFS archive).

use std::collections::HashSet;

use unity_assets::serialized::{FileIdentifier, ScriptType, SerializedType};
use unity_assets::typehash::{Md4, script_id, script_properties_hash, type_tree_hash};
use unity_assets::value::{Object, Value};
use unity_assets::write::{
    BundleNode, BundleWriter, Compression, SerializedFileWriter, TARGET_STANDALONE_WINDOWS64,
    WriteObject, default_value, write_value,
};

use crate::shrink::shrunk;
use crate::typetrees::TypeTrees;
use crate::work;

/// ClassIDs used by the builder.
pub mod class {
    pub const GAME_OBJECT: i32 = 1;
    pub const TRANSFORM: i32 = 4;
    pub const MATERIAL: i32 = 21;
    pub const MESH_RENDERER: i32 = 23;
    pub const MESH_FILTER: i32 = 33;
    pub const MESH: i32 = 43;
    pub const SHADER: i32 = 48;
    pub const ANIMATOR: i32 = 95;
    pub const MONO_BEHAVIOUR: i32 = 114;
    pub const MONO_SCRIPT: i32 = 115;
    pub const ASSET_BUNDLE: i32 = 142;
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A `PPtr` value.
pub fn pptr(file_id: i32, path_id: i64) -> Value {
    Value::Object(Object {
        type_name: "PPtr<Object>".into(),
        fields: vec![
            ("m_FileID".into(), Value::Int(i64::from(file_id))),
            ("m_PathID".into(), Value::Int(path_id)),
        ],
    })
}

/// A struct value with float fields, e.g. `vec(&["x","y","z"], &[0.0, 1.0, 0.0])`.
pub fn floats(names: &[&str], vals: &[f32]) -> Value {
    Value::Object(Object {
        type_name: String::new(),
        fields: names
            .iter()
            .zip(vals)
            .map(|(n, v)| ((*n).to_owned(), Value::Float(*v)))
            .collect(),
    })
}

/// `Vector3f`.
pub fn vec3(x: f32, y: f32, z: f32) -> Value {
    floats(&["x", "y", "z"], &[x, y, z])
}

/// `Quaternionf`.
pub fn quat(x: f32, y: f32, z: f32, w: f32) -> Value {
    floats(&["x", "y", "z", "w"], &[x, y, z, w])
}

/// Built-in external files available in every Unity player.
pub mod builtin {
    /// `Library/unity default resources` (primitive meshes, default shaders...).
    pub const DEFAULT_RESOURCES: (&str, [u8; 16]) = (
        "Library/unity default resources",
        [0, 0, 0, 0, 0, 0, 0, 0, 0x0e, 0, 0, 0, 0, 0, 0, 0],
    );
    /// `Resources/unity_builtin_extra` (Default-Material, Standard shader...).
    pub const BUILTIN_EXTRA: (&str, [u8; 16]) = (
        "Resources/unity_builtin_extra",
        [0, 0, 0, 0, 0, 0, 0, 0, 0x0f, 0, 0, 0, 0, 0, 0, 0],
    );
    /// Cube mesh in default resources.
    pub const CUBE_MESH: i64 = 10202;
    /// `Default-Material` in builtin extra.
    pub const DEFAULT_MATERIAL: i64 = 10303;
    /// `Standard` shader in `unity_builtin_extra`.
    pub const STANDARD_SHADER: i64 = 46;
}

struct Obj {
    path_id: i64,
    class_id: i32,
    script: Option<String>,
    value: Value,
    /// Already serialized (then `value` is unused).
    data: Option<Vec<u8>>,
}

/// Collects objects and writes them as an AssetBundle.
pub struct AssetBundleBuilder<'t> {
    trees: &'t TypeTrees,
    objects: Vec<Obj>,
    externals: Vec<FileIdentifier>,
    external_refs: Vec<(i32, i64)>,
    /// MonoScripts referenced directly (e.g. by a clip's script binding): name, path ID.
    mono_scripts: Vec<(String, i64)>,
    next_path_id: i64,
    /// The `.resource` file beside the serialized one: sound banks.
    resource: Vec<u8>,
    pub compression: Compression,
}

/// The file name inside a bundle: `CAB-<MD4 of the bundle name>`, as Unity names it.
fn cab_name(bundle_name: &str) -> String {
    let mut h = Md4::new();
    h.update(bundle_name.as_bytes());
    format!("CAB-{}", hex(&h.finish()))
}

impl<'t> AssetBundleBuilder<'t> {
    /// A builder writing types from `trees`.
    pub fn new(trees: &'t TypeTrees) -> Self {
        Self {
            trees,
            objects: Vec::new(),
            externals: Vec::new(),
            external_refs: Vec::new(),
            mono_scripts: Vec::new(),
            // Path ID 1 is the AssetBundle object.
            next_path_id: 2,
            resource: Vec::new(),
            compression: Compression::default(),
        }
    }

    /// Allocates a path ID for an object added later.
    pub fn alloc(&mut self) -> i64 {
        let id = self.next_path_id;
        self.next_path_id += 1;
        id
    }

    /// Default value for a built-in class.
    pub fn new_value(&self, class_id: i32) -> Result<Value, String> {
        Ok(default_value(
            self.trees
                .class(class_id)
                .ok_or(format!("no type tree for class {class_id}"))?,
        ))
    }

    /// Default value for a script's MonoBehaviour.
    pub fn new_script_value(&self, script: &str) -> Result<Value, String> {
        Ok(default_value(
            &self
                .trees
                .script(script)
                .ok_or(format!("no script {script}"))?
                .tree,
        ))
    }

    /// Adds a built-in object.
    pub fn add(&mut self, path_id: i64, class_id: i32, value: Value) {
        self.objects.push(Obj {
            path_id,
            class_id,
            script: None,
            value,
            data: None,
        });
    }

    /// Adds a built-in object serialized now with its class's tree, so a large value (a mesh)
    /// needn't be kept until [`Self::build`].
    pub fn add_serialized(
        &mut self,
        path_id: i64,
        class_id: i32,
        value: &Value,
    ) -> Result<(), String> {
        let tree = self
            .trees
            .class(class_id)
            .ok_or(format!("no type tree for class {class_id}"))?;
        let data = write_value(tree, value).map_err(|e| format!("object {path_id}: {e}"))?;
        self.add_data(path_id, class_id, data);
        Ok(())
    }

    /// Adds an object whose data goes to the bundle's `.resource` file: its `m_Resource` is
    /// set to where.
    pub fn add_with_resource(
        &mut self,
        path_id: i64,
        class_id: i32,
        mut value: Value,
        data: &[u8],
        bundle_name: &str,
    ) -> Result<(), String> {
        let cab = cab_name(bundle_name);
        for (k, v) in [
            (
                "m_Resource.m_Source",
                Value::String(format!("archive:/{cab}/{cab}.resource")),
            ),
            (
                "m_Resource.m_Offset",
                Value::UInt(self.resource.len() as u64),
            ),
            ("m_Resource.m_Size", Value::UInt(data.len() as u64)),
        ] {
            value.set(k, v).map_err(|e| e.to_string())?;
        }
        self.resource.extend_from_slice(data);
        self.resource
            .resize(self.resource.len().next_multiple_of(crate::audio::ALIGN), 0);
        self.add_serialized(path_id, class_id, &value)
    }

    /// Adds an object already serialized with the class's tree.
    pub fn add_data(&mut self, path_id: i64, class_id: i32, data: Vec<u8>) {
        self.objects.push(Obj {
            path_id,
            class_id,
            script: None,
            value: Value::Bool(false),
            data: Some(data),
        });
    }

    /// Takes out the objects with these path IDs, which nothing may refer to. Returns how many
    /// there were.
    pub fn remove(&mut self, path_ids: &HashSet<i64>) -> usize {
        let before = self.objects.len();
        self.objects.retain(|o| !path_ids.contains(&o.path_id));
        before - self.objects.len()
    }

    /// Makes textures and meshes pack smaller where nobody can see it ([`crate::shrink`]).
    pub fn shrink(&mut self) -> Result<(), String> {
        let trees = self.trees;
        let objects: Vec<&Obj> = self.objects.iter().collect();
        let made = work::map_on(work::threads(), &objects, |o| match &o.data {
            Some(data) => shrunk(trees, o.class_id, data)
                .map_err(|e| format!("making object {} smaller: {e}", o.path_id)),
            None => Ok(None),
        });
        for (o, made) in self.objects.iter_mut().zip(made) {
            if let Some(data) = made? {
                o.data = Some(data);
            }
        }
        Ok(())
    }

    /// Adds a MonoBehaviour for `script`; `m_Script` is filled in at build time.
    pub fn add_script(&mut self, path_id: i64, script: &str, value: Value) {
        self.objects.push(Obj {
            path_id,
            class_id: class::MONO_BEHAVIOUR,
            script: Some(script.to_owned()),
            value,
            data: None,
        });
    }

    /// Writes `script`'s MonoScript at `path_id`, so references to it can be made before
    /// [`Self::build`]; MonoBehaviours of the script use the same one.
    pub fn add_mono_script(&mut self, path_id: i64, script: &str) {
        if !self.mono_scripts.iter().any(|(n, _)| n == script) {
            self.mono_scripts.push((script.to_owned(), path_id));
        }
    }

    /// The path ID [`Self::add_mono_script`] gave `script`.
    pub fn mono_script(&self, script: &str) -> Option<i64> {
        self.mono_scripts
            .iter()
            .find(|(n, _)| n == script)
            .map(|&(_, id)| id)
    }

    /// A PPtr into an external file, registering the file and the reference.
    pub fn external(&mut self, (path, guid): (&str, [u8; 16]), path_id: i64) -> Value {
        let idx = match self.externals.iter().position(|e| e.path == path) {
            Some(i) => i,
            None => {
                self.externals.push(FileIdentifier {
                    temp_empty: String::new(),
                    guid,
                    kind: 0,
                    path: path.to_owned(),
                });
                self.externals.len() - 1
            }
        };
        let file_id = idx as i32 + 1;
        if !self.external_refs.contains(&(file_id, path_id)) {
            self.external_refs.push((file_id, path_id));
        }
        pptr(file_id, path_id)
    }

    /// Writes the bundle with one container entry (`asset_path` → `main_path_id`).
    pub fn build(
        self,
        bundle_name: &str,
        asset_path: &str,
        main_path_id: i64,
    ) -> Result<Vec<u8>, String> {
        let r = self.build_sized(bundle_name, asset_path, main_path_id);
        r.map(|(bytes, _)| bytes)
    }

    /// [`Self::build`], with the size of the files before compression.
    pub fn build_sized(
        mut self,
        bundle_name: &str,
        asset_path: &str,
        main_path_id: i64,
    ) -> Result<(Vec<u8>, u64), String> {
        let trees = self.trees;
        let err = |e: unity_assets::Error| e.to_string();

        // MonoScripts, one per distinct script used.
        let mut scripts: Vec<(String, i64)> = std::mem::take(&mut self.mono_scripts);
        for o in &self.objects {
            if let Some(s) = &o.script
                && !scripts.iter().any(|(n, _)| n == s)
            {
                let id = self.next_path_id;
                self.next_path_id += 1;
                scripts.push((s.clone(), id));
            }
        }

        let mut w = SerializedFileWriter::new(&trees.unity_version, TARGET_STANDALONE_WINDOWS64);
        let type_index = |w: &mut SerializedFileWriter,
                          class_id: i32,
                          script: Option<usize>|
         -> Result<usize, String> {
            if let Some(i) = w.types.iter().position(|t| {
                t.class_id == class_id
                    && (script.is_none() || t.script_type_index as i64 == script.unwrap() as i64)
            }) {
                return Ok(i);
            }
            let (tree, script_id, old_hash) = match script {
                Some(si) => {
                    let s = trees.script(&scripts[si].0).ok_or("script")?;
                    let id = script_id(&s.class_name, &s.namespace, &s.assembly);
                    let props = script_properties_hash(
                        &s.class_name,
                        &s.namespace,
                        &s.assembly,
                        s.tree.nodes(),
                    );
                    (s.tree.clone(), Some(id), props)
                }
                None => {
                    let tree = trees
                        .class(class_id)
                        .ok_or(format!("class {class_id}"))?
                        .clone();
                    let hash = type_tree_hash(tree.nodes());
                    (tree, None, hash)
                }
            };
            w.types.push(SerializedType {
                class_id,
                is_stripped: false,
                script_type_index: script.map_or(-1, |s| s as i16),
                script_id,
                old_type_hash: Some(old_hash),
                type_tree: Some(tree),
                class_name: String::new(),
                namespace: String::new(),
                assembly_name: String::new(),
                type_dependencies: Vec::new(),
            });
            Ok(w.types.len() - 1)
        };

        // AssetBundle object.
        let mut preload: Vec<Value> = self
            .objects
            .iter()
            .map(|o| pptr(0, o.path_id))
            .chain(scripts.iter().map(|(_, id)| pptr(0, *id)))
            .collect();
        preload.extend(self.external_refs.iter().map(|&(f, p)| pptr(f, p)));
        let mut ab = default_value(trees.class(class::ASSET_BUNDLE).ok_or("AssetBundle tree")?);
        let set = |v: &mut Value, p: &str, x: Value| v.set(p, x).map_err(err);
        set(&mut ab, "m_Name", Value::String(bundle_name.into()))?;
        set(
            &mut ab,
            "m_AssetBundleName",
            Value::String(bundle_name.into()),
        )?;
        let n_preload = preload.len() as i64;
        set(&mut ab, "m_PreloadTable", Value::Array(preload))?;
        set(
            &mut ab,
            "m_Container",
            Value::Map(vec![(
                Value::String(asset_path.into()),
                Value::Object(Object {
                    type_name: "AssetInfo".into(),
                    fields: vec![
                        ("preloadIndex".into(), Value::Int(0)),
                        ("preloadSize".into(), Value::Int(n_preload)),
                        ("asset".into(), pptr(0, main_path_id)),
                    ],
                }),
            )]),
        )?;
        set(&mut ab, "m_RuntimeCompatibility", Value::UInt(1))?;
        set(&mut ab, "m_PathFlags", Value::Int(7))?;
        let ti = type_index(&mut w, class::ASSET_BUNDLE, None)?;
        let tree = &trees.class(class::ASSET_BUNDLE).ok_or("tree")?;
        w.objects.push(WriteObject {
            path_id: 1,
            type_index: ti,
            data: write_value(tree, &ab).map_err(err)?,
        });

        // MonoScripts.
        for (si, (name, path_id)) in scripts.iter().enumerate() {
            let s = trees.script(name).ok_or("script")?;
            let props =
                script_properties_hash(&s.class_name, &s.namespace, &s.assembly, s.tree.nodes());
            let mut v = default_value(trees.class(class::MONO_SCRIPT).ok_or("MonoScript tree")?);
            set(&mut v, "m_Name", Value::String(s.class_name.clone()))?;
            set(&mut v, "m_ClassName", Value::String(s.class_name.clone()))?;
            set(&mut v, "m_Namespace", Value::String(s.namespace.clone()))?;
            set(&mut v, "m_AssemblyName", Value::String(s.assembly.clone()))?;
            for (i, b) in props.iter().enumerate() {
                set(
                    &mut v,
                    &format!("m_PropertiesHash.bytes[{i}]"),
                    Value::UInt(u64::from(*b)),
                )?;
            }
            let ti = type_index(&mut w, class::MONO_SCRIPT, None)?;
            w.objects.push(WriteObject {
                path_id: *path_id,
                type_index: ti,
                data: write_value(trees.class(class::MONO_SCRIPT).ok_or("tree")?, &v)
                    .map_err(err)?,
            });
            w.script_types.push(ScriptType {
                local_serialized_file_index: 0,
                local_identifier_in_file: *path_id,
            });
            debug_assert_eq!(w.script_types.len() - 1, si);
        }

        // Everything else.
        for o in &mut self.objects {
            if let Some(data) = o.data.take() {
                let ti = type_index(&mut w, o.class_id, None)?;
                w.objects.push(WriteObject {
                    path_id: o.path_id,
                    type_index: ti,
                    data,
                });
                continue;
            }
            let (ti, tree) = match &o.script {
                Some(s) => {
                    let si = scripts
                        .iter()
                        .position(|(n, _)| n == s)
                        .ok_or("script index")?;
                    o.value
                        .set("m_Script", pptr(0, scripts[si].1))
                        .map_err(err)?;
                    (
                        type_index(&mut w, class::MONO_BEHAVIOUR, Some(si))?,
                        &trees.script(s).ok_or("script")?.tree,
                    )
                }
                None => (
                    type_index(&mut w, o.class_id, None)?,
                    trees
                        .class(o.class_id)
                        .ok_or(format!("class {}", o.class_id))?,
                ),
            };
            w.objects.push(WriteObject {
                path_id: o.path_id,
                type_index: ti,
                data: write_value(tree, &o.value)
                    .map_err(|e| format!("object {}: {e}", o.path_id))?,
            });
        }
        w.externals = self.externals;

        let cab = cab_name(bundle_name);
        let file = w.build().map_err(err)?;
        let mut b = BundleWriter::new(&trees.unity_version);
        b.compression = self.compression;
        b.workers = crate::work::threads();
        #[cfg(windows)]
        {
            b.on_worker = shader_compiler::d3d::lower_thread_priority;
        }
        let resource = std::mem::take(&mut self.resource);
        b.nodes.push(BundleNode {
            path: cab.clone(),
            flags: 4,
            data: file,
        });
        if !resource.is_empty() {
            b.nodes.push(BundleNode {
                path: format!("{cab}.resource"),
                flags: 0,
                data: resource,
            });
        }
        let size = b.nodes.iter().map(|n| n.data.len() as u64).sum();
        Ok((b.build().map_err(err)?, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `old_type_hash` / properties hash values from a Unity 2022.3.22f1 build with VRChat SDK
    /// 3.10.7 (43 and 95 from other real 2022.3.22f1 bundles). Checks both the hash recipe and
    /// that our type trees are byte-for-byte Unity's.
    #[test]
    fn type_hashes_match_unity() {
        let trees = TypeTrees::unity_2022_3_22f1();
        for (class_id, want) in [
            (1, "86e34eb8ee7642b089fb98c9d81dd9b0"),
            (4, "55ef5908c66860587f939791f59650e6"),
            (21, "c60098ac66a28b50aa0580db11bf018c"),
            (23, "e07b8fbbe1e7b8f953df1f094e626daa"),
            (33, "9d1630b1d7e3bc24abe46e5860a2a179"),
            (43, "c18fd529f71dbfc0f9b3cdbfb98ea7cd"),
            (48, "ea424a5fc1e48db62144df956f9e1005"),
            (95, "157ac76304440e8dd2945b36b049d91c"),
            (115, "1ef11aca485740f58970222ce928d7e9"),
            (142, "97da5f4688e45a57c8b42d4f42497297"),
        ] {
            let tree = trees.class(class_id).unwrap();
            assert_eq!(hex(&type_tree_hash(tree.nodes())), want, "class {class_id}");
        }
        for (class, want) in [
            ("PipelineManager", "3607af82c896f922ab108a0c63b749dd"),
            ("VRCAvatarDescriptor", "f76e57d85bc731c660720176f00fde82"),
            ("VRCTestMarker", "23c38dbd848b9cf3af3568bb5878a195"),
        ] {
            let s = trees.script(class).unwrap();
            let got =
                script_properties_hash(&s.class_name, &s.namespace, &s.assembly, s.tree.nodes());
            assert_eq!(hex(&got), want, "{class}");
        }
    }

    #[test]
    fn cab_name_matches_unity() {
        assert_eq!(
            cab_name("prefab-id-v1__0123456789.prefab.unity3d"),
            "CAB-d229dbebc5ede4887591f46e756ee100"
        );
    }
}
