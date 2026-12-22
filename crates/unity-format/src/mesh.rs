//! Mesh (class 43) decoding: submeshes, index buffer, vertex channels, CompressedMesh (spec §6.7).

use crate::classes::{opt_bool, opt_i64, req, req_i64, vec3, Aabb, StreamingInfo};
use crate::error::{Error, Result};
use crate::reader::Endian;
use crate::value::Value;

const C: &str = "Mesh";

/// Index buffer element width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexFormat {
    /// 16-bit indices.
    UInt16,
    /// 32-bit indices.
    UInt32,
}

impl IndexFormat {
    /// Bytes per index.
    pub fn size(self) -> u32 {
        match self {
            IndexFormat::UInt16 => 2,
            IndexFormat::UInt32 => 4,
        }
    }
}

/// `GfxPrimitiveType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topology {
    /// Triangle list.
    Triangles,
    /// Triangle strip.
    TriangleStrip,
    /// Quad list.
    Quads,
    /// Line list.
    Lines,
    /// Line strip.
    LineStrip,
    /// Points.
    Points,
    /// Unknown value.
    Other(i32),
}

impl From<i64> for Topology {
    fn from(v: i64) -> Self {
        match v {
            0 => Self::Triangles,
            1 => Self::TriangleStrip,
            2 => Self::Quads,
            3 => Self::Lines,
            4 => Self::LineStrip,
            5 => Self::Points,
            o => Self::Other(o as i32),
        }
    }
}

/// One submesh (spec §6.7 item 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubMesh {
    /// Byte offset into the index buffer.
    pub first_byte: u32,
    /// Number of indices.
    pub index_count: u32,
    /// Primitive topology.
    pub topology: Topology,
    /// Base vertex.
    pub base_vertex: u32,
    /// First vertex.
    pub first_vertex: u32,
    /// Vertex count.
    pub vertex_count: u32,
    /// Local bounds.
    pub local_aabb: Aabb,
}

/// Vertex channel descriptor (spec §6.7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelInfo {
    /// Stream index.
    pub stream: u8,
    /// Byte offset within a vertex of that stream.
    pub offset: u8,
    /// `VertexFormat` value (2019+ numbering).
    pub format: u8,
    /// Component count (low 4 bits of the raw byte).
    pub dimension: u8,
}

/// Vertex channel semantics for 2018+ (spec §6.7.1).
pub mod channel {
    #![allow(missing_docs)]
    pub const VERTEX: usize = 0;
    pub const NORMAL: usize = 1;
    pub const TANGENT: usize = 2;
    pub const COLOR: usize = 3;
    pub const TEXCOORD0: usize = 4;
    pub const BLEND_WEIGHT: usize = 12;
    pub const BLEND_INDICES: usize = 13;
}

/// Size in bytes of a `VertexFormat` component (spec §6.7.2).
pub fn vertex_format_size(format: u8) -> Option<usize> {
    Some(match format {
        0 | 10 | 11 => 4,
        1 | 4 | 5 | 8 | 9 => 2,
        2 | 3 | 6 | 7 => 1,
        _ => return None,
    })
}

/// Converts an IEEE half to f32.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0f32 } else { 1.0 };
    let exp = (h >> 10) & 0x1F;
    let mant = f32::from(h & 0x3FF);
    match exp {
        0 => sign * mant * 2f32.powi(-24),
        0x1F => {
            if mant == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        e => sign * (1.0 + mant / 1024.0) * 2f32.powi(i32::from(e) - 15),
    }
}

fn read_component(format: u8, b: &[u8], endian: Endian) -> f32 {
    let u16v = |b: &[u8]| match endian {
        Endian::Little => u16::from_le_bytes([b[0], b[1]]),
        Endian::Big => u16::from_be_bytes([b[0], b[1]]),
    };
    let u32v = |b: &[u8]| match endian {
        Endian::Little => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        Endian::Big => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
    };
    match format {
        0 => f32::from_bits(u32v(b)),
        1 => f16_to_f32(u16v(b)),
        2 => f32::from(b[0]) / 255.0,
        3 => (f32::from(b[0] as i8) / 127.0).max(-1.0),
        4 => f32::from(u16v(b)) / 65535.0,
        5 => (f32::from(u16v(b) as i16) / 32767.0).max(-1.0),
        6 => f32::from(b[0]),
        7 => f32::from(b[0] as i8),
        8 => f32::from(u16v(b)),
        9 => f32::from(u16v(b) as i16),
        10 => u32v(b) as f32,
        _ => (u32v(b) as i32) as f32,
    }
}

/// Up to four skin influences.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoneWeights4 {
    /// Weights (0..1).
    pub weights: [f32; 4],
    /// Bone indices into `SkinnedMeshRenderer::bones`.
    pub indices: [u32; 4],
}

/// A UV channel's flat data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UvChannel {
    /// Components per vertex (1..4); 0 when absent.
    pub dimension: u8,
    /// `vertex_count * dimension` floats.
    pub data: Vec<f32>,
}

/// One blend-shape vertex delta.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BlendShapeVertex {
    /// Position delta.
    pub vertex: [f32; 3],
    /// Normal delta.
    pub normal: [f32; 3],
    /// Tangent delta.
    pub tangent: [f32; 3],
    /// Target vertex index.
    pub index: u32,
}

/// One blend-shape frame range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MeshBlendShape {
    /// First entry in `BlendShapeData::vertices`.
    pub first_vertex: u32,
    /// Entry count.
    pub vertex_count: u32,
    /// Normals present.
    pub has_normals: bool,
    /// Tangents present.
    pub has_tangents: bool,
}

/// A named blend-shape channel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BlendShapeChannel {
    /// Name.
    pub name: String,
    /// CRC of the name.
    pub name_hash: u32,
    /// First frame index into `shapes` / `full_weights`.
    pub frame_index: i32,
    /// Frame count.
    pub frame_count: i32,
}

