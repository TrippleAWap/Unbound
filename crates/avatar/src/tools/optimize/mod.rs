//! Makes an avatar cheaper to draw without a visible change: what nothing can ever show leaves it,
//! and meshes that are always shown together become one. Runs on a copy, after the avatar's tools.

mod animated;
mod constants;
mod materials;
mod merging;
mod shaders;
mod shapes;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use import::clip_build::RendererValue;
use import::project::Project;
use import::yaml::Node;
use import::yaml_edit::{float, local_ref, map_of, text, vector};
use serde::{Deserialize, Serialize};
use unity_assets::classes::Aabb;
use unity_assets::mesh::Mesh;

use super::animators::{ANIMATOR, Animators, Work, curves_mut};
use super::clip_text::Curve;
use super::cutting::{SKINNED_MESH, put_mesh, set_mesh};
use super::docs::{self, asset, boolean, integer, items, local, string};
use super::mesh_edit::{Fate, corners_of, primitives, split};
use super::modular::body;
use super::scene::Scene;
use crate::{Session, assets};
use animated::{Animated, NameHash, name_hash};
pub(crate) use materials::reachable_materials;
use shaders::Shaders;

/// Dance worlds animate the shapes of the mesh by this name, by their Japanese names.
const DANCE_WORLD_MESH: &str = "Body";

/// The component that plays clips without a controller.
const LEGACY_ANIMATION: i32 = 111;

/// What an avatar is optimized for. The shaders its materials get differ, and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptimizeFor {
    /// The least work for the graphics card: a shader for each material, with all its values.
    Rendering,
    /// The smallest file: one shader for all materials that used the same, with the values they
    /// have in common.
    Size,
}

impl OptimizeFor {
    pub const ALL: [OptimizeFor; 2] = [OptimizeFor::Rendering, OptimizeFor::Size];

    pub fn label(self) -> &'static str {
        match self {
            OptimizeFor::Rendering => "Rendering",
            OptimizeFor::Size => "Size",
        }
    }
}

/// An optimized avatar.
pub struct Optimized {
    pub project: Project,
    pub before: Cost,
    pub after: Cost,
    /// Materials whose values became part of their shader.
    pub simplified_materials: usize,
    /// For materials whose shader doesn't have all their values built in: the GUID of a copy that
    /// does, by the GUID of their file. See [`builder::pack::PackOptions::own_shaders`].
    pub own_shaders: HashMap<String, String>,
    /// Why something was left as it was.
    pub notes: Vec<String>,
}

/// What drawing the avatar's skinned meshes takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub meshes: usize,
    pub material_slots: usize,
    pub vertices: usize,
    pub blend_shapes: usize,
}

/// A skinned renderer whose mesh may change.
struct Part {
    object: usize,
    renderer: i64,
    /// Where the prefab has it, which is how animations call it.
    path: String,
    mesh: Arc<Mesh>,
    /// The file IDs of its bones.
    bones: Vec<i64>,
    materials: Vec<Node>,
    /// Of each blend shape.
    weights: Vec<f32>,
    /// Of the renderer, in the space of its root bone.
    bounds: Aabb,
    /// Without one, shaders see its vertices in the space of its own object.
    has_root_bone: bool,
    /// Others than animations refer to it, so it can't go into another.
    is_named: bool,
    is_changed: bool,
}

