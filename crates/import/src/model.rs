//! 3D models (FBX, glTF/VRM, PMX) brought into Unity's terms: a node tree, meshes, materials
//! and a humanoid description, converted the way Unity's ModelImporter converts an FBX file
//! (left-handed, Y up, meters), so prefabs that point into a model find what they expect.

use std::collections::{HashMap, HashSet};

use unity_assets::mesh::{
    BlendShapeChannel, BlendShapeData, BlendShapeVertex, BoneWeights4, IndexFormat, Mesh,
    MeshBlendShape, SubMesh, Topology, UvChannel,
};

use crate::math::{Quat, Vec3, add, cross, dot, normalize, qconj, qmul, qrotate, scale, sub};

pub mod assets;
pub mod avatar;
pub mod character;
pub mod face;
pub mod fbx;
pub mod gltf;
mod humanoid_map;
pub mod ids;
pub mod normals;
pub mod pmx;
pub mod reposed;
pub mod settings;
pub mod standalone;

/// Finds files next to the model by their relative path.
pub type Files<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;

/// A model file's content.
#[derive(Debug, Clone, Default)]
pub struct Model {
    /// The hierarchy; index 0 is the root, parents come before their children.
    pub nodes: Vec<Node>,
    pub meshes: Vec<Geometry>,
    pub materials: Vec<Material>,
    /// Pictures stored in the file.
    pub textures: Vec<Texture>,
    pub character: Option<character::Character>,
    pub warnings: Vec<String>,
}

impl Model {
    /// The names from below the root down to `node`, joined by `/`; empty for the root.
    pub fn path(&self, node: usize) -> String {
        let mut names = Vec::new();
        let mut at = node;
        while let Some(parent) = self.nodes[at].parent {
            names.push(self.nodes[at].name.as_str());
            at = parent;
        }
        names.reverse();
        names.join("/")
    }

    /// Every node's transform relative to the root, given each one's relative to its parent.
    pub fn from_root(&self, locals: &[Transform]) -> Vec<Transform> {
        let mut out: Vec<Transform> = Vec::with_capacity(self.nodes.len());
        for (n, local) in self.nodes.iter().zip(locals) {
            out.push(match n.parent {
                Some(p) => out[p].then(local),
                None => Transform::IDENTITY,
            });
        }
        out
    }

    /// The pose the skins were bound in, relative to each node's parent; nodes without a skin
    /// stay as they are.
    pub fn bind_pose(&self) -> Vec<Transform> {
        let rest: Vec<Transform> = self.nodes.iter().map(|n| n.local).collect();
        let world = self.from_root(&rest);
        let mut bound: Vec<Option<Transform>> = vec![None; self.nodes.len()];
        for (n, node) in self.nodes.iter().enumerate() {
            let Some(skin) = node.mesh.and_then(|m| self.meshes[m].skin.as_ref()) else {
                continue;
            };
            for (&bone, bind) in skin.bones.iter().zip(&skin.bind_poses) {
                bound[bone].get_or_insert_with(|| world[n].then(&inverse(bind)));
            }
        }
        let mut posed = world;
        let mut out = rest;
        for (n, node) in self.nodes.iter().enumerate() {
            let Some(p) = node.parent else {
                continue;
            };
            posed[n] = match bound[n] {
                Some(b) => b,
                None => posed[p].then(&out[n]),
            };
            out[n] = posed[p].to(&posed[n]);
        }
        out
    }

    /// The bone all of a skin's bones hang from.
    pub fn root_bone(&self, skin: &Skin) -> usize {
        let depth = |mut n: usize| {
            let mut d = 0;
            while let Some(p) = self.nodes[n].parent {
                n = p;
                d += 1;
            }
            d
        };
        let topmost = skin.bones.iter().copied().min_by_key(|&b| depth(b));
        topmost.unwrap_or(0)
    }

