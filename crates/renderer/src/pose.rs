//! CPU-side pose evaluation: node world matrices, blend shapes and linear blend skinning.
//!
//! Skinned vertices come out in the space of the renderer's root bone, which is what Unity
//! feeds the shader with `unity_ObjectToWorld` = the root bone's `localToWorldMatrix`.

use import::avatar::{Avatar, Renderer};
use unity_assets::mesh::Mesh;

use crate::math::{self, Mat4};

/// Per-node local transform plus the GameObject's own active flag.
#[derive(Debug, Clone)]
pub struct Pose {
    /// Local position per node.
    pub position: Vec<[f32; 3]>,
    /// Local rotation per node (`[x, y, z, w]`).
    pub rotation: Vec<[f32; 4]>,
    /// Local scale per node.
    pub scale: Vec<[f32; 3]>,
    /// `GameObject.activeSelf` per node.
    pub active: Vec<bool>,
}

impl Pose {
    /// The avatar's rest pose, as saved in the prefab.
    pub fn rest(av: &Avatar) -> Self {
        Pose {
            position: av.nodes.iter().map(|n| n.position).collect(),
            rotation: av.nodes.iter().map(|n| n.rotation).collect(),
            scale: av.nodes.iter().map(|n| n.scale).collect(),
            active: av.nodes.iter().map(|n| n.active).collect(),
        }
    }

    /// `localToWorldMatrix` of every node (the avatar root sits at the world origin).
    pub fn world_matrices(&self, av: &Avatar) -> Vec<Mat4> {
        let mut world = vec![math::IDENTITY; av.nodes.len()];
        // Nodes are numbered parents-first.
        for (i, n) in av.nodes.iter().enumerate() {
            let local = math::trs(self.position[i], self.rotation[i], self.scale[i]);
            world[i] = match n.parent {
                Some(p) => math::mul(&world[p], &local),
                None => local,
            };
        }
        world
    }

    /// Whether a node and all of its parents are active.
    pub fn active_in_hierarchy(&self, av: &Avatar, mut n: usize) -> bool {
        loop {
            if !self.active[n] {
                return false;
            }
            match av.nodes[n].parent {
                Some(p) => n = p,
                None => return true,
            }
        }
    }
}

/// Deformed vertex streams of one renderer.
#[derive(Debug, Clone, Default)]
pub struct Deformed {
    /// Positions (object space).
    pub positions: Vec<[f32; 3]>,
    /// Normals (object space).
    pub normals: Vec<[f32; 3]>,
    /// Tangents (object space, `w` = handedness).
    pub tangents: Vec<[f32; 4]>,
    /// `unity_ObjectToWorld`.
    pub object_to_world: Mat4,
}

/// Adds the blend-shape deltas for `weights` (0–100 per channel) to the mesh's streams.
pub fn apply_blend_shapes(
    mesh: &Mesh,
    weights: &[f32],
    pos: &mut [[f32; 3]],
    nrm: &mut [[f32; 3]],
    tan: &mut [[f32; 4]],
) {
    let bs = &mesh.blend_shapes;
    for (ci, ch) in bs.channels.iter().enumerate() {
        let w = weights.get(ci).copied().unwrap_or(0.0);
        if w == 0.0 || ch.frame_count <= 0 {
            continue;
        }
        let first = ch.frame_index as usize;
        let count = ch.frame_count as usize;
        let full = |f: usize| bs.full_weights.get(first + f).copied().unwrap_or(100.0);
        // Pick the frame pair around `w` (Unity interpolates between frames, from zero below
        // the first one, and extrapolates past the last).
        let mut parts: Vec<(usize, f32)> = Vec::new();
        if count == 1 || w <= full(0) {
            parts.push((0, w / full(0)));
        } else {
            let mut k = 1;
            while k + 1 < count && w > full(k) {
                k += 1;
            }
            let (a, b) = (full(k - 1), full(k));
            let t = (w - a) / (b - a);
            parts.push((k - 1, 1.0 - t));
            parts.push((k, t));
        }
        for (f, scale) in parts {
            let Some(shape) = bs.shapes.get(first + f) else {
                continue;
            };
            let start = shape.first_vertex as usize;
            let end = start + shape.vertex_count as usize;
            for d in bs.vertices.get(start..end).unwrap_or(&[]) {
                let i = d.index as usize;
                if i >= pos.len() {
                    continue;
                }
                for c in 0..3 {
                    pos[i][c] += d.vertex[c] * scale;
                    if shape.has_normals && i < nrm.len() {
                        nrm[i][c] += d.normal[c] * scale;
                    }
                    if shape.has_tangents && i < tan.len() {
                        tan[i][c] += d.tangent[c] * scale;
                    }
                }
            }
        }
    }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { v.map(|c| c / l) } else { v }
}

/// Blend shapes then skinning for one renderer, given world matrices from
/// [`Pose::world_matrices`].
pub fn deform(r: &Renderer, mesh: &Mesh, world: &[Mat4], weights: &[f32]) -> Deformed {
    let n = mesh.vertex_count;
    let mut pos = mesh.positions.clone();
    pos.resize(n, [0.0; 3]);
    let mut nrm = mesh.normals.clone();
    nrm.resize(n, [0.0, 1.0, 0.0]);
    let mut tan = mesh.tangents.clone();
    tan.resize(n, [1.0, 0.0, 0.0, 1.0]);
    apply_blend_shapes(mesh, weights, &mut pos, &mut nrm, &mut tan);

    let skinned = !mesh.bone_weights.is_empty() && !r.bones.is_empty();
    if !skinned {
        return Deformed {
            positions: pos,
            normals: nrm,
            tangents: tan,
            object_to_world: world[r.node],
        };
    }
    let root = r.root_bone.unwrap_or(r.node);
    let object_to_world = world[root];
    let world_to_object = math::inverse(&object_to_world);
    // Per bone: object ← world ← bone ← bind pose.
    let skin: Vec<Mat4> = r
        .bones
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let bind = mesh
                .bind_poses
                .get(i)
                .map_or(math::IDENTITY, math::from_serialized);
            let bone = b.map_or(object_to_world, |b| world[b]);
            math::mul(&world_to_object, &math::mul(&bone, &bind))
        })
        .collect();
    let mut out = Deformed {
        positions: Vec::with_capacity(n),
        normals: Vec::with_capacity(n),
        tangents: Vec::with_capacity(n),
        object_to_world,
    };
    for v in 0..n {
        let bw = mesh.bone_weights.get(v).copied().unwrap_or_default();
        let mut m = [[0.0f32; 4]; 4];
        let mut total = 0.0;
        for k in 0..4 {
            let w = bw.weights[k];
            if w == 0.0 {
                continue;
            }
            let Some(s) = skin.get(bw.indices[k] as usize) else {
                continue;
            };
            total += w;
            for (row, srow) in m.iter_mut().zip(s.iter()) {
                for (x, y) in row.iter_mut().zip(srow.iter()) {
                    *x += y * w;
                }
            }
        }
        if total == 0.0 {
            m = math::IDENTITY;
        }
        out.positions.push(math::point(&m, pos[v]));
        out.normals.push(normalize(math::vector(&m, nrm[v])));
        let t = normalize(math::vector(&m, [tan[v][0], tan[v][1], tan[v][2]]));
        out.tangents.push([t[0], t[1], t[2], tan[v][3]]);
    }
    out
}
