//! Assembles an avatar from a prefab: its transform hierarchy, renderers, and the meshes and
//! materials they use (by asset GUID).
//!
//! Prefabs made of other prefabs or model files are to be flattened first
//! ([`crate::flatten`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use unity_assets::classes::{
    GameObject, Material, MeshFilter, MeshRenderer, PPtr, SkinnedMeshRenderer, Transform,
};
use unity_assets::mesh::Mesh;
use unity_assets::reader::Endian;

use crate::parallel;
use crate::project::{Object, Project};
use crate::yaml::Document;

/// A transform node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// GameObject name.
    pub name: String,
    /// Parent node.
    pub parent: Option<usize>,
    /// Children, in order.
    pub children: Vec<usize>,
    /// Local position.
    pub position: [f32; 3],
    /// Local rotation `[x, y, z, w]`.
    pub rotation: [f32; 4],
    /// Local scale.
    pub scale: [f32; 3],
    /// `m_IsActive` of the GameObject (the node renders only if it and every ancestor are
    /// active).
    pub active: bool,
    /// File ID of the Transform in the prefab.
    pub transform_id: i64,
    /// File ID of the GameObject in the prefab.
    pub game_object_id: i64,
}

/// A renderer of a mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Renderer {
    /// Node of the renderer's GameObject.
    pub node: usize,
    /// `m_Enabled`.
    pub enabled: bool,
    /// Mesh asset GUID (and its file ID inside the asset).
    pub mesh: Option<(String, i64)>,
    /// Bone nodes, parallel to the mesh's bind poses.
    pub bones: Vec<Option<usize>>,
    /// Root bone node.
    pub root_bone: Option<usize>,
    /// Material asset GUIDs per submesh slot.
    pub materials: Vec<Option<String>>,
    /// SkinnedMeshRenderer (moved by bones and blend shapes), not MeshRenderer.
    pub skinned: bool,
    /// Blend shape weights (0–100) per channel.
    pub blend_shape_weights: Vec<f32>,
    /// File ID of the component in the prefab.
    pub component_id: i64,
}

/// A material with its references resolved to GUIDs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialAsset {
    /// The decoded material.
    pub material: Material,
    /// Shader asset GUID.
    pub shader: Option<String>,
    /// Texture asset GUID per texture property.
    pub textures: BTreeMap<String, String>,
}

/// An assembled avatar.
#[derive(Debug, Clone, Default)]
pub struct Avatar {
    /// Transform nodes; index 0 is the root.
    pub nodes: Vec<Node>,
    /// Mesh renderers.
    pub renderers: Vec<Renderer>,
    /// Meshes by GUID; copies of an avatar share them.
    pub meshes: BTreeMap<String, Arc<Mesh>>,
    /// Materials by [`material_key`].
    pub materials: BTreeMap<String, MaterialAsset>,
    /// GUID of the Avatar asset on the root Animator (humanoid definition).
    pub animator_avatar: Option<String>,
    /// Problems that did not stop the import.
    pub warnings: Vec<String>,
}

impl Avatar {
    /// Whether a node and all its ancestors are active.
    pub fn active_in_hierarchy(&self, mut n: usize) -> bool {
        loop {
            if !self.nodes[n].active {
                return false;
            }
            match self.nodes[n].parent {
                Some(p) => n = p,
                None => return true,
            }
        }
    }