/// Blend-shape data (spec §6.7 item 2).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlendShapeData {
    /// Vertex deltas.
    pub vertices: Vec<BlendShapeVertex>,
    /// Frames.
    pub shapes: Vec<MeshBlendShape>,
    /// Channels.
    pub channels: Vec<BlendShapeChannel>,
    /// Frame weights.
    pub full_weights: Vec<f32>,
}

/// A decoded mesh, ready for GPU upload. Coordinates are Unity's (left-handed, Y-up).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    /// Name.
    pub name: String,
    /// Submeshes.
    pub submeshes: Vec<SubMesh>,
    /// Original index width.
    pub index_format: Option<IndexFormat>,
    /// Index buffer widened to u32.
    pub indices: Vec<u32>,
    /// Vertex count.
    pub vertex_count: usize,
    /// Positions.
    pub positions: Vec<[f32; 3]>,
    /// Normals (empty when absent).
    pub normals: Vec<[f32; 3]>,
    /// Tangents `[x, y, z, w]` (empty when absent).
    pub tangents: Vec<[f32; 4]>,
    /// Vertex colors RGBA (empty when absent).
    pub colors: Vec<[f32; 4]>,
    /// TexCoord0..7.
    pub uvs: [UvChannel; 8],
    /// Skin influences (empty when not skinned).
    pub bone_weights: Vec<BoneWeights4>,
    /// Bind poses, 16 floats each in serialized order `e00 e01 e02 e03 e10 …` (row-major).
    pub bind_poses: Vec<[f32; 16]>,
    /// Bone name hashes.
    pub bone_name_hashes: Vec<u32>,
    /// Root bone name hash.
    pub root_bone_name_hash: u32,
    /// Blend shapes.
    pub blend_shapes: BlendShapeData,
    /// Mesh bounds.
    pub local_aabb: Aabb,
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

/// Fixed-size array of default UV channels.
fn empty_uvs() -> [UvChannel; 8] {
    Default::default()
}

impl Mesh {
    /// The `m_StreamData` reference when vertex data lives in a `.resS` node.
    pub fn stream_info(v: &Value) -> Option<StreamingInfo> {
        StreamingInfo::from_value(v.get("m_StreamData"))
    }

    /// Decodes a Mesh value. `external_vertex_data` supplies the bytes referenced by
    /// `m_StreamData` when the vertex data is streamed.
    pub fn from_value(
        v: &Value,
        endian: Endian,
        external_vertex_data: Option<&[u8]>,
    ) -> Result<Self> {
        let mut m = Mesh {
            name: v
                .get("m_Name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            uvs: empty_uvs(),
            ..Default::default()
        };
        m.submeshes = match v.get("m_SubMeshes").and_then(Value::as_array) {
            Some(a) => a.iter().map(parse_submesh).collect::<Result<_>>()?,
            None => Vec::new(),
        };
        m.local_aabb = Aabb::from_value(v.get("m_LocalAABB"));
        m.bind_poses = v
            .get("m_BindPose")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(matrix).collect::<Result<_>>())
            .transpose()?
            .unwrap_or_default();
        m.bone_name_hashes = u32_array(v.get("m_BoneNameHashes"));
        m.root_bone_name_hash = opt_i64(v, "m_RootBoneNameHash", 0) as u32;
        if let Some(s) = v.get("m_Shapes") {
            m.blend_shapes = parse_blend_shapes(s);
        }
        if v.get("m_VariableBoneCountWeights")
            .and_then(|w| w.get("m_Data"))
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            // SPEC-GAP: §6.7.2 variable bone-count weights encoding is undocumented; ignored.
            tracing::warn!(mesh = %m.name, "m_VariableBoneCountWeights present but not decoded");
        }

        let index_format = if opt_i64(v, "m_IndexFormat", 0) == 1 {
            IndexFormat::UInt32
        } else {
            IndexFormat::UInt16
        };
        let compression = opt_i64(v, "m_MeshCompression", 0);
        let ib = v
            .get("m_IndexBuffer")
            .and_then(Value::as_bytes)
            .unwrap_or(&[]);
        m.index_format = Some(index_format);
        m.indices = decode_index_buffer(ib, index_format, endian);

        if let Some(vd) = v.get("m_VertexData") {
            let inline = vd
                .get("m_DataSize")
                .and_then(Value::as_bytes)
                .unwrap_or(&[]);
            let data = if inline.is_empty() {
                external_vertex_data.unwrap_or(&[])
            } else {
                inline
            };
            decode_vertex_data(vd, data, endian, &mut m)?;
        }

        let cm = v.get("m_CompressedMesh");
        let has_compressed = cm
            .and_then(|c| c.get("m_Vertices"))
            .and_then(|p| p.get("m_NumItems"))
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0);
        if let Some(cm) =
            cm.filter(|_| compression != 0 || (m.positions.is_empty() && has_compressed))
        {
            decompress_compressed_mesh(cm, index_format, &mut m)?;
        }
        Ok(m)
    }

    /// Indices of submesh `i` (raw slice; `baseVertex` not applied).
    pub fn submesh_indices(&self, i: usize) -> Result<&[u32]> {
        let sm = self
            .submeshes
            .get(i)
            .ok_or_else(|| Error::malformed(format!("submesh {i} out of range")))?;
        let size = self.index_format.unwrap_or(IndexFormat::UInt16).size();
        let first = (sm.first_byte / size) as usize;
        let end = first
            .checked_add(sm.index_count as usize)
            .filter(|&e| e <= self.indices.len())
            .ok_or_else(|| Error::malformed(format!("submesh {i} index range outside buffer")))?;
        Ok(&self.indices[first..end])
    }

    /// Triangle list for submesh `i`, converting strips and quads. `add_base_vertex` adds
    /// `baseVertex` to every index.
    // SPEC-GAP: §6.7.4 whether baseVertex must be added is uncertain; caller decides.
    pub fn submesh_triangles(&self, i: usize, add_base_vertex: bool) -> Result<Vec<[u32; 3]>> {
        let idx = self.submesh_indices(i)?;
        let sm = &self.submeshes[i];
        let base = if add_base_vertex { sm.base_vertex } else { 0 };
        let b = |x: u32| x.wrapping_add(base);
        let mut out = Vec::new();
        match sm.topology {
            Topology::Triangles => {
                for t in idx.as_chunks::<3>().0 {
                    out.push([b(t[0]), b(t[1]), b(t[2])]);
                }
            }
            Topology::TriangleStrip => {
                for k in 0..idx.len().saturating_sub(2) {
                    let (a, c, d) = (idx[k], idx[k + 1], idx[k + 2]);
                    if a == c || c == d || a == d {
                        continue;
                    }
                    if k % 2 == 0 {
                        out.push([b(a), b(c), b(d)]);
                    } else {
                        out.push([b(c), b(a), b(d)]);
                    }
                }
            }
            Topology::Quads => {
                for q in idx.as_chunks::<4>().0 {
                    out.push([b(q[0]), b(q[1]), b(q[2])]);
                    out.push([b(q[0]), b(q[2]), b(q[3])]);
                }
            }
            other => {
                return Err(Error::malformed(format!(
                    "submesh {i} topology {other:?} has no triangles"
                )))
            }
        }
        Ok(out)
    }
}

