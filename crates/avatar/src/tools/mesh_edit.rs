//! Taking triangles out of meshes, and giving those that come and go vertices of their own.

use std::collections::HashMap;

use unity_assets::mesh::{IndexFormat, Mesh, Topology};

/// What becomes of a triangle (or line or point).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Fate {
    Stays,
    Removed,
    /// Hidden and shown together with the others of the same group.
    Switched(usize),
}

pub(super) fn corners_of(topology: Topology) -> usize {
    match topology {
        Topology::Lines => 2,
        Topology::Points => 1,
        Topology::Quads => 4,
        _ => 3,
    }
}

/// Every primitive of a submesh as the vertices of its corners.
pub(super) fn primitives(mesh: &Mesh, submesh: usize) -> impl Iterator<Item = Vec<u32>> {
    let s = &mesh.submeshes[submesh];
    let width = index_width(mesh);
    let first = (s.first_byte / width) as usize;
    let indices = &mesh.indices[first..first + s.index_count as usize];
    let corners = indices.chunks_exact(corners_of(s.topology));
    corners.map(|c| c.iter().map(|i| i + s.base_vertex).collect())
}

/// The smallest that has a number for every vertex.
pub(super) fn index_format(vertices: usize) -> IndexFormat {
    match vertices {
        0..=0xffff => IndexFormat::UInt16,
        _ => IndexFormat::UInt32,
    }
}

fn index_width(mesh: &Mesh) -> u32 {
    match mesh.index_format {
        Some(IndexFormat::UInt32) => 4,
        _ => 2,
    }
}

