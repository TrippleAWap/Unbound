//! Patches compiled DXBC so wgpu's D3D12 backend can run it unchanged otherwise:
//!
//! - **Input semantics**: wgpu names every vertex attribute `LOC<shader_location>`. The vertex
//!   shader's ISGN elements are renamed to `LOC` with semantic index = their input register
//!   (system values such as `SV_VertexID` keep their names), so attribute `shader_location` =
//!   register.
//! - **Registers**: wgpu binds every sampler through one global sampler heap table
//!   (`s0`–`s2047`, comparison samplers from `s2048`), and gives constant buffers and
//!   textures registers in bind-group entry order, shared by all stages. Each `s#`, `t#`,
//!   `cb#` and `u#` operand and declaration is renumbered by the caller's map (heap slot for
//!   samplers; for the others, a register no other stage of the pipeline uses).
//! - The container checksum is recomputed (D3D rejects a DXBC whose checksum doesn't match).
//!
//! Token layouts: Microsoft's d3d11TokenizedProgramFormat.hpp.

use std::collections::HashMap;

/// DXBC's checksum: MD5 over everything after the 20-byte header (magic + checksum), with its
/// own final-block padding (bit length first, `(bits >> 2) | 1` last).
pub fn checksum(dxbc: &[u8]) -> [u8; 16] {
    let data = &dxbc[20..];
    let bits = (data.len() as u32).wrapping_mul(8);
    let mut s = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let full = data.len() - data.len() % 64;
    for block in data[..full].as_chunks::<64>().0 {
        md5_block(&mut s, block);
    }
    let rest = &data[full..];
    let mut block = [0u8; 64];
    if rest.len() >= 56 {
        block[..rest.len()].copy_from_slice(rest);
        block[rest.len()] = 0x80;
        md5_block(&mut s, &block);
        block = [0; 64];
        block[..4].copy_from_slice(&bits.to_le_bytes());
        block[60..].copy_from_slice(&((bits >> 2) | 1).to_le_bytes());
    } else {
        block[..4].copy_from_slice(&bits.to_le_bytes());
        block[4..4 + rest.len()].copy_from_slice(rest);
        block[4 + rest.len()] = 0x80;
        block[60..].copy_from_slice(&((bits >> 2) | 1).to_le_bytes());
    }
    md5_block(&mut s, &block);
    let mut out = [0u8; 16];
    for (i, w) in s.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn md5_block(s: &mut [u32; 4], block: &[u8]) {
    const R: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k = |i: usize| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32;
    let m: Vec<u32> = block
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let [mut a, mut b, mut c, mut d] = *s;
    for (i, &r) in R.iter().enumerate() {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let t = d;
        d = c;
        c = b;
        b = b.wrapping_add(
            a.wrapping_add(f)
                .wrapping_add(k(i))
                .wrapping_add(m[g])
                .rotate_left(r),
        );
        a = t;
    }
    s[0] = s[0].wrapping_add(a);
    s[1] = s[1].wrapping_add(b);
    s[2] = s[2].wrapping_add(c);
    s[3] = s[3].wrapping_add(d);
}

/// Splits a container into `(fourcc, data)` chunks (owned, for rebuilding).
/// A container chunk: fourcc and data.
type Chunk = ([u8; 4], Vec<u8>);

/// A renamed vertex input: original semantic, semantic index, register.
pub type RenamedInput = (String, u32, u32);

fn chunks(dxbc: &[u8]) -> Result<Vec<Chunk>, String> {
    let d = crate::dxbc::Dxbc::parse(dxbc)?;
    Ok(d.chunks.into_iter().map(|(t, c)| (t, c.to_vec())).collect())
}

/// Builds a container (header, chunk table, chunks) and fills in its checksum.
fn assemble(header_version: u32, chunks: &[Chunk]) -> Vec<u8> {
    let table = 32 + 4 * chunks.len();
    let total = table + chunks.iter().map(|(_, c)| 8 + c.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&header_version.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    let mut off = table;
    for (_, c) in chunks {
        out.extend_from_slice(&(off as u32).to_le_bytes());
        off += 8 + c.len();
    }
    for (t, c) in chunks {
        out.extend_from_slice(t);
        out.extend_from_slice(&(c.len() as u32).to_le_bytes());
        out.extend_from_slice(c);
    }
    let sum = checksum(&out);
    out[4..20].copy_from_slice(&sum);
    out
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("DXBC patch: read past end at {o:#x}"))
}

/// Renames non-system-value ISGN elements to `LOC` with semantic index = register. Returns
/// the new chunk and `(original semantic, index, register)` per renamed element.
fn rename_inputs(isgn: &[u8]) -> Result<(Vec<u8>, Vec<RenamedInput>), String> {
    let count = u32_at(isgn, 0)? as usize;
    let elems = crate::dxbc::parse_signature(isgn)?;
    if elems.len() != count {
        return Err("ISGN element count mismatch".into());
    }
    // Header (8) + elements (24 each), then the strings: one shared "LOC" plus kept names.
    let strings_start = 8 + 24 * count;
    let mut strings: Vec<u8> = Vec::new();
    let mut offsets: HashMap<String, u32> = HashMap::new();
    let mut intern = |s: &str, strings: &mut Vec<u8>| -> u32 {
        *offsets.entry(s.to_string()).or_insert_with(|| {
            let o = (strings_start + strings.len()) as u32;
            strings.extend_from_slice(s.as_bytes());
            strings.push(0);
            o
        })
    };
    let mut out = isgn[..8].to_vec();
    let mut renamed = Vec::new();
    for (i, e) in elems.iter().enumerate() {
        let raw = &isgn[8 + 24 * i..8 + 24 * (i + 1)];
        let system_value = e.system_value;
        let (name, index) = if system_value == 0 {
            renamed.push((e.semantic.clone(), e.semantic_index, e.register));
            ("LOC", e.register)
        } else {
            (e.semantic.as_str(), e.semantic_index)
        };
        let off = intern(name, &mut strings);
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&raw[8..24]);
    }
    out.extend_from_slice(&strings);
    while !out.len().is_multiple_of(4) {
        out.push(0xab);
    }
    Ok((out, renamed))
}