    /// Node by GameObject name (first match).
    pub fn node_by_name(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    /// The path of a node below the root, as animation bindings name it (`Armature/Hips`).
    pub fn path(&self, mut n: usize) -> String {
        let mut parts = Vec::new();
        while let Some(p) = self.nodes[n].parent {
            parts.push(self.nodes[n].name.as_str());
            n = p;
        }
        parts.reverse();
        parts.join("/")
    }
}

fn value(o: &Object) -> Result<&unity_assets::value::Value, String> {
    o.value
        .as_ref()
        .ok_or_else(|| format!("no type tree for class {}", o.class_id))
}

/// Loads the prefab at `prefab_path` and everything its renderers reference. In `project`, the
/// prefab becomes a plain one ([`crate::flatten`]).
pub fn load(project: &mut Project, prefab_path: &str) -> Result<Avatar, String> {
    load_cached(project, prefab_path, None)
}

/// [`load`], keeping converted meshes in `cache` ([`crate::mesh_cache`], keyed by the asset's
/// bytes): parsing mesh YAML is most of an avatar's import time.
pub fn load_cached(
    project: &mut Project,
    prefab_path: &str,
    cache: Option<&std::path::Path>,
) -> Result<Avatar, String> {
    let warnings = crate::flatten::flatten(project, prefab_path)?;
    let mut avatar = reload(project, prefab_path, cache, Avatar::default())?;
    let of_project = project.warnings.iter().cloned();
    avatar.warnings.splice(0..0, of_project.chain(warnings));
    Ok(avatar)
}

/// [`load_cached`], taking the meshes and materials already decoded in `old` instead of
/// reading them again (after the prefab itself changed).
pub fn reload(
    project: &mut Project,
    prefab_path: &str,
    cache: Option<&std::path::Path>,
    old: Avatar,
) -> Result<Avatar, String> {
    let guid = project
        .guid_of(prefab_path)
        .ok_or_else(|| format!("{prefab_path}: not in the package"))?
        .to_string();
    let objects = project.objects(&guid)?;
    let mut av = Avatar {
        meshes: old.meshes,
        materials: old.materials,
        ..Avatar::default()
    };
    if objects.iter().any(|o| o.class_id == 1001 || o.stripped) {
        av.warnings
            .push("parts of the prefab that come from other prefabs are left out".into());
    }
    let by_id: HashMap<i64, &Object> = objects.iter().map(|o| (o.file_id, o)).collect();

    // Transforms → nodes.
    let mut transforms: Vec<(i64, Transform)> = Vec::new();
    for o in objects.iter().filter(|o| o.class_id == 4 && !o.stripped) {
        transforms.push((
            o.file_id,
            Transform::from_value(value(o)?).map_err(|e| e.to_string())?,
        ));
    }
    let roots: Vec<i64> = transforms
        .iter()
        .filter(|(_, t)| t.father.is_null())
        .map(|(id, _)| *id)
        .collect();
    let [root] = roots[..] else {
        return Err(format!(
            "{prefab_path}: expected one root transform, found {}",
            roots.len()
        ));
    };
    let tmap: HashMap<i64, &Transform> = transforms.iter().map(|(id, t)| (*id, t)).collect();
    let mut node_of: HashMap<i64, usize> = HashMap::new();
    let mut stack = vec![(root, None)];
    while let Some((tid, parent)) = stack.pop() {
        let t = tmap[&tid];
        let go = by_id
            .get(&t.game_object.path_id)
            .and_then(|o| o.value.as_ref())
            .map(GameObject::from_value)
            .transpose()
            .map_err(|e| e.to_string())?;
        let idx = av.nodes.len();
        av.nodes.push(Node {
            name: go.as_ref().map(|g| g.name.clone()).unwrap_or_default(),
            parent,
            children: Vec::new(),
            position: t.local_position,
            rotation: t.local_rotation,
            scale: t.local_scale,
            active: go.as_ref().is_none_or(|g| g.is_active),
            transform_id: tid,
            game_object_id: t.game_object.path_id,
        });
        node_of.insert(tid, idx);
        if let Some(p) = parent {
            av.nodes[p].children.push(idx);
        }
        // Reversed so children are visited (and numbered) in order.
        for c in t.children.iter().rev() {
            if tmap.contains_key(&c.path_id) {
                stack.push((c.path_id, Some(idx)));
            } else {
                av.warnings
                    .push(format!("transform {tid}: child {} missing", c.path_id));
            }
        }
    }
    // Children were pushed in visit order; restore declaration order.
    for (tid, t) in &transforms {
        if let Some(&n) = node_of.get(tid) {
            av.nodes[n].children = t
                .children
                .iter()
                .filter_map(|c| node_of.get(&c.path_id).copied())
                .collect();
        }
    }
    let node_of_go: HashMap<i64, usize> = av
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.game_object_id, i))
        .collect();

    let guid_of = |p: &Project, ptr: &PPtr| -> Option<String> {
        p.guid_for_file_id(i64::from(ptr.file_id))
            .map(str::to_owned)
    };
    for o in objects.iter().filter(|o| o.class_id == 137 && !o.stripped) {
        let smr = SkinnedMeshRenderer::from_value(value(o)?).map_err(|e| e.to_string())?;
        let Some(&node) = node_of_go.get(&smr.base.game_object.path_id) else {
            av.warnings.push(format!(
                "renderer {}: GameObject not in hierarchy",
                o.file_id
            ));
            continue;
        };
        let bone = |p: &PPtr| node_of.get(&p.path_id).copied();
        av.renderers.push(Renderer {
            node,
            enabled: smr.base.enabled,
            mesh: (!smr.mesh.is_null())
                .then(|| guid_of(project, &smr.mesh).map(|g| (g, smr.mesh.path_id)))
                .flatten(),
            bones: smr.bones.iter().map(bone).collect(),
            root_bone: smr.root_bone.as_ref().and_then(bone),
            materials: smr
                .base
                .materials
                .iter()
                .map(|m| Some(material_key(&guid_of(project, m)?, m.path_id)))
                .collect(),
            skinned: true,
            blend_shape_weights: smr.blend_shape_weights.clone(),
            component_id: o.file_id,
        });
    }
    let mut mesh_of: HashMap<i64, PPtr> = HashMap::new();
    for o in objects.iter().filter(|o| o.class_id == 33 && !o.stripped) {
        let f = MeshFilter::from_value(value(o)?).map_err(|e| e.to_string())?;
        mesh_of.insert(f.game_object.path_id, f.mesh);
    }
    for o in objects.iter().filter(|o| o.class_id == 23 && !o.stripped) {
        let r = MeshRenderer::from_value(value(o)?).map_err(|e| e.to_string())?;
        let object = r.base.game_object.path_id;
        let Some(&node) = node_of_go.get(&object) else {
            continue;
        };
        let mesh = mesh_of.get(&object).filter(|m| !m.is_null());
        av.renderers.push(Renderer {
            node,
            enabled: r.base.enabled,
            mesh: mesh.and_then(|m| Some((guid_of(project, m)?, m.path_id))),
            bones: Vec::new(),
            root_bone: None,
            materials: r
                .base
                .materials
                .iter()
                .map(|m| Some(material_key(&guid_of(project, m)?, m.path_id)))
                .collect(),
            skinned: false,
            blend_shape_weights: Vec::new(),
            component_id: o.file_id,
        });
    }

    // The Animator's Avatar (humanoid definition).
    for o in objects.iter().filter(|o| o.class_id == 95 && !o.stripped) {
        let ptr = o
            .value
            .as_ref()
            .and_then(|v| v.get("m_Avatar"))
            .and_then(|p| PPtr::from_value(p).ok());
        if let Some(p) = ptr.filter(|p| !p.is_null()) {
            av.animator_avatar = guid_of(project, &p);
        }
    }

    // Meshes and materials.
    let mut mesh_guids: Vec<String> = Vec::new();
    for g in av
        .renderers
        .iter()
        .filter_map(|r| r.mesh.as_ref().map(|(g, _)| g))
    {
        if !mesh_guids.contains(g) && !av.meshes.contains_key(g) {
            mesh_guids.push(g.clone());
        }
    }
    type Cached = (Option<std::path::PathBuf>, Option<Mesh>);
    let cached: Vec<Cached> = parallel::map(&mesh_guids, |g| {
        let made = project.assets.get(g).and_then(|a| a.data.as_deref());
        if let Some(m) = made.and_then(crate::mesh_cache::decode) {
            return (None, Some(m));
        }
        let path = cache.and_then(|dir| mesh_cache_path(project, g, dir));
        let mesh = path
            .as_deref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| crate::mesh_cache::decode(&b));
        (path, mesh)
    });
    let missing: Vec<String> = mesh_guids
        .iter()
        .zip(&cached)
        .filter(|(_, (_, m))| m.is_none())
        .map(|(g, _)| g.clone())
        .collect();
    // Parsing mesh YAML needs only `&Project`: it runs on a few threads; converting (which
    // numbers referenced GUIDs) stays in order.
    let parsed = parallel::map_on(MESH_PARSERS, &missing, |g| project.documents(g));
    let mut parsed = parsed.into_iter();
    for (g, (path, hit)) in mesh_guids.into_iter().zip(cached) {
        let mesh = match hit {
            Some(m) => Ok(m),
            None => parsed.next().expect("parsed every miss").and_then(|docs| {
                let objects = project.convert_all(&docs.unwrap_or_default());
                let mesh = mesh_from_objects(&objects);
                if let (Some(p), Ok(m)) = (&path, &mesh) {
                    write_cached_mesh(m, p);
                }
                mesh
            }),
        };
        match mesh {
            Ok(m) => {
                av.meshes.insert(g, Arc::new(m));
            }
            Err(e) => av.warnings.push(format!("mesh {g}: {e}")),
        }
    }
    let used: Vec<String> = av
        .renderers
        .iter()
        .flat_map(|r| r.materials.iter().flatten().cloned())
        .collect();
    add_materials(project, &mut av, used);
    Ok(av)
}

