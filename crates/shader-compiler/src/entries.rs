//! Builds Unity 2022.3 blob entries ([`crate::blob`]) from compiled d3d11 variants, the way
//! Unity does: program records (instruction stats, resource counts, vertex bind channels),
//! per-variant parameter records minus the parameters common to every variant of a stage,
//! and a deduplicating platform blob. Rules and evidence: docs/formats/unity-shader.md.

use std::collections::HashMap;

use crate::blob::{BindingParam, Entry, NumericParam, ParamEntry, ParamGroup, ProgramEntry};
use crate::dxbc::{Dxbc, Reflection, SignatureElement, VarType, input_type, stat};

/// One compiled variant, as the entry builders need it.
#[derive(Debug, Clone, Copy)]
pub struct CompiledVariant<'a> {
    /// Keywords of the variant, as Unity lists them.
    pub keywords: &'a [String],
    /// Stripped DXBC (what the blob stores).
    pub dxbc: &'a [u8],
    /// Reflection of the unstripped DXBC.
    pub reflection: &'a Reflection,
    /// Input signature.
    pub inputs: &'a [SignatureElement],
    /// STAT chunk words of the unstripped DXBC.
    pub stats: &'a [u32],
}

/// `ShaderGpuProgramType` from the DXBC version token.
pub fn gpu_program_type(dxbc: &[u8]) -> Result<i32, String> {
    use crate::blob::gpu_program_type as t;
    let (kind, major, _) = Dxbc::parse(dxbc)?.version()?;
    Ok(match (kind, major) {
        (1, 4) => t::DX11_VERTEX_SM40,
        (1, 5) => t::DX11_VERTEX_SM50,
        (0, 4) => t::DX11_PIXEL_SM40,
        (0, 5) => t::DX11_PIXEL_SM50,
        (2, 4) => t::DX11_GEOMETRY_SM40,
        (2, 5) => t::DX11_GEOMETRY_SM50,
        (3, 5) => t::DX11_HULL_SM50,
        (4, 5) => t::DX11_DOMAIN_SM50,
        _ => {
            return Err(format!(
                "no Unity program type for DXBC type {kind} SM{major}"
            ));
        }
    })
}

fn stat_word(stats: &[u32], i: usize) -> Result<i32, String> {
    stats
        .get(i)
        .map(|&v| v as i32)
        .ok_or_else(|| format!("STAT chunk has no word {i}"))
}

/// Unity's `(alu, tex, flow, temp)`: float+int+uint instructions, `sample` instructions,
/// static+dynamic flow control minus the final `ret`, temp registers.
pub fn program_stats(stats: &[u32]) -> Result<[i32; 4], String> {
    let w = |i| stat_word(stats, i);
    Ok([
        w(stat::FLOAT)? + w(stat::INT)? + w(stat::UINT)?,
        w(stat::TEXTURE_NORMAL)?,
        (w(stat::STATIC_FLOW)? + w(stat::DYNAMIC_FLOW)? - 1).max(0),
        w(stat::TEMP_REGISTERS)?,
    ])
}

/// Unity `ShaderChannel` and `VertexAttribute` for an input semantic.
fn channel(semantic: &str, index: u32) -> Result<(u32, u32), String> {
    Ok(match (semantic.to_ascii_uppercase().as_str(), index) {
        ("POSITION", 0) => (0, 0),
        ("NORMAL", 0) => (1, 1),
        ("TANGENT", 0) => (2, 2),
        ("COLOR", 0) => (3, 3),
        ("TEXCOORD", n @ 0..=7) => (4 + n, 5 + n),
        (s, n) => {
            return Err(format!(
                "vertex input {s}{n}: no known Unity channel (TODO)"
            ));
        }
    })
}

