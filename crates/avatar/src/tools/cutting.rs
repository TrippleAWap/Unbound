//! Parts of meshes that are cut out, or hidden while something applies: Mesh Cutter, its vertex
//! filters, Shape Changer's deletions, and Remove Vertex Color.
//!
//! What is always hidden leaves the mesh. What comes and goes hangs from added bones, whose
//! scale is animated to NaN: the GPU draws no triangle with such a corner.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use import::math::{Vec3, add, dot, qconj, qrotate, scale, sub};
use import::mesh_cache;
use import::mesh_yaml::MESH_FILE_ID;
use import::project::Project;
use import::texture::{Image, ImportSettings, import_layers};
use import::yaml::Node;
use import::yaml_edit::{asset_ref, local_ref, text};
use unity_assets::mesh::{BoneWeights4, Mesh, apply_blend_shapes};

use super::Body;
use super::animators::Work;
use super::condition::Condition;
use super::docs::{asset, boolean, integer, items, number, string};
use super::effects::{Binding, Effect, Reaction, Shapes, Value};
use super::mesh_edit::{Fate, corners_of, primitives, split};
use super::modular::{
    REMOVE_VERTEX_COLOR, VERTEX_FILTER_AXIS, VERTEX_FILTER_BONE, VERTEX_FILTER_MASK,
    VERTEX_FILTER_SHAPE, VERTEX_FILTER_UV_TILE, body, component_of, object,
};
use super::scene::{Pose, Scene};
use crate::assets;

/// The class of bindings that stand for a part of a mesh, until [`Sections::cut`] replaces them.
const SECTION: i32 = -1;
pub(super) const SKINNED_MESH: i32 = 137;
const MESH_FILTER: i32 = 33;

const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Meshes of the avatar by asset GUID.
pub(super) type Meshes = BTreeMap<String, Arc<Mesh>>;

/// Which corners of a triangle have to pass a filter.
#[derive(Clone, Copy)]
enum Corners {
    Any,
    All,
    /// The point in their middle.
    Centroid,
}

enum Test {
    /// On one side of a plane, in the renderer's space.
    Axis {
        center: Vec3,
        axis: Vec3,
    },
    Bone {
        bone: Option<usize>,
        least: f32,
    },
    /// Where a texture has one color.
    Mask {
        material: usize,
        texture: Option<String>,
        level: u8,
        channel: usize,
    },
    /// Moved by any of some blend shapes.
    Shape {
        shapes: Vec<String>,
        least: f32,
    },
    UvTile {
        channel: usize,
        u: Range,
        v: Range,
        inverted: bool,
    },
}

/// Ends of a range that count, and whether they belong to it.
struct Range {
    min: Option<(f32, bool)>,
    max: Option<(f32, bool)>,
}

impl Range {
    fn read(b: &Node, axis: char) -> Range {
        let end = |which: &str| {
            let used = boolean(b, &format!("m_use{}{which}", axis.to_ascii_uppercase()));
            let field = format!("m_{axis}{which}");
            used.then(|| (number(b, &field), boolean(b, &format!("{field}Inclusive"))))
        };
        Range {
            min: end("Min"),
            max: end("Max"),
        }
    }

    fn contains(&self, v: f32) -> bool {
        let above = |(end, inclusive)| v > end || (inclusive && v == end);
        let below = |(end, inclusive)| v < end || (inclusive && v == end);
        self.min.is_none_or(above) && self.max.is_none_or(below)
    }
}

struct Filter {
    test: Test,
    corners: Corners,
}

/// A part of an object's mesh.
struct Section {
    object: usize,
    filters: Vec<Filter>,
    /// Needs every filter rather than any.
    all: bool,
}

/// The parts of meshes that reactions hide.
#[derive(Default)]
pub(super) struct Sections {
    list: Vec<Section>,
    of_shapes: HashMap<(usize, String), usize>,
}

fn corners(b: &Node) -> Corners {
    match integer(b, "m_selectionMode") {
        1 => Corners::All,
        2 => Corners::Centroid,
        _ => Corners::Any,
    }
}