/// Loads materials the avatar doesn't have yet (e.g. ones animation swaps in); failures go to
/// `warnings`.
pub fn add_materials(
    project: &mut Project,
    av: &mut Avatar,
    keys: impl IntoIterator<Item = String>,
) {
    let new: BTreeSet<String> = keys
        .into_iter()
        .filter(|k| !av.materials.contains_key(k))
        .collect();
    // The materials of one file are next to each other, so each file is parsed once.
    let new = Vec::from_iter(new);
    let of_file: Vec<&[String]> = new
        .chunk_by(|a, b| split_object_key(a).0 == split_object_key(b).0)
        .collect();
    let parsed = parallel::map(&of_file, |keys| {
        project.documents(split_object_key(&keys[0]).0)
    });
    for (keys, docs) in of_file.into_iter().zip(parsed) {
        let docs = docs.map(Option::unwrap_or_default);
        for key in keys {
            let id = split_object_key(key).1;
            let loaded = (docs.as_ref().map_err(String::clone))
                .and_then(|d| material_from_documents(project, d, id));
            match loaded {
                Ok(m) => {
                    av.materials.insert(key.clone(), m);
                }
                Err(e) => av.warnings.push(format!("material {key}: {e}")),
            }
        }
    }
}

/// Decodes the Mesh in an asset file.
pub fn load_mesh(project: &mut Project, guid: &str) -> Result<Mesh, String> {
    mesh_from_objects(&project.objects(guid)?)
}