/// Builds the program record of a variant.
pub fn program_entry(v: &CompiledVariant<'_>) -> Result<ProgramEntry, String> {
    let program_type = gpu_program_type(v.dxbc)?;
    let count = |ty: u32| {
        v.reflection
            .bindings
            .iter()
            .filter(|b| b.input_type == ty)
            .count()
    };
    let byte = |n: usize| u8::try_from(n).map_err(|_| "too many resources".to_string());
    let uavs = v
        .reflection
        .bindings
        .iter()
        .filter(|b| matches!(b.input_type, 4 | 6 | 8..=11))
        .count();
    let header = [
        2,
        byte(count(input_type::TEXTURE))?,
        byte(count(input_type::CBUFFER))?,
        byte(count(input_type::SAMPLER))?,
        byte(uavs)?,
        Dxbc::parse(v.dxbc)?.input_primitive()?,
    ];
    let mut source_map = 0;
    let mut channels = Vec::new();
    let vertex = matches!(
        program_type,
        crate::blob::gpu_program_type::DX11_VERTEX_SM40
            | crate::blob::gpu_program_type::DX11_VERTEX_SM50
    );
    if vertex {
        for e in v.inputs.iter().filter(|e| e.system_value == 0) {
            let (source, target) = channel(&e.semantic, e.semantic_index)?;
            source_map |= 1 << source;
            if e.rw_mask != 0 {
                channels.push((source, target));
            }
        }
    }
    Ok(ProgramEntry {
        program_type,
        stats: program_stats(v.stats)?,
        keywords: v.keywords.to_vec(),
        header,
        header_extra: [0; 32],
        dxbc: v.dxbc.to_vec(),
        source_map,
        channels,
    })
}

/// A constant buffer's parameters as Unity records them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CbParams {
    /// Name.
    pub name: String,
    /// Byte size.
    pub size: i32,
    /// Scalar and vector variables the shader reads, by offset.
    pub vectors: Vec<NumericParam>,
    /// Matrix variables the shader reads, by offset.
    pub matrices: Vec<NumericParam>,
}

/// All parameters of one variant (or the common subset of a stage).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VariantParams {
    /// Constant buffers in RDEF order.
    pub cbuffers: Vec<CbParams>,
    /// Texture bindings (kind 0) in register order.
    pub textures: Vec<BindingParam>,
    /// Constant buffer bindings (kind 1) in register order.
    pub cbuffer_bindings: Vec<BindingParam>,
    /// Inline sampler states (kind 4: no name, `index` = register, `extra` = state bits from
    /// [`inline_sampler_state`]) in register order.
    pub samplers: Vec<BindingParam>,
}

/// Unity's sampler state bits for an inline sampler (a sampler named after its filter and wrap
/// modes, e.g. `sampler_linear_clampU_mirrorV`), or `None` when the name is not one. Bits 0-1
/// filter (point 0, linear 1, trilinear 2), 2-3/4-5/6-7 wrap U/V/W (repeat 0, clamp 1, mirror 2,
/// mirroronce 3), bit 8 compare, bits 9+ log2 of the anisotropy. Words are `_`-separated and
/// case-insensitive; a wrap word ending in `u`, `v` or `w` sets that axis only. Fixture:
/// Ref/InlineSampler.
pub fn inline_sampler_state(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let (mut filter, mut wrap, mut state) = (None, false, 0u32);
    for word in lower.split('_') {
        match word {
            "point" => filter = Some(0),
            "linear" => filter = Some(1),
            "trilinear" => filter = Some(2),
            "compare" => state |= 1 << 8,
            _ => {}
        }
        if let Some(n) = word.strip_prefix("aniso") {
            let n: u32 = n.parse().ok()?;
            if !matches!(n, 2 | 4 | 8 | 16) {
                return None;
            }
            state |= n.trailing_zeros() << 9;
        }
        for (mode, bits) in [
            ("mirroronce", 3),
            ("mirror", 2),
            ("clamp", 1),
            ("repeat", 0),
        ] {
            let Some(rest) = word.strip_prefix(mode) else {
                continue;
            };
            let axes: &[u32] = match rest {
                "" => &[0, 1, 2],
                "u" => &[0],
                "v" => &[1],
                "w" => &[2],
                _ => continue,
            };
            for a in axes {
                state = state & !(3 << (2 + 2 * a)) | bits << (2 + 2 * a);
            }
            wrap = true;
            break;
        }
    }
    // [uncertain] whether Unity accepts a name with only a filter or only a wrap mode, and
    // what it defaults the other to; such names are refused here.
    Some(state | filter.filter(|_| wrap)?)
}

