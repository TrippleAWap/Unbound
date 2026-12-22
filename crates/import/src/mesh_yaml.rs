//! A [`Mesh`] as the YAML fields Unity saves in a `.asset` file.

use std::fmt::Write;

use unity_assets::classes::Aabb;
use unity_assets::mesh::{BlendShapeData, IndexFormat, Mesh, Topology};

use crate::math::{Vec3, add, scale, sub};
use crate::yaml::{Document, Node};
use crate::yaml_edit::{emit, flag, float, map_of, packed, text, vector};

/// The file ID of the only mesh of an asset.
pub const MESH_FILE_ID: i64 = 4_300_000;

/// The object of a mesh asset.
pub fn document(m: &Mesh) -> Document {
    Document {
        class_id: 43,
        file_id: MESH_FILE_ID,
        stripped: false,
        type_name: "Mesh".into(),
        body: mesh_yaml(m),
    }
}

/// A mesh asset file.
pub fn file(m: &Mesh) -> Vec<u8> {
    let mut out = b"%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n".to_vec();
    out.extend(format!("--- !u!43 &{MESH_FILE_ID}\n").bytes());
    out.extend(emit("Mesh", &mesh_yaml(m)).bytes());
    out
}

fn mesh_yaml(m: &Mesh) -> Node {
    map_of([
        ("m_ObjectHideFlags", text(0)),
        ("m_Name", text(&m.name)),
        ("serializedVersion", text(11)),
        ("m_SubMeshes", submeshes(m)),
        ("m_Shapes", shapes(&m.blend_shapes)),
        (
            "m_BindPose",
            Node::Seq(m.bind_poses.iter().map(matrix).collect()),
        ),
        (
            "m_BoneNameHashes",
            packed(m.bone_name_hashes.iter().copied()),
        ),
        ("m_RootBoneNameHash", text(m.root_bone_name_hash)),
        ("m_BonesAABB", bone_bounds(m)),
        ("m_VariableBoneCountWeights", map_of([("m_Data", text(""))])),
        ("m_MeshCompression", text(0)),
        ("m_IsReadable", flag(true)),
        ("m_KeepVertices", flag(false)),
        ("m_KeepIndices", flag(false)),
        (
            "m_IndexFormat",
            flag(m.index_format == Some(IndexFormat::UInt32)),
        ),
        ("m_IndexBuffer", index_buffer(m)),
        ("m_VertexData", vertex_data(m)),
        ("m_CompressedMesh", no_compressed_mesh()),
        ("m_LocalAABB", bounds(&m.local_aabb)),
        ("m_MeshUsageFlags", text(0)),
        ("m_CookingOptions", text(30)),
        ("m_BakedConvexCollisionMesh", text("")),
        ("m_BakedTriangleCollisionMesh", text("")),
        ("m_MeshMetrics[0]", text(1)),
        ("m_MeshMetrics[1]", text(1)),
        ("m_MeshOptimizationFlags", text(1)),
        (
            "m_StreamData",
            map_of([
                ("serializedVersion", text(2)),
                ("offset", text(0)),
                ("size", text(0)),
                ("path", text("")),
            ]),
        ),
    ])
}

fn bounds(b: &Aabb) -> Node {
    map_of([
        ("m_Center", vector(&b.center)),
        ("m_Extent", vector(&b.extent)),
    ])
}

fn submeshes(m: &Mesh) -> Node {
    let topology = |t: Topology| match t {
        Topology::Triangles => 0,
        Topology::TriangleStrip => 1,
        Topology::Quads => 2,
        Topology::Lines => 3,
        Topology::LineStrip => 4,
        Topology::Points => 5,
        Topology::Other(v) => v,
    };
    let submesh = |s: &unity_assets::mesh::SubMesh| {
        map_of([
            ("serializedVersion", text(2)),
            ("firstByte", text(s.first_byte)),
            ("indexCount", text(s.index_count)),
            ("topology", text(topology(s.topology))),
            ("baseVertex", text(s.base_vertex)),
            ("firstVertex", text(s.first_vertex)),
            ("vertexCount", text(s.vertex_count)),
            ("localAABB", bounds(&s.local_aabb)),
        ])
    };
    Node::Seq(m.submeshes.iter().map(submesh).collect())
}