/// The Mesh in an asset file in the form of [`crate::mesh_cache`], converted at most once if there
/// is a `cache`.
pub fn encoded_mesh(
    project: &mut Project,
    guid: &str,
    cache: Option<&std::path::Path>,
) -> Result<Vec<u8>, String> {
    let made = project.assets.get(guid).and_then(|a| a.data.as_deref());
    if let Some(data) = made.filter(|d| crate::mesh_cache::is_encoded(d)) {
        return Ok(data.to_vec());
    }
    let path = cache.and_then(|dir| mesh_cache_path(project, guid, dir));
    let cached = path.as_deref().and_then(|p| std::fs::read(p).ok());
    if let Some(data) = cached.filter(|d| crate::mesh_cache::is_encoded(d)) {
        return Ok(data);
    }
    let mesh = load_mesh(project, guid)?;
    if let Some(p) = &path {
        write_cached_mesh(&mesh, p);
    }
    Ok(crate::mesh_cache::encode(&mesh))
}

/// Meshes parsed at a time: each takes hundreds of MB.
const MESH_PARSERS: usize = 3;

/// Bump when the mesh cache's contents change.
const MESH_CACHE_VERSION: &[u8] = b"unbound-mesh-2";

fn mesh_cache_path(
    project: &Project,
    guid: &str,
    dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let data = project.assets.get(guid)?.data.as_deref()?;
    let mut h = unity_assets::typehash::Md4::new();
    h.update(MESH_CACHE_VERSION);
    h.update(&[0]);
    h.update(data);
    let hex: String = h.finish().iter().map(|b| format!("{b:02x}")).collect();
    Some(dir.join(format!("{hex}.mesh")))
}

