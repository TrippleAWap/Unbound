//! Reader for DXBC containers (FXC output): chunk table, input/output signatures and the
//! RDEF reflection chunk. Layouts follow Microsoft's d3d11shader.h / d3dcommon.h and are
//! documented in docs/formats/unity-shader.md.

/// A parsed DXBC container (borrowing the bytes).
#[derive(Debug, Clone)]
pub struct Dxbc<'a> {
    /// `(fourcc, chunk data)` in container order.
    pub chunks: Vec<([u8; 4], &'a [u8])>,
}

fn u16_at(b: &[u8], o: usize) -> Result<u16, String> {
    b.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| format!("DXBC: read past end at {o:#x}"))
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("DXBC: read past end at {o:#x}"))
}

fn cstr_at(b: &[u8], o: usize) -> Result<String, String> {
    let s = b.get(o..).ok_or("DXBC: string offset past end")?;
    let end = s
        .iter()
        .position(|&c| c == 0)
        .ok_or("DXBC: unterminated string")?;
    Ok(String::from_utf8_lossy(&s[..end]).into_owned())
}

impl<'a> Dxbc<'a> {
    /// Parses the container header and chunk table.
    pub fn parse(b: &'a [u8]) -> Result<Self, String> {
        if b.get(0..4) != Some(b"DXBC") {
            return Err("not a DXBC container".into());
        }
        let total = u32_at(b, 24)? as usize;
        if total != b.len() {
            return Err(format!("DXBC size {total} != {}", b.len()));
        }
        let n = u32_at(b, 28)? as usize;
        let mut chunks = Vec::with_capacity(n);
        for i in 0..n {
            let off = u32_at(b, 32 + 4 * i)? as usize;
            let tag: [u8; 4] = b
                .get(off..off + 4)
                .ok_or("DXBC: chunk offset past end")?
                .try_into()
                .expect("4 bytes");
            let size = u32_at(b, off + 4)? as usize;
            let data = b
                .get(off + 8..off + 8 + size)
                .ok_or("DXBC: chunk past end")?;
            chunks.push((tag, data));
        }
        Ok(Dxbc { chunks })
    }

    /// The first chunk with this fourcc.
    pub fn chunk(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        self.chunks.iter().find(|(t, _)| t == tag).map(|(_, d)| *d)
    }

    /// Shader version token of SHDR/SHEX: `(program type, major, minor)`; program type 0 =
    /// pixel, 1 = vertex, 2 = geometry, 3 = hull, 4 = domain, 5 = compute.
    pub fn version(&self) -> Result<(u16, u8, u8), String> {
        let code = self
            .chunk(b"SHEX")
            .or_else(|| self.chunk(b"SHDR"))
            .ok_or("DXBC: no SHDR/SHEX chunk")?;
        let tok = u32_at(code, 0)?;
        Ok((
            (tok >> 16) as u16,
            ((tok >> 4) & 0xf) as u8,
            (tok & 0xf) as u8,
        ))
    }

    /// What a geometry program takes: its `dcl_inputprimitive` value (`D3D_PRIMITIVE`: 1 point,
    /// 2 line, 3 triangle, 6 and 7 with adjacency), 0 for other programs.
    pub fn input_primitive(&self) -> Result<u8, String> {
        if self.version()?.0 != 2 {
            return Ok(0);
        }
        let code = self
            .chunk(b"SHEX")
            .or_else(|| self.chunk(b"SHDR"))
            .ok_or("DXBC: no SHDR/SHEX chunk")?;
        // Version and length, then instructions, each with its length in bits 24-30.
        let mut at = 8;
        while at + 4 <= code.len() {
            let tok = u32_at(code, at)?;
            let words = match tok & 0x7ff {
                // dcl_inputprimitive
                93 => return Ok((tok >> 11 & 0x3f) as u8),
                // Custom data (immediate constants) has its length in the next word.
                53 => u32_at(code, at + 4)? as usize,
                _ => (tok >> 24 & 0x7f) as usize,
            };
            at += 4 * words.max(1);
        }
        Err("DXBC: a geometry program without an input primitive".into())
    }

    /// The ISGN (input signature) elements.
    pub fn inputs(&self) -> Result<Vec<SignatureElement>, String> {
        parse_signature(self.chunk(b"ISGN").ok_or("DXBC: no ISGN chunk")?)
    }

    /// The STAT chunk (`D3D11_SHADER_DESC` instruction counts) as raw words; see [`stat`].
    pub fn stats(&self) -> Result<Vec<u32>, String> {
        let c = self
            .chunk(b"STAT")
            .ok_or("DXBC: no STAT chunk (stripped?)")?;
        (0..c.len() / 4).map(|i| u32_at(c, 4 * i)).collect()
    }