fn parse_submesh(v: &Value) -> Result<SubMesh> {
    const S: &str = "SubMesh";
    Ok(SubMesh {
        first_byte: req_i64(v, S, "firstByte")? as u32,
        index_count: req_i64(v, S, "indexCount")? as u32,
        topology: Topology::from(opt_i64(v, "topology", 0)),
        base_vertex: opt_i64(v, "baseVertex", 0) as u32,
        first_vertex: opt_i64(v, "firstVertex", 0) as u32,
        vertex_count: opt_i64(v, "vertexCount", 0) as u32,
        local_aabb: Aabb::from_value(v.get("localAABB")),
    })
}

fn matrix(v: &Value) -> Result<[f32; 16]> {
    let o = v
        .as_object()
        .ok_or_else(|| Error::missing(C, "m_BindPose"))?;
    if o.fields.len() != 16 {
        return Err(Error::missing(C, "m_BindPose[16]"));
    }
    let mut out = [0f32; 16];
    for (dst, (_, f)) in out.iter_mut().zip(&o.fields) {
        *dst = f.as_f32().ok_or_else(|| Error::missing(C, "m_BindPose"))?;
    }
    Ok(out)
}

fn u32_array(v: Option<&Value>) -> Vec<u32> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_u64)
                .map(|x| x as u32)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_blend_shapes(s: &Value) -> BlendShapeData {
    let arr = |n: &str| s.get(n).and_then(Value::as_array).unwrap_or(&[]);
    BlendShapeData {
        vertices: arr("vertices")
            .iter()
            .map(|e| BlendShapeVertex {
                vertex: e.get("vertex").and_then(vec3).unwrap_or_default(),
                normal: e.get("normal").and_then(vec3).unwrap_or_default(),
                tangent: e.get("tangent").and_then(vec3).unwrap_or_default(),
                index: opt_i64(e, "index", 0) as u32,
            })
            .collect(),
        shapes: arr("shapes")
            .iter()
            .map(|e| MeshBlendShape {
                first_vertex: opt_i64(e, "firstVertex", 0) as u32,
                vertex_count: opt_i64(e, "vertexCount", 0) as u32,
                has_normals: opt_bool(e, "hasNormals", false),
                has_tangents: opt_bool(e, "hasTangents", false),
            })
            .collect(),
        channels: arr("channels")
            .iter()
            .map(|e| BlendShapeChannel {
                name: e
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                name_hash: opt_i64(e, "nameHash", 0) as u32,
                frame_index: opt_i64(e, "frameIndex", 0) as i32,
                frame_count: opt_i64(e, "frameCount", 0) as i32,
            })
            .collect(),
        full_weights: arr("fullWeights")
            .iter()
            .filter_map(Value::as_f32)
            .collect(),
    }
}

/// Widens a raw index buffer (spec §6.7.4).
pub fn decode_index_buffer(ib: &[u8], format: IndexFormat, endian: Endian) -> Vec<u32> {
    match format {
        IndexFormat::UInt16 => ib
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                u32::from(match endian {
                    Endian::Little => u16::from_le_bytes([c[0], c[1]]),
                    Endian::Big => u16::from_be_bytes([c[0], c[1]]),
                })
            })
            .collect(),
        IndexFormat::UInt32 => ib
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let a = [c[0], c[1], c[2], c[3]];
                match endian {
                    Endian::Little => u32::from_le_bytes(a),
                    Endian::Big => u32::from_be_bytes(a),
                }
            })
            .collect(),
    }
}

/// Parses `m_Channels`.
pub fn parse_channels(vd: &Value) -> Result<Vec<ChannelInfo>> {
    let chans = req(vd, C, "m_Channels")?
        .as_array()
        .ok_or_else(|| Error::missing(C, "m_Channels"))?;
    chans
        .iter()
        .map(|c| {
            Ok(ChannelInfo {
                stream: req_i64(c, C, "stream")? as u8,
                offset: req_i64(c, C, "offset")? as u8,
                format: req_i64(c, C, "format")? as u8,
                dimension: (req_i64(c, C, "dimension")? as u8) & 0x0F,
            })
        })
        .collect()
}

