//! What a compiled pass needs from a graphics API, worked out once from its DXBC reflection,
//! its `m_State` and the material, without touching any API: its constant buffers, the texture
//! each register reads, the sampler state each sampler register uses, its vertex inputs and its
//! fixed-function state. Each backend turns a [`PassLayout`] into its own objects.

use builder::shader::PassVariant;
use serde_json::Value as Json;
use shader_compiler::dxbc::{Binding, ConstantBuffer};
use shader_compiler::unity::{Program, Stage};
use shaderlab::PropertyKind;

use crate::gpu::SamplerKey;
use crate::uniforms::MaterialValues;

use super::{AddKind, CameraTarget};

/// Unity's camera depth texture (`Camera.depthTextureMode`), bound as a depth texture.
pub(crate) const CAMERA_DEPTH: &str = "_CameraDepthTexture";
/// `_ShadowMapTexture`: the light's depth map in the collector, the screen-space shadows in
/// `ForwardBase` passes.
pub(crate) const SHADOW_MAP: &str = "_ShadowMapTexture";

const SIT_CBUFFER: u32 = 0;
const SIT_TEXTURE: u32 = 2;
const SIT_SAMPLER: u32 = 3;
/// `D3D_SIF_COMPARISON_SAMPLER`.
const SIF_COMPARISON_SAMPLER: u32 = 2;

/// A texture register's view dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TexDim {
    D2,
    D2Array,
    D3,
    Cube,
    CubeArray,
}

impl TexDim {
    fn of(b: &Binding) -> Result<TexDim, String> {
        Ok(match b.dimension {
            4 => TexDim::D2,
            5 => TexDim::D2Array,
            8 => TexDim::D3,
            9 => TexDim::Cube,
            10 => TexDim::CubeArray,
            d => return Err(format!("texture {}: dimension {d} not supported", b.name)),
        })
    }
}

/// Built-in light textures (see `LightTextures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LightTex {
    /// Attenuation by (distance / range)².
    Atten,
    /// The default spot cookie.
    Cookie,
}

/// Where a texture register's texture comes from (screen textures, named by
/// [`TexSlot::name`], are bound over it while the camera has them).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TexSource {
    /// A material texture by asset GUID.
    Asset(String),
    /// A built-in light texture.
    Light(LightTex),
    /// A 1×1 (6 layers for cubes) texture of this linear RGBA8 color.
    Default([u8; 4]),
    /// A 1×1 depth texture: what `_CameraDepthTexture` is when the camera renders no depth.
    NoDepth,
    /// A 1×1 texture of zeros for `Texture2D<int>` and `<uint>`, which only worlds fill.
    NoIntegers(IntegerKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntegerKind {
    Signed,
    Unsigned,
}

/// `D3D_RESOURCE_RETURN_TYPE`.
const RETURN_UNORM: u32 = 1;
const RETURN_SINT: u32 = 3;
const RETURN_UINT: u32 = 4;
const RETURN_FLOAT: u32 = 5;

/// The integers a texture holds; `None` when it holds colors.
fn integers_of(b: &Binding) -> Result<Option<IntegerKind>, String> {
    match (b.return_type, TexDim::of(b)?) {
        (RETURN_UNORM | RETURN_FLOAT, _) => Ok(None),
        (RETURN_SINT, TexDim::D2) => Ok(Some(IntegerKind::Signed)),
        (RETURN_UINT, TexDim::D2) => Ok(Some(IntegerKind::Unsigned)),
        (other, dim) => Err(format!(
            "texture {}: return type {other} of a {dim:?} texture is not supported",
            b.name
        )),
    }
}

/// One texture a pass reads.
#[derive(Debug, Clone)]
pub(crate) struct TexSlot {
    /// Shader name.
    pub name: String,
    pub dim: TexDim,
    /// Sampled as a depth texture (`_CameraDepthTexture`, the collector's shadow map).
    pub depth: bool,
    pub source: TexSource,
}

/// The sampler state a sampler register uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SamplerUse {
    /// The shadow map comparison sampler (`UNITY_DECLARE_SHADOWMAP`).
    Comparison,
    State(SamplerKey),
}

/// One stage's registers.
#[derive(Debug, Clone, Default)]
pub(crate) struct StageMap {
    /// (register `b#`, index into [`PassLayout::cbuffers`]).
    pub cbuffers: Vec<(u32, u32)>,
    /// (register `t#`, index into [`PassLayout::textures`]).
    pub textures: Vec<(u32, u32)>,
    /// (register `s#`, state).
    pub samplers: Vec<(u32, SamplerUse)>,
}