    /// Mesh `index` as Unity's importer makes it.
    pub fn build_mesh(&self, index: usize, o: &BuildOptions) -> Mesh {
        let g = &self.meshes[index];
        let Some(skin) = &g.skin else {
            return g.build(&[], "", o);
        };
        let paths: Vec<String> = skin.bones.iter().map(|&b| self.path(b)).collect();
        g.build(&paths, &self.path(self.root_bone(skin)), o)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Transform {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };

    /// `self`, then a transform relative to it.
    pub fn then(&self, child: &Transform) -> Transform {
        let scaled = std::array::from_fn(|k| child.position[k] * self.scale[k]);
        Transform {
            position: add(self.position, qrotate(self.rotation, scaled)),
            rotation: qmul(self.rotation, child.rotation),
            scale: std::array::from_fn(|k| self.scale[k] * child.scale[k]),
        }
    }

    /// The transform that [`Self::then`] takes from `self` to `target`.
    pub fn to(&self, target: &Transform) -> Transform {
        let back = qconj(self.rotation);
        let offset = qrotate(back, sub(target.position, self.position));
        Transform {
            position: std::array::from_fn(|k| offset[k] / self.scale[k]),
            rotation: qmul(back, target.rotation),
            scale: std::array::from_fn(|k| target.scale[k] / self.scale[k]),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Relative to the parent.
    pub local: Transform,
    pub visible: bool,
    pub mesh: Option<usize>,
    /// Material per submesh of the mesh.
    pub materials: Vec<Option<usize>>,
}

impl Node {
    pub fn new(name: impl Into<String>, parent: Option<usize>) -> Self {
        Node {
            name: name.into(),
            parent,
            children: Vec::new(),
            local: Transform::IDENTITY,
            visible: true,
            mesh: None,
            materials: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Material {
    pub name: String,
    pub color: [f32; 4],
    pub emission: Vec3,
    /// Index into [`Model::textures`], or a file name outside the model.
    pub main_texture: Option<TextureRef>,
    pub normal_texture: Option<TextureRef>,
    pub emission_texture: Option<TextureRef>,
    pub cutoff: Option<f32>,
    pub transparent: bool,
    pub double_sided: bool,
    /// Drawn like a cartoon instead of like the real material.
    pub toon: Option<Toon>,
}

/// Cartoon shading; the default is evenly lit.
#[derive(Debug, Clone, PartialEq)]
pub struct Toon {
    /// Color on the side away from the light, times `shade_texture`.
    pub shade: Vec3,
    pub shade_texture: Option<TextureRef>,
    /// Cosines between normal and light where the shade ends and the lit side begins.
    pub edge: [f32; 2],
    /// Meters.
    pub outline: f32,
    pub outline_color: Vec3,
    pub outline_texture: Option<TextureRef>,
    pub rim: Vec3,
    pub rim_power: f32,
    /// A picture of a lit sphere laid over the surface by its normal.
    pub sphere: Option<TextureRef>,
    pub sphere_multiplies: bool,
}

impl Default for Toon {
    fn default() -> Self {
        Toon {
            shade: [1.0; 3],
            shade_texture: None,
            edge: [0.0; 2],
            outline: 0.0,
            outline_color: [0.0; 3],
            outline_texture: None,
            rim: [0.0; 3],
            rim_power: 1.0,
            sphere: None,
            sphere_multiplies: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextureRef {
    Embedded(usize),
    File(String),
}

#[derive(Debug, Clone, Default)]
pub struct Texture {
    pub name: String,
    /// File extension without the dot.
    pub extension: String,
    pub data: Vec<u8>,
}

/// One corner of a polygon.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Corner {
    /// Index into [`Geometry::positions`].
    pub point: u32,
    pub normal: Vec3,
    pub uvs: [[f32; 2]; 4],
    pub color: [f32; 4],
}

#[derive(Debug, Clone, Default)]
pub struct Face {
    pub first: u32,
    pub count: u32,
    pub submesh: u32,
    /// Faces sharing a bit are smooth across their common points.
    pub smoothing: u32,
}

/// A mesh as model files store it: shared points and polygon corners.
#[derive(Debug, Clone, Default)]
pub struct Geometry {
    pub name: String,
    pub positions: Vec<Vec3>,
    pub corners: Vec<Corner>,
    pub faces: Vec<Face>,
    /// UV sets used by the corners (up to 4).
    pub uv_count: usize,
    pub has_colors: bool,
    pub has_normals: bool,
    pub submeshes: usize,
    pub skin: Option<Skin>,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, Default)]
pub struct Skin {
    /// Node of each bone.
    pub bones: Vec<usize>,
    /// Mesh space to bone space, row-major.
    pub bind_poses: Vec<[f32; 16]>,
    /// `(bone, weight)` per point.
    pub weights: Vec<Vec<(u32, f32)>>,
}

#[derive(Debug, Clone, Default)]
pub struct Shape {
    pub name: String,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// 0–100.
    pub weight: f32,
    /// Point and how far it moves.
    pub offsets: Vec<(u32, Vec3)>,
    /// Normal change per entry of `offsets`; empty when the file has none.
    pub normals: Vec<Vec3>,
}

/// How [`Geometry::build`] fills in normals and tangents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuildOptions {
    pub normals: Normals,
    /// Shape normals come from the smoothing groups, and with shapes the mesh's own do too.
    pub legacy_shape_normals: bool,
    pub shape_normals: Normals,
    pub tangents: bool,
    pub smoothing_angle: f32,
    pub weighting: normals::Weighting,
    pub max_bones: usize,
    pub min_weight: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Normals {
    Import,
    Calculate,
    None,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            normals: Normals::Import,
            legacy_shape_normals: false,
            shape_normals: Normals::Import,
            tangents: true,
            smoothing_angle: 60.0,
            weighting: normals::Weighting::AreaAndAngle,
            max_bones: 4,
            min_weight: 0.001,
        }
    }
}

/// `given`, or with a number behind it when something else has that name.
fn free_name(given: &str, taken: &mut HashSet<String>) -> String {
    if taken.insert(given.to_owned()) {
        return given.to_owned();
    }
    (1..)
        .map(|n| format!("{given} {n}"))
        .find(|name| taken.insert(name.clone()))
        .expect("some name is free")
}

/// Undoes a row-major matrix without shear.
fn inverse(m: &[f32; 16]) -> Transform {
    let column = |k: usize| [m[k], m[4 + k], m[8 + k]];
    let columns = [column(0), column(1), column(2)];
    let size = columns.map(|c| dot(c, c).sqrt());
    let [x, y, z] = std::array::from_fn(|k| scale(columns[k], 1.0 / size[k]));
    let rotation = qconj(crate::body::mat_to_quat(x, y, z));
    let moved = qrotate(rotation, column(3));
    Transform {
        position: std::array::from_fn(|k| -moved[k] / size[k]),
        rotation,
        scale: size.map(|s| 1.0 / s),
    }
}

/// A triangle's corners, as indices into [`Geometry::corners`].
type Triangle = [u32; 3];

impl Geometry {
    fn face_corners(&self, f: &Face) -> std::ops::Range<usize> {
        f.first as usize..(f.first + f.count) as usize
    }

    /// Splits polygons into triangles: quads along their shorter diagonal, others by clipping
    /// ears.
    fn triangulate(&self) -> Vec<Vec<Triangle>> {
        let mut out = vec![Vec::new(); self.submeshes.max(1)];
        for f in &self.faces {
            let tris = &mut out[f.submesh as usize];
            let at = |i: u32| self.positions[self.corners[(f.first + i) as usize].point as usize];
            match f.count {
                0..=2 => {}
                3 => tris.push([f.first, f.first + 1, f.first + 2]),
                4 => {
                    let span = |a, b| {
                        let d = sub(at(a), at(b));
                        dot(d, d)
                    };
                    let split = if span(0, 2) <= span(1, 3) {
                        [[0, 1, 2], [0, 2, 3]]
                    } else {
                        [[0, 1, 3], [1, 2, 3]]
                    };
                    tris.extend(split.map(|t| t.map(|i| f.first + i)));
                }
                n => clip_ears(n, at, |t| tris.push(t.map(|i| f.first + i))),
            }
        }
        out
    }

    fn corner_normals(&self, positions: &[Vec3], o: &BuildOptions) -> Vec<Vec3> {
        use normals::{Smoothing, Weighting};
        let (rule, weighting) = if o.legacy_shape_normals {
            (Smoothing::Groups, Weighting::Corner)
        } else {
            (Smoothing::Angle(o.smoothing_angle), o.weighting)
        };
        normals::compute(self, positions, rule, weighting)
    }

    fn corner_tangents(
        &self,
        positions: &[Vec3],
        triangles: &[Vec<Triangle>],
        normals: &[Vec3],
    ) -> Vec<[f32; 4]> {
        if self.uv_count == 0 {
            return vec![[1.0, 0.0, 0.0, -1.0]; self.corners.len()];
        }
        normals::tangents(self, positions, triangles, normals)
    }

    /// The mesh Unity's importer makes of it. `bone_paths`: each bone's path below the root.
    pub fn build(&self, bone_paths: &[String], root_bone_path: &str, o: &BuildOptions) -> Mesh {
        let o = &BuildOptions {
            legacy_shape_normals: o.legacy_shape_normals && !self.shapes.is_empty(),
            ..*o
        };
        let triangles = self.triangulate();
        let base_normals: Vec<Vec3> = if o.normals == Normals::None {
            Vec::new()
        } else if o.legacy_shape_normals || o.normals == Normals::Calculate || !self.has_normals {
            self.corner_normals(&self.positions, o)
        } else {
            self.corners.iter().map(|c| c.normal).collect()
        };
        let with_tangents = o.tangents && !base_normals.is_empty();
        let tangents = if with_tangents {
            self.corner_tangents(&self.positions, &triangles, &base_normals)
        } else {
            Vec::new()
        };

        let mut mesh = Mesh {
            name: self.name.clone(),
            uvs: std::array::from_fn(|k| UvChannel {
                dimension: if k < self.uv_count { 2 } else { 0 },
                data: Vec::new(),
            }),
            ..Mesh::default()
        };
        // A corner of each output vertex.
        let mut corner_of: Vec<u32> = Vec::with_capacity(self.positions.len());
        for tris in triangles.iter().filter(|t| !t.is_empty()) {
            let first_vertex = corner_of.len() as u32;
            let first_index = mesh.indices.len();
            let looks = |c: u32| Look {
                corner: &self.corners[c as usize],
                normal: base_normals.get(c as usize).copied().unwrap_or_default(),
                tangent: tangents.get(c as usize).copied().unwrap_or_default(),
            };
            let mut at_point: HashMap<u32, Vec<u32>> = HashMap::with_capacity(tris.len());
            for &c in tris.iter().flatten() {
                let look = looks(c);
                let here = at_point.entry(look.corner.point).or_default();
                let same = here
                    .iter()
                    .find(|&&v| looks(corner_of[v as usize]).welds_with(&look));
                let v = same.copied().unwrap_or_else(|| {
                    corner_of.push(c);
                    let v = corner_of.len() as u32 - 1;
                    here.push(v);
                    v
                });
                mesh.indices.push(v);
            }
            let used = &corner_of[first_vertex as usize..];
            mesh.submeshes.push(SubMesh {
                first_byte: first_index as u32,
                index_count: (mesh.indices.len() - first_index) as u32,
                topology: Topology::Triangles,
                base_vertex: 0,
                first_vertex,
                vertex_count: used.len() as u32,
                local_aabb: bounds(
                    used.iter()
                        .map(|&c| self.positions[self.corners[c as usize].point as usize]),
                ),
            });
        }
        let format = if corner_of.len() > 0xffff {
            IndexFormat::UInt32
        } else {
            IndexFormat::UInt16
        };
        for s in &mut mesh.submeshes {
            s.first_byte *= format.size();
        }
        mesh.index_format = Some(format);
        mesh.vertex_count = corner_of.len();
        for &c in &corner_of {
            let i = c as usize;
            let corner = &self.corners[i];
            mesh.positions.push(self.positions[corner.point as usize]);
            if !base_normals.is_empty() {
                mesh.normals.push(base_normals[i]);
            }
            if with_tangents {
                mesh.tangents.push(tangents[i]);
            }
            if self.has_colors {
                mesh.colors.push(corner.color);
            }
            for (k, uv) in corner.uvs.iter().enumerate().take(self.uv_count) {
                mesh.uvs[k].data.extend(uv);
            }
        }
        mesh.local_aabb = bounds(mesh.positions.iter().copied());
        if let Some(skin) = &self.skin {
            let points = corner_of.iter().map(|&c| self.corners[c as usize].point);
            mesh.bone_weights = points
                .map(|p| strongest(&skin.weights[p as usize], o))
                .collect();
            mesh.bind_poses = skin.bind_poses.clone();
            mesh.bone_name_hashes = bone_paths.iter().map(|p| crc32(p)).collect();
            mesh.root_bone_name_hash = crc32(root_bone_path);
        }
        mesh.blend_shapes = self.build_shapes(&corner_of, &base_normals, &tangents, &triangles, o);
        mesh
    }

    fn build_shapes(
        &self,
        corner_of: &[u32],
        base_normals: &[Vec3],
        base_tangents: &[[f32; 4]],
        triangles: &[Vec<Triangle>],
        o: &BuildOptions,
    ) -> BlendShapeData {
        let mut out = BlendShapeData::default();
        let mut offset_of = vec![0u32; self.positions.len()];
        let calculate = o.legacy_shape_normals
            || o.shape_normals == Normals::Calculate
            || (o.shape_normals == Normals::Import
                && self
                    .shapes
                    .iter()
                    .flat_map(|s| &s.frames)
                    .any(|f| f.normals.is_empty() && !f.offsets.is_empty()));
        let with_normals = o.shape_normals != Normals::None && !base_normals.is_empty();
        for shape in &self.shapes {
            out.channels.push(BlendShapeChannel {
                name: shape.name.clone(),
                name_hash: crc32(&shape.name),
                frame_index: out.shapes.len() as i32,
                frame_count: shape.frames.len() as i32,
            });
            for f in &shape.frames {
                let mut moved = self.positions.clone();
                for (k, (p, d)) in f.offsets.iter().enumerate() {
                    offset_of[*p as usize] = k as u32 + 1;
                    moved[*p as usize] = add(moved[*p as usize], *d);
                }
                let shaped_normals =
                    (calculate && with_normals).then(|| self.corner_normals(&moved, o));
                let normal_change = |corner: usize, offset: u32| -> Vec3 {
                    match (&shaped_normals, offset) {
                        (Some(n), _) => {
                            let from = base_normals;
                            sub(n[corner], from[corner])
                        }
                        (None, k) if k > 0 && with_normals => {
                            f.normals.get(k as usize - 1).copied().unwrap_or_default()
                        }
                        _ => [0.0; 3],
                    }
                };
                let has_tangents = with_normals && !base_tangents.is_empty();
                let shaped_tangents = has_tangents.then(|| {
                    let changed: Vec<Vec3> = (0..self.corners.len())
                        .map(|c| {
                            let k = offset_of[self.corners[c].point as usize];
                            normalize(add(base_normals[c], normal_change(c, k)))
                        })
                        .collect();
                    self.corner_tangents(&moved, triangles, &changed)
                });
                let first_vertex = out.vertices.len() as u32;
                for (v, &c) in corner_of.iter().enumerate() {
                    let c = c as usize;
                    let k = offset_of[self.corners[c].point as usize];
                    let vertex = match k {
                        0 => [0.0; 3],
                        k => f.offsets[k as usize - 1].1,
                    };
                    let normal = normal_change(c, k);
                    let tangent = shaped_tangents.as_ref().map_or([0.0; 3], |t| {
                        std::array::from_fn(|a| t[c][a] - base_tangents[c][a])
                    });
                    let moves = |d: Vec3| dot(d, d) > SMALLEST_CHANGE * SMALLEST_CHANGE;
                    if moves(vertex) || moves(normal) || moves(tangent) {
                        out.vertices.push(BlendShapeVertex {
                            vertex,
                            normal,
                            tangent,
                            index: v as u32,
                        });
                    }
                }
                out.shapes.push(MeshBlendShape {
                    first_vertex,
                    vertex_count: out.vertices.len() as u32 - first_vertex,
                    has_normals: with_normals,
                    has_tangents,
                });
                out.full_weights.push(f.weight);
                for (p, _) in &f.offsets {
                    offset_of[*p as usize] = 0;
                }
            }
        }
        out
    }
}

/// Blend shape deltas shorter than this are left out.
const SMALLEST_CHANGE: f32 = 1e-5;

/// What a vertex looks like, besides where it is.
struct Look<'a> {
    corner: &'a Corner,
    normal: Vec3,
    tangent: [f32; 4],
}

impl Look<'_> {
    /// Whether one vertex can stand for both; the tolerances are Unity's.
    fn welds_with(&self, o: &Look) -> bool {
        const SAME_DIRECTION: f32 = 0.999;
        const SAME_VALUE: f32 = 2e-4;
        let [x, y, z, w] = self.tangent;
        let [ox, oy, oz, ow] = o.tangent;
        let close = |a: &f32, b: &f32| (a - b).abs() <= SAME_VALUE;
        let uvs = |c: &Corner| c.uvs.into_iter().flatten();
        let same_direction = |a: Vec3, b: Vec3| a == b || dot(a, b) >= SAME_DIRECTION;
        same_direction(self.normal, o.normal)
            && same_direction([x, y, z], [ox, oy, oz])
            && w == ow
            && uvs(self.corner)
                .zip(uvs(o.corner))
                .all(|(a, b)| close(&a, &b))
            && self
                .corner
                .color
                .iter()
                .zip(&o.corner.color)
                .all(|(a, b)| close(a, b))
    }
}

/// The heaviest influences, adding up to 1.
fn strongest(weights: &[(u32, f32)], o: &BuildOptions) -> BoneWeights4 {
    let mut w: Vec<(u32, f32)> = weights.iter().copied().filter(|w| w.1 > 0.0).collect();
    w.sort_by(|a, b| b.1.total_cmp(&a.1));
    w.truncate(o.max_bones.min(4));
    let sum: f32 = w.iter().map(|w| w.1).sum();
    if sum <= 0.0 {
        return BoneWeights4 {
            weights: [1.0, 0.0, 0.0, 0.0],
            indices: [0; 4],
        };
    }
    let keep = w
        .iter()
        .filter(|w| w.1 / sum >= o.min_weight)
        .count()
        .max(1);
    w.truncate(keep);
    let sum: f32 = w.iter().map(|w| w.1).sum();
    let mut out = BoneWeights4::default();
    for (i, (bone, weight)) in w.iter().enumerate() {
        out.weights[i] = weight / sum;
        out.indices[i] = *bone;
    }
    out
}

/// The box around points.
pub fn bounds(points: impl Iterator<Item = Vec3>) -> unity_assets::classes::Aabb {
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    if low[0] > high[0] {
        return Default::default();
    }
    unity_assets::classes::Aabb {
        center: scale(add(low, high), 0.5),
        extent: scale(sub(high, low), 0.5),
    }
}

/// The CRC-32 Unity hashes bone paths and blend shape names with.
pub fn crc32(s: &str) -> u32 {
    let mut crc = !0u32;
    for b in s.bytes() {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Triangulates a polygon of `n` corners by cutting off convex corners that hold no other
/// corner; what is left of a degenerate polygon becomes a fan.
fn clip_ears(n: u32, at: impl Fn(u32) -> Vec3, mut emit: impl FnMut([u32; 3])) {
    let mut normal = [0.0; 3];
    for i in 0..n {
        normal = add(normal, cross(at(i), at((i + 1) % n)));
    }
    let mut left: Vec<u32> = (0..n).collect();
    while left.len() > 3 {
        let m = left.len();
        let ear = (0..m).find(|&i| {
            let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
            let (pa, pb, pc) = (at(a), at(b), at(c));
            let inside = |p: Vec3| {
                [(pa, pb), (pb, pc), (pc, pa)]
                    .iter()
                    .all(|(s, e)| dot(cross(sub(*e, *s), sub(p, *s)), normal) >= 0.0)
            };
            dot(cross(sub(pb, pa), sub(pc, pb)), normal) > 0.0
                && !left
                    .iter()
                    .any(|&o| o != a && o != b && o != c && inside(at(o)))
        });
        let i = ear.unwrap_or(1);
        emit([left[(i + m - 1) % m], left[i], left[(i + 1) % m]]);
        left.remove(i);
    }
    emit([left[0], left[1], left[2]]);
}