const OPERAND_SAMPLER: u32 = 6;
const OPERAND_RESOURCE: u32 = 7;
const OPERAND_CONSTANT_BUFFER: u32 = 8;
const OPERAND_UAV: u32 = 30;
const OPERAND_IMMEDIATE32: u32 = 4;
const OPERAND_IMMEDIATE64: u32 = 5;
const OPCODE_CUSTOMDATA: u32 = 53;
const OPCODE_DCL_RESOURCE: u32 = 88;
const OPCODE_DCL_CONSTANT_BUFFER: u32 = 89;
const OPCODE_DCL_SAMPLER: u32 = 90;
/// `dcl_uav_typed`/`raw`/`structured`, `dcl_resource_raw`/`structured`: first operand is the
/// register.
const OPCODE_DCL_REGISTER_SM5: std::ops::RangeInclusive<u32> = 156..=162;
const OPCODE_INTERFACE_CALL: u32 = 120;

/// A register kind [`patch`] renumbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Register {
    /// `cb#`.
    ConstantBuffer,
    /// `t#`.
    Texture,
    /// `s#`.
    Sampler,
    /// `u#`.
    Uav,
}

fn register_kind(operand_type: u32) -> Option<Register> {
    Some(match operand_type {
        OPERAND_SAMPLER => Register::Sampler,
        OPERAND_RESOURCE => Register::Texture,
        OPERAND_CONSTANT_BUFFER => Register::ConstantBuffer,
        OPERAND_UAV => Register::Uav,
        _ => return None,
    })
}

/// Renumbers a register.
pub type Remap<'a> = &'a dyn Fn(Register, u32) -> Result<u32, String>;

/// Declarations whose tokens after the opcode are not (only) operands.
fn is_declaration(op: u32) -> bool {
    matches!(op, 88..=106 | 143..=162 | 206)
}

