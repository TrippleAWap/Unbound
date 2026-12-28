//! Packs a prefab and the assets it references into an avatar bundle, as the SDK's upload
//! build does with `BuildPipeline.BuildAssetBundles`: objects are collected by following PPtrs
//! from the root GameObject, renumbered into the bundle and written with the player type trees.
//!
//! The objects come from a [`Source`] (e.g. `import::project::Project` for a `.unitypackage`).
//! Classes the source gives in their build form ([`PASSTHROUGH`]) are copied; scripts are
//! packed when [`TypeTrees`] has their tree. Shaders ([`Loaded::Shader`]) are built last, once
//! every material using them is known, so each gets the `shader_feature` variants its materials
//! enable, and so are their fallback shaders. A script reference ([`Loaded::MonoScript`])
//! becomes the bundle's MonoScript for it. Built-in assets are packed too, as Unity's build
//! does, except those every player has ([`PLAYER_SHADERS`], the default resources).
//! Everything else (scripts without trees, shaders that fail to build) is left out: references to it become null and a component that
//! is left out is removed from its GameObject. Each such case is reported in
//! [`Packed::warnings`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use unity_assets::typehash::Md4;
use unity_assets::value::{Object, Value};
pub use unity_assets::write::Compression;
use unity_assets::write::write_value;

use crate::assetbundle::{AssetBundleBuilder, builtin, class};
use crate::shrink::contents;
use crate::typetrees::TypeTrees;
use crate::unread;

/// GUID of `Library/unity default resources` in project files.
pub const DEFAULT_RESOURCES_GUID: &str = "0000000000000000e000000000000000";
/// GUID of `Resources/unity_builtin_extra` in project files.
pub const BUILTIN_EXTRA_GUID: &str = "0000000000000000f000000000000000";

/// Shaders of `unity_builtin_extra` the VRChat client has: Legacy Shaders/VertexLit and
/// Diffuse. The rest of that file is not in a player build, so a reference to it would dangle.
pub const PLAYER_SHADERS: [i64; 2] = [6, 7];

/// Classes a [`Source`] provides in their build form. The source imports or compiles textures,
/// AnimationClips and AnimatorControllers; an Avatar has its AvatarConstant in the asset.
pub const PASSTHROUGH: &[i32] = &[
    1,          // GameObject
    4,          // Transform
    20,         // Camera
    21,         // Material
    23,         // MeshRenderer
    28,         // Texture2D
    33,         // MeshFilter
    43,         // Mesh
    54,         // Rigidbody
    59,         // HingeJoint
    64,         // MeshCollider
    65,         // BoxCollider
    74,         // AnimationClip
    82,         // AudioSource
    84,         // RenderTexture
    86,         // CustomRenderTexture
    89,         // Cubemap
    213,        // Sprite
    90,         // Avatar
    91,         // AnimatorController
    95,         // Animator
    96,         // TrailRenderer
    108,        // Light
    111,        // Animation
    117,        // Texture3D
    120,        // LineRenderer
    121,        // Flare
    134,        // PhysicMaterial
    135,        // SphereCollider
    136,        // CapsuleCollider
    137,        // SkinnedMeshRenderer
    138,        // FixedJoint
    144,        // CharacterJoint
    145,        // SpringJoint
    153,        // ConfigurableJoint
    183,        // Cloth
    187,        // Texture2DArray
    198,        // ParticleSystem
    199,        // ParticleSystemRenderer
    221,        // AnimatorOverrideController
    319,        // AvatarMask
    895512359,  // AimConstraint
    1183024399, // LookAtConstraint
    1773428102, // ParentConstraint
    1818360608, // PositionConstraint
    1818360609, // RotationConstraint
    1818360610, // ScaleConstraint
];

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
    /// A script asset (a MonoScript) whose class has a tree in the packer's [`TypeTrees`].
    MonoScript {
        /// Script class name.
        script: String,
    },
    /// An object whose data goes to the bundle's `.resource` file (an AudioClip and its sound
    /// bank); it has no references and the packer sets its `m_Resource`.
    Resource {
        /// Unity ClassID.
        class_id: i32,
        /// The object.
        value: Value,
        /// The data.
        data: Vec<u8>,
    },
    /// A shader the source builds with [`Source::build_shader`] after the walk, when the
    /// keywords of every material using it are known.
    Shader,
    /// The object exists but can't be packed; the reason is reported.
    Unsupported(String),
    /// A built-in class as an earlier pack wrote it ([`Source::packed`]): serialized with the
    /// class's tree in the packer's [`TypeTrees`], build fixups applied, no references.
    Packed {
        /// Unity ClassID.
        class_id: i32,
        /// The object's bytes.
        data: Vec<u8>,
    },
}