/// Optimizes `prefab`, whose tools were applied. `meshes`: where decoded meshes are kept.
pub fn optimize(
    project: &Project,
    prefab: &str,
    meshes: Option<&Path>,
    goal: OptimizeFor,
) -> Result<Optimized, String> {
    let guid = project.guid_of(prefab).ok_or("prefab not in package")?;
    let guid = guid.to_string();
    let mut session = Session::new(project.clone(), Path::new(""), prefab, meshes)?;
    let mut project = project.clone();
    let mut scene = Scene::load(&project, &guid)?;
    let stem = prefab.rsplit('/').next().unwrap_or("Avatar");
    let stem = assets::file_name(stem.trim_end_matches(".prefab"));
    let folder = format!("{}/{stem}/Optimized", assets::FOLDER);

    let before = cost(&scene, &session);
    let mut notes = Vec::new();
    let mut w = Work {
        project: &mut project,
        scene: &mut scene,
        notes: &mut notes,
    };
    let mut animators = Animators::load(&mut w, folder.clone())?;
    let unread = animators.unread_motions(w.project);
    if !unread.is_empty() {
        let files = unread.join(", ");
        return Ok(Optimized {
            project: Project::clone(session.project()),
            before,
            after: before,
            simplified_materials: 0,
            own_shaders: HashMap::new(),
            notes: vec![format!(
                "nothing was optimized: animations inside {files} could need any of it"
            )],
        });
    }
    let objects = w.scene.subtree(w.scene.root).into_iter();
    let played_by_objects: Vec<&str> = objects.flat_map(|n| played_by(w.scene, n)).collect();
    let animated = Animated::read(&mut animators, w.project, &played_by_objects)?;
    let face = Face::read(w.scene);
    let mut parts = parts(w.scene, &session, &animated, &face);
    remove_unseen(w.scene, &mut parts, &animated, &face);
    for p in &mut parts {
        remove_unused_shapes(p, &animated, &face);
        remove_unused_vertices(p);
    }
    parts.sort_by_key(|p| !p.is_named);

    let mut shaders = Shaders::new(&session);
    let mut moved = MovedCurves::default();
    for group in merging::groups(w.scene, parts, &animated, &mut shaders) {
        moved.add(&group, &animated);
        for p in &group[1..] {
            w.scene.remove_component(p.renderer);
        }
        let merged = merging::merge(group, &mut shaders);
        if merged.is_changed {
            let mesh = put_mesh(w.project, &folder, &merged.mesh);
            write(w.scene, &merged, &mesh);
        }
    }
    moved.rename(&mut animators, w.project)?;
    animators.save(w.project)?;
    scene.finish().save(&mut project, &guid)?;

    let shown = reachable_materials(&project, &guid);
    session.add_materials(shown.clone());
    let loaded = &session.avatar().materials;
    let shown = shown.iter().map(String::as_str);
    let shown: Vec<_> = shown.filter_map(|m| Some((m, loaded.get(m)?))).collect();
    let copied = constants::compile_in(&mut project, &shown, &animated, goal)?;

    let session = Session::new(project, Path::new(""), prefab, meshes)?;
    let after = cost(&Scene::load(session.project(), &guid)?, &session);
    Ok(Optimized {
        project: Project::clone(session.project()),
        before,
        after,
        simplified_materials: copied.materials,
        own_shaders: copied.own_shaders,
        notes,
    })
}

fn cost(scene: &Scene, session: &Session) -> Cost {
    let mut cost = Cost::default();
    for (_, d) in scene.components() {
        if d.class_id != SKINNED_MESH {
            continue;
        }
        cost.meshes += 1;
        cost.material_slots += items(&d.body, "m_Materials").len();
        let mesh = asset(&d.body, "m_Mesh").and_then(|g| session.avatar().meshes.get(&g));
        if let Some(mesh) = mesh {
            cost.vertices += mesh.vertex_count;
            cost.blend_shapes += mesh.blend_shapes.channels.len();
        }
    }
    cost
}

/// The renderers that nothing but animations and the avatar's descriptor refers to.
fn parts(scene: &Scene, session: &Session, animated: &Animated, face: &Face) -> Vec<Part> {
    let mut paths: HashMap<&str, usize> = HashMap::new();
    for n in scene.subtree(scene.root) {
        *paths.entry(&scene.objects[n].path).or_default() += 1;
    }
    let animates_itself = |n: usize| !played_by(scene, n).is_empty();
    let referred = referred_components(scene);
    let is_ours = |n: usize, renderer: i64| {
        let path = scene.objects[n].path.as_str();
        paths[path] == 1
            && !referred.contains(&renderer)
            && !animated.renderer(path).is_some_and(|r| r.swaps_materials)
            && !scene.ancestors(n).any(animates_itself)
    };
    let part = |(n, d): (usize, &import::yaml::Document)| {
        if d.class_id != SKINNED_MESH || !is_ours(n, d.file_id) {
            return None;
        }
        let mesh = session.avatar().meshes.get(&asset(&d.body, "m_Mesh")?)?;
        let weights = items(&d.body, "m_BlendShapeWeights").iter();
        let mut weights: Vec<f32> = weights
            .map(|w| w.as_str().and_then(|w| w.parse().ok()).unwrap_or(0.0))
            .collect();
        weights.resize(mesh.blend_shapes.channels.len(), 0.0);
        let bones = items(&d.body, "m_Bones").iter();
        let bones = bones.map(|b| docs::reference(Some(b)).map_or(0, |(id, _)| id));
        Some(Part {
            object: n,
            renderer: d.file_id,
            path: scene.objects[n].path.clone(),
            mesh: mesh.clone(),
            bones: bones.collect(),
            materials: items(&d.body, "m_Materials").to_vec(),
            weights,
            bounds: bounds(&d.body),
            has_root_bone: local(&d.body, "m_RootBone").is_some(),
            is_named: face.renderers.contains(&d.file_id)
                || scene.objects[n].path == DANCE_WORLD_MESH,
            is_changed: false,
        })
    };
    scene.components().filter_map(part).collect()
}