/// Decodes one channel to `vertex_count * dimension` floats (spec §6.7.1 addressing).
pub fn decode_channel(
    data: &[u8],
    channels: &[ChannelInfo],
    index: usize,
    vertex_count: usize,
    endian: Endian,
) -> Result<Option<(u8, Vec<f32>)>> {
    let Some(ch) = channels.get(index).copied().filter(|c| c.dimension > 0) else {
        return Ok(None);
    };
    let layout = stream_layout(channels, vertex_count)?;
    let (stream_off, stride) = *layout
        .get(ch.stream as usize)
        .ok_or_else(|| Error::malformed("channel stream out of range"))?;
    let csize = vertex_format_size(ch.format)
        .ok_or_else(|| Error::malformed(format!("unknown vertex format {}", ch.format)))?;
    let dim = ch.dimension as usize;
    if vertex_count == 0 {
        return Ok(Some((ch.dimension, Vec::new())));
    }
    let last_end = (stream_off as u128)
        + u128::from(ch.offset)
        + (stride as u128) * (vertex_count as u128 - 1)
        + (csize * dim) as u128;
    if last_end > data.len() as u128 {
        return Err(Error::malformed(format!(
            "vertex channel {index} needs {last_end} bytes, data has {}",
            data.len()
        )));
    }
    let mut out = Vec::with_capacity(vertex_count * dim);
    for v in 0..vertex_count {
        let base = stream_off + ch.offset as usize + stride * v;
        for d in 0..dim {
            let p = base + csize * d;
            out.push(read_component(ch.format, &data[p..p + csize], endian));
        }
    }
    Ok(Some((ch.dimension, out)))
}

/// `(offset, stride)` per stream: streams packed back to back, each 16-aligned (spec §6.7.1).
pub fn stream_layout(channels: &[ChannelInfo], vertex_count: usize) -> Result<Vec<(usize, usize)>> {
    let stream_count = channels
        .iter()
        .map(|c| c.stream as usize + 1)
        .max()
        .unwrap_or(0);
    let mut out = Vec::with_capacity(stream_count);
    let mut offset = 0usize;
    for s in 0..stream_count {
        let mut stride = 0usize;
        for c in channels
            .iter()
            .filter(|c| c.stream as usize == s && c.dimension > 0)
        {
            let size = vertex_format_size(c.format)
                .ok_or_else(|| Error::malformed(format!("unknown vertex format {}", c.format)))?;
            stride += size * c.dimension as usize;
        }
        out.push((offset, stride));
        offset = vertex_count
            .checked_mul(stride)
            .and_then(|n| n.checked_add(offset))
            .and_then(|n| n.checked_add(15))
            .map(|n| n & !15)
            .ok_or_else(|| Error::limit("vertex stream size overflow"))?;
    }
    Ok(out)
}

fn decode_vertex_data(vd: &Value, data: &[u8], endian: Endian, m: &mut Mesh) -> Result<()> {
    let vertex_count = req(vd, C, "m_VertexCount")?
        .as_u64()
        .ok_or_else(|| Error::missing(C, "m_VertexCount"))? as usize;
    if vertex_count == 0 {
        return Ok(());
    }
    let channels = parse_channels(vd)?;
    if channels.len() < 14 {
        // SPEC-GAP: §6.7.1 pre-2018 channel layouts (fewer than 14 channels) are not mapped.
        return Err(Error::malformed(format!(
            "{} vertex channels; only the 2018+ 14-channel layout is supported",
            channels.len()
        )));
    }
    if vertex_count > data.len() && channels.iter().any(|c| c.dimension > 0) {
        return Err(Error::malformed("vertex count larger than vertex data"));
    }
    m.vertex_count = vertex_count;
    let get = |i| decode_channel(data, &channels, i, vertex_count, endian);
    let pad = |dim: u8, d: &[f32], v: usize, n: usize| -> f32 {
        if n < dim as usize {
            d[v * dim as usize + n]
        } else {
            0.0
        }
    };
    if let Some((dim, d)) = get(channel::VERTEX)? {
        m.positions = (0..vertex_count)
            .map(|v| [pad(dim, &d, v, 0), pad(dim, &d, v, 1), pad(dim, &d, v, 2)])
            .collect();
    }
    if let Some((dim, d)) = get(channel::NORMAL)? {
        m.normals = (0..vertex_count)
            .map(|v| [pad(dim, &d, v, 0), pad(dim, &d, v, 1), pad(dim, &d, v, 2)])
            .collect();
    }
    if let Some((dim, d)) = get(channel::TANGENT)? {
        m.tangents = (0..vertex_count)
            .map(|v| {
                let w = if dim >= 4 {
                    d[v * dim as usize + 3]
                } else {
                    1.0
                };
                [
                    pad(dim, &d, v, 0),
                    pad(dim, &d, v, 1),
                    pad(dim, &d, v, 2),
                    w,
                ]
            })
            .collect();
    }
    if let Some((dim, d)) = get(channel::COLOR)? {
        m.colors = (0..vertex_count)
            .map(|v| {
                let a = if dim >= 4 {
                    d[v * dim as usize + 3]
                } else {
                    1.0
                };
                [
                    pad(dim, &d, v, 0),
                    pad(dim, &d, v, 1),
                    pad(dim, &d, v, 2),
                    a,
                ]
            })
            .collect();
    }
    for (uv, slot) in m.uvs.iter_mut().enumerate() {
        if let Some((dim, d)) = get(channel::TEXCOORD0 + uv)? {
            *slot = UvChannel {
                dimension: dim,
                data: d,
            };
        }
    }
    let weights = get(channel::BLEND_WEIGHT)?;
    let indices = get(channel::BLEND_INDICES)?;
    if let Some((idim, id)) = indices {
        m.bone_weights = (0..vertex_count)
            .map(|v| {
                let mut bw = BoneWeights4::default();
                for k in 0..(idim as usize).min(4) {
                    bw.indices[k] = id[v * idim as usize + k] as u32;
                }
                match &weights {
                    Some((wdim, wd)) => {
                        for k in 0..(*wdim as usize).min(4) {
                            bw.weights[k] = wd[v * *wdim as usize + k];
                        }
                        // Unity omits the last weight when fewer weights than indices are stored.
                        if (*wdim as usize) < (idim as usize).min(4) {
                            let sum: f32 = bw.weights[..*wdim as usize].iter().sum();
                            bw.weights[*wdim as usize] = (1.0 - sum).max(0.0);
                        }
                    }
                    None => bw.weights[0] = 1.0,
                }
                bw
            })
            .collect();
    }
    Ok(())
}