/// Bump when what [`pack`] writes for an object without references changes (its build
/// fixups, chiefly), so sources stop returning old [`Loaded::Packed`] bytes.
pub const PACKED_VERSION: &[u8] = b"pack-written-1";

/// A shader built by a [`Source`] (from [`crate::shader::BuiltShader`] on Windows).
#[derive(Debug, Clone)]
pub struct ShaderBuild {
    /// Value for [`crate::json_value::value_from_json`] with the Shader tree; its top-level
    /// `m_Dependencies` is replaced.
    pub json: serde_json::Value,
    /// The textures its programs read.
    pub textures: BTreeSet<String>,
    /// Passes left out and why.
    pub warnings: Vec<String>,
}

/// A shader for [`Source::build_shaders`].
#[derive(Debug, Clone)]
pub struct ShaderRequest {
    pub guid: String,
    pub path_id: i64,
    /// The enabled keywords of each material using it.
    pub material_keywords: Vec<Vec<String>>,
}

/// Where the packer reads objects from.
pub trait Source {
    /// Object `path_id` of the asset `guid`; `Ok(None)` when there is no such object.
    fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String>;
    /// The GUID a non-zero PPtr `m_FileID` refers to.
    fn guid(&self, file_id: i64) -> Option<String>;
    /// The fallback chain of a shader [`Self::load`] returned as [`Loaded::Shader`], as
    /// (GUID, file ID), in Unity's order: the fallback, then its own.
    fn shader_fallbacks(&mut self, guid: &str, path_id: i64) -> Vec<(String, i64)> {
        let _ = (guid, path_id);
        Vec::new()
    }
    /// Builds shaders [`Self::load`] returned as [`Loaded::Shader`], in order.
    fn build_shaders(&mut self, shaders: &[ShaderRequest]) -> Vec<Result<ShaderBuild, String>> {
        let cannot = |_| Err("this source cannot build shaders".into());
        shaders.iter().map(cannot).collect()
    }
    /// Those of `textures` that the programs of a shader read, without building it.
    fn textures_read(
        &mut self,
        shader: &ShaderRequest,
        textures: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, String> {
        let _ = (shader, textures);
        Err("this source cannot build shaders".into())
    }
    /// Objects [`Self::load`] will be asked for next, which a source may get ready on several
    /// threads.
    fn prepare(&mut self, next: &[(&str, i64)]) {
        let _ = next;
    }
    /// The bytes [`pack`] wrote for object `path_id` of `guid`, which has no references; a
    /// source may keep them (keyed by [`PACKED_VERSION`] and the class's tree) and return them
    /// as [`Loaded::Packed`] next time.
    fn packed(&mut self, guid: &str, path_id: i64, class_id: i32, data: &[u8]) {
        let _ = (guid, path_id, class_id, data);
    }
}

/// Packing options.
#[derive(Debug, Clone, Default)]
pub struct PackOptions {
    /// Written to every `PipelineManager.blueprintId` (the avatar ID the upload reserved);
    /// `None` keeps the prefab's.
    pub blueprint_id: Option<String>,
    /// Adds `VRCTestMarker` to the root, as the SDK's Build & Test does.
    pub test_marker: bool,
    /// LZ4 is quick to write; LZMA is what the SDK uploads, about a third smaller.
    pub compression: Compression,
    /// Leaves out textures that materials have but their shaders' programs don't read.
    pub drop_unread_textures: bool,
    /// To see which textures a material reads whose shader also serves others: the GUID of a
    /// shader with the values of that material built in, by the GUID of the material's file. It
    /// isn't packed.
    pub own_shaders: HashMap<String, String>,
    /// Keeps one of textures and meshes that are the same, and changes them to pack smaller where
    /// nobody can see it.
    pub shrink: bool,
}

/// A packed bundle.
#[derive(Debug, Clone)]
pub struct Packed {
    /// The `.vrca` bytes.
    pub bytes: Vec<u8>,
    /// Size of its files before compression.
    pub unpacked: u64,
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

pub(crate) fn get_pptr(o: &Object) -> (i64, i64) {
    let int = |n: &str| match o.fields.iter().find(|(k, _)| k == n).map(|(_, v)| v) {
        Some(&Value::Int(i)) => i,
        Some(&Value::UInt(u)) => u as i64,
        _ => 0,
    };
    (int("m_FileID"), int("m_PathID"))
}

pub(crate) fn set_pptr(o: &mut Object, file_id: i64, path_id: i64) {
    for (k, v) in &mut o.fields {
        match k.as_str() {
            "m_FileID" => *v = Value::Int(file_id),
            "m_PathID" => *v = Value::Int(path_id),
            _ => {}
        }
    }
}

/// What Unity's build changes or fills in on objects as the project stores them. A change
/// here needs a new [`PACKED_VERSION`].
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

/// Materials' enabled keywords as [`Source::build_shader`] gets them: each set byte-sorted (as
/// Unity stores them) without duplicates, and each set once, in first-seen order.
pub fn keyword_sets(sets: impl IntoIterator<Item = Vec<String>>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for mut kw in sets {
        kw.sort();
        kw.dedup();
        if !out.contains(&kw) {
            out.push(kw);
        }
    }
    out
}

/// The enabled keywords of each packed material using shader `id` ([`keyword_sets`]).
fn material_keywords(packed: &[(i64, Kind, Value)], id: i64) -> Vec<Vec<String>> {
    let materials = packed
        .iter()
        .filter(|(_, kind, _)| matches!(kind, Kind::Class(class::MATERIAL)));
    let users = materials.filter(|(_, _, m)| unread::shader_of(m) == Some(id));
    keyword_sets(users.map(|(_, _, m)| enabled_keywords(m)))
}

fn enabled_keywords(material: &Value) -> Vec<String> {
    match material.get("m_ValidKeywords") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|k| k.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// Empties the texture slots that the shader of `material` reads only for other materials: the
/// shader `own`, which has the values of this one, doesn't. `kept`: the names of slots that stay
/// in any case. Returns the path IDs of the textures.
fn clear_read_for_others(
    source: &mut dyn Source,
    material: &mut Value,
    own: &str,
    mut kept: BTreeSet<String>,
) -> Result<Vec<i64>, String> {
    let in_question = &unread::textures_of(material) - &kept;
    if in_question.is_empty() {
        return Ok(Vec::new());
    }
    let own = ShaderRequest {
        guid: own.to_string(),
        path_id: SHADER_FILE_ID,
        material_keywords: keyword_sets([enabled_keywords(material)]),
    };
    kept.extend(source.textures_read(&own, &in_question)?);
    Ok(unread::clear_all_but(material, &kept))
}

/// ClassID of SkinnedMeshRenderer.
const SKINNED_MESH_RENDERER: i32 = 137;
/// The file IDs of the main objects in `.mat` and `.shader` files.
const MATERIAL_FILE_ID: i64 = 2_100_000;
const SHADER_FILE_ID: i64 = 4_800_000;

fn has_references(v: &mut Value) -> bool {
    let mut any = false;
    pptrs_mut(v, &mut |o| any |= get_pptr(o) != (0, 0));
    any
}

/// The external file a reference to built-in object `path_id` of `guid` stays in: only what
/// every player has.
fn player_file(guid: &str, path_id: i64) -> Option<(&'static str, [u8; 16])> {
    match guid {
        DEFAULT_RESOURCES_GUID => Some(builtin::DEFAULT_RESOURCES),
        BUILTIN_EXTRA_GUID if PLAYER_SHADERS.contains(&path_id) => Some(builtin::BUILTIN_EXTRA),
        _ => None,
    }
}

/// Textures and meshes by what is in them, to find those that are the same.
#[derive(Default)]
struct Copies(HashMap<(i32, [u8; 16]), i64>);

impl Copies {
    /// The path ID of an earlier object with the contents of this one, which else is the first.
    fn first(&mut self, id: i64, class_id: i32, data: &[u8]) -> Option<i64> {
        let mut hash = Md4::new();
        hash.update(contents(class_id, data)?);
        let first = *self.0.entry((class_id, hash.finish())).or_insert(id);
        (first != id).then_some(first)
    }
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
    b.compression = opts.compression;
    let mut warnings: BTreeMap<String, usize> = BTreeMap::new();
    let mut warn = |w: String| *warnings.entry(w).or_default() += 1;

    let mut ids: HashMap<(String, i64), i64> = HashMap::new();
    let mut queue: VecDeque<(String, i64, i64)> = VecDeque::new();
    let root_id = b.alloc();
    ids.insert((root.0.to_owned(), root.1), root_id);
    queue.push_back((root.0.to_owned(), root.1, root_id));

    let mut packed: Vec<(i64, Kind, Value)> = Vec::new();
    let mut shaders: Vec<(i64, String, i64)> = Vec::new();
    let mut resources: Vec<(i64, i32, Value, Vec<u8>)> = Vec::new();
    let mut dropped: HashSet<i64> = HashSet::new();
    // Path IDs that turned out to be something already written under another ID.
    let mut alias: HashMap<i64, i64> = HashMap::new();
    let mut copies = Copies::default();
    let mut written = 0;
    let mut prepared = 0;
    loop {
        if prepared == 0 {
            let next: Vec<_> = queue.iter().map(|(g, p, _)| (g.as_str(), *p)).collect();
            source.prepare(&next);
            prepared = queue.len();
        }
        let Some((guid, path_id, id)) = queue.pop_front() else {
            break;
        };
        prepared -= 1;
        let (kind, mut value) = match source.load(&guid, path_id)? {
            Some(Loaded::Object { class_id, value }) if PASSTHROUGH.contains(&class_id) => {
                (Kind::Class(class_id), value)
            }
            Some(Loaded::Packed { class_id, data }) if PASSTHROUGH.contains(&class_id) => {
                if opts.shrink
                    && let Some(same) = copies.first(id, class_id, &data)
                {
                    alias.insert(id, same);
                    continue;
                }
                b.add_data(id, class_id, data);
                written += 1;
                continue;
            }
            Some(Loaded::Resource {
                class_id,
                value,
                data,
            }) => {
                resources.push((id, class_id, value, data));
                continue;
            }
            Some(Loaded::Object { class_id, .. } | Loaded::Packed { class_id, .. }) => {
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
            Some(Loaded::Shader) => {
                shaders.push((id, guid, path_id));
                continue;
            }
            Some(Loaded::MonoScript { script }) => {
                if trees.script(&script).is_none() {
                    return Err(format!("source returned script {script} without a tree"));
                }
                match b.mono_script(&script) {
                    Some(other) => {
                        alias.insert(id, other);
                    }
                    None => b.add_mono_script(id, &script),
                }
                continue;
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
                Some(t) if let Some(file) = player_file(t, pid) => {
                    if let Value::Object(e) = b.external(file, pid) {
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
            let tree = trees
                .class(c)
                .ok_or(format!("no type tree for class {c}"))?;
            let data = write_value(tree, &value).map_err(|e| format!("object {id}: {e}"))?;
            source.packed(&guid, path_id, c, &data);
            if opts.shrink
                && let Some(same) = copies.first(id, c, &data)
            {
                alias.insert(id, same);
                continue;
            }
            b.add_data(id, c, data);
            written += 1;
            continue;
        }
        packed.push((id, kind, value));
    }

    for (_, _, value) in &mut packed {
        pptrs_mut(value, &mut |o| {
            if let (0, id) = get_pptr(o)
                && let Some(&to) = alias.get(&id)
            {
                set_pptr(o, 0, to);
            }
        });
    }

    // Each shader's keyword sets: of the materials using it, or using one that falls back to it.
    let mut sets: HashMap<i64, Vec<Vec<String>>> = (shaders.iter())
        .map(|(id, ..)| (*id, material_keywords(&packed, *id)))
        .collect();
    let mut fallbacks: HashMap<i64, Vec<(String, i64)>> = HashMap::new();
    let used = shaders.len();
    let mut i = 0;
    while let Some((id, guid, path_id)) = shaders.get(i).cloned() {
        let chain = source.shader_fallbacks(&guid, path_id);
        for (g, p) in &chain {
            if player_file(g, *p).is_some() {
                continue;
            }
            let fallback = *ids.entry((g.clone(), *p)).or_insert_with(|| {
                let n = b.alloc();
                shaders.push((n, g.clone(), *p));
                n
            });
            // The chain is complete, so only the shaders materials use pass their sets on.
            if i < used {
                let more = sets.get(&id).cloned().unwrap_or_default();
                sets.entry(fallback).or_default().extend(more);
            }
        }
        fallbacks.insert(id, chain);
        i += 1;
    }
    let (shader_ids, requests): (Vec<i64>, Vec<ShaderRequest>) = shaders
        .into_iter()
        .map(|(id, guid, path_id)| {
            let material_keywords = keyword_sets(sets.remove(&id).unwrap_or_default());
            let request = ShaderRequest {
                guid,
                path_id,
                material_keywords,
            };
            (id, request)
        })
        .unzip();
    let mut built = Vec::new();
    let mut textures: HashMap<i64, BTreeSet<String>> = HashMap::new();
    for (id, shader) in shader_ids.into_iter().zip(source.build_shaders(&requests)) {
        match shader {
            Ok(s) => {
                s.warnings.into_iter().for_each(&mut warn);
                textures.insert(id, s.textures);
                built.push((id, s.json));
            }
            Err(e) => {
                warn(format!("shader not built: {e}"));
                dropped.insert(id);
            }
        }
    }
    if opts.drop_unread_textures {
        let of_fallbacks = |chain: &Vec<(String, i64)>| -> BTreeSet<String> {
            let read = chain.iter().filter_map(|f| textures.get(ids.get(f)?));
            read.flatten().cloned().collect()
        };
        let read_by_fallbacks: HashMap<i64, BTreeSet<String>> = (fallbacks.iter())
            .map(|(id, chain)| (*id, of_fallbacks(chain)))
            .collect();
        for (id, read) in &read_by_fallbacks {
            let all = textures.entry(*id).or_default();
            all.extend(read.iter().cloned());
        }
        textures.retain(|id, _| !dropped.contains(id));
        let own_shaders: HashMap<i64, &String> = (opts.own_shaders.iter())
            .filter_map(|(guid, own)| Some((*ids.get(&(guid.clone(), MATERIAL_FILE_ID))?, own)))
            .collect();
        let materials =
            (packed.iter_mut()).filter(|(_, kind, _)| matches!(kind, Kind::Class(class::MATERIAL)));
        let mut cleared = Vec::new();
        for (id, _, material) in materials {
            cleared.extend(unread::clear_unread(material, &textures));
            let Some(own) = own_shaders.get(id) else {
                continue;
            };
            let shader = unread::shader_of(material);
            let by_fallbacks = shader.and_then(|id| read_by_fallbacks.get(&id));
            let kept = by_fallbacks.cloned().unwrap_or_default();
            match clear_read_for_others(source, material, own, kept) {
                Ok(more) => cleared.extend(more),
                Err(e) => warn(format!("textures that may not be needed stay: {e}")),
            }
        }
        let values = packed.iter_mut().map(|(_, _, value)| value);
        let left_out = unread::unreferenced(cleared, values);
        written -= b.remove(&left_out);
        resources.retain(|(id, ..)| !left_out.contains(id));
        packed.retain(|(id, ..)| !left_out.contains(id));
    }
    if opts.shrink {
        b.shrink()?;
    }
    for (id, mut json) in built {
        let mut dependencies = Vec::new();
        for (i, (g, p)) in fallbacks.remove(&id).into_iter().flatten().enumerate() {
            let pptr = match player_file(&g, p) {
                Some(file) => b.external(file, p),
                None => match ids.get(&(g, p)) {
                    Some(n) if !dropped.contains(n) => crate::assetbundle::pptr(0, *n),
                    // Without its fallback a shader still draws; it may not cast shadows.
                    _ => {
                        if i == 0 {
                            json["m_ParsedForm"]["m_FallbackName"] = "".into();
                        }
                        continue;
                    }
                },
            };
            if let Value::Object(e) = pptr {
                let (f, p) = get_pptr(&e);
                dependencies.push(serde_json::json!({ "m_FileID": f, "m_PathID": p }));
            }
        }
        json["m_Dependencies"] = dependencies.into();
        let tree = trees.class(class::SHADER).ok_or("no Shader type tree")?;
        let value = crate::json_value::value_from_json(tree, &json)?;
        b.add_serialized(id, class::SHADER, &value)?;
        written += 1;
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

    let objects = written + packed.len() + resources.len();
    for (id, class_id, value, data) in resources {
        b.add_with_resource(id, class_id, value, &data, &bundle_name)?;
    }
    for (id, kind, value) in packed {
        match kind {
            Kind::Class(c) => b.add(id, c, value),
            Kind::Script(s) => b.add_script(id, &s, value),
        }
    }
    let (bytes, unpacked) = b.build_sized(&bundle_name, &asset_path, root_id)?;
    Ok(Packed {
        unpacked,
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
        /// Whether `build_shader` succeeds.
        shader_builds: bool,
        /// Keywords `build_shader` was given.
        built_with: Vec<Vec<String>>,
        /// What `packed` was given; `load` returns it as [`Loaded::Packed`].
        kept: Vec<(String, i64, i32, Vec<u8>)>,
    }

    /// Ref/FallbackDiffuse as Unity built it, with its blob (the dump abbreviates it).
    fn fixture_shader() -> ShaderBuild {
        let fx = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/unity-ref/shaders/ref-fallbackdiffuse");
        let read = |ext: &str| std::fs::read(fx.with_extension(ext)).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&read("shader.json")).unwrap();
        let compressed = lz4_flex::block::compress(&read("d3d11.blob"));
        json["compressedLengths"] = serde_json::json!([[compressed.len()]]);
        json["compressedBlob"] = serde_json::json!(compressed);
        ShaderBuild {
            json,
            textures: BTreeSet::from(["_MainTex".to_string()]),
            warnings: Vec::new(),
        }
    }

    impl Source for Fake {
        fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
            let new = |c: i32| default_value(self.trees.class(c).unwrap());
            let set = |v: &mut Value, k: &str, x: Value| v.set(k, x).unwrap();
            if let Some((_, _, class_id, data)) = self
                .kept
                .iter()
                .find(|k| (k.0.as_str(), k.1) == (guid, path_id))
            {
                return Ok(Some(Loaded::Packed {
                    class_id: *class_id,
                    data: data.clone(),
                }));
            }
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
                    let cs = [11, 12, 13, 14].map(component).to_vec();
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
                ("prefab", 14) => {
                    let mut mr = new(23);
                    set(&mut mr, "m_GameObject", pptr(0, 10));
                    let mats = vec![pptr(2, 2100000), pptr(2, 2100001)];
                    set(&mut mr, "m_Materials", Value::Array(mats));
                    Loaded::Object {
                        class_id: 23,
                        value: mr,
                    }
                }
                ("mats", 2100000 | 2100001) => {
                    let mut m = new(21);
                    set(&mut m, "m_Shader", pptr(3, 4800000));
                    let kw: &[&str] = if path_id == 2100000 { &["B", "A"] } else { &[] };
                    let kw = kw.iter().map(|k| Value::String((*k).into())).collect();
                    set(&mut m, "m_ValidKeywords", Value::Array(kw));
                    Loaded::Object {
                        class_id: 21,
                        value: m,
                    }
                }
                ("shader", 4800000) => Loaded::Shader,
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
            Some(
                ["mesh", "mats", "shader"]
                    .get(file_id as usize - 1)?
                    .to_string(),
            )
        }

        fn shader_fallbacks(&mut self, guid: &str, _: i64) -> Vec<(String, i64)> {
            let builtin = |id| (BUILTIN_EXTRA_GUID.to_string(), id);
            match guid {
                "shader" => vec![builtin(30), builtin(6)],
                _ => vec![builtin(6)],
            }
        }

        fn build_shaders(&mut self, shaders: &[ShaderRequest]) -> Vec<Result<ShaderBuild, String>> {
            let build = |s: &ShaderRequest| {
                if (s.guid.as_str(), s.path_id) == (BUILTIN_EXTRA_GUID, 30) {
                    // The fallback gets the sets of the materials falling back to it.
                    assert_eq!(s.material_keywords, self.built_with);
                    return Ok(fixture_shader());
                }
                assert_eq!((s.guid.as_str(), s.path_id), ("shader", 4800000));
                self.built_with = s.material_keywords.clone();
                if self.shader_builds {
                    Ok(fixture_shader())
                } else {
                    Err("FXC failed".into())
                }
            };
            shaders.iter().map(build).collect()
        }

        fn packed(&mut self, guid: &str, path_id: i64, class_id: i32, data: &[u8]) {
            self.kept
                .push((guid.to_owned(), path_id, class_id, data.to_vec()));
        }
    }

    #[test]
    fn objects_without_references_are_handed_back_and_reused_as_written() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut src = Fake {
            trees: trees.clone(),
            shader_builds: true,
            built_with: Vec::new(),
            kept: Vec::new(),
        };
        let mesh_of = |src: &mut Fake| {
            let packed = pack(&trees, src, ("prefab", 10), &PackOptions::default()).unwrap();
            assert_eq!(packed.objects, 9);
            let b = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
            let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
            let o = f.objects.iter().find(|o| o.class_id == 43).unwrap();
            f.read_value(o, &ReadLimits::default()).unwrap()
        };
        let first = mesh_of(&mut src);
        // Only the mesh has no references.
        let kept: Vec<_> = src.kept.iter().map(|k| (k.0.as_str(), k.1, k.2)).collect();
        assert_eq!(kept, [("mesh", 4300000, 43)]);
        let second = mesh_of(&mut src);
        assert_eq!(second, first);
        assert_eq!(
            src.kept.len(),
            1,
            "a reused object is not handed back again"
        );
    }

    #[test]
    fn packs_the_referenced_graph() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut src = Fake {
            trees: trees.clone(),
            shader_builds: true,
            built_with: Vec::new(),
            kept: Vec::new(),
        };
        let packed = pack(&trees, &mut src, ("prefab", 10), &PackOptions::default()).unwrap();
        // GameObject, Transform, MeshFilter, Mesh, MeshRenderer, 2 Materials, Shader and its fallback.
        assert_eq!(packed.objects, 9);
        // Each material's keyword set once, sorted.
        assert_eq!(src.built_with, [vec!["A".to_string(), "B".into()], vec![]]);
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
        assert_eq!(cs.len(), 3);
        let (shader_id, _) = read(48);
        let (_, mat) = read(21);
        assert_eq!(target(mat.get("m_Shader").unwrap()), (0, shader_id));
    }

    #[test]
    fn a_shader_that_fails_to_build_is_left_out() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut src = Fake {
            trees: trees.clone(),
            shader_builds: false,
            built_with: Vec::new(),
            kept: Vec::new(),
        };
        let packed = pack(&trees, &mut src, ("prefab", 10), &PackOptions::default()).unwrap();
        assert_eq!(packed.objects, 8);
        assert_eq!(packed.warnings, ["no tree", "shader not built: FXC failed"]);
        let b = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
        let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
        for o in f.objects.iter().filter(|o| o.class_id == 21) {
            let mat = f.read_value(o, &ReadLimits::default()).unwrap();
            let Some(Value::Object(s)) = mat.get("m_Shader") else {
                panic!()
            };
            assert_eq!(get_pptr(s), (0, 0));
        }
    }

    /// Two objects, each with a mesh of its own. The meshes differ only in their names.
    struct TwoMeshes {
        trees: TypeTrees,
    }

    impl Source for TwoMeshes {
        fn load(&mut self, _: &str, path_id: i64) -> Result<Option<Loaded>, String> {
            let object = |class_id: i32, fields: Vec<(&str, Value)>| {
                let mut value = default_value(self.trees.class(class_id).unwrap());
                for (field, v) in fields {
                    value.set(field, v).unwrap();
                }
                Some(Loaded::Object { class_id, value })
            };
            Ok(match path_id {
                1 => {
                    let component = |id: i64| {
                        Value::Object(Object {
                            type_name: "ComponentPair".into(),
                            fields: vec![("component".into(), pptr(0, id))],
                        })
                    };
                    let components = [2, 3].map(component).to_vec();
                    object(1, vec![("m_Component", Value::Array(components))])
                }
                2 | 3 => object(33, vec![("m_Mesh", pptr(0, path_id + 2))]),
                4 | 5 => {
                    let name = Value::String("Body".repeat(path_id as usize));
                    object(43, vec![("m_Name", name)])
                }
                _ => None,
            })
        }

        fn guid(&self, _: i64) -> Option<String> {
            None
        }

        fn build_shaders(&mut self, _: &[ShaderRequest]) -> Vec<Result<ShaderBuild, String>> {
            Vec::new()
        }
    }

    #[test]
    fn meshes_that_are_the_same_are_kept_once_when_shrinking() {
        let trees = TypeTrees::unity_2022_3_22f1();
        for (shrink, expected) in [(false, 2), (true, 1)] {
            let mut source = TwoMeshes {
                trees: trees.clone(),
            };
            let options = PackOptions {
                shrink,
                ..PackOptions::default()
            };
            let packed = pack(&trees, &mut source, ("avatar", 1), &options).unwrap();
            let b = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
            let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
            let of_class = |class: i32| f.objects.iter().filter(move |o| o.class_id == class);
            let meshes: HashSet<i64> = of_class(43).map(|o| o.path_id).collect();
            assert_eq!(meshes.len(), expected);
            let used = of_class(33).map(|o| {
                let filter = f.read_value(o, &ReadLimits::default()).unwrap();
                let Some(Value::Object(mesh)) = filter.get("m_Mesh") else {
                    panic!()
                };
                get_pptr(mesh).1
            });
            assert_eq!(used.collect::<HashSet<_>>(), meshes);
        }
    }

    /// A clip whose bindings name a script through two different references (as a DLL script
    /// can be: by its DLL's GUID or another asset's) gets one MonoScript, also used by the
    /// script's MonoBehaviours.
    struct ClipSource {
        trees: TypeTrees,
    }

    impl Source for ClipSource {
        fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
            let set = |v: &mut Value, k: &str, x: Value| v.set(k, x).unwrap();
            Ok(Some(match (guid, path_id) {
                ("clip", 7400000) => {
                    let mut c = default_value(self.trees.class(74).unwrap());
                    let binding = |script: Value| {
                        Value::Object(Object {
                            type_name: "GenericBinding".into(),
                            fields: vec![
                                ("path".into(), Value::UInt(0)),
                                ("attribute".into(), Value::UInt(0)),
                                ("script".into(), script),
                                ("typeID".into(), Value::Int(114)),
                                ("customType".into(), Value::UInt(24)),
                                ("isPPtrCurve".into(), Value::UInt(0)),
                                ("isIntCurve".into(), Value::UInt(0)),
                                ("isSerializeReferenceCurve".into(), Value::UInt(0)),
                            ],
                        })
                    };
                    let bindings = vec![binding(pptr(1, 99)), binding(pptr(2, 99))];
                    set(
                        &mut c,
                        "m_ClipBindingConstant.genericBindings",
                        Value::Array(bindings),
                    );
                    set(
                        &mut c,
                        "m_ClipBindingConstant.pptrCurveMapping",
                        Value::Array(vec![pptr(3, 5)]),
                    );
                    Loaded::Object {
                        class_id: 74,
                        value: c,
                    }
                }
                ("dll" | "other", 99) => Loaded::MonoScript {
                    script: "VRCPhysBone".into(),
                },
                ("physbone", 5) => {
                    let s = self.trees.script("VRCPhysBone").unwrap();
                    Loaded::Script {
                        script: "VRCPhysBone".into(),
                        value: default_value(&s.tree),
                    }
                }
                _ => return Ok(None),
            }))
        }

        fn guid(&self, file_id: i64) -> Option<String> {
            Some(
                ["dll", "other", "physbone"]
                    .get(file_id as usize - 1)?
                    .to_string(),
            )
        }
    }

    #[test]
    fn script_references_become_the_bundles_mono_script() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut src = ClipSource {
            trees: trees.clone(),
        };
        let packed = pack(&trees, &mut src, ("clip", 7400000), &PackOptions::default()).unwrap();
        assert!(packed.warnings.is_empty(), "{:?}", packed.warnings);
        let b = UnityFsBundle::parse(packed.bytes, &LoadOptions::default()).unwrap();
        let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
        let limits = ReadLimits::default();
        let scripts: Vec<_> = f.objects.iter().filter(|o| o.class_id == 115).collect();
        assert_eq!(scripts.len(), 1);
        let ms = f.read_value(scripts[0], &limits).unwrap();
        assert_eq!(ms.get("m_ClassName").unwrap().as_str(), Some("VRCPhysBone"));
        let target = |v: &Value| {
            let Value::Object(o) = v else { panic!() };
            get_pptr(o)
        };
        let clip = f.objects.iter().find(|o| o.class_id == 74).unwrap();
        let clip = f.read_value(clip, &limits).unwrap();
        let bindings = clip
            .get("m_ClipBindingConstant")
            .and_then(|c| c.get("genericBindings"));
        let Some(Value::Array(bs)) = bindings else {
            panic!()
        };
        for b in bs {
            assert_eq!(target(b.get("script").unwrap()), (0, scripts[0].path_id));
        }
        let pb = f.objects.iter().find(|o| o.class_id == 114).unwrap();
        let pb = f.read_value(pb, &limits).unwrap();
        assert_eq!(target(pb.get("m_Script").unwrap()), (0, scripts[0].path_id));
    }
}