fn point(b: &Node, field: &str) -> Vec3 {
    let p = b.get(field);
    ["x", "y", "z"].map(|axis| p.map_or(0.0, |p| number(p, axis)))
}

fn channel(b: &Node) -> usize {
    integer(b, "m_uvChannel").clamp(0, 7) as usize
}

fn read_filter(scene: &Scene, b: &Node) -> Option<Filter> {
    let test = match asset(b, "m_Script")?.as_str() {
        VERTEX_FILTER_AXIS => Test::Axis {
            center: point(b, "m_center"),
            axis: point(b, "m_axis"),
        },
        VERTEX_FILTER_BONE => Test::Bone {
            bone: object(scene, b, "m_bone"),
            least: number(b, "m_threshold"),
        },
        VERTEX_FILTER_MASK => Test::Mask {
            material: integer(b, "m_materialIndex").max(0) as usize,
            texture: asset(b, "m_maskTexture"),
            level: if boolean(b, "m_deleteMode") { 255 } else { 0 },
            channel: channel(b),
        },
        VERTEX_FILTER_SHAPE => Test::Shape {
            shapes: items(b, "m_shapes")
                .iter()
                .filter_map(|s| Some(s.as_str()?.to_string()))
                .collect(),
            least: number(b, "m_threshold"),
        },
        VERTEX_FILTER_UV_TILE => Test::UvTile {
            channel: channel(b),
            u: Range::read(b, 'u'),
            v: Range::read(b, 'v'),
            inverted: boolean(b, "m_invert"),
        },
        _ => return None,
    };
    let corners = corners(b);
    Some(Filter { test, corners })
}

impl Sections {
    fn push(&mut self, section: Section) -> usize {
        self.list.push(section);
        self.list.len() - 1
    }

    fn effect(&self, section: usize, hidden: bool) -> Effect {
        Effect {
            binding: Binding {
                object: self.list[section].object,
                class_id: SECTION,
                attribute: section.to_string(),
                script: None,
            },
            value: Value::on(hidden),
            rest: Some(Value::on(false)),
        }
    }

    /// Hides or shows what a blend shape moves by more than `least`.
    pub fn of_shape(&mut self, object: usize, shape: &str, least: f32, hidden: bool) -> Effect {
        let key = (object, shape.to_string());
        let known = self.of_shapes.get(&key).copied();
        let section = known.unwrap_or_else(|| {
            let test = Test::Shape {
                shapes: vec![shape.to_string()],
                least,
            };
            let corners = Corners::Any;
            self.push(Section {
                object,
                filters: vec![Filter { test, corners }],
                all: false,
            })
        });
        self.of_shapes.insert(key, section);
        // Components that only show the part again don't say what moves enough to belong to it.
        if let Test::Shape { least: known, .. } = &mut self.list[section].filters[0].test
            && hidden
        {
            *known = least;
        }
        self.effect(section, hidden)
    }

    /// Hides what the filters beside a Mesh Cutter pick.
    pub fn of_cutter(&mut self, scene: &Scene, n: usize, b: &Node) -> Option<Effect> {
        let object = object(scene, b, "m_object")?;
        let filters = scene.parts(n).filter_map(|d| read_filter(scene, &d.body));
        let filters: Vec<Filter> = filters.collect();
        if filters.is_empty() || skinned_mesh(scene, object).is_none() {
            return None;
        }
        let section = self.push(Section {
            object,
            filters,
            all: boolean(b, "m_multiMode"),
        });
        Some(self.effect(section, true))
    }