/// A vertex input: which vertex buffer slot it reads (0 = deformed position, normal and tangent;
/// 1..=9 = the static channels, see `CHANNELS`), at which byte offset, how many floats.
#[derive(Debug, Clone)]
pub(crate) struct VertexInput {
    /// Semantic as Unity names it (`POSITION`, `NORMAL`, `TANGENT`, `COLOR`, `TEXCOORD`).
    pub semantic: &'static str,
    pub semantic_index: u32,
    /// Input register.
    pub location: u32,
    pub slot: u32,
    pub offset: u32,
    /// 3 or 4 floats.
    pub components: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlendFactor {
    Zero,
    One,
    Src,
    OneMinusSrc,
    SrcAlpha,
    OneMinusSrcAlpha,
    Dst,
    OneMinusDst,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlendOp {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlendComponent {
    pub src: BlendFactor,
    pub dst: BlendFactor,
    pub op: BlendOp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compare {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StencilOp {
    Keep,
    Zero,
    Replace,
    IncrementClamp,
    DecrementClamp,
    Invert,
    IncrementWrap,
    DecrementWrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StencilFace {
    pub compare: Compare,
    pub fail: StencilOp,
    pub depth_fail: StencilOp,
    pub pass: StencilOp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cull {
    None,
    Front,
    Back,
}

/// Fixed-function state, Unity's values mapped to the reversed-Z, flipped-target setup every
/// backend uses (front faces wind counter-clockwise in the flipped render texture).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PassState {
    /// [color, alpha]; `None` = no blending.
    pub blend: Option<[BlendComponent; 2]>,
    /// Bits: 1 red, 2 green, 4 blue, 8 alpha.
    pub write_mask: u8,
    pub cull: Cull,
    pub depth_write: bool,
    pub depth_compare: Compare,
    pub stencil_front: StencilFace,
    pub stencil_back: StencilFace,
    pub stencil_read: u8,
    pub stencil_write: u8,
    pub stencil_ref: u32,
    /// Depth bias in reversed-Z units.
    pub depth_bias: i32,
    pub slope_scale: f32,
    pub alpha_to_coverage: bool,
}

/// What a pass draws into.
#[derive(Debug, Clone, Copy)]
pub(crate) enum PassTarget {
    /// Depth only, single-sampled: the light's shadow map or the camera depth.
    Caster,
    /// The camera's color target.
    Camera(CameraTarget),
    /// The screen-space shadow map (Unity's shadow collector): no depth, and
    /// `_ShadowMapTexture` is the light's depth map.
    Collector,
}

/// Everything a backend needs to build one compiled pass.
pub(crate) struct PassLayout {
    /// The original DXBC of the vertex and pixel programs, then of the geometry, hull and
    /// domain programs the pass has ([`Self::extra`]).
    pub dxbc: Vec<Vec<u8>>,
    /// What the programs after the first two are.
    pub extra: Vec<Stage>,
    pub cbuffers: Vec<ConstantBuffer>,
    pub textures: Vec<TexSlot>,
    /// Registers of each program in [`Self::dxbc`].
    pub stages: Vec<StageMap>,
    pub inputs: Vec<VertexInput>,
    pub state: PassState,
    /// The pass's `m_State`, which `state` was resolved from.
    pub state_source: Json,
    pub target: PassTarget,
    /// `ForwardAdd` passes: the light kind; drawn once per matching pixel light.
    pub light: Option<AddKind>,
}

impl PassLayout {
    /// Shader names of the textures.
    pub fn texture_names(&self) -> impl Iterator<Item = &str> {
        self.textures.iter().map(|t| t.name.as_str())
    }
}

/// A texture a material binds: its sampler state and whether it is a cubemap.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TexInfo {
    pub sampler: SamplerKey,
    pub cube: bool,
}

/// Finds the texture a pass's texture named `name` reads, if one is bound.
pub(crate) type TextureLookup<'a> = &'a dyn Fn(&str, TexDim) -> Option<(TexSource, TexInfo)>;

/// Unity's default texture for a property default name.
pub(crate) fn default_color(name: &str) -> [u8; 4] {
    match name.to_ascii_lowercase().as_str() {
        "white" => [255, 255, 255, 255],
        "black" => [0, 0, 0, 0],
        "bump" => [128, 128, 255, 255],
        "red" => [255, 0, 0, 255],
        _ => [128, 128, 128, 128],
    }
}

/// Lays out one compiled pass of one material.
pub(crate) fn layout_pass(
    v: &PassVariant,
    mv: &MaterialValues,
    texture: TextureLookup<'_>,
    shader: &shaderlab::Shader,
    target: PassTarget,
) -> Result<PassLayout, String> {
    let collector = matches!(target, PassTarget::Collector);
    let is_depth = |name: &str, dim| {
        dim == TexDim::D2 && (name == CAMERA_DEPTH || (collector && name == SHADOW_MAP))
    };
    let programs: Vec<&Program> = [&v.vertex, &v.fragment]
        .into_iter()
        .chain(v.extra.iter().map(|(_, p)| p))
        .collect();
    let mut cbuffers: Vec<ConstantBuffer> = Vec::new();
    let mut tex_names: Vec<(String, TexDim, Option<IntegerKind>)> = Vec::new();
    let mut stages: Vec<StageMap> = programs.iter().map(|_| StageMap::default()).collect();
    for (si, p) in programs.iter().enumerate() {
        for b in &p.reflection.bindings {
            if b.bind_count != 1 {
                return Err(format!("{}: arrays of resources not supported", b.name));
            }
            match b.input_type {
                SIT_CBUFFER => {
                    let cb = p
                        .reflection
                        .cbuffers
                        .iter()
                        .find(|c| c.name == b.name)
                        .ok_or_else(|| format!("cbuffer {} has no layout", b.name))?;
                    let i = match cbuffers.iter().position(|c| c == cb) {
                        Some(i) => i,
                        None => {
                            cbuffers.push(cb.clone());
                            cbuffers.len() - 1
                        }
                    };
                    stages[si].cbuffers.push((b.bind_point, i as u32));
                }
                SIT_TEXTURE => {
                    let (dim, integers) = (TexDim::of(b)?, integers_of(b)?);
                    let known = |t: &(String, TexDim, Option<IntegerKind>)| {
                        t.0 == b.name && t.1 == dim && t.2 == integers
                    };
                    let i = match tex_names.iter().position(known) {
                        Some(i) => i,
                        None => {
                            tex_names.push((b.name.clone(), dim, integers));
                            tex_names.len() - 1
                        }
                    };
                    stages[si].textures.push((b.bind_point, i as u32));
                }
                SIT_SAMPLER => {}
                t => return Err(format!("{}: resource type {t} not supported", b.name)),
            }
        }
    }
    // Resolve textures (and their sampler settings).
    let mut textures = Vec::new();
    let mut tex_sampler: Vec<(String, SamplerKey)> = Vec::new();
    for (name, dim, integers) in &tex_names {
        let depth = is_depth(name, *dim);
        let source = if let Some(kind) = integers {
            TexSource::NoIntegers(*kind)
        } else if depth {
            TexSource::NoDepth
        } else if let Some((source, info)) = texture(name, *dim) {
            tex_sampler.push((name.clone(), info.sampler));
            source
        } else {
            let prop = shader.properties.iter().find(|p| p.name == *name);
            TexSource::Default(match prop {
                Some(p) if matches!(p.kind, PropertyKind::Texture(_)) => {
                    default_color(&p.default_texture)
                }
                _ if name.starts_with("unity_SpecCube") => [51, 51, 56, 255],
                // Unshadowed until the frame's screen-space shadows are bound.
                _ if name == SHADOW_MAP => [255, 255, 255, 255],
                _ => [0, 0, 0, 0],
            })
        };
        textures.push(TexSlot {
            name: name.clone(),
            dim: *dim,
            depth,
            source,
        });
    }
    let bilinear_repeat = SamplerKey::from_import(1, [0, 0], 1);
    // `Camera::RenderDepthTexture` sets the depth texture's filter to point (render
    // textures clamp).
    tex_sampler.push((CAMERA_DEPTH.into(), SamplerKey::from_import(0, [1, 1], 1)));
    let sampler_of = |n: &str| tex_sampler.iter().find(|(t, _)| t == n).map(|(_, k)| *k);
    for (si, p) in programs.iter().enumerate() {
        for b in p
            .reflection
            .bindings
            .iter()
            .filter(|b| b.input_type == SIT_SAMPLER)
        {
            let r#use = if b.flags & SIF_COMPARISON_SAMPLER != 0 {
                SamplerUse::Comparison
            } else {
                let tex = b.name.strip_prefix("sampler").unwrap_or(&b.name);
                SamplerUse::State(
                    if let Some(k) = sampler_of(tex).or_else(|| sampler_of(&b.name)) {
                        k
                    } else if tex_names.iter().any(|t| t.0 == tex || t.0 == b.name) {
                        bilinear_repeat
                    } else if let Some(k) = SamplerKey::from_inline_name(&b.name) {
                        k
                    } else {
                        bilinear_repeat
                    },
                )
            };
            stages[si].samplers.push((b.bind_point, r#use));
        }
    }

    // Vertex inputs by semantic: slot 0 = deformed (position, normal, tangent), slots 1..=9 =
    // static channels (color, uv0..7), 16 bytes each.
    let mut inputs = Vec::new();
    for i in v.vertex.inputs.iter().filter(|i| i.system_value == 0) {
        let (semantic, slot, offset, components) =
            match (i.semantic.to_ascii_uppercase().as_str(), i.semantic_index) {
                ("POSITION", 0) => ("POSITION", 0, 0, 3),
                ("NORMAL", 0) => ("NORMAL", 0, 12, 3),
                ("TANGENT", 0) => ("TANGENT", 0, 24, 4),
                ("COLOR", 0) => ("COLOR", 1, 0, 4),
                ("TEXCOORD", n) if n < 8 => ("TEXCOORD", 2 + n, 0, 4),
                (s, n) => return Err(format!("vertex input {s}{n} not supported")),
            };
        inputs.push(VertexInput {
            semantic,
            semantic_index: i.semantic_index,
            location: i.register,
            slot,
            offset,
            components,
        });
    }
    let state = resolve_state(&v.state, mv, target);
    Ok(PassLayout {
        dxbc: programs.iter().map(|p| p.dxbc.clone()).collect(),
        extra: v.extra.iter().map(|(s, _)| *s).collect(),
        cbuffers,
        textures,
        stages,
        inputs,
        state,
        state_source: v.state.clone(),
        target,
        light: None,
    })
}

/// A pass's fixed-function state for a material's values.
pub(crate) fn resolve_state(source: &Json, mv: &MaterialValues, target: PassTarget) -> PassState {
    let caster = matches!(target, PassTarget::Caster | PassTarget::Collector);
    let st = RenderState { json: source, mv };
    PassState {
        blend: st.blend(),
        write_mask: st.write_mask(),
        cull: match st.get(&["culling"]) as i32 {
            1 => Cull::Front,
            2 => Cull::Back,
            _ => Cull::None,
        },
        depth_write: st.get(&["zWrite"]) > 0.5,
        depth_compare: compare(st.get(&["zTest"]) as i32, true),
        stencil_front: st.face("stencilOpFront"),
        stencil_back: st.face("stencilOpBack"),
        stencil_read: st.get(&["stencilReadMask"]) as u32 as u8,
        stencil_write: st.get(&["stencilWriteMask"]) as u32 as u8,
        stencil_ref: st.get(&["stencilRef"]) as u32 & 0xff,
        // Reversed Z: Unity negates offsets.
        depth_bias: -(st.get(&["offsetUnits"]) as i32),
        slope_scale: -st.get(&["offsetFactor"]),
        alpha_to_coverage: !caster && st.get(&["alphaToMask"]) > 0.5,
    }
}

/// The material properties an `m_State` refers to (`[_Cull]`).
pub(crate) fn state_properties(source: &Json, out: &mut std::collections::BTreeSet<String>) {
    match source {
        Json::Object(o) => {
            if o.contains_key("val")
                && let Some(n) = o.get("name").and_then(Json::as_str)
                && !n.is_empty()
                && n != "<noninit>"
            {
                out.insert(n.to_string());
            }
            o.values().for_each(|v| state_properties(v, out));
        }
        Json::Array(a) => a.iter().for_each(|v| state_properties(v, out)),
        _ => {}
    }
}

/// `m_State` values with `[_Prop]` references resolved against the material.
struct RenderState<'a> {
    json: &'a Json,
    mv: &'a MaterialValues,
}

impl RenderState<'_> {
    fn get(&self, path: &[&str]) -> f32 {
        let mut o = self.json;
        for k in path {
            o = &o[*k];
        }
        let val = o["val"].as_f64().unwrap_or(0.0) as f32;
        match o["name"].as_str() {
            Some(n) if !n.is_empty() && n != "<noninit>" => self.mv.float(n).unwrap_or(val),
            _ => val,
        }
    }

    fn named(&self, path: &[&str]) -> bool {
        let mut o = self.json;
        for k in path {
            o = &o[*k];
        }
        o["name"]
            .as_str()
            .is_some_and(|n| !n.is_empty() && n != "<noninit>")
    }

    fn blend(&self) -> Option<[BlendComponent; 2]> {
        let g = |k: &str| self.get(&["rtBlend0", k]) as i32;
        let (src, dst, srca, dsta) = (
            g("srcBlend"),
            g("destBlend"),
            g("srcBlendAlpha"),
            g("destBlendAlpha"),
        );
        let (op, opa) = (g("blendOp"), g("blendOpAlpha"));
        if src == 1 && dst == 0 && srca == 1 && dsta == 0 && op == 0 && opa == 0 {
            return None;
        }
        let comp = |s: i32, d: i32, o: i32| {
            let op = blend_op(o);
            let minmax = matches!(op, BlendOp::Min | BlendOp::Max);
            BlendComponent {
                src: if minmax {
                    BlendFactor::One
                } else {
                    blend_factor(s)
                },
                dst: if minmax {
                    BlendFactor::One
                } else {
                    blend_factor(d)
                },
                op,
            }
        };
        Some([comp(src, dst, op), comp(srca, dsta, opa)])
    }

    /// Unity's `colMask` has red in bit 3 … alpha in bit 0; returned red in bit 0.
    fn write_mask(&self) -> u8 {
        let m = self.get(&["rtBlend0", "colMask"]) as u32;
        let mut w = 0;
        for (bit, c) in [(8, 1), (4, 2), (2, 4), (1, 8)] {
            if m & bit != 0 {
                w |= c;
            }
        }
        w
    }

    fn face(&self, key: &str) -> StencilFace {
        // The plain `stencilOp` applies to both faces unless per-face state is given.
        let k = if ["comp", "pass", "fail", "zFail"]
            .iter()
            .any(|f| self.named(&[key, f]))
        {
            key
        } else {
            "stencilOp"
        };
        StencilFace {
            compare: compare(self.get(&[k, "comp"]) as i32, false),
            fail: stencil_op(self.get(&[k, "fail"]) as i32),
            depth_fail: stencil_op(self.get(&[k, "zFail"]) as i32),
            pass: stencil_op(self.get(&[k, "pass"]) as i32),
        }
    }
}

fn blend_factor(f: i32) -> BlendFactor {
    use BlendFactor as B;
    match f {
        0 => B::Zero,
        2 => B::Dst,
        3 => B::Src,
        4 => B::OneMinusDst,
        5 => B::SrcAlpha,
        6 => B::OneMinusSrc,
        7 => B::DstAlpha,
        8 => B::OneMinusDstAlpha,
        9 => B::SrcAlphaSaturated,
        10 => B::OneMinusSrcAlpha,
        _ => B::One,
    }
}

fn blend_op(o: i32) -> BlendOp {
    match o {
        1 => BlendOp::Subtract,
        2 => BlendOp::ReverseSubtract,
        3 => BlendOp::Min,
        4 => BlendOp::Max,
        _ => BlendOp::Add,
    }
}

/// Unity `CompareFunction`; depth comparisons are flipped for reversed Z.
fn compare(c: i32, reversed: bool) -> Compare {
    use Compare as C;
    match (c, reversed) {
        (1, _) => C::Never,
        (2, false) | (5, true) => C::Less,
        (3, _) => C::Equal,
        (4, false) | (7, true) => C::LessEqual,
        (5, false) | (2, true) => C::Greater,
        (6, _) => C::NotEqual,
        (7, false) | (4, true) => C::GreaterEqual,
        _ => C::Always,
    }
}

fn stencil_op(o: i32) -> StencilOp {
    use StencilOp as S;
    match o {
        1 => S::Zero,
        2 => S::Replace,
        3 => S::IncrementClamp,
        4 => S::DecrementClamp,
        5 => S::Invert,
        6 => S::IncrementWrap,
        7 => S::DecrementWrap,
        _ => S::Keep,
    }
}