/// A mesh whose switched primitives each have a vertex only their group uses.
pub(super) struct Split {
    pub mesh: Mesh,
    /// The group of each vertex that belongs to one.
    pub groups: Vec<Option<usize>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Users {
    None,
    Only(Fate),
    Several,
}

/// Rebuilds a mesh by the fate of each primitive, listed by submesh.
pub(super) fn split(mesh: &Mesh, fates: &[Vec<Fate>]) -> Split {
    let mut submeshes: Vec<Vec<(Vec<u32>, Fate)>> = fates
        .iter()
        .enumerate()
        .map(|(s, fates)| {
            let all = primitives(mesh, s).zip(fates.iter().copied());
            all.filter(|(_, fate)| *fate != Fate::Removed).collect()
        })
        .collect();
    let mut users = vec![Users::None; mesh.vertex_count];
    for (corners, fate) in submeshes.iter().flatten() {
        for &v in corners {
            let user = &mut users[v as usize];
            *user = match *user {
                Users::None => Users::Only(*fate),
                Users::Only(other) if other == *fate => continue,
                _ => Users::Several,
            };
        }
    }
    // One vertex that goes away takes the whole primitive with it.
    let mut copied = Vec::new();
    let mut copies: HashMap<(u32, Fate), u32> = HashMap::new();
    for (corners, fate) in submeshes.iter_mut().flatten() {
        let is_own = |v: &u32| users[*v as usize] == Users::Only(*fate);
        if *fate == Fate::Stays || corners.iter().any(is_own) {
            continue;
        }
        let known = |v: &u32| copies.contains_key(&(*v, *fate));
        let corner = corners.iter().position(known).unwrap_or(0);
        let copy = copies.entry((corners[corner], *fate)).or_insert_with(|| {
            copied.push((corners[corner], *fate));
            (mesh.vertex_count + copied.len() - 1) as u32
        });
        corners[corner] = *copy;
    }

    let mut used = vec![false; mesh.vertex_count];
    for &v in submeshes.iter().flatten().flat_map(|(corners, _)| corners) {
        if let Some(used) = used.get_mut(v as usize) {
            *used = true;
        }
    }
    if copied.is_empty() && !used.contains(&true) {
        // Unity takes no mesh without vertices.
        used.iter_mut().take(1).for_each(|used| *used = true);
    }
    let group = |fate| match fate {
        Fate::Switched(group) => Some(group),
        _ => None,
    };
    let mut origins = Vec::new();
    let mut groups = Vec::new();
    let mut moved = vec![0; mesh.vertex_count + copied.len()];
    for v in (0..mesh.vertex_count).filter(|&v| used[v]) {
        moved[v] = origins.len() as u32;
        origins.push(v as u32);
        groups.push(match users[v] {
            Users::Only(fate) => group(fate),
            _ => None,
        });
    }
    for (i, (v, fate)) in copied.into_iter().enumerate() {
        moved[mesh.vertex_count + i] = origins.len() as u32;
        origins.push(v);
        groups.push(group(fate));
    }
    let mut out = with_vertices(mesh, &origins);
    out.index_format = Some(index_format(origins.len()));
    let width = index_width(&out);
    out.indices.clear();
    for (s, primitives) in out.submeshes.iter_mut().zip(submeshes) {
        s.first_byte = out.indices.len() as u32 * width;
        let corners = primitives.iter().flat_map(|(corners, _)| corners);
        out.indices.extend(corners.map(|&v| moved[v as usize]));
        let own = &out.indices[(s.first_byte / width) as usize..];
        s.index_count = own.len() as u32;
        s.base_vertex = 0;
        s.first_vertex = own.iter().min().copied().unwrap_or(0);
        s.vertex_count = own.iter().max().map_or(0, |last| last + 1 - s.first_vertex);
    }
    Split { mesh: out, groups }
}

/// The mesh with its vertices replaced by those at `origins`; indices still name the old ones.
fn with_vertices(mesh: &Mesh, origins: &[u32]) -> Mesh {
    fn pick<T: Copy>(from: &[T], origins: &[u32]) -> Vec<T> {
        if from.is_empty() {
            return Vec::new();
        }
        origins.iter().map(|&v| from[v as usize]).collect()
    }
    let mut out = mesh.clone();
    out.vertex_count = origins.len();
    out.positions = pick(&mesh.positions, origins);
    out.normals = pick(&mesh.normals, origins);
    out.tangents = pick(&mesh.tangents, origins);
    out.colors = pick(&mesh.colors, origins);
    out.bone_weights = pick(&mesh.bone_weights, origins);
    for (to, from) in out.uvs.iter_mut().zip(&mesh.uvs) {
        let size = usize::from(from.dimension);
        if size > 0 {
            let vertex = |&v: &u32| &from.data[v as usize * size..][..size];
            to.data = origins.iter().flat_map(vertex).copied().collect();
        }
    }

    let mut copies: Vec<Vec<u32>> = vec![Vec::new(); mesh.vertex_count];
    for (new, &old) in origins.iter().enumerate() {
        copies[old as usize].push(new as u32);
    }
    let shapes = &mut out.blend_shapes;
    shapes.vertices.clear();
    for shape in &mut shapes.shapes {
        let first = shape.first_vertex as usize;
        let old = &mesh.blend_shapes.vertices[first..first + shape.vertex_count as usize];
        shape.first_vertex = shapes.vertices.len() as u32;
        for delta in old {
            for &index in &copies[delta.index as usize] {
                let mut delta = *delta;
                delta.index = index;
                shapes.vertices.push(delta);
            }
        }
        let own = &mut shapes.vertices[shape.first_vertex as usize..];
        own.sort_unstable_by_key(|delta| delta.index);
        shape.vertex_count = own.len() as u32;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::classes::Aabb;
    use unity_assets::mesh::{BlendShapeVertex, MeshBlendShape, SubMesh, UvChannel};

    /// A strip of `n` triangles over `n + 2` vertices, each at its number.
    fn strip(n: u32) -> Mesh {
        let count = n as usize + 2;
        let at = |v: usize| [v as f32, 0.0, 0.0];
        let mut mesh = Mesh {
            submeshes: vec![SubMesh {
                first_byte: 0,
                index_count: n * 3,
                topology: Topology::Triangles,
                base_vertex: 0,
                first_vertex: 0,
                vertex_count: count as u32,
                local_aabb: Aabb::default(),
            }],
            index_format: Some(IndexFormat::UInt16),
            indices: (0..n).flat_map(|t| [t, t + 1, t + 2]).collect(),
            vertex_count: count,
            positions: (0..count).map(at).collect(),
            ..Mesh::default()
        };
        mesh.uvs[0] = UvChannel {
            dimension: 2,
            data: (0..count).flat_map(|v| [v as f32, 0.5]).collect(),
        };
        let moved = |index: u32| BlendShapeVertex {
            vertex: [0.0, index as f32, 0.0],
            index,
            ..BlendShapeVertex::default()
        };
        mesh.blend_shapes.vertices = (0..count as u32).map(moved).collect();
        mesh.blend_shapes.shapes = vec![MeshBlendShape {
            first_vertex: 0,
            vertex_count: count as u32,
            ..MeshBlendShape::default()
        }];
        mesh
    }

    /// Where the corners of each triangle are, checking that everything of a vertex moved along.
    fn triangles(mesh: &Mesh) -> Vec<Vec<u32>> {
        for v in 0..mesh.vertex_count {
            let was = mesh.positions[v][0];
            assert_eq!(mesh.uvs[0].data[v * 2], was);
            assert_eq!(mesh.blend_shapes.vertices[v].index, v as u32);
            assert_eq!(mesh.blend_shapes.vertices[v].vertex[1], was);
        }
        let was = |v: u32| mesh.positions[v as usize][0] as u32;
        let all = primitives(mesh, 0);
        all.map(|t| t.into_iter().map(was).collect()).collect()
    }

    #[test]
    fn removed_triangles_take_their_vertices_along() {
        let fates = [Fate::Removed, Fate::Removed, Fate::Stays, Fate::Stays];
        let split = split(&strip(4), &[fates.to_vec()]);
        assert_eq!(triangles(&split.mesh), [[2, 3, 4], [3, 4, 5]]);
        assert_eq!(split.mesh.vertex_count, 4);
        assert_eq!(split.mesh.submeshes[0].index_count, 6);
        assert_eq!(split.groups, [None; 4]);
    }

    #[test]
    fn a_mesh_without_triangles_keeps_a_vertex() {
        let split = split(&strip(1), &[vec![Fate::Removed]]);
        assert_eq!(split.mesh.vertex_count, 1);
        assert_eq!(split.mesh.submeshes[0].index_count, 0);
    }

    #[test]
    fn switched_triangles_have_a_vertex_of_their_own() {
        let fates = [
            Fate::Stays,
            Fate::Switched(0),
            Fate::Switched(1),
            Fate::Stays,
        ];
        let whole = strip(4);
        let split = split(&whole, &[fates.to_vec()]);
        assert_eq!(triangles(&split.mesh), triangles(&whole));
        let corners: Vec<_> = primitives(&split.mesh, 0).collect();
        for (corners, fate) in corners.iter().zip(fates) {
            let groups = corners.iter().map(|&v| split.groups[v as usize]);
            let groups: Vec<usize> = groups.flatten().collect();
            match fate {
                Fate::Switched(group) => assert_eq!(groups, [group]),
                _ => assert!(groups.is_empty()),
            }
        }
        assert_eq!(split.mesh.vertex_count, whole.vertex_count + 2);
    }
}