/// Walks one operand at `pos`, renumbering it when it is a sampler; returns the position
/// after it.
fn operand(code: &mut [u32], mut pos: usize, remap: Remap<'_>) -> Result<usize, String> {
    let tok = *code.get(pos).ok_or("SHEX: operand past end")?;
    let start = pos;
    pos += 1;
    let mut ext = tok >> 31 != 0;
    while ext {
        ext = code.get(pos).ok_or("SHEX: extended operand past end")? >> 31 != 0;
        pos += 1;
    }
    let ty = (tok >> 12) & 0xff;
    let num_components = tok & 3;
    match ty {
        OPERAND_IMMEDIATE32 => return Ok(pos + if num_components == 2 { 4 } else { 1 }),
        OPERAND_IMMEDIATE64 => return Ok(pos + if num_components == 2 { 8 } else { 2 }),
        _ => {}
    }
    let dims = (tok >> 20) & 3;
    for d in 0..dims {
        let repr = (tok >> (22 + 3 * d)) & 7;
        match repr {
            0 => {
                if let (Some(kind), 0) = (register_kind(ty), d) {
                    let slot = code.get_mut(pos).ok_or("SHEX: index past end")?;
                    *slot = remap(kind, *slot)?;
                }
                pos += 1;
            }
            1 => pos += 2,
            2 => {
                if d == 0 && register_kind(ty).is_some() {
                    return Err("dynamically indexed register".into());
                }
                pos = operand(code, pos, remap)?;
            }
            3 => {
                if d == 0 && register_kind(ty).is_some() {
                    return Err("dynamically indexed register".into());
                }
                pos = operand(code, pos + 1, remap)?;
            }
            4 => pos = operand(code, pos + 2, remap)?,
            _ => return Err(format!("SHEX: bad index representation {repr} at {start}")),
        }
    }
    Ok(pos)
}

/// Renumbers sampler registers in a SHDR/SHEX chunk.
fn remap_registers(shex: &[u8], remap: Remap<'_>) -> Result<Vec<u8>, String> {
    let mut code: Vec<u32> = shex
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    // Version token, length token, then instructions.
    let mut pos = 2;
    while pos < code.len() {
        let tok = code[pos];
        let op = tok & 0x7ff;
        let len = if op == OPCODE_CUSTOMDATA {
            *code.get(pos + 1).ok_or("SHEX: customdata past end")? as usize
        } else {
            ((tok >> 24) & 0x7f) as usize
        };
        if len == 0 {
            return Err(format!("SHEX: zero-length instruction {op} at {pos}"));
        }
        let end = pos + len;
        if end > code.len() {
            return Err(format!("SHEX: instruction {op} runs past the end"));
        }
        if op == OPCODE_INTERFACE_CALL {
            return Err("interface calls are not supported".into());
        }
        let register_decl = matches!(
            op,
            OPCODE_DCL_RESOURCE | OPCODE_DCL_CONSTANT_BUFFER | OPCODE_DCL_SAMPLER
        ) || OPCODE_DCL_REGISTER_SM5.contains(&op);
        let operands = op != OPCODE_CUSTOMDATA && (register_decl || !is_declaration(op));
        if operands {
            let mut p = pos + 1;
            let mut ext = tok >> 31 != 0;
            while ext {
                ext = code[p] >> 31 != 0;
                p += 1;
            }
            if register_decl {
                operand(&mut code, p, remap)?;
            } else {
                while p < end {
                    p = operand(&mut code, p, remap)?;
                }
                if p != end {
                    return Err(format!("SHEX: operands of {op} overrun it"));
                }
            }
        }
        pos = end;
    }
    Ok(code.iter().flat_map(|w| w.to_le_bytes()).collect())
}

/// What [`patch`] changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Patched {
    /// The patched container.
    pub dxbc: Vec<u8>,
    /// Vertex inputs renamed to `LOC<register>`: `(semantic, semantic index, register)`.
    pub inputs: Vec<RenamedInput>,
}