fn shapes(s: &BlendShapeData) -> Node {
    let vertices = s.vertices.iter().map(|v| {
        map_of([
            ("vertex", vector(&v.vertex)),
            ("normal", vector(&v.normal)),
            ("tangent", vector(&v.tangent)),
            ("index", text(v.index)),
        ])
    });
    let frames = s.shapes.iter().map(|f| {
        map_of([
            ("firstVertex", text(f.first_vertex)),
            ("vertexCount", text(f.vertex_count)),
            ("hasNormals", flag(f.has_normals)),
            ("hasTangents", flag(f.has_tangents)),
        ])
    });
    let channels = s.channels.iter().map(|c| {
        map_of([
            ("name", text(&c.name)),
            ("nameHash", text(c.name_hash)),
            ("frameIndex", text(c.frame_index)),
            ("frameCount", text(c.frame_count)),
        ])
    });
    map_of([
        ("vertices", Node::Seq(vertices.collect())),
        ("shapes", Node::Seq(frames.collect())),
        ("channels", Node::Seq(channels.collect())),
        (
            "fullWeights",
            Node::Seq(s.full_weights.iter().map(|w| float(*w)).collect()),
        ),
    ])
}

fn matrix(m: &[f32; 16]) -> Node {
    let cells = m.iter().enumerate();
    Node::Map(
        cells
            .map(|(i, v)| (format!("e{}{}", i / 4, i % 4), float(*v)))
            .collect(),
    )
}

/// The box around the vertices each bone moves, in the bone's space.
fn bone_bounds(m: &Mesh) -> Node {
    let mut boxes: Vec<Option<(Vec3, Vec3)>> = vec![None; m.bind_poses.len()];
    for (p, w) in m.positions.iter().zip(&m.bone_weights) {
        for (bone, _) in w.indices.iter().zip(w.weights).filter(|w| w.1 > 0.0) {
            let Some(b) = m.bind_poses.get(*bone as usize) else {
                continue;
            };
            let q: Vec3 = std::array::from_fn(|r| {
                let row = &b[r * 4..];
                row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3]
            });
            let (low, high) = boxes[*bone as usize].get_or_insert((q, q));
            for a in 0..3 {
                low[a] = low[a].min(q[a]);
                high[a] = high[a].max(q[a]);
            }
        }
    }
    let boxes = boxes.iter().map(|b| {
        // Unity marks bones without vertices with an inside-out box.
        let (low, high) = b.unwrap_or(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
        map_of([("m_Min", vector(&low)), ("m_Max", vector(&high))])
    });
    Node::Seq(boxes.collect())
}

fn hex(bytes: &[u8]) -> Node {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").expect("writing to a string");
    }
    Node::Scalar(out)
}

fn index_buffer(m: &Mesh) -> Node {
    let bytes: Vec<u8> = match m.index_format {
        Some(IndexFormat::UInt32) => m.indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
        _ => {
            let short = m.indices.iter().map(|&i| i as u16);
            short.flat_map(u16::to_le_bytes).collect()
        }
    };
    hex(&bytes)
}

/// Appends one vertex's value.
type WriteVertex<'a> = dyn Fn(usize, &mut Vec<u8>) + 'a;

/// One attribute of the vertices.
struct Channel<'a> {
    stream: usize,
    format: u8,
    dimension: usize,
    write: Box<WriteVertex<'a>>,
}

const FLOAT: u8 = 0;
const UNORM8: u8 = 2;
const UINT32: u8 = 10;