    /// Cuts the meshes and has the reactions switch the bones the switched parts hang from.
    pub fn cut(
        &self,
        w: &mut Work<'_>,
        meshes: &mut Meshes,
        avatar: &Body,
        reactions: &mut [Reaction],
    ) -> Result<(), String> {
        let mut by_object: BTreeMap<usize, Vec<(usize, Condition)>> = BTreeMap::new();
        for (i, s) in self.list.iter().enumerate() {
            let hidden = hidden_when(i, reactions);
            if hidden != Condition::Never {
                by_object.entry(s.object).or_default().push((i, hidden));
            }
        }
        let mut bones: HashMap<usize, Vec<usize>> = HashMap::new();
        for (object, sections) in by_object {
            let Some((renderer, guid)) = skinned_mesh(w.scene, object) else {
                continue;
            };
            let Some(mesh) = meshes.get(&guid).cloned() else {
                continue;
            };
            let view = View::new(w, object, renderer, &mesh);
            let sections: Vec<(usize, bool, Vec<Vec<bool>>)> = sections
                .into_iter()
                .map(|(i, hidden)| {
                    let is_removed = hidden == Condition::Always;
                    Ok((i, is_removed, view.select(w.project, &self.list[i])?))
                })
                .collect::<Result<_, String>>()?;
            let (fates, groups) = fates(&mesh, &sections);
            let mut split = split(&mesh, &fates);
            let mut hung = Hanging::new(w.scene, object, renderer, &mut split.mesh);
            for (v, group) in split.groups.iter().enumerate() {
                if let Some(group) = group {
                    hung.hang(w.scene, v, &groups[*group], &mut bones);
                }
            }
            hung.finish(w.scene, renderer);
            let new = put_mesh(w.project, &avatar.folder, &split.mesh);
            set_mesh(w.scene, renderer, &new);
            meshes.insert(new, Arc::new(split.mesh));
        }
        for r in reactions {
            let effects = std::mem::take(&mut r.effects).into_iter();
            r.effects = effects
                .flat_map(|e| match section_of(&e) {
                    None => vec![e],
                    Some(section) => switches(bones.get(&section), e.value == Value::on(true)),
                })
                .collect();
        }
        Ok(())
    }
}

fn section_of(e: &Effect) -> Option<usize> {
    let is_section = e.binding.class_id == SECTION;
    is_section.then(|| e.binding.attribute.parse().expect("written by `effect`"))
}

/// Effects that hide or show what hangs from some bones.
fn switches(bones: Option<&Vec<usize>>, hidden: bool) -> Vec<Effect> {
    let scale = if hidden { f32::NAN } else { 1.0 };
    let bones = bones.into_iter().flatten();
    bones
        .map(|&bone| Effect {
            binding: Binding::scale(bone),
            value: Value::Vector(vec![scale; 3]),
            rest: Some(Value::Vector(vec![1.0; 3])),
        })
        .collect()
}

/// When a part is hidden, the last reaction about it having the last word.
fn hidden_when(section: usize, reactions: &[Reaction]) -> Condition {
    let mut hidden = Condition::Never;
    for r in reactions {
        for e in r.effects.iter().filter(|e| section_of(e) == Some(section)) {
            hidden = match e.value == Value::on(true) {
                true => Condition::any([r.when.clone(), hidden]),
                false => Condition::all([r.when.clone().not(), hidden]),
            };
        }
    }
    hidden
}

/// What becomes of each primitive, and the sections that switch each group.
fn fates(
    mesh: &Mesh,
    sections: &[(usize, bool, Vec<Vec<bool>>)],
) -> (Vec<Vec<Fate>>, Vec<Vec<usize>>) {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut numbers: HashMap<Vec<usize>, usize> = HashMap::new();
    let mut of_primitive = |s: usize, p: usize| {
        let picked = sections.iter().filter(|(_, _, picked)| picked[s][p]);
        let mut switched = Vec::new();
        for (section, is_removed, _) in picked {
            if *is_removed {
                return Fate::Removed;
            }
            switched.push(*section);
        }
        if switched.is_empty() {
            return Fate::Stays;
        }
        let next = groups.len();
        let number = *numbers.entry(switched.clone()).or_insert(next);
        if number == next {
            groups.push(switched);
        }
        Fate::Switched(number)
    };
    let submeshes = mesh.submeshes.iter().enumerate();
    let fates = submeshes
        .map(|(s, submesh)| {
            let count = submesh.index_count as usize / corners_of(submesh.topology);
            (0..count).map(|p| of_primitive(s, p)).collect()
        })
        .collect();
    (fates, groups)
}