/// Unity `ShaderParamType` for a D3D variable type. Unity stores `uint` as int (1).
fn param_type(ty: &VarType) -> Result<i32, String> {
    Ok(match ty.base {
        3 => 0,
        2 | 19 => 1,
        // [uncertain] no fixture has a bool global yet.
        1 => 2,
        b => {
            return Err(format!(
                "cbuffer variable type {b}: no Unity mapping (TODO)"
            ));
        }
    })
}

/// Unity `TextureDimension` and multisample flag for a `D3D_SRV_DIMENSION`.
fn texture_dimension(dim: u32) -> Result<(u32, u32), String> {
    Ok(match dim {
        4 => (2, 0),
        5 => (5, 0),
        6 => (2, 1),
        7 => (5, 1),
        8 => (3, 0),
        9 => (4, 0),
        10 => (6, 0),
        d => {
            return Err(format!(
                "texture SRV dimension {d}: no Unity mapping (TODO)"
            ));
        }
    })
}

/// Collects a variant's parameters from its reflection.
pub fn variant_params(r: &Reflection) -> Result<VariantParams, String> {
    let mut out = VariantParams::default();
    for cb in r.cbuffers.iter().filter(|c| c.kind == 0) {
        let mut p = CbParams {
            name: cb.name.clone(),
            size: cb.size as i32,
            vectors: Vec::new(),
            matrices: Vec::new(),
        };
        for v in cb.variables.iter().filter(|v| v.used()) {
            let matrix = match v.ty.class {
                0 | 1 => false,
                2 | 3 => true,
                c => {
                    return Err(format!(
                        "cbuffer {} variable {}: class {c} (structs/objects) not supported yet",
                        cb.name, v.name
                    ));
                }
            };
            let np = NumericParam {
                name: v.name.clone(),
                ty: param_type(&v.ty)?,
                rows: if matrix { v.ty.rows as i32 } else { 1 },
                cols: v.ty.columns as i32,
                is_matrix: matrix,
                array_size: v.ty.elements as i32,
                index: v.offset as i32,
            };
            if matrix {
                p.matrices.push(np);
            } else {
                p.vectors.push(np);
            }
        }
        out.cbuffers.push(p);
    }
    let sampler = |tex: &str| {
        let prefixed = format!("sampler{tex}");
        r.bindings
            .iter()
            .find(|b| b.input_type == input_type::SAMPLER && (b.name == tex || b.name == prefixed))
            .map_or(-1, |b| b.bind_point as i32)
    };
    for b in &r.bindings {
        match b.input_type {
            input_type::TEXTURE => {
                let (dim, ms) = texture_dimension(b.dimension)?;
                out.textures.push(BindingParam {
                    name: b.name.clone(),
                    kind: 0,
                    index: b.bind_point as i32,
                    extra: sampler(&b.name),
                    texture_extra: Some(dim << 1 | ms),
                });
            }
            input_type::CBUFFER => out.cbuffer_bindings.push(BindingParam {
                name: b.name.clone(),
                kind: 1,
                index: b.bind_point as i32,
                extra: 0,
                texture_extra: None,
            }),
            input_type::SAMPLER => {
                let paired = r.bindings.iter().any(|t| {
                    t.input_type == input_type::TEXTURE
                        && (b.name == t.name || b.name == format!("sampler{}", t.name))
                });
                if paired {
                    continue;
                }
                let state = inline_sampler_state(&b.name).ok_or_else(|| {
                    format!(
                        "sampler {} matches no texture and is not an inline sampler state name",
                        b.name
                    )
                })?;
                out.samplers.push(BindingParam {
                    name: String::new(),
                    kind: 4,
                    index: b.bind_point as i32,
                    extra: state as i32,
                    texture_extra: None,
                });
            }
            t => {
                return Err(format!(
                    "resource {} of input type {t} (buffers/UAVs) not supported yet",
                    b.name
                ));
            }
        }
    }
    Ok(out)
}

