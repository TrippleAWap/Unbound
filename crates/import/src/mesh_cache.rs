//! A compact binary form of [`Mesh`] for the import cache: plain little-endian arrays, so a
//! cached mesh loads in milliseconds instead of being parsed from YAML (blend shapes alone are
//! hundreds of thousands of YAML lines) or rebuilt through a [`unity_assets::value::Value`]
//! tree.

use unity_assets::classes::Aabb;
use unity_assets::mesh::{
    BlendShapeChannel, BlendShapeData, BlendShapeVertex, BoneWeights4, IndexFormat, Mesh,
    MeshBlendShape, SubMesh, Topology, UvChannel,
};

/// Bump when the layout below changes.
const MAGIC: &[u8; 8] = b"UBMESH02";

/// Serializes `m`.
pub fn encode(m: &Mesh) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(
        64 + m.vertex_count * 64 + m.indices.len() * 4 + m.blend_shapes.vertices.len() * 40,
    ));
    w.0.extend_from_slice(MAGIC);
    w.str(&m.name);
    w.len(m.submeshes.len());
    for s in &m.submeshes {
        w.u32(s.first_byte);
        w.u32(s.index_count);
        w.i32(topology_code(s.topology));
        w.u32(s.base_vertex);
        w.u32(s.first_vertex);
        w.u32(s.vertex_count);
        w.aabb(&s.local_aabb);
    }
    w.u32(match m.index_format {
        None => 0,
        Some(IndexFormat::UInt16) => 1,
        Some(IndexFormat::UInt32) => 2,
    });
    w.len(m.indices.len());
    for &i in &m.indices {
        w.u32(i);
    }
    w.len(m.vertex_count);
    w.floats(m.positions.as_flattened());
    w.floats(m.normals.as_flattened());
    w.floats(m.tangents.as_flattened());
    w.floats(m.colors.as_flattened());
    for uv in &m.uvs {
        w.u32(u32::from(uv.dimension));
        w.floats(&uv.data);
    }
    w.len(m.bone_weights.len());
    for b in &m.bone_weights {
        for v in b.weights {
            w.f32(v);
        }
        for v in b.indices {
            w.u32(v);
        }
    }
    w.floats(m.bind_poses.as_flattened());
    w.len(m.bone_name_hashes.len());
    for &h in &m.bone_name_hashes {
        w.u32(h);
    }
    w.u32(m.root_bone_name_hash);
    let bs = &m.blend_shapes;
    w.len(bs.vertices.len());
    for v in &bs.vertices {
        for f in v.vertex.iter().chain(&v.normal).chain(&v.tangent) {
            w.f32(*f);
        }
        w.u32(v.index);
    }
    w.len(bs.shapes.len());
    for s in &bs.shapes {
        w.u32(s.first_vertex);
        w.u32(s.vertex_count);
        w.u32(u32::from(s.has_normals) | u32::from(s.has_tangents) << 1);
    }
    w.len(bs.channels.len());
    for c in &bs.channels {
        w.str(&c.name);
        w.u32(c.name_hash);
        w.i32(c.frame_index);
        w.i32(c.frame_count);
    }
    w.floats(&bs.full_weights);
    w.aabb(&m.local_aabb);
    w.0
}

/// Whether `b` starts as what [`encode`] writes does.
pub fn is_encoded(b: &[u8]) -> bool {
    b.starts_with(MAGIC)
}

/// Reads what [`encode`] wrote; `None` for anything else (an older layout, a truncated file).
pub fn decode(b: &[u8]) -> Option<Mesh> {
    let mut r = R(b.strip_prefix(MAGIC.as_slice())?);
    let name = r.str()?;
    let n = r.len()?;
    let mut submeshes = Vec::with_capacity(n);
    for _ in 0..n {
        submeshes.push(SubMesh {
            first_byte: r.u32()?,
            index_count: r.u32()?,
            topology: Topology::from(i64::from(r.i32()?)),
            base_vertex: r.u32()?,
            first_vertex: r.u32()?,
            vertex_count: r.u32()?,
            local_aabb: r.aabb()?,
        });
    }
    let index_format = match r.u32()? {
        0 => None,
        1 => Some(IndexFormat::UInt16),
        2 => Some(IndexFormat::UInt32),
        _ => return None,
    };
    let n = r.len()?;
    let indices = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
    let vertex_count = r.len()?;
    let positions = r.arrays::<3>()?;
    let normals = r.arrays::<3>()?;
    let tangents = r.arrays::<4>()?;
    let colors = r.arrays::<4>()?;
    let mut uvs: [UvChannel; 8] = Default::default();
    for uv in &mut uvs {
        uv.dimension = u8::try_from(r.u32()?).ok()?;
        uv.data = r.floats()?;
    }
    let n = r.len()?;
    let mut bone_weights = Vec::with_capacity(n);
    for _ in 0..n {
        let weights = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let indices = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
        bone_weights.push(BoneWeights4 { weights, indices });
    }
    let bind_poses = r.arrays::<16>()?;
    let n = r.len()?;
    let bone_name_hashes = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
    let root_bone_name_hash = r.u32()?;
    let n = r.len()?;
    let mut vertices = Vec::with_capacity(n);
    for _ in 0..n {
        let mut f = [0f32; 9];
        for v in &mut f {
            *v = r.f32()?;
        }
        vertices.push(BlendShapeVertex {
            vertex: [f[0], f[1], f[2]],
            normal: [f[3], f[4], f[5]],
            tangent: [f[6], f[7], f[8]],
            index: r.u32()?,
        });
    }
    let n = r.len()?;
    let mut shapes = Vec::with_capacity(n);
    for _ in 0..n {
        let (first_vertex, vertex_count, flags) = (r.u32()?, r.u32()?, r.u32()?);
        shapes.push(MeshBlendShape {
            first_vertex,
            vertex_count,
            has_normals: flags & 1 != 0,
            has_tangents: flags & 2 != 0,
        });
    }
    let n = r.len()?;
    let mut channels = Vec::with_capacity(n);
    for _ in 0..n {
        channels.push(BlendShapeChannel {
            name: r.str()?,
            name_hash: r.u32()?,
            frame_index: r.i32()?,
            frame_count: r.i32()?,
        });
    }
    let full_weights = r.floats()?;
    let local_aabb = r.aabb()?;
    r.0.is_empty().then_some(Mesh {
        name,
        submeshes,
        index_format,
        indices,
        vertex_count,
        positions,
        normals,
        tangents,
        colors,
        uvs,
        bone_weights,
        bind_poses,
        bone_name_hashes,
        root_bone_name_hash,
        blend_shapes: BlendShapeData {
            vertices,
            shapes,
            channels,
            full_weights,
        },
        local_aabb,
    })
}