/// The skinned renderer of an object and its mesh.
fn skinned_mesh(scene: &Scene, n: usize) -> Option<(i64, String)> {
    let mut parts = scene.parts(n);
    let renderer = parts.find(|d| d.class_id == SKINNED_MESH)?;
    Some((renderer.file_id, asset(&renderer.body, "m_Mesh")?))
}

pub(super) fn put_mesh(project: &mut Project, folder: &str, mesh: &Mesh) -> String {
    let (path, guid) = assets::free_path(project, folder, &mesh.name, "asset");
    let made = assets::native(&path, &guid, MESH_FILE_ID, mesh_cache::encode(mesh));
    project.assets.insert(guid.clone(), made);
    guid
}

pub(super) fn set_mesh(scene: &mut Scene, component: i64, guid: &str) {
    if let Some(b) = scene.docs.body_mut(component) {
        b.set("m_Mesh", asset_ref(MESH_FILE_ID, guid, 2));
    }
}

/// The objects a renderer's mesh is skinned to.
fn bones_of(scene: &Scene, renderer: i64) -> Vec<Option<usize>> {
    let bones = items(body(scene, renderer), "m_Bones").iter();
    bones
        .map(|b| scene.object_of(b.get("fileID")?.as_i64()?))
        .collect()
}

/// A mesh as its filters see it.
struct View<'a> {
    mesh: &'a Mesh,
    bones: Vec<Option<usize>>,
    /// Bones that only scale another's vertices, and that other.
    stands_for: HashMap<usize, usize>,
    /// Vertices where the avatar's pose has them, in the renderer's space.
    posed: Vec<Vec3>,
}