/// A failed write only costs a reparse next time.
fn write_cached_mesh(mesh: &Mesh, path: &std::path::Path) {
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, crate::mesh_cache::encode(mesh)).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn mesh_from_objects(objects: &[Object]) -> Result<Mesh, String> {
    let o = objects
        .iter()
        .find(|o| o.class_id == 43)
        .ok_or("no Mesh in the asset")?;
    Mesh::from_value(value(o)?, Endian::Little, None).map_err(|e| e.to_string())
}

/// The file ID of the material in a `.mat` file.
const MATERIAL_FILE_ID: i64 = 2_100_000;

/// What [`Avatar::materials`] calls a material: its file's GUID, and `guid:file ID` for one that
/// shares its file with other objects.
pub fn material_key(guid: &str, file_id: i64) -> String {
    object_key(guid, file_id, MATERIAL_FILE_ID)
}

/// An object of a file: the file's GUID if it is the file's `main` one, else `guid:file ID`.
pub fn object_key(guid: &str, file_id: i64, main: i64) -> String {
    if file_id == main {
        guid.to_owned()
    } else {
        format!("{guid}:{file_id}")
    }
}

/// The file of an [`object_key`] (or of a path written the same way), and the file ID if it
/// has one.
pub fn split_object_key(key: &str) -> (&str, Option<i64>) {
    match key.rsplit_once(':').map(|(file, id)| (file, id.parse())) {
        Some((file, Ok(id))) => (file, Some(id)),
        _ => (key, None),
    }
}

/// Decodes a material by its [`material_key`] and resolves its references.
pub fn load_material(project: &mut Project, key: &str) -> Result<MaterialAsset, String> {
    let (guid, id) = split_object_key(key);
    let docs = project.documents(guid)?.unwrap_or_default();
    material_from_documents(project, &docs, id)
}

/// The document of a file's material `id`, or of its first one.
pub fn material_document(docs: &[Document], id: Option<i64>) -> Option<&Document> {
    docs.iter()
        .find(|d| d.class_id == 21 && id.is_none_or(|id| d.file_id == id))
}

fn material_from_documents(
    project: &mut Project,
    docs: &[Document],
    id: Option<i64>,
) -> Result<MaterialAsset, String> {
    let doc = material_document(docs, id).ok_or("no Material in the asset")?;
    let o = project.convert(doc);
    let material = Material::from_value(value(&o)?).map_err(|e| e.to_string())?;
    let shader = project
        .guid_for_file_id(i64::from(material.shader.file_id))
        .map(str::to_owned);
    let textures = material
        .textures
        .iter()
        .filter(|(_, t)| !t.texture.is_null())
        .filter_map(|(n, t)| {
            let g = project.guid_for_file_id(i64::from(t.texture.file_id))?;
            Some((n.clone(), g.to_string()))
        })
        .collect();
    Ok(MaterialAsset {
        material,
        shader,
        textures,
    })
}