fn topology_code(t: Topology) -> i32 {
    match t {
        Topology::Triangles => 0,
        Topology::TriangleStrip => 1,
        Topology::Quads => 2,
        Topology::Lines => 3,
        Topology::LineStrip => 4,
        Topology::Points => 5,
        Topology::Other(o) => o,
    }
}

struct W(Vec<u8>);

impl W {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("mesh arrays fit u32"));
    }
    fn floats(&mut self, v: &[f32]) {
        self.len(v.len());
        for &f in v {
            self.f32(f);
        }
    }
    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn aabb(&mut self, a: &Aabb) {
        for &f in a.center.iter().chain(&a.extent) {
            self.f32(f);
        }
    }
}

struct R<'a>(&'a [u8]);

impl R<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take::<4>().map(u32::from_le_bytes)
    }
    fn i32(&mut self) -> Option<i32> {
        self.take::<4>().map(i32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take::<4>().map(f32::from_le_bytes)
    }
    fn len(&mut self) -> Option<usize> {
        self.u32().map(|n| n as usize)
    }
    fn floats(&mut self) -> Option<Vec<f32>> {
        let n = self.len()?;
        let bytes = self.0.get(..n.checked_mul(4)?)?;
        self.0 = &self.0[n * 4..];
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect(),
        )
    }
    fn arrays<const N: usize>(&mut self) -> Option<Vec<[f32; N]>> {
        let f = self.floats()?;
        let (chunks, rest) = f.as_chunks::<N>();
        rest.is_empty().then(|| chunks.to_vec())
    }
    fn str(&mut self) -> Option<String> {
        let n = self.len()?;
        let s = std::str::from_utf8(self.0.get(..n)?).ok()?.to_string();
        self.0 = &self.0[n..];
        Some(s)
    }
    fn aabb(&mut self) -> Option<Aabb> {
        let mut f = [0f32; 6];
        for v in &mut f {
            *v = self.f32()?;
        }
        Some(Aabb {
            center: [f[0], f[1], f[2]],
            extent: [f[3], f[4], f[5]],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let mut m = Mesh {
            name: "Body".into(),
            submeshes: vec![SubMesh {
                first_byte: 6,
                index_count: 3,
                topology: Topology::Other(9),
                base_vertex: 1,
                first_vertex: 2,
                vertex_count: 3,
                local_aabb: Aabb {
                    center: [1.0, 2.0, 3.0],
                    extent: [0.5, 0.25, 0.125],
                },
            }],
            index_format: Some(IndexFormat::UInt16),
            indices: vec![0, 1, 2],
            vertex_count: 3,
            positions: vec![[1.0, 2.0, 3.0]; 3],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            tangents: vec![[1.0, 0.0, 0.0, -1.0]; 3],
            colors: Vec::new(),
            bone_weights: vec![BoneWeights4 {
                weights: [0.5, 0.5, 0.0, 0.0],
                indices: [3, 7, 0, 0],
            }],
            bind_poses: vec![[2.0; 16]],
            bone_name_hashes: vec![42, 43],
            root_bone_name_hash: 99,
            blend_shapes: BlendShapeData {
                vertices: vec![BlendShapeVertex {
                    vertex: [0.1, 0.2, 0.3],
                    normal: [0.4, 0.5, 0.6],
                    tangent: [0.7, 0.8, 0.9],
                    index: 2,
                }],
                shapes: vec![MeshBlendShape {
                    first_vertex: 0,
                    vertex_count: 1,
                    has_normals: true,
                    has_tangents: false,
                }],
                channels: vec![BlendShapeChannel {
                    name: "blink".into(),
                    name_hash: 5,
                    frame_index: 0,
                    frame_count: 1,
                }],
                full_weights: vec![100.0],
            },
            ..Default::default()
        };
        m.uvs[0] = UvChannel {
            dimension: 2,
            data: vec![0.0, 1.0, 0.5, 0.5, 1.0, 0.0],
        };
        let bytes = encode(&m);
        assert_eq!(decode(&bytes), Some(m));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
    }
}