    /// The RDEF reflection chunk.
    pub fn reflection(&self) -> Result<Reflection, String> {
        parse_rdef(
            self.chunk(b"RDEF")
                .ok_or("DXBC: no RDEF chunk (stripped?)")?,
        )
    }
}

/// One ISGN/OSGN element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureElement {
    /// Semantic name, e.g. `TEXCOORD`.
    pub semantic: String,
    /// Semantic index.
    pub semantic_index: u32,
    /// `D3D_NAME` system value (0 = none).
    pub system_value: u32,
    /// `D3D_REGISTER_COMPONENT_TYPE`.
    pub component_type: u32,
    /// Register.
    pub register: u32,
    /// Components declared.
    pub mask: u8,
    /// Components read (inputs) or not written (outputs).
    pub rw_mask: u8,
}

pub(crate) fn parse_signature(c: &[u8]) -> Result<Vec<SignatureElement>, String> {
    let n = u32_at(c, 0)? as usize;
    (0..n)
        .map(|i| {
            let o = 8 + 24 * i;
            Ok(SignatureElement {
                semantic: cstr_at(c, u32_at(c, o)? as usize)?,
                semantic_index: u32_at(c, o + 4)?,
                system_value: u32_at(c, o + 8)?,
                component_type: u32_at(c, o + 12)?,
                register: u32_at(c, o + 16)?,
                mask: *c.get(o + 20).ok_or("DXBC: signature past end")?,
                rw_mask: *c.get(o + 21).ok_or("DXBC: signature past end")?,
            })
        })
        .collect()
}

/// Word indices into the STAT chunk ([`Dxbc::stats`]).
pub mod stat {
    /// Total instructions.
    pub const INSTRUCTIONS: usize = 0;
    /// Temp registers.
    pub const TEMP_REGISTERS: usize = 1;
    /// Float arithmetic instructions.
    pub const FLOAT: usize = 4;
    /// Signed integer instructions.
    pub const INT: usize = 5;
    /// Unsigned integer instructions.
    pub const UINT: usize = 6;
    /// Static flow control (includes the final `ret`).
    pub const STATIC_FLOW: usize = 7;
    /// Dynamic flow control.
    pub const DYNAMIC_FLOW: usize = 8;
    /// `sample` instructions (not load/compare/bias/gradient).
    pub const TEXTURE_NORMAL: usize = 14;
}

/// `D3D_SHADER_INPUT_TYPE`.
pub mod input_type {
    /// Constant buffer.
    pub const CBUFFER: u32 = 0;
    /// Texture buffer.
    pub const TBUFFER: u32 = 1;
    /// Texture.
    pub const TEXTURE: u32 = 2;
    /// Sampler.
    pub const SAMPLER: u32 = 3;
}

/// One resource binding (`D3D11_SHADER_INPUT_BIND_DESC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Name.
    pub name: String,
    /// [`input_type`].
    pub input_type: u32,
    /// `D3D_RESOURCE_RETURN_TYPE`.
    pub return_type: u32,
    /// `D3D_SRV_DIMENSION`.
    pub dimension: u32,
    /// Samples (-1 / 0xffffffff when not multisampled).
    pub num_samples: u32,
    /// First register.
    pub bind_point: u32,
    /// Register count.
    pub bind_count: u32,
    /// `D3D_SHADER_INPUT_FLAGS`.
    pub flags: u32,
}

/// Variable type (`D3D11_SHADER_TYPE_DESC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarType {
    /// `D3D_SHADER_VARIABLE_CLASS`: 0 scalar, 1 vector, 2 matrix rows, 3 matrix columns,
    /// 4 object, 5 struct.
    pub class: u16,
    /// `D3D_SHADER_VARIABLE_TYPE`: 1 bool, 2 int, 3 float, 19 uint, ...
    pub base: u16,
    /// Rows.
    pub rows: u16,
    /// Columns.
    pub columns: u16,
    /// Array elements (0 = not an array).
    pub elements: u16,
    /// Struct members.
    pub members: Vec<(String, u32, VarType)>,
}

/// A cbuffer variable (`D3D11_SHADER_VARIABLE_DESC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// Name.
    pub name: String,
    /// Byte offset in the buffer.
    pub offset: u32,
    /// Byte size.
    pub size: u32,
    /// `D3D_SHADER_VARIABLE_FLAGS` (`0x2` = used).
    pub flags: u32,
    /// Type.
    pub ty: VarType,
}

impl Variable {
    /// Whether the shader reads it.
    pub fn used(&self) -> bool {
        self.flags & 0x2 != 0
    }
}