fn in_all<T: PartialEq>(
    variants: &[VariantParams],
    x: &T,
    get: impl Fn(&VariantParams) -> &[T],
) -> bool {
    variants.iter().all(|v| get(v).contains(x))
}

/// The parameters every variant of a stage shares (Unity's `m_CommonParameters`), in the
/// first variant's order. [uncertain] whether a cbuffer present in every variant but with no
/// common variable is listed; it is here.
pub fn common_params(variants: &[VariantParams]) -> VariantParams {
    let Some(first) = variants.first() else {
        return VariantParams::default();
    };
    let cb_in = |v: &VariantParams, name: &str| v.cbuffers.iter().find(|c| c.name == name).cloned();
    let mut out = VariantParams::default();
    for cb in &first.cbuffers {
        let others: Option<Vec<CbParams>> = variants.iter().map(|v| cb_in(v, &cb.name)).collect();
        let Some(others) = others else { continue };
        let keep = |list: &[NumericParam], pick: fn(&CbParams) -> &Vec<NumericParam>| {
            list.iter()
                .filter(|p| others.iter().all(|o| pick(o).contains(p)))
                .cloned()
                .collect()
        };
        let vectors: Vec<NumericParam> = keep(&cb.vectors, |c| &c.vectors);
        let matrices: Vec<NumericParam> = keep(&cb.matrices, |c| &c.matrices);
        // A cbuffer in every variant but without a common variable is not listed
        // (Ref/Surface forward-add vertex stage: only `$Globals`' binding is common).
        if vectors.is_empty() && matrices.is_empty() {
            continue;
        }
        out.cbuffers.push(CbParams {
            name: cb.name.clone(),
            size: cb.size,
            vectors,
            matrices,
        });
    }
    out.textures = first
        .textures
        .iter()
        .filter(|t| in_all(variants, *t, |v| &v.textures))
        .cloned()
        .collect();
    out.cbuffer_bindings = first
        .cbuffer_bindings
        .iter()
        .filter(|t| in_all(variants, *t, |v| &v.cbuffer_bindings))
        .cloned()
        .collect();
    out.samplers = first
        .samplers
        .iter()
        .filter(|t| in_all(variants, *t, |v| &v.samplers))
        .cloned()
        .collect();
    out
}

/// Removes the elements in `common` the way Unity does: walking the list and swap-removing,
/// so the last element moves into each removed slot.
fn swap_remove_common<T: PartialEq + Clone>(list: &[T], common: &[T]) -> Vec<T> {
    let mut v = list.to_vec();
    let mut i = 0;
    while i < v.len() {
        if common.contains(&v[i]) {
            v.swap_remove(i);
        } else {
            i += 1;
        }
    }
    v
}