/// The GUIDs of the controllers and clips that components of object `n` play by themselves. The
/// Animator of the avatar plays what the descriptor names instead.
fn played_by(scene: &Scene, n: usize) -> Vec<&str> {
    let motions = scene.parts(n).flat_map(|d| match d.class_id {
        ANIMATOR if n != scene.root => d.body.get("m_Controller").into_iter().collect(),
        LEGACY_ANIMATION => {
            let clips = items(&d.body, "m_Animations").iter();
            clips.chain(d.body.get("m_Animation")).collect()
        }
        _ => Vec::new(),
    });
    motions
        .filter_map(|motion| docs::reference(Some(motion))?.1)
        .collect()
}

/// Everything components refer to, such as the mesh that particles come out of.
fn referred_components(scene: &Scene) -> HashSet<i64> {
    const GAME_OBJECT: i32 = 1;
    let descriptor = scene.of_class("VRCAvatarDescriptor");
    let mut referred = HashSet::new();
    for d in scene.docs.iter() {
        let is_descriptor = descriptor.iter().any(|(_, id)| *id == d.file_id);
        if !is_descriptor && d.class_id != GAME_OBJECT {
            collect_references(&d.body, &mut referred);
        }
    }
    referred
}

fn collect_references(n: &Node, into: &mut HashSet<i64>) {
    if let Some((id, None)) = docs::reference(Some(n)) {
        into.insert(id);
    }
    match n {
        Node::Map(m) => m.iter().for_each(|(_, v)| collect_references(v, into)),
        Node::Seq(s) => s.iter().for_each(|v| collect_references(v, into)),
        Node::Scalar(_) => {}
    }
}

/// Takes out the renderers that are off, or below an object that is, with nothing to turn it on.
fn remove_unseen(scene: &mut Scene, parts: &mut Vec<Part>, animated: &Animated, face: &Face) {
    parts.retain(|p| {
        let is_enabled = boolean(body(scene, p.renderer), "m_Enabled");
        let is_off = !is_enabled
            && animated
                .renderer(&p.path)
                .is_none_or(|r| r.settings.is_empty());
        let is_hidden = scene.ancestors(p.object).any(|n| {
            let o = &scene.objects[n];
            !o.active && animated.switches(&o.path).is_none()
        });
        let stays = !(is_off || is_hidden) || face.renderers.contains(&p.renderer);
        if !stays {
            scene.remove_component(p.renderer);
        }
        stays
    });
}

fn remove_unused_shapes(p: &mut Part, animated: &Animated, face: &Face) {
    let is_used = |i: usize, name: &str| {
        face.uses(p.renderer, i, name)
            || animated.shape(&p.path, name).is_some()
            || (p.path == DANCE_WORLD_MESH && !name.is_ascii())
    };
    if let Some((mesh, weights)) = shapes::without_unused(&p.mesh, &p.weights, &is_used) {
        p.mesh = Arc::new(mesh);
        p.weights = weights;
        p.is_changed = true;
    }
}

fn remove_unused_vertices(p: &mut Part) {
    let submeshes = 0..p.mesh.submeshes.len();
    let mut used = vec![false; p.mesh.vertex_count];
    for v in submeshes.flat_map(|s| primitives(&p.mesh, s)).flatten() {
        used[v as usize] = true;
    }
    if !used.contains(&false) {
        return;
    }
    let submeshes = p.mesh.submeshes.iter();
    let fates: Vec<Vec<Fate>> = submeshes
        .map(|s| vec![Fate::Stays; s.index_count as usize / corners_of(s.topology)])
        .collect();
    p.mesh = Arc::new(split(&p.mesh, &fates).mesh);
    p.is_changed = true;
}

fn bounds(renderer: &Node) -> Aabb {
    let triple = |field: &str| {
        let v = renderer.get("m_AABB").and_then(|b| b.get(field));
        ["x", "y", "z"].map(|axis| v.map_or(0.0, |v| docs::number(v, axis)))
    };
    Aabb {
        center: triple("m_Center"),
        extent: triple("m_Extent"),
    }
}

fn write(scene: &mut Scene, p: &Part, mesh: &str) {
    set_mesh(scene, p.renderer, mesh);
    let Some(b) = scene.docs.body_mut(p.renderer) else {
        return;
    };
    let bones = p.bones.iter().copied().map(local_ref);
    let weights = p.weights.iter().copied().map(float);
    b.set("m_Materials", Node::Seq(p.materials.clone()));
    b.set("m_Bones", Node::Seq(bones.collect()));
    b.set("m_BlendShapeWeights", Node::Seq(weights.collect()));
    let bounds = map_of([
        ("m_Center", vector(&p.bounds.center)),
        ("m_Extent", vector(&p.bounds.extent)),
    ]);
    b.set("m_AABB", bounds);
}

