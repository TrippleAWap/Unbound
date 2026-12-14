//! Unity 2022.3 shader platform blob (one decompressed `compressedBlob` segment): an entry
//! table of compiled programs and per-variant parameter records. Layout in
//! docs/formats/unity-shader.md; checked against Unity-built fixtures in tests.

/// Version tag at the start of every entry in 2021.2+ (`202012090`).
pub const PROGRAM_VERSION: i32 = 202_012_090;

/// `ShaderGpuProgramType` values used for d3d11.
pub mod gpu_program_type {
    /// `vs_4_0`.
    pub const DX11_VERTEX_SM40: i32 = 15;
    /// `vs_5_0`.
    pub const DX11_VERTEX_SM50: i32 = 16;
    /// `ps_4_0`.
    pub const DX11_PIXEL_SM40: i32 = 17;
    /// `ps_5_0`.
    pub const DX11_PIXEL_SM50: i32 = 18;
    /// `gs_4_0`.
    pub const DX11_GEOMETRY_SM40: i32 = 19;
    /// `gs_5_0`.
    pub const DX11_GEOMETRY_SM50: i32 = 20;
    /// `hs_5_0`.
    pub const DX11_HULL_SM50: i32 = 21;
    /// `ds_5_0`.
    pub const DX11_DOMAIN_SM50: i32 = 22;
}

/// A compiled program entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramEntry {
    /// `ShaderGpuProgramType`.
    pub program_type: i32,
    /// Instruction statistics: ALU, texture, flow control, temp registers.
    pub stats: [i32; 4],
    /// Keywords of this variant.
    pub keywords: Vec<String>,
    /// d3d11 header: `[2, textures, cbuffers, samplers, uavs, gs input primitive]`.
    pub header: [u8; 6],
    /// 32 bytes after the header; zero in every observed program.
    pub header_extra: [u8; 32],
    /// Stripped DXBC.
    pub dxbc: Vec<u8>,
    /// Bit per Unity `ShaderChannel` the vertex shader declares.
    pub source_map: i32,
    /// `(ShaderChannel, VertexComponent)` per vertex input the shader reads.
    pub channels: Vec<(u32, u32)>,
}

/// One cbuffer variable / struct member record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumericParam {
    /// Name.
    pub name: String,
    /// `ShaderParamType`: 0 float, 1 int, 2 bool, 3 half, 4 short, 5 uint.
    pub ty: i32,
    /// Rows (1 for vectors).
    pub rows: i32,
    /// Columns.
    pub cols: i32,
    /// Matrix flag.
    pub is_matrix: bool,
    /// Array elements (0 = not an array).
    pub array_size: i32,
    /// Byte offset in the buffer.
    pub index: i32,
}

/// A struct-typed cbuffer variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructParam {
    /// Name.
    pub name: String,
    /// Byte offset.
    pub index: i32,
    /// Array elements.
    pub array_size: i32,
    /// Struct byte size.
    pub size: i32,
    /// Members.
    pub members: Vec<NumericParam>,
}

/// A parameter group: the unnamed globals group first, then one per cbuffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamGroup {
    /// Cbuffer name (`""` for the first group).
    pub name: String,
    /// Cbuffer byte size.
    pub used_size: i32,
    /// Variables.
    pub params: Vec<NumericParam>,
    /// Struct variables.
    pub structs: Vec<StructParam>,
}

/// A resource binding record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingParam {
    /// Name.
    pub name: String,
    /// 0 texture, 1 cbuffer, 2 buffer, 3 UAV, 4 sampler.
    pub kind: i32,
    /// Register.
    pub index: i32,
    /// Texture: sampler register; UAV: original index; sampler: sampler state.
    pub extra: i32,
    /// Texture only: `(dimension << 1) | multisampled`.
    pub texture_extra: Option<u32>,
}

/// A per-variant parameter entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamEntry {
    /// Groups.
    pub groups: Vec<ParamGroup>,
    /// Bindings.
    pub bindings: Vec<BindingParam>,
}

/// A blob entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Compiled program.
    Program(ProgramEntry),
    /// Parameters of one variant.
    Params(ParamEntry),
}

struct W(Vec<u8>);

impl W {
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn align(&mut self) {
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
    }
    fn bytes(&mut self, b: &[u8]) {
        self.i32(b.len() as i32);
        self.0.extend_from_slice(b);
        self.align();
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn numeric(&mut self, p: &NumericParam) {
        self.str(&p.name);
        self.i32(p.ty);
        self.i32(p.rows);
        self.i32(p.cols);
        self.i32(p.is_matrix as i32);
        self.i32(p.array_size);
        self.i32(p.index);
    }
}

struct R<'a> {
    b: &'a [u8],
    o: usize,
}

impl R<'_> {
    fn i32(&mut self) -> Result<i32, String> {
        let s = self
            .b
            .get(self.o..self.o + 4)
            .ok_or("shader blob: read past end")?;
        self.o += 4;
        Ok(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn len(&mut self) -> Result<usize, String> {
        usize::try_from(self.i32()?).map_err(|_| "shader blob: negative length".to_string())
    }
    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.len()?;
        let v = self
            .b
            .get(self.o..self.o + n)
            .ok_or("shader blob: read past end")?
            .to_vec();
        self.o += (n + 3) & !3;
        Ok(v)
    }
    fn str(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|_| "shader blob: bad UTF-8".into())
    }
    fn numeric(&mut self) -> Result<NumericParam, String> {
        Ok(NumericParam {
            name: self.str()?,
            ty: self.i32()?,
            rows: self.i32()?,
            cols: self.i32()?,
            is_matrix: self.i32()? != 0,
            array_size: self.i32()?,
            index: self.i32()?,
        })
    }
}