/// Patches a DXBC program for wgpu's D3D12 backend: vertex inputs renamed (`rename_inputs`)
/// and registers renumbered by `remap`.
pub fn patch(dxbc: &[u8], rename_vertex_inputs: bool, remap: Remap<'_>) -> Result<Patched, String> {
    let version = u32_at(dxbc, 20)?;
    let mut chunks = chunks(dxbc)?;
    let mut inputs = Vec::new();
    for (tag, data) in &mut chunks {
        match &*tag {
            b"ISGN" if rename_vertex_inputs => {
                let (c, r) = rename_inputs(data)?;
                *data = c;
                inputs = r;
            }
            b"SHEX" | b"SHDR" => *data = remap_registers(data, remap)?,
            _ => {}
        }
    }
    Ok(Patched {
        dxbc: assemble(version, &chunks),
        inputs,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::d3d;

    const SRC: &str = "
Texture2D _MainTex; SamplerState sampler_MainTex;
Texture2D _Other; SamplerState sampler_Other;
cbuffer UnityPerDraw { float4x4 unity_ObjectToWorld; };
struct appdata { float4 vertex : POSITION; float2 uv : TEXCOORD0; uint id : SV_VertexID; };
struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
v2f vert(appdata v) { v2f o; o.pos = mul(unity_ObjectToWorld, v.vertex) + v.id; o.uv = v.uv; return o; }
float4 frag(v2f i) : SV_Target {
    return _MainTex.Sample(sampler_MainTex, i.uv) + _Other.Sample(sampler_Other, i.uv * 2);
}";

    fn compile(entry: &str, target: &str) -> Vec<u8> {
        let inc = d3d::IncludePaths::default();
        d3d::compile(SRC, "t.hlsl", &[], &inc, entry, target, 0)
            .unwrap()
            .dxbc
    }

    #[test]
    fn checksum_matches_d3dcompiler() {
        for (e, t) in [("vert", "vs_5_0"), ("frag", "ps_5_0")] {
            let dxbc = compile(e, t);
            assert_eq!(checksum(&dxbc), dxbc[4..20], "{t}");
        }
    }

    #[test]
    fn renames_inputs_and_samplers() {
        let vs = compile("vert", "vs_5_0");
        let p = patch(&vs, true, &|_, r| Ok(r)).unwrap();
        assert_eq!(
            p.inputs,
            [
                ("POSITION".to_string(), 0, 0),
                ("TEXCOORD".to_string(), 0, 1)
            ]
        );
        let d = crate::dxbc::Dxbc::parse(&p.dxbc).unwrap();
        let names: Vec<_> = d
            .inputs()
            .unwrap()
            .into_iter()
            .map(|e| (e.semantic, e.semantic_index))
            .collect();
        assert_eq!(
            names,
            [
                ("LOC".to_string(), 0),
                ("LOC".to_string(), 1),
                ("SV_VertexID".to_string(), 0)
            ]
        );
        assert_eq!(checksum(&p.dxbc), p.dxbc[4..20]);

        let ps = compile("frag", "ps_5_0");
        let seen = std::cell::RefCell::new(Vec::new());
        let p = patch(&ps, false, &|k, r| {
            seen.borrow_mut().push((k, r));
            Ok(r + 7)
        })
        .unwrap();
        // dcl_resource t0, t1 and dcl_sampler s0, s1, then one sample of each pair.
        let mut seen = seen.into_inner();
        seen.sort_by_key(|&(k, r)| (k as u8, r));
        use Register::*;
        assert_eq!(
            seen,
            [
                (Texture, 0),
                (Texture, 0),
                (Texture, 1),
                (Texture, 1),
                (Sampler, 0),
                (Sampler, 0),
                (Sampler, 1),
                (Sampler, 1)
            ]
        );
        // Patching back restores the original program.
        let back = patch(&p.dxbc, false, &|_, r| Ok(r - 7)).unwrap();
        assert_eq!(back.dxbc, ps);
    }
}