impl<'a> View<'a> {
    fn new(w: &Work<'_>, object: usize, renderer: i64, mesh: &'a Mesh) -> View<'a> {
        let bones = bones_of(w.scene, renderer);
        let made = w.scene.made.iter();
        let stands_for = made.filter_map(|&n| Some((n, w.scene.objects[n].parent?)));
        View {
            mesh,
            stands_for: stands_for.collect(),
            posed: posed(w.scene, object, renderer, mesh, &bones),
            bones,
        }
    }

    /// The primitives a section consists of, by submesh.
    fn select(&self, project: &Project, section: &Section) -> Result<Vec<Vec<bool>>, String> {
        let submeshes = 0..self.mesh.submeshes.len();
        let mut picked: Vec<Vec<bool>> = submeshes
            .map(|s| primitives(self.mesh, s).map(|_| section.all).collect())
            .collect();
        for f in &section.filters {
            let passes = self.test(project, f)?;
            for (s, picked) in picked.iter_mut().enumerate() {
                for (p, corners) in picked.iter_mut().zip(primitives(self.mesh, s)) {
                    let passed = match f.corners {
                        Corners::Any => corners.iter().any(|c| passes(s, &[*c])),
                        Corners::All => corners.iter().all(|c| passes(s, &[*c])),
                        Corners::Centroid => passes(s, &corners),
                    };
                    *p = if section.all {
                        *p && passed
                    } else {
                        *p || passed
                    };
                }
            }
        }
        Ok(picked)
    }

    /// Tells whether the middle of some vertices of a submesh passes.
    fn test<'t>(&'t self, project: &Project, f: &'t Filter) -> Result<Passes<'t>, String> {
        let any = |passing: Vec<bool>| -> Passes<'t> {
            Box::new(move |_, vertices| vertices.iter().any(|&v| passing[v as usize]))
        };
        Ok(match &f.test {
            Test::Axis { center, axis } => Box::new(move |_, vertices| {
                let sum = vertices.iter().fold([0.0; 3], |sum, &v| {
                    add(sum, self.posed.get(v as usize).copied().unwrap_or(*center))
                });
                let middle = scale(sum, 1.0 / vertices.len() as f32);
                dot(*axis, sub(middle, *center)) > 0.0
            }),
            Test::Bone { bone, least } => any(self.held_by(*bone, *least)),
            Test::Shape { shapes, least } => any(self.moved_by(shapes, *least)),
            Test::UvTile {
                channel,
                u,
                v,
                inverted,
            } => Box::new(move |_, vertices| {
                let [x, y] = self.uv(*channel, vertices).unwrap_or_default();
                (u.contains(x) && v.contains(y)) != *inverted
            }),
            Test::Mask {
                material,
                texture,
                level,
                channel,
            } => {
                let mask = texture.as_deref().map(|t| Mask::load(project, t));
                let mask = mask.transpose()?;
                let last = self.mesh.submeshes.len().saturating_sub(1);
                Box::new(move |submesh, vertices| {
                    let uv = self.uv(*channel, vertices);
                    let color = mask.as_ref().zip(uv).map(|(mask, uv)| mask.at(uv));
                    submesh == (*material).min(last) && color == Some([*level; 3])
                })
            }
        })
    }

    fn uv(&self, channel: usize, vertices: &[u32]) -> Option<[f32; 2]> {
        let uvs = &self.mesh.uvs[channel];
        let size = usize::from(uvs.dimension);
        let mut sum = [0.0; 2];
        for &v in vertices {
            let [x, y] = uvs.data.get(v as usize * size..)?.first_chunk()?;
            sum = [sum[0] + x, sum[1] + y];
        }
        (size >= 2).then(|| sum.map(|v| v / vertices.len() as f32))
    }

    fn held_by(&self, bone: Option<usize>, least: f32) -> Vec<bool> {
        let is_it = |n: usize| Some(n) == bone || self.stands_for.get(&n).copied() == bone;
        let own: Vec<bool> = self.bones.iter().map(|b| b.is_some_and(is_it)).collect();
        let mut held = vec![false; self.mesh.vertex_count];
        for (held, w) in held.iter_mut().zip(&self.mesh.bone_weights) {
            let influences = w.weights.iter().zip(&w.indices);
            let ours = influences.filter(|(_, i)| own.get(**i as usize) == Some(&true));
            let ours: f32 = ours.map(|(weight, _)| weight).sum();
            let total: f32 = w.weights.iter().sum();
            *held = ours > 0.0 && ours / total >= least;
        }
        held
    }

    fn moved_by(&self, names: &[String], least: f32) -> Vec<bool> {
        let mut moved = vec![false; self.mesh.vertex_count];
        let shapes = &self.mesh.blend_shapes;
        for channel in shapes.channels.iter().filter(|c| names.contains(&c.name)) {
            let first = channel.frame_index.max(0) as usize;
            let frames = shapes.shapes.iter().skip(first);
            for frame in frames.take(channel.frame_count.max(0) as usize) {
                let deltas = shapes.vertices.iter().skip(frame.first_vertex as usize);
                for d in deltas.take(frame.vertex_count as usize) {
                    if dot(d.vertex, d.vertex) > least * least {
                        moved[d.index as usize] = true;
                    }
                }
            }
        }
        moved
    }
}

type Passes<'a> = Box<dyn Fn(usize, &[u32]) -> bool + 'a>;

fn posed(
    scene: &Scene,
    object: usize,
    renderer: i64,
    mesh: &Mesh,
    bones: &[Option<usize>],
) -> Vec<Vec3> {
    let weights = items(body(scene, renderer), "m_BlendShapeWeights").iter();
    let weights: Vec<f32> = weights
        .map(|w| w.as_str().and_then(|w| w.parse().ok()).unwrap_or(0.0))
        .collect();
    let mut out = mesh.positions.clone();
    apply_blend_shapes(mesh, &weights, &mut out, &mut [], &mut []);
    let worlds: Vec<Option<Pose>> = bones.iter().map(|b| Some(scene.world((*b)?))).collect();
    if worlds.is_empty() {
        return out;
    }
    let own = scene.world(object);
    for (p, w) in out.iter_mut().zip(&mesh.bone_weights) {
        let mut world = [0.0; 3];
        let mut total = 0.0;
        for (&weight, &i) in w.weights.iter().zip(&w.indices) {
            let bone = worlds.get(i as usize).copied().flatten();
            let (Some(bone), Some(bind)) = (bone, mesh.bind_poses.get(i as usize)) else {
                continue;
            };
            world = add(world, scale(from_space(&bone, transform(bind, *p)), weight));
            total += weight;
        }
        if total > 0.0 {
            *p = to_space(&own, scale(world, 1.0 / total));
        }
    }
    out
}