/// A `PackedFloatVector` / `PackedIntVector` (spec §6.7.3).
#[derive(Debug, Clone, Copy)]
pub struct PackedBits<'a> {
    /// `m_NumItems`.
    pub num_items: usize,
    /// `m_Range` (floats only).
    pub range: f32,
    /// `m_Start` (floats only).
    pub start: f32,
    /// `m_Data`.
    pub data: &'a [u8],
    /// `m_BitSize`.
    pub bit_size: u8,
}

impl<'a> PackedBits<'a> {
    /// Reads a packed vector value; absent vectors yield an empty one.
    pub fn from_value(v: Option<&'a Value>) -> Result<Self> {
        let Some(v) = v else {
            return Ok(Self {
                num_items: 0,
                range: 0.0,
                start: 0.0,
                data: &[],
                bit_size: 0,
            });
        };
        let bit_size = opt_i64(v, "m_BitSize", 0);
        if !(0..=32).contains(&bit_size) {
            return Err(Error::malformed(format!(
                "packed vector bit size {bit_size}"
            )));
        }
        Ok(Self {
            num_items: opt_i64(v, "m_NumItems", 0) as usize,
            range: v.get("m_Range").and_then(Value::as_f32).unwrap_or(0.0),
            start: v.get("m_Start").and_then(Value::as_f32).unwrap_or(0.0),
            data: v.get("m_Data").and_then(Value::as_bytes).unwrap_or(&[]),
            bit_size: bit_size as u8,
        })
    }

    /// Unpacks `count` integers starting at item `start` (LSB-first bit order).
    pub fn unpack_ints(&self, start: usize, count: usize) -> Result<Vec<u32>> {
        let bits = self.bit_size as usize;
        if bits == 0 {
            check_zero_bit_count(count)?;
            return Ok(vec![0; count]);
        }
        let total_bits = start
            .checked_add(count)
            .and_then(|n| n.checked_mul(bits))
            .ok_or_else(|| Error::limit("packed vector overflow"))?;
        if total_bits.div_ceil(8) > self.data.len() {
            return Err(Error::malformed("packed vector data too short"));
        }
        let mut out = Vec::with_capacity(count);
        let mut bit_pos = bits * start;
        let mut idx = bit_pos / 8;
        bit_pos %= 8;
        let mask: u64 = (1u64 << bits) - 1;
        for _ in 0..count {
            let mut value: u64 = 0;
            let mut got = 0usize;
            while got < bits {
                let byte = u64::from(
                    *self
                        .data
                        .get(idx)
                        .ok_or_else(|| Error::malformed("packed data"))?,
                );
                value |= (byte >> bit_pos) << got;
                let n = (bits - got).min(8 - bit_pos);
                bit_pos += n;
                got += n;
                if bit_pos == 8 {
                    idx += 1;
                    bit_pos = 0;
                }
            }
            out.push((value & mask) as u32);
        }
        Ok(out)
    }

    /// Unpacks `count` floats starting at item `start`.
    pub fn unpack_floats(&self, start: usize, count: usize) -> Result<Vec<f32>> {
        if self.bit_size == 0 {
            check_zero_bit_count(count)?;
            return Ok(vec![self.start; count]);
        }
        let max = ((1u64 << self.bit_size) - 1) as f32;
        let scale = self.range / max;
        Ok(self
            .unpack_ints(start, count)?
            .into_iter()
            .map(|i| i as f32 * scale + self.start)
            .collect())
    }
}

/// Item cap for packed vectors with `m_BitSize == 0`: such a vector carries no data bytes, so
/// its item count cannot be validated against the input and must be bounded on its own.
const MAX_ZERO_BIT_ITEMS: usize = 1 << 24;

fn check_zero_bit_count(count: usize) -> Result<()> {
    if count > MAX_ZERO_BIT_ITEMS {
        return Err(Error::limit(format!(
            "{count} zero-bit packed vector items"
        )));
    }
    Ok(())
}

fn reconstruct_z(x: f32, y: f32) -> [f32; 3] {
    let zsqr = 1.0 - x * x - y * y;
    if zsqr >= 0.0 {
        [x, y, zsqr.sqrt()]
    } else {
        let len = (x * x + y * y).sqrt();
        if len > 0.0 {
            [x / len, y / len, 0.0]
        } else {
            [0.0, 0.0, 0.0]
        }
    }
}