impl Entry {
    /// Serializes the entry.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        w.i32(PROGRAM_VERSION);
        match self {
            Entry::Program(p) => {
                w.i32(p.program_type);
                for s in p.stats {
                    w.i32(s);
                }
                w.i32(p.keywords.len() as i32);
                for k in &p.keywords {
                    w.str(k);
                }
                let mut code = Vec::with_capacity(38 + p.dxbc.len());
                code.extend_from_slice(&p.header);
                code.extend_from_slice(&p.header_extra);
                code.extend_from_slice(&p.dxbc);
                w.bytes(&code);
                w.i32(p.source_map);
                w.i32(p.channels.len() as i32);
                for &(s, t) in &p.channels {
                    w.u32(s);
                    w.u32(t);
                }
            }
            Entry::Params(p) => {
                w.i32(p.groups.len() as i32);
                for g in &p.groups {
                    w.str(&g.name);
                    w.i32(g.used_size);
                    w.i32(g.params.len() as i32);
                    for v in &g.params {
                        w.numeric(v);
                    }
                    w.i32(g.structs.len() as i32);
                    for s in &g.structs {
                        w.str(&s.name);
                        w.i32(s.index);
                        w.i32(s.array_size);
                        w.i32(s.size);
                        w.i32(s.members.len() as i32);
                        for m in &s.members {
                            w.numeric(m);
                        }
                    }
                }
                w.i32(p.bindings.len() as i32);
                for b in &p.bindings {
                    w.str(&b.name);
                    w.i32(b.kind);
                    w.i32(b.index);
                    w.i32(b.extra);
                    if b.kind == 0 {
                        w.u32(b.texture_extra.unwrap_or(0));
                    }
                }
            }
        }
        w.0
    }

    /// Parses one entry. Program entries are told apart by their second word, a GPU program
    /// type (>= 15 for d3d11), where parameter entries have a small group count.
    pub fn decode(b: &[u8]) -> Result<Entry, String> {
        let mut r = R { b, o: 0 };
        let version = r.i32()?;
        if version != PROGRAM_VERSION {
            return Err(format!("shader blob: entry version {version}"));
        }
        let second = r.i32()?;
        if second >= gpu_program_type::DX11_VERTEX_SM40 {
            let stats = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
            let n = r.len()?;
            let keywords = (0..n).map(|_| r.str()).collect::<Result<_, _>>()?;
            let code = r.bytes()?;
            if code.len() < 38 {
                return Err("shader blob: program shorter than its header".into());
            }
            let source_map = r.i32()?;
            let n = r.len()?;
            let mut channels = Vec::with_capacity(n);
            for _ in 0..n {
                channels.push((r.i32()? as u32, r.i32()? as u32));
            }
            Ok(Entry::Program(ProgramEntry {
                program_type: second,
                stats,
                keywords,
                header: code[..6].try_into().expect("6"),
                header_extra: code[6..38].try_into().expect("32"),
                dxbc: code[38..].to_vec(),
                source_map,
                channels,
            }))
        } else {
            let n = usize::try_from(second).map_err(|_| "shader blob: bad group count")?;
            let mut groups = Vec::with_capacity(n);
            for _ in 0..n {
                let name = r.str()?;
                let used_size = r.i32()?;
                let np = r.len()?;
                let params = (0..np).map(|_| r.numeric()).collect::<Result<_, _>>()?;
                let ns = r.len()?;
                let mut structs = Vec::with_capacity(ns);
                for _ in 0..ns {
                    let name = r.str()?;
                    let index = r.i32()?;
                    let array_size = r.i32()?;
                    let size = r.i32()?;
                    let nm = r.len()?;
                    let members = (0..nm).map(|_| r.numeric()).collect::<Result<_, _>>()?;
                    structs.push(StructParam {
                        name,
                        index,
                        array_size,
                        size,
                        members,
                    });
                }
                groups.push(ParamGroup {
                    name,
                    used_size,
                    params,
                    structs,
                });
            }
            let nb = r.len()?;
            let mut bindings = Vec::with_capacity(nb);
            for _ in 0..nb {
                let name = r.str()?;
                let kind = r.i32()?;
                let index = r.i32()?;
                let extra = r.i32()?;
                let texture_extra = if kind == 0 {
                    Some(r.i32()? as u32)
                } else {
                    None
                };
                bindings.push(BindingParam {
                    name,
                    kind,
                    index,
                    extra,
                    texture_extra,
                });
            }
            Ok(Entry::Params(ParamEntry { groups, bindings }))
        }
    }
}

/// Serializes a platform blob: entry count, `(offset, length, segment)` table, entries.
pub fn encode_blob(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as i32).to_le_bytes());
    let mut offset = 4 + 12 * entries.len();
    for e in entries {
        out.extend_from_slice(&(offset as i32).to_le_bytes());
        out.extend_from_slice(&(e.len() as i32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        offset += e.len();
    }
    for e in entries {
        out.extend_from_slice(e);
    }
    out
}

/// Splits a platform blob into its entries' bytes.
pub fn decode_blob(b: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut r = R { b, o: 0 };
    let n = r.len()?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let off = r.len()?;
        let len = r.len()?;
        let segment = r.i32()?;
        if segment != 0 {
            return Err(format!("shader blob: segment {segment} not supported"));
        }
        out.push(b.get(off..off + len).ok_or("shader blob: entry past end")?);
    }
    Ok(out)
}