fn transform(m: &[f32; 16], p: Vec3) -> Vec3 {
    [0, 4, 8].map(|row| m[row] * p[0] + m[row + 1] * p[1] + m[row + 2] * p[2] + m[row + 3])
}

fn from_space(space: &Pose, p: Vec3) -> Vec3 {
    let scaled = std::array::from_fn(|i| p[i] * space.scale[i]);
    add(qrotate(space.rotation, scaled), space.position)
}

fn to_space(space: &Pose, p: Vec3) -> Vec3 {
    let turned = qrotate(qconj(space.rotation), sub(p, space.position));
    std::array::from_fn(|i| turned[i] / space.scale[i])
}

struct Mask {
    image: Image,
    wrap: [i32; 2],
}

impl Mask {
    fn load(project: &Project, guid: &str) -> Result<Mask, String> {
        let asset = project.assets.get(guid);
        let file = asset.and_then(|a| Some((a.data.as_deref()?, a.meta.as_deref()?)));
        let (data, meta) = file.ok_or("a Mesh Cutter's mask isn't in the package")?;
        let settings = ImportSettings {
            mipmaps: false,
            ..ImportSettings::from_meta(meta)?
        };
        let mut layers = import_layers(data, &settings)?;
        let image = layers.first_mut().and_then(Vec::pop);
        Ok(Mask {
            image: image.ok_or("a Mesh Cutter's mask is empty")?,
            wrap: settings.wrap,
        })
    }

    fn at(&self, uv: [f32; 2]) -> [u8; 3] {
        let size = [self.image.width, self.image.height];
        let [x, y]: [usize; 2] = std::array::from_fn(|i| texel(uv[i], size[i], self.wrap[i]));
        let first = (y * size[0] as usize + x) * 4;
        std::array::from_fn(|c| self.image.rgba[first + c])
    }
}

/// The texel at a coordinate. `wrap`: 1 clamps, 2 mirrors, 3 mirrors once, others repeat.
fn texel(coordinate: f32, size: u32, wrap: i32) -> usize {
    let size = i64::from(size);
    let i = (coordinate * size as f32).floor() as i64;
    let i = match wrap {
        1 => i.clamp(0, size - 1),
        2 => {
            let i = i.rem_euclid(2 * size);
            i.min(2 * size - 1 - i)
        }
        3 => i.max(-1 - i).min(size - 1),
        _ => i.rem_euclid(size),
    };
    i as usize
}

/// Hangs vertices from bones that can be hidden.
struct Hanging<'m> {
    mesh: &'m mut Mesh,
    /// The renderer's own object.
    object: usize,
    bones: Vec<Option<usize>>,
    /// Bones made for a section below another, by both.
    made: HashMap<(u32, usize), u32>,
}