/// A variant's parameter record: an empty unnamed group, one group per cbuffer with its
/// non-common variables (vectors, then matrices), and its non-common bindings (textures,
/// then cbuffers, then inline samplers; [uncertain] where samplers go relative to the others:
/// Ref/InlineSampler has only samplers left).
pub fn param_entry(variant: &VariantParams, common: &VariantParams) -> ParamEntry {
    let mut groups = vec![ParamGroup {
        name: String::new(),
        used_size: 0,
        params: Vec::new(),
        structs: Vec::new(),
    }];
    for cb in &variant.cbuffers {
        let c = common.cbuffers.iter().find(|c| c.name == cb.name);
        let empty = Vec::new();
        let mut params = swap_remove_common(&cb.vectors, c.map_or(&empty, |c| &c.vectors));
        params.extend(swap_remove_common(
            &cb.matrices,
            c.map_or(&empty, |c| &c.matrices),
        ));
        groups.push(ParamGroup {
            name: cb.name.clone(),
            used_size: cb.size,
            params,
            structs: Vec::new(),
        });
    }
    let mut bindings = swap_remove_common(&variant.textures, &common.textures);
    bindings.extend(swap_remove_common(
        &variant.cbuffer_bindings,
        &common.cbuffer_bindings,
    ));
    bindings.extend(swap_remove_common(&variant.samplers, &common.samplers));
    ParamEntry { groups, bindings }
}

/// A platform blob under construction. Identical entries are stored once.
#[derive(Debug, Default)]
pub struct BlobBuilder {
    entries: Vec<Vec<u8>>,
    index: HashMap<Vec<u8>, u32>,
}

/// Blob indices of one stage of a pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageIndices {
    /// `m_ParameterBlobIndices`: per variant.
    pub params: Vec<u32>,
    /// `m_BlobIndex` of each variant's program.
    pub programs: Vec<u32>,
    /// Parameters shared by every variant.
    pub common: VariantParams,
}

impl BlobBuilder {
    /// Adds an entry, or returns the index of an identical one.
    pub fn add(&mut self, entry: &Entry) -> u32 {
        let bytes = entry.encode();
        if let Some(&i) = self.index.get(&bytes) {
            return i;
        }
        let i = self.entries.len() as u32;
        self.entries.push(bytes.clone());
        self.index.insert(bytes, i);
        i
    }

    /// Adds one stage of a pass: every variant's parameter record, then every program.
    pub fn add_stage(&mut self, variants: &[CompiledVariant<'_>]) -> Result<StageIndices, String> {
        let params = variants
            .iter()
            .map(|v| variant_params(v.reflection))
            .collect::<Result<Vec<_>, _>>()?;
        let common = common_params(&params);
        let param_idx = params
            .iter()
            .map(|p| self.add(&Entry::Params(param_entry(p, &common))))
            .collect();
        let programs = variants
            .iter()
            .map(|v| Ok(self.add(&Entry::Program(program_entry(v)?))))
            .collect::<Result<_, String>>()?;
        Ok(StageIndices {
            params: param_idx,
            programs,
            common,
        })
    }

    /// The finished blob bytes.
    pub fn finish(&self) -> Vec<u8> {
        crate::blob::encode_blob(&self.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::inline_sampler_state as state;

    /// Values from Unity's Ref/InlineSampler build (`m_CommonParameters.m_Samplers` and the
    /// per-variant kind-4 bindings).
    #[test]
    fn inline_sampler_states_match_unity() {
        assert_eq!(state("sampler_point_clamp"), Some(84));
        assert_eq!(state("sampler_linear_repeat"), Some(1));
        assert_eq!(state("sampler_trilinear_clamp"), Some(86));
        assert_eq!(state("sampler_point_repeat"), Some(0));
        assert_eq!(state("sampler_linear_clampU_mirrorV"), Some(37));
        assert_eq!(state("sampler_trilinear_mirroronce_aniso8"), Some(1790));
        assert_eq!(state("sampler_LTCGI_trilinear_clamp_sampler"), Some(86));
        assert_eq!(state("sampler_linear_clamp_compare"), Some(341));
    }

    #[test]
    fn other_sampler_names_are_refused() {
        assert_eq!(state("sampler_MainTex"), None);
        assert_eq!(state("sampler_linear"), None);
        assert_eq!(state("sampler_clamp"), None);
        assert_eq!(state("sampler_point_clamp_aniso3"), None);
    }
}