/// CompressedMesh decode (spec §6.7.3).
fn decompress_compressed_mesh(cm: &Value, index_format: IndexFormat, m: &mut Mesh) -> Result<()> {
    let verts = PackedBits::from_value(cm.get("m_Vertices"))?;
    let vertex_count = verts.num_items / 3;
    if vertex_count > 0 {
        let f = verts.unpack_floats(0, vertex_count * 3)?;
        m.positions = f.as_chunks::<3>().0.to_vec();
        m.vertex_count = vertex_count;
    }
    let vc = m.vertex_count;

    let uv = PackedBits::from_value(cm.get("m_UV"))?;
    if uv.num_items > 0 {
        let uv_info = opt_i64(cm, "m_UVInfo", 0) as u32;
        if uv_info != 0 {
            let mut src = 0usize;
            for (k, slot) in m.uvs.iter_mut().enumerate() {
                let bits = (uv_info >> (k * 4)) & 0xF;
                if bits & 4 != 0 {
                    let dim = 1 + (bits & 3) as usize;
                    let n = dim * vc;
                    *slot = UvChannel {
                        dimension: dim as u8,
                        data: uv.unpack_floats(src, n)?,
                    };
                    src += n;
                }
            }
        } else {
            m.uvs[0] = UvChannel {
                dimension: 2,
                data: uv.unpack_floats(0, 2 * vc)?,
            };
            if uv.num_items >= 4 * vc {
                m.uvs[1] = UvChannel {
                    dimension: 2,
                    data: uv.unpack_floats(2 * vc, 2 * vc)?,
                };
            }
        }
    }

    let normals = PackedBits::from_value(cm.get("m_Normals"))?;
    if normals.num_items > 0 {
        let n = normals.num_items / 2;
        let f = normals.unpack_floats(0, n * 2)?;
        let signs = PackedBits::from_value(cm.get("m_NormalSigns"))?;
        let s = signs.unpack_ints(0, signs.num_items.min(n))?;
        m.normals = (0..n)
            .map(|i| {
                let mut v = reconstruct_z(f[2 * i], f[2 * i + 1]);
                if s.get(i) == Some(&0) {
                    v[2] = -v[2];
                }
                v
            })
            .collect();
    }

    let tangents = PackedBits::from_value(cm.get("m_Tangents"))?;
    if tangents.num_items > 0 {
        let n = tangents.num_items / 2;
        let f = tangents.unpack_floats(0, n * 2)?;
        let signs = PackedBits::from_value(cm.get("m_TangentSigns"))?;
        let s = signs.unpack_ints(0, signs.num_items.min(n * 2))?;
        m.tangents = (0..n)
            .map(|i| {
                let mut v = reconstruct_z(f[2 * i], f[2 * i + 1]);
                if s.get(2 * i) == Some(&0) {
                    v[2] = -v[2];
                }
                let w = if s.get(2 * i + 1).is_some_and(|&x| x > 0) {
                    1.0
                } else {
                    -1.0
                };
                [v[0], v[1], v[2], w]
            })
            .collect();
    }

    let colors = PackedBits::from_value(cm.get("m_FloatColors"))?;
    if colors.num_items > 0 {
        let n = colors.num_items / 4;
        let f = colors.unpack_floats(0, n * 4)?;
        m.colors = f
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect();
    }

    let weights = PackedBits::from_value(cm.get("m_Weights"))?;
    if weights.num_items > 0 && vc > 0 {
        let w = weights.unpack_ints(0, weights.num_items)?;
        let bi = PackedBits::from_value(cm.get("m_BoneIndices"))?;
        let b = bi.unpack_ints(0, bi.num_items)?;
        let mut skin = vec![BoneWeights4::default(); vc];
        let (mut vpos, mut bpos, mut j, mut sum) = (0usize, 0usize, 0usize, 0u32);
        let next_bone = |bpos: &mut usize| -> Result<u32> {
            let v = *b
                .get(*bpos)
                .ok_or_else(|| Error::malformed("compressed bone indices too short"))?;
            *bpos += 1;
            Ok(v)
        };
        for &wi in &w {
            if vpos >= vc {
                break;
            }
            skin[vpos].weights[j] = wi as f32 / 31.0;
            skin[vpos].indices[j] = next_bone(&mut bpos)?;
            j += 1;
            sum = sum.saturating_add(wi);
            if sum >= 31 {
                vpos += 1;
                j = 0;
                sum = 0;
            } else if j == 3 {
                skin[vpos].weights[3] = (31 - sum) as f32 / 31.0;
                skin[vpos].indices[3] = next_bone(&mut bpos)?;
                vpos += 1;
                j = 0;
                sum = 0;
            }
        }
        m.bone_weights = skin;
    }

    let tris = PackedBits::from_value(cm.get("m_Triangles"))?;
    if tris.num_items > 0 {
        let total: u64 = m.submeshes.iter().map(|s| u64::from(s.index_count)).sum();
        if index_format == IndexFormat::UInt32 && (tris.num_items / 2) as u64 == total {
            // AS-fork special case (AssetStudioMod #147): raw u32 values in m_Data.
            m.indices = tris
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
        } else {
            m.indices = tris.unpack_ints(0, tris.num_items)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::test_values::{obj, v3};

    fn chan(stream: i64, offset: i64, format: i64, dim: i64) -> Value {
        obj(
            "ChannelInfo",
            vec![
                ("stream", Value::UInt(stream as u64)),
                ("offset", Value::UInt(offset as u64)),
                ("format", Value::UInt(format as u64)),
                ("dimension", Value::UInt(dim as u64)),
            ],
        )
    }

    fn submesh(first_byte: i64, count: i64, topo: i64) -> Value {
        obj(
            "SubMesh",
            vec![
                ("firstByte", Value::UInt(first_byte as u64)),
                ("indexCount", Value::UInt(count as u64)),
                ("topology", Value::Int(topo)),
                ("baseVertex", Value::UInt(0)),
                ("firstVertex", Value::UInt(0)),
                ("vertexCount", Value::UInt(3)),
                (
                    "localAABB",
                    obj(
                        "AABB",
                        vec![
                            ("m_Center", v3(0.0, 0.0, 0.0)),
                            ("m_Extent", v3(1.0, 1.0, 1.0)),
                        ],
                    ),
                ),
            ],
        )
    }

    /// Builds a 3-vertex mesh: stream 0 = position(f32x3) + normal(f16x3 padded to 4) ,
    /// stream 1 = color(UNorm8x4) + uv0(f32x2) + weights(f32x2) + indices(UInt8x2 -> pad 4).
    fn mesh_value() -> Value {
        let mut chans = vec![chan(0, 0, 0, 0); 14];
        chans[0] = chan(0, 0, 0, 3);
        chans[1] = chan(0, 12, 1, 3);
        chans[3] = chan(1, 0, 2, 4);
        chans[4] = chan(1, 4, 0, 2);
        chans[12] = chan(1, 12, 0, 2);
        chans[13] = chan(1, 20, 6, 2);
        // stride0 = 12 + 6 = 18; stride1 = 4 + 8 + 8 + 2 = 22.
        let mut data = Vec::new();
        let h1 = 0x3C00u16.to_le_bytes(); // 1.0
        for v in 0..3 {
            for c in 0..3 {
                data.extend_from_slice(&((v * 10 + c) as f32).to_le_bytes());
            }
            data.extend_from_slice(&[0, 0]);
            data.extend_from_slice(&[0, 0]);
            data.extend_from_slice(&h1);
        }
        assert_eq!(data.len(), 54);
        data.resize(64, 0); // align16
        for v in 0..3u8 {
            data.extend_from_slice(&[255, 0, 51, 255]);
            data.extend_from_slice(&(f32::from(v) * 0.5).to_le_bytes());
            data.extend_from_slice(&0.25f32.to_le_bytes());
            data.extend_from_slice(&0.75f32.to_le_bytes());
            data.extend_from_slice(&0.25f32.to_le_bytes());
            data.extend_from_slice(&[v, 7]);
        }
        let mut ib = Vec::new();
        for i in [0u16, 1, 2, 2, 1, 0] {
            ib.extend_from_slice(&i.to_le_bytes());
        }
        obj(
            "Mesh",
            vec![
                ("m_Name", Value::String("Tri".into())),
                (
                    "m_SubMeshes",
                    Value::Array(vec![submesh(0, 3, 0), submesh(6, 3, 0)]),
                ),
                ("m_MeshCompression", Value::UInt(0)),
                ("m_IndexFormat", Value::Int(0)),
                ("m_IndexBuffer", Value::Bytes(ib)),
                (
                    "m_VertexData",
                    obj(
                        "VertexData",
                        vec![
                            ("m_VertexCount", Value::UInt(3)),
                            ("m_Channels", Value::Array(chans)),
                            ("m_DataSize", Value::Bytes(data)),
                        ],
                    ),
                ),
            ],
        )
    }

    #[test]
    fn decodes_streams_and_channels() {
        let m = Mesh::from_value(&mesh_value(), Endian::Little, None).unwrap();
        assert_eq!(m.vertex_count, 3);
        assert_eq!(m.positions[2], [20.0, 21.0, 22.0]);
        assert_eq!(m.normals[1], [0.0, 0.0, 1.0]);
        assert_eq!(m.colors[0], [1.0, 0.0, 0.2, 1.0]);
        assert_eq!(m.uvs[0].dimension, 2);
        assert_eq!(&m.uvs[0].data[4..6], &[1.0, 0.25]);
        assert_eq!(m.bone_weights[2].indices, [2, 7, 0, 0]);
        assert_eq!(m.bone_weights[2].weights, [0.75, 0.25, 0.0, 0.0]);
        assert_eq!(m.indices, vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(m.submesh_indices(1).unwrap(), &[2, 1, 0]);
        assert_eq!(m.submesh_triangles(0, false).unwrap(), vec![[0, 1, 2]]);
        assert!(m.submesh_indices(5).is_err());
    }

    #[test]
    fn truncated_vertex_data_errors() {
        let mut v = mesh_value();
        if let Value::Object(o) = &mut v {
            for (n, f) in &mut o.fields {
                if n == "m_VertexData" {
                    if let Value::Object(vd) = f {
                        vd.fields[2].1 = Value::Bytes(vec![0; 70]);
                    }
                }
            }
        }
        assert!(Mesh::from_value(&v, Endian::Little, None).is_err());
    }

    #[test]
    fn streamed_vertex_data_used_when_inline_empty() {
        let full = mesh_value();
        let data = full
            .path("m_VertexData.m_DataSize")
            .unwrap()
            .as_bytes()
            .unwrap()
            .to_vec();
        let mut v = full.clone();
        if let Value::Object(o) = &mut v {
            for (n, f) in &mut o.fields {
                if n == "m_VertexData" {
                    if let Value::Object(vd) = f {
                        vd.fields[2].1 = Value::Bytes(vec![]);
                    }
                }
            }
        }
        let m = Mesh::from_value(&v, Endian::Little, Some(&data)).unwrap();
        assert_eq!(m.positions[1], [10.0, 11.0, 12.0]);
    }

    #[test]
    fn stream_layout_align16() {
        let chans = [
            ChannelInfo {
                stream: 0,
                offset: 0,
                format: 0,
                dimension: 3,
            },
            ChannelInfo {
                stream: 1,
                offset: 0,
                format: 2,
                dimension: 4,
            },
        ];
        assert_eq!(stream_layout(&chans, 3).unwrap(), vec![(0, 12), (48, 4)]);
        assert_eq!(stream_layout(&chans, 5).unwrap(), vec![(0, 12), (64, 4)]);
    }

    #[test]
    fn normalisation_rules_6_7_2() {
        assert_eq!(read_component(3, &[0x80], Endian::Little), -1.0);
        assert_eq!(
            read_component(5, &0x8000u16.to_le_bytes(), Endian::Little),
            -1.0
        );
        assert_eq!(
            read_component(4, &0xFFFFu16.to_le_bytes(), Endian::Little),
            1.0
        );
        assert_eq!(read_component(2, &[255], Endian::Little), 1.0);
        assert_eq!(f16_to_f32(0xC000), -2.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
    }

    #[test]
    fn packed_bits_lsb_first() {
        // Items of 3 bits: 5, 2, 7, 1 -> bits 101 010 111 001 LSB-first.
        let vals = [5u32, 2, 7, 1];
        let mut bits: u32 = 0;
        for (i, v) in vals.iter().enumerate() {
            bits |= v << (3 * i);
        }
        let data = bits.to_le_bytes()[..2].to_vec();
        let p = PackedBits {
            num_items: 4,
            range: 7.0,
            start: 1.0,
            data: &data,
            bit_size: 3,
        };
        assert_eq!(p.unpack_ints(0, 4).unwrap(), vals);
        assert_eq!(p.unpack_ints(2, 2).unwrap(), [7, 1]);
        assert_eq!(p.unpack_floats(0, 2).unwrap(), [6.0, 3.0]);
        assert!(p.unpack_ints(0, 6).is_err());
    }

    #[test]
    fn zero_bit_packed_vector_count_is_capped() {
        // bitSize 0 needs no data bytes, so a huge item count must not drive the allocation.
        let p = PackedBits {
            num_items: usize::MAX,
            range: 0.0,
            start: 2.5,
            data: &[],
            bit_size: 0,
        };
        assert!(matches!(
            p.unpack_ints(0, 1 << 40),
            Err(Error::LimitExceeded(_))
        ));
        assert!(matches!(
            p.unpack_floats(0, 1 << 40),
            Err(Error::LimitExceeded(_))
        ));
        assert_eq!(p.unpack_floats(0, 3).unwrap(), [2.5, 2.5, 2.5]);
    }

    fn pack(vals: &[u32], bits: u8) -> Vec<u8> {
        let mut out = vec![0u8; (vals.len() * bits as usize).div_ceil(8)];
        for (i, &v) in vals.iter().enumerate() {
            for b in 0..bits as usize {
                if v >> b & 1 == 1 {
                    let p = i * bits as usize + b;
                    out[p / 8] |= 1 << (p % 8);
                }
            }
        }
        out
    }

    fn packed(n: usize, range: f32, start: f32, data: Vec<u8>, bits: u8) -> Value {
        obj(
            "PackedBitVector",
            vec![
                ("m_NumItems", Value::UInt(n as u64)),
                ("m_Range", Value::Float(range)),
                ("m_Start", Value::Float(start)),
                ("m_Data", Value::Bytes(data)),
                ("m_BitSize", Value::UInt(u64::from(bits))),
            ],
        )
    }

    #[test]
    fn tangent_w_uses_channel_dimension() {
        // Tangent channel with dimension 5 (UInt8) in its own stream: w is component 3 of each
        // vertex, addressed with the channel's dimension rather than a fixed 4.
        let mut v = mesh_value();
        let Value::Object(o) = &mut v else {
            unreachable!()
        };
        let vd = o
            .fields
            .iter_mut()
            .find(|(n, _)| n == "m_VertexData")
            .unwrap();
        let Value::Object(vd) = &mut vd.1 else {
            unreachable!()
        };
        let Value::Array(chans) = &mut vd.fields[1].1 else {
            unreachable!()
        };
        chans[2] = chan(2, 0, 6, 5);
        let Value::Bytes(data) = &mut vd.fields[2].1 else {
            unreachable!()
        };
        // stream 1 ends at 64 + 3 * 22 = 130 -> stream 2 starts at 144.
        data.resize(144, 0);
        for vtx in 0..3u8 {
            data.extend((0..5u8).map(|c| vtx * 10 + c));
        }
        let m = Mesh::from_value(&v, Endian::Little, None).unwrap();
        assert_eq!(m.tangents[0], [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(m.tangents[1], [10.0, 11.0, 12.0, 13.0]);
        assert_eq!(m.tangents[2], [20.0, 21.0, 22.0, 23.0]);
    }

    #[test]
    fn compressed_skin_weight_sum_does_not_overflow() {
        // 32-bit packed weights: 30 then u32::MAX must not overflow the running sum.
        let cm = obj(
            "CompressedMesh",
            vec![
                (
                    "m_Vertices",
                    packed(6, 255.0, 0.0, pack(&[0, 1, 2, 10, 20, 30], 8), 8),
                ),
                (
                    "m_Weights",
                    packed(2, 0.0, 0.0, pack(&[30, u32::MAX], 32), 32),
                ),
                ("m_BoneIndices", packed(2, 0.0, 0.0, pack(&[1, 2], 4), 4)),
            ],
        );
        let v = obj(
            "Mesh",
            vec![
                ("m_MeshCompression", Value::UInt(1)),
                ("m_CompressedMesh", cm),
            ],
        );
        let m = Mesh::from_value(&v, Endian::Little, None).unwrap();
        assert_eq!(m.bone_weights.len(), 2);
        assert_eq!(m.bone_weights[0].indices[..2], [1, 2]);
    }

    #[test]
    fn compressed_mesh_fallback() {
        // 2 vertices, positions quantised with 8 bits over [0, 255].
        let pos = [0u32, 1, 2, 10, 20, 30];
        let normals = [255u32, 0, 0, 0]; // (1,0) and (0,0) with range [0,1]... see below
        let cm = obj(
            "CompressedMesh",
            vec![
                ("m_Vertices", packed(6, 255.0, 0.0, pack(&pos, 8), 8)),
                ("m_UV", packed(4, 255.0, 0.0, pack(&[1, 2, 3, 4], 8), 8)),
                ("m_Normals", packed(4, 1.0, 0.0, pack(&normals, 8), 8)),
                ("m_NormalSigns", packed(2, 0.0, 0.0, pack(&[1, 0], 1), 1)),
                ("m_Weights", packed(3, 0.0, 0.0, pack(&[31, 10, 21], 5), 5)),
                ("m_BoneIndices", packed(3, 0.0, 0.0, pack(&[4, 1, 2], 4), 4)),
                ("m_Triangles", packed(3, 0.0, 0.0, pack(&[0, 1, 1], 2), 2)),
                ("m_UVInfo", Value::UInt(0)),
            ],
        );
        let v = obj(
            "Mesh",
            vec![
                ("m_SubMeshes", Value::Array(vec![submesh(0, 3, 0)])),
                ("m_MeshCompression", Value::UInt(1)),
                ("m_IndexBuffer", Value::Bytes(vec![])),
                ("m_CompressedMesh", cm),
            ],
        );
        let m = Mesh::from_value(&v, Endian::Little, None).unwrap();
        assert_eq!(m.positions, vec![[0.0, 1.0, 2.0], [10.0, 20.0, 30.0]]);
        assert_eq!(m.uvs[0].data, vec![1.0, 2.0, 3.0, 4.0]);
        assert_eq!(m.normals[0], [1.0, 0.0, 0.0]);
        assert_eq!(m.normals[1], [0.0, 0.0, -1.0]);
        assert_eq!(m.bone_weights[0].weights, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(m.bone_weights[0].indices[0], 4);
        assert_eq!(m.bone_weights[1].indices[..2], [1, 2]);
        assert!((m.bone_weights[1].weights[0] - 10.0 / 31.0).abs() < 1e-6);
        assert_eq!(m.indices, vec![0, 1, 1]);
    }
}