/// Curves for blend shapes and materials that are part of another renderer now.
#[derive(Default)]
struct MovedCurves {
    /// The path of the new renderer by the path of the old one and what the curve sets.
    to: HashMap<(NameHash, RendererValue), String>,
}

impl MovedCurves {
    /// Notes the curves of a group that is about to be merged into its first part. Those for what
    /// that has itself are there already.
    fn add(&mut self, group: &[Part], animated: &Animated) {
        let values = |p: &Part| -> Vec<RendererValue> {
            let shapes = p.mesh.blend_shapes.channels.iter();
            let animated = animated.renderer(&p.path).map(|r| r.values.keys());
            let shapes = shapes.map(|c| RendererValue::Shape(name_hash(&c.name)));
            shapes
                .chain(animated.into_iter().flatten().copied())
                .collect()
        };
        let main = &group[0].path;
        let mut there: HashSet<RendererValue> = values(&group[0]).into_iter().collect();
        for p in &group[1..] {
            for value in values(p) {
                if there.insert(value) {
                    let from = (name_hash(&p.path), value);
                    self.to.insert(from, main.clone());
                }
            }
        }
    }

    fn rename(&self, animators: &mut Animators, project: &mut Project) -> Result<(), String> {
        if self.to.is_empty() {
            return Ok(());
        }
        let find = |path: &str, class_id: i32, attribute: &str| {
            let value = RendererValue::set_by(attribute).filter(|_| class_id == SKINNED_MESH)?;
            self.to.get(&(name_hash(path), value)).cloned()
        };
        let in_text = |c: &Curve<'_>| find(&c.path, c.class_id, c.attribute.as_deref()?);
        let edit = |clip: &mut Node| {
            curves_mut(clip, &mut |c, _| {
                let class_id = integer(c, "classID") as i32;
                if let Some(new) = find(string(c, "path"), class_id, string(c, "attribute")) {
                    c.set("path", text(new));
                }
            });
        };
        animators.edit_motions(project, &|_| false, &in_text, &edit, &|_| {})
    }
}

/// The blend shapes the avatar descriptor drives.
struct Face {
    renderers: Vec<i64>,
    names: HashSet<String>,
    /// The renderer with the eyelids, and how many of its first shapes must keep their places.
    eyelids: Option<(i64, usize)>,
}

impl Face {
    fn read(scene: &Scene) -> Face {
        let mut face = Face {
            renderers: Vec::new(),
            names: HashSet::new(),
            eyelids: None,
        };
        let descriptor = scene.of_class("VRCAvatarDescriptor").first().copied();
        let Some((_, id)) = descriptor else {
            return face;
        };
        let b = body(scene, id);
        face.renderers.extend(local(b, "VisemeSkinnedMesh"));
        let visemes = items(b, "VisemeBlendShapes").iter();
        let names = visemes.filter_map(Node::as_str);
        let names = names.chain([string(b, "MouthOpenBlendShapeName")]);
        face.names = names.map(str::to_string).collect();
        if let Some(eyes) = b.get("customEyeLookSettings")
            && let Some(lids) = local(eyes, "eyelidsSkinnedMesh")
        {
            face.renderers.push(lids);
            let last = eyelid_shapes(eyes).into_iter().max();
            face.eyelids = last.map(|last| (lids, last + 1));
        }
        face
    }

    fn uses(&self, renderer: i64, index: usize, name: &str) -> bool {
        let keeps_place = |(lids, count)| lids == renderer && index < count;
        (self.renderers.contains(&renderer) && self.names.contains(name))
            || self.eyelids.is_some_and(keeps_place)
    }
}

/// Indices of the blink, look up and look down shapes, which Unity writes as a list or in hex.
fn eyelid_shapes(eyes: &Node) -> Vec<usize> {
    let listed = items(eyes, "eyelidsBlendshapes").iter();
    let mut shapes: Vec<i64> = listed.filter_map(Node::as_i64).collect();
    let hex = string(eyes, "eyelidsBlendshapes");
    let byte = |i: usize| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok();
    let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(byte).collect();
    let packed = bytes.as_chunks::<4>().0.iter();
    shapes.extend(packed.map(|b| i64::from(i32::from_le_bytes(*b))));
    let shapes = shapes.into_iter();
    shapes.filter_map(|i| i.try_into().ok()).collect()
}