impl<'m> Hanging<'m> {
    fn new(scene: &Scene, object: usize, renderer: i64, mesh: &'m mut Mesh) -> Hanging<'m> {
        let mut bones = bones_of(scene, renderer);
        if mesh.bone_weights.is_empty() || bones.is_empty() {
            // A mesh without bones moves with its own object.
            bones = vec![Some(object)];
            mesh.bind_poses = vec![IDENTITY];
            mesh.bone_name_hashes = vec![0];
            let whole = BoneWeights4 {
                weights: [1.0, 0.0, 0.0, 0.0],
                indices: [0; 4],
            };
            mesh.bone_weights = vec![whole; mesh.vertex_count];
        }
        Hanging {
            mesh,
            object,
            bones,
            made: HashMap::new(),
        }
    }

    /// Has a vertex vanish while any of `sections` is hidden; notes the bones made for each.
    fn hang(
        &mut self,
        scene: &mut Scene,
        vertex: usize,
        sections: &[usize],
        bones: &mut HashMap<usize, Vec<usize>>,
    ) {
        let weights = self.mesh.bone_weights[vertex].weights;
        let heaviest = (0..4).max_by(|&a, &b| weights[a].total_cmp(&weights[b]));
        let heaviest = heaviest.expect("four influences");
        let mut bone = self.mesh.bone_weights[vertex].indices[heaviest];
        for &section in sections {
            bone = match self.made.get(&(bone, section)) {
                Some(&made) => made,
                None => {
                    let made = self.add_bone(scene, bone);
                    self.made.insert((bone, section), made);
                    let object = self.bones[made as usize].expect("just made");
                    bones.entry(section).or_default().push(object);
                    made
                }
            };
        }
        self.mesh.bone_weights[vertex].indices[heaviest] = bone;
    }

    /// Adds a bone that moves exactly like another.
    fn add_bone(&mut self, scene: &mut Scene, like: u32) -> u32 {
        let like = like as usize;
        let parent = self.bones.get(like).copied().flatten();
        let made = scene.add_object(parent.unwrap_or(self.object), "Hidden", Pose::IDENTITY);
        self.bones.push(Some(made));
        let bind = self.mesh.bind_poses.get(like).copied();
        self.mesh.bind_poses.resize(self.bones.len() - 1, IDENTITY);
        self.mesh.bind_poses.push(bind.unwrap_or(IDENTITY));
        self.mesh.bone_name_hashes.resize(self.bones.len(), 0);
        self.bones.len() as u32 - 1
    }

    fn finish(self, scene: &mut Scene, renderer: i64) {
        if self.made.is_empty() {
            return;
        }
        let transform = |n: usize| scene.objects[n].transform;
        let bones = self.bones.iter();
        let bones = bones.map(|n| local_ref(n.map_or(0, transform)));
        let bones = Node::Seq(bones.collect());
        if let Some(b) = scene.docs.body_mut(renderer) {
            b.set("m_Bones", bones);
            // Bounds worked out from the bones would be NaN too.
            b.set("m_UpdateWhenOffscreen", text(0));
        }
    }
}

/// Whether the avatar has a blend shape.
pub(super) fn has_shape(shapes: &Shapes, object: usize, shape: &str) -> bool {
    let names = shapes.get(&object);
    names.is_some_and(|names| names.iter().any(|name| name == shape))
}

/// Takes the vertex colors from the meshes below Remove Vertex Color components.
pub(super) fn remove_colors(w: &mut Work<'_>, meshes: &mut Meshes, avatar: &Body) {
    let mut colorless: HashMap<String, String> = HashMap::new();
    let holders: Vec<(i64, String)> = w
        .scene
        .components()
        .filter(|(_, d)| [SKINNED_MESH, MESH_FILTER].contains(&d.class_id))
        .filter(|(n, _)| {
            let mut above = w.scene.ancestors(*n);
            let nearest = above.find_map(|a| component_of(w.scene, a, REMOVE_VERTEX_COLOR));
            nearest.is_some_and(|b| string(b, "Mode") != "1")
        })
        .filter_map(|(_, d)| Some((d.file_id, asset(&d.body, "m_Mesh")?)))
        .collect();
    for (component, guid) in holders {
        let Some(mesh) = meshes.get(&guid).filter(|m| !m.colors.is_empty()) else {
            continue;
        };
        let new = match colorless.get(&guid) {
            Some(new) => new.clone(),
            None => {
                let mut mesh = Mesh::clone(mesh);
                mesh.colors.clear();
                let new = put_mesh(w.project, &avatar.folder, &mesh);
                colorless.insert(guid, new.clone());
                new
            }
        };
        set_mesh(w.scene, component, &new);
    }
}