fn floats<'a, const N: usize>(stream: usize, values: &'a [[f32; N]]) -> Option<Channel<'a>> {
    (!values.is_empty()).then(|| Channel {
        stream,
        format: FLOAT,
        dimension: N,
        write: Box::new(|v, out| out.extend(values[v].iter().flat_map(|f| f.to_le_bytes()))),
    })
}

/// The vertices as Unity's importer lays them out: shape and color, then texture coordinates,
/// then skinning, each in a stream of its own.
fn vertex_data(m: &Mesh) -> Node {
    let colors = (!m.colors.is_empty()).then(|| Channel {
        stream: 0,
        format: UNORM8,
        dimension: 4,
        write: Box::new(|v, out| {
            out.extend(m.colors[v].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
        }),
    });
    let mut channels = vec![
        floats(0, &m.positions),
        floats(0, &m.normals),
        floats(0, &m.tangents),
        colors,
    ];
    channels.extend(m.uvs.iter().map(|uv| {
        let n = usize::from(uv.dimension);
        (n > 0).then(|| Channel {
            stream: 1,
            format: FLOAT,
            dimension: n,
            write: Box::new(move |v, out| {
                out.extend(uv.data[v * n..][..n].iter().flat_map(|f| f.to_le_bytes()));
            }),
        })
    }));
    let skinned = !m.bone_weights.is_empty();
    channels.push(skinned.then(|| Channel {
        stream: 2,
        format: FLOAT,
        dimension: 4,
        write: Box::new(|v, out| {
            let w = m.bone_weights[v].weights;
            out.extend(w.iter().flat_map(|w| w.to_le_bytes()));
        }),
    }));
    channels.push(skinned.then(|| Channel {
        stream: 2,
        format: UINT32,
        dimension: 4,
        write: Box::new(|v, out| {
            let i = m.bone_weights[v].indices;
            out.extend(i.iter().flat_map(|i| i.to_le_bytes()));
        }),
    }));

    // Streams without channels take no number.
    let mut numbers = [None; 3];
    let mut next = 0;
    for c in channels.iter().flatten() {
        numbers[c.stream].get_or_insert_with(|| {
            next += 1;
            next - 1
        });
    }
    let mut strides = [0; 3];
    let layout: Vec<Node> = channels
        .iter()
        .map(|c| {
            let (stream, offset, format, dimension) = match c {
                Some(c) => {
                    let offset = strides[c.stream];
                    strides[c.stream] += c.dimension * if c.format == UNORM8 { 1 } else { 4 };
                    let number = numbers[c.stream].unwrap_or(0);
                    (number, offset, c.format, c.dimension)
                }
                None => (0, 0, 0, 0),
            };
            map_of([
                ("stream", text(stream)),
                ("offset", text(offset)),
                ("format", text(format)),
                ("dimension", text(dimension)),
            ])
        })
        .collect();
    const STREAM_ALIGNMENT: usize = 16;
    let size = strides.iter().sum::<usize>() * m.vertex_count + 3 * STREAM_ALIGNMENT;
    let mut data = Vec::with_capacity(size);
    for stream in 0..3 {
        let here: Vec<&Channel> = channels
            .iter()
            .flatten()
            .filter(|c| c.stream == stream)
            .collect();
        if here.is_empty() {
            continue;
        }
        data.resize(data.len().next_multiple_of(STREAM_ALIGNMENT), 0);
        for v in 0..m.vertex_count {
            for c in &here {
                (c.write)(v, &mut data);
            }
        }
    }
    map_of([
        ("serializedVersion", text(3)),
        ("m_VertexCount", text(m.vertex_count)),
        ("m_Channels", Node::Seq(layout)),
        ("m_DataSize", text(data.len())),
        ("_typelessdata", hex(&data)),
    ])
}

fn no_compressed_mesh() -> Node {
    let ranged = || {
        map_of([
            ("m_NumItems", text(0)),
            ("m_Range", text(0)),
            ("m_Start", text(0)),
            ("m_Data", text("")),
            ("m_BitSize", text(0)),
        ])
    };
    let whole = || {
        map_of([
            ("m_NumItems", text(0)),
            ("m_Data", text("")),
            ("m_BitSize", text(0)),
        ])
    };
    map_of([
        ("m_Vertices", ranged()),
        ("m_UV", ranged()),
        ("m_Normals", ranged()),
        ("m_Tangents", ranged()),
        ("m_Weights", whole()),
        ("m_NormalSigns", whole()),
        ("m_TangentSigns", whole()),
        ("m_FloatColors", ranged()),
        ("m_BoneIndices", whole()),
        ("m_Triangles", whole()),
        ("m_UVInfo", text(0)),
    ])
}

/// The box around the skinned vertices of a mesh in the space of the node its renderer's bounds
/// follow; `to_root` is that node's bind pose.
pub fn skinned_bounds(m: &Mesh, to_root: &[f32; 16]) -> Aabb {
    let (low, high) = m.positions.iter().fold(
        ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]),
        |(mut low, mut high), p| {
            for a in 0..3 {
                let row = &to_root[a * 4..];
                let v = row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
                low[a] = low[a].min(v);
                high[a] = high[a].max(v);
            }
            (low, high)
        },
    );
    if m.positions.is_empty() {
        return Aabb::default();
    }
    Aabb {
        center: scale(add(low, high), 0.5),
        extent: scale(sub(high, low), 0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use unity_assets::mesh::{
        BlendShapeChannel, BlendShapeVertex, BoneWeights4, MeshBlendShape, SubMesh, UvChannel,
    };
    use unity_assets::reader::Endian;

    #[test]
    fn a_mesh_survives_being_saved() {
        let one = |v: f32| std::array::from_fn(|i| v + i as f32);
        let mut m = Mesh {
            name: "Body".into(),
            submeshes: vec![SubMesh {
                first_byte: 0,
                index_count: 3,
                topology: Topology::Triangles,
                base_vertex: 0,
                first_vertex: 0,
                vertex_count: 3,
                local_aabb: Aabb::default(),
            }],
            index_format: Some(IndexFormat::UInt16),
            indices: vec![0, 2, 1],
            vertex_count: 3,
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            tangents: vec![[1.0, 0.0, 0.0, -1.0]; 3],
            colors: vec![[1.0, 0.0, 0.2, 1.0]; 3],
            bone_weights: vec![
                BoneWeights4 {
                    weights: [0.75, 0.25, 0.0, 0.0],
                    indices: [1, 0, 0, 0],
                };
                3
            ],
            bind_poses: vec![one(1.0), one(20.0)],
            bone_name_hashes: vec![7, u32::MAX],
            root_bone_name_hash: 7,
            ..Mesh::default()
        };
        m.uvs[1] = UvChannel {
            dimension: 2,
            data: vec![0.0, 0.5, 1.0, 0.5, 0.25, 0.125],
        };
        m.blend_shapes = BlendShapeData {
            vertices: vec![BlendShapeVertex {
                vertex: [0.5, 0.0, 0.0],
                index: 2,
                ..Default::default()
            }],
            shapes: vec![MeshBlendShape {
                first_vertex: 0,
                vertex_count: 1,
                has_normals: true,
                has_tangents: false,
            }],
            channels: vec![BlendShapeChannel {
                name: "笑い".into(),
                name_hash: 3,
                frame_index: 0,
                frame_count: 1,
            }],
            full_weights: vec![100.0],
        };
        let text = String::from_utf8(file(&m)).unwrap();
        let saved = &crate::yaml::parse(&text).unwrap()[0];
        assert_eq!(saved, &document(&m));
        let o = Project::from_assets(Default::default()).convert(saved);
        assert_eq!(o.warnings, Vec::<String>::new());
        let back = Mesh::from_value(&o.value.unwrap(), Endian::Little, None).unwrap();
        assert_eq!(back, m);
    }
}