/// A constant buffer (`D3D11_SHADER_BUFFER_DESC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantBuffer {
    /// Name, e.g. `$Globals`.
    pub name: String,
    /// Byte size.
    pub size: u32,
    /// `D3D_CBUFFER_TYPE` (0 = cbuffer).
    pub kind: u32,
    /// Variables in declaration order.
    pub variables: Vec<Variable>,
}

/// Parsed RDEF chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reflection {
    /// Constant buffers.
    pub cbuffers: Vec<ConstantBuffer>,
    /// Resource bindings.
    pub bindings: Vec<Binding>,
    /// Shader model `(major, minor)`.
    pub model: (u8, u8),
}

impl Reflection {
    /// The names of the textures that the program reads or whose sampler, size or decoding it
    /// uses.
    pub fn textures(&self) -> impl Iterator<Item = &str> {
        let bound = self.bindings.iter().map(|b| b.name.as_str());
        let bound = bound.map(|name| name.strip_prefix("sampler").unwrap_or(name));
        let variables = self.cbuffers.iter().flat_map(|c| &c.variables);
        let described = variables.filter(|v| v.used()).filter_map(|v| {
            let suffixes = ["_TexelSize", "_HDR"].into_iter();
            suffixes.filter_map(|s| v.name.strip_suffix(s)).next()
        });
        bound.chain(described)
    }
}

fn parse_type(c: &[u8], o: usize, depth: u32) -> Result<VarType, String> {
    if depth > 16 {
        return Err("DXBC: type nesting too deep".into());
    }
    let class = u16_at(c, o)?;
    let base = u16_at(c, o + 2)?;
    let rows = u16_at(c, o + 4)?;
    let columns = u16_at(c, o + 6)?;
    let elements = u16_at(c, o + 8)?;
    let n_members = u16_at(c, o + 10)? as usize;
    let members_off = u32_at(c, o + 12)? as usize;
    let mut members = Vec::with_capacity(n_members);
    for i in 0..n_members {
        // D3D11 member entry: name offset, type offset, byte offset.
        let m = members_off + 12 * i;
        let name = cstr_at(c, u32_at(c, m)? as usize)?;
        let ty = parse_type(c, u32_at(c, m + 4)? as usize, depth + 1)?;
        let off = u32_at(c, m + 8)?;
        members.push((name, off, ty));
    }
    Ok(VarType {
        class,
        base,
        rows,
        columns,
        elements,
        members,
    })
}

fn parse_rdef(c: &[u8]) -> Result<Reflection, String> {
    let n_cb = u32_at(c, 0)? as usize;
    let cb_off = u32_at(c, 4)? as usize;
    let n_bind = u32_at(c, 8)? as usize;
    let bind_off = u32_at(c, 12)? as usize;
    let minor = c.get(16).copied().ok_or("RDEF short")?;
    let major = c.get(17).copied().ok_or("RDEF short")?;
    let sm5 = major >= 5;
    let var_size = if sm5 { 40 } else { 24 };

    let mut bindings = Vec::with_capacity(n_bind);
    for i in 0..n_bind {
        let o = bind_off + 32 * i;
        bindings.push(Binding {
            name: cstr_at(c, u32_at(c, o)? as usize)?,
            input_type: u32_at(c, o + 4)?,
            return_type: u32_at(c, o + 8)?,
            dimension: u32_at(c, o + 12)?,
            num_samples: u32_at(c, o + 16)?,
            bind_point: u32_at(c, o + 20)?,
            bind_count: u32_at(c, o + 24)?,
            flags: u32_at(c, o + 28)?,
        });
    }

    let mut cbuffers = Vec::with_capacity(n_cb);
    for i in 0..n_cb {
        let o = cb_off + 24 * i;
        let n_vars = u32_at(c, o + 4)? as usize;
        let vars_off = u32_at(c, o + 8)? as usize;
        let mut variables = Vec::with_capacity(n_vars);
        for v in 0..n_vars {
            let vo = vars_off + var_size * v;
            variables.push(Variable {
                name: cstr_at(c, u32_at(c, vo)? as usize)?,
                offset: u32_at(c, vo + 4)?,
                size: u32_at(c, vo + 8)?,
                flags: u32_at(c, vo + 12)?,
                ty: parse_type(c, u32_at(c, vo + 16)? as usize, 0)?,
            });
        }
        cbuffers.push(ConstantBuffer {
            name: cstr_at(c, u32_at(c, o)? as usize)?,
            size: u32_at(c, o + 12)?,
            kind: u32_at(c, o + 20)?,
            variables,
        });
    }
    Ok(Reflection {
        cbuffers,
        bindings,
        model: (major, minor),
    })
}
