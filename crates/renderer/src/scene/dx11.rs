//! The Direct3D 11 backend: the API VRChat on PC renders with.
//!
//! The compiled DXBC is used exactly as compiled: every constant buffer, texture and sampler
//! is bound at the register the shader declares (no patching), samplers are real sampler
//! states made from texture import settings, and vertex inputs are matched by semantic.

pub mod blit;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use shader_compiler::dxbc::ConstantBuffer;
use windows::Win32::Foundation::{FALSE, HMODULE, S_OK, TRUE};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, s};

use super::{
    CAMERA_DEPTH, CHANNEL_STRIDE, CHANNELS, COLLECTOR_INDICES, CameraTarget, Core, DEPTH_CASTERS,
    DYN_STRIDE, DraftFrame, DraftMode, Draw, FORWARD, Frame, IntegerKind, LIGHT_CASTERS, LightTex,
    MeshData, PassLayout, PassTarget, SHADOW_MAP, SamplerUse, Step, TexDim, TexSource, layout,
};
use crate::assets::TextureData;
use crate::gpu::{Filter, SamplerKey, Wrap};
use shader_compiler::unity::Stage;

/// A Direct3D 11 device and its immediate context.
pub struct D3d11 {
    /// Adapter name.
    pub adapter: String,
    device: ID3D11Device,
    /// The immediate context: not thread-safe, so every use locks it.
    ctx: Mutex<ID3D11DeviceContext>,
}

// SAFETY: `ID3D11Device` is free-threaded; the immediate context is only used under `ctx`'s
// lock.
unsafe impl Send for D3d11 {}
unsafe impl Sync for D3d11 {}

impl D3d11 {
    /// Opens the hardware adapter with the most dedicated video memory at feature level 11.0
    /// (shader model 5, what Unity's DX11 shaders target).
    pub fn new() -> Result<Self, String> {
        // SAFETY: plain DXGI/D3D11 calls with valid out pointers.
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("DXGI factory: {e}"))?;
            let mut best: Option<(IDXGIAdapter1, usize, String)> = None;
            let mut i = 0;
            while let Ok(a) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(d) = a.GetDesc1() else { continue };
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                if best
                    .as_ref()
                    .is_none_or(|(_, m, _)| d.DedicatedVideoMemory > *m)
                {
                    let end = d.Description.iter().position(|&c| c == 0).unwrap_or(128);
                    let name = String::from_utf16_lossy(&d.Description[..end]);
                    best = Some((a, d.DedicatedVideoMemory, name));
                }
            }
            let (adapter, _, name) = best.ok_or("no hardware adapter")?;
            let adapter = adapter.cast().map_err(err("adapter"))?;
            Self::open(name, Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)
        }
    }

    /// Windows' renderer that runs on the processor.
    fn software() -> Result<Self, String> {
        // SAFETY: WARP takes no adapter.
        unsafe { Self::open("WARP".into(), None, D3D_DRIVER_TYPE_WARP) }
    }

    /// # Safety
    /// `kind` is `D3D_DRIVER_TYPE_UNKNOWN` exactly when there is an adapter.
    unsafe fn open(
        name: String,
        adapter: Option<&IDXGIAdapter>,
        kind: D3D_DRIVER_TYPE,
    ) -> Result<Self, String> {
        let mut device = None;
        let mut ctx = None;
        // SAFETY: the caller's; valid out pointers.
        unsafe {
            D3D11CreateDevice(
                adapter,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
        }
        .map_err(|e| format!("D3D11 device: {e}"))?;
        Ok(D3d11 {
            adapter: name,
            device: device.ok_or("no device")?,
            ctx: Mutex::new(ctx.ok_or("no context")?),
        })
    }
}

fn err(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("D3D11 {what}: {e}")
}

/// The DXGI format a camera draws (and GrabPass copies) in.
fn camera_format(c: CameraTarget) -> DXGI_FORMAT {
    if c.hdr {
        DXGI_FORMAT_R16G16B16A16_FLOAT
    } else {
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
    }
}

struct Texture {
    _texture: ID3D11Resource,
    srv: ID3D11ShaderResourceView,
}

/// A program after the vertex one that only some passes have.
enum ExtraStage {
    Geometry(ID3D11GeometryShader),
    Hull(ID3D11HullShader),
    Domain(ID3D11DomainShader),
}

/// One stage's bindings as tables from register 0 (gaps `None`), so each kind binds with
/// one call.
#[derive(Default)]
struct StageBind {
    /// Constant buffer index per register.
    cbuffers: Vec<Option<usize>>,
    /// Texture slot per register.
    slots: Vec<Option<usize>>,
    /// The slots' views when no screen texture of their name is bound.
    textures: Vec<Option<ID3D11ShaderResourceView>>,
    samplers: Vec<Option<ID3D11SamplerState>>,
}

/// A stage's constant buffers by register.
type CbTable = Vec<Option<ID3D11Buffer>>;

/// `items` placed at their registers, gaps `None`.
fn table<T: Clone>(items: impl IntoIterator<Item = (u32, T)>) -> Vec<Option<T>> {
    let mut out: Vec<Option<T>> = Vec::new();
    for (r, x) in items {
        let r = r as usize;
        if out.len() <= r {
            out.resize(r + 1, None);
        }
        out[r] = Some(x);
    }
    out
}

struct PassDx {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input: Option<ID3D11InputLayout>,
    blend: ID3D11BlendState,
    depth: ID3D11DepthStencilState,
    raster: ID3D11RasterizerState,
    stencil_ref: u32,
    stages: Vec<StageBind>,
    /// Geometry, hull and domain programs.
    extra: Vec<ExtraStage>,
    /// Per texture slot: the pass's own view.
    textures: Vec<ID3D11ShaderResourceView>,
    texture_names: Vec<String>,
}

struct MeshDx {
    dynamic: ID3D11Buffer,
    /// Vertex buffers by slot: the skinned stream, then each channel (or its default).
    vbs: [Option<ID3D11Buffer>; 1 + CHANNELS],
    indices: ID3D11Buffer,
}

struct DrawDx {
    pass: usize,
    buffers: Vec<ID3D11Buffer>,
    /// `buffers` per stage, by register.
    tables: Vec<CbTable>,
}

/// A 2D texture with the views it is used through.
struct Target {
    texture: ID3D11Texture2D,
    rtv: Option<ID3D11RenderTargetView>,
    dsv: Option<ID3D11DepthStencilView>,
    srv: Option<ID3D11ShaderResourceView>,
}

struct Targets {
    size: (u32, u32),
    color: Target,
    resolve: Target,
    output: Option<Target>,
    depth: Target,
    depth1: Target,
    camera_depth: Target,
    screen_shadow: Target,
    grabs: HashMap<String, Target>,
}

impl Targets {
    /// A screen texture shaders read by `name`.
    fn view(&self, name: &str) -> Option<&ID3D11ShaderResourceView> {
        match name {
            CAMERA_DEPTH => self.camera_depth.srv.as_ref(),
            SHADOW_MAP => self.screen_shadow.srv.as_ref(),
            n => self.grabs.get(n).and_then(|t| t.srv.as_ref()),
        }
    }
}

struct CollectorDx {
    dynamic: ID3D11Buffer,
    channels: Vec<ID3D11Buffer>,
    indices: ID3D11Buffer,
    buffers: [Vec<ID3D11Buffer>; 2],
}

/// Full-screen helper passes (HLSL compiled on first use).
struct Helpers {
    vs: ID3D11VertexShader,
    blit: ID3D11PixelShader,
    depth_copy: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    no_depth: ID3D11DepthStencilState,
    write_depth: ID3D11DepthStencilState,
    opaque: ID3D11BlendState,
    no_color: ID3D11BlendState,
}

const HELPERS_HLSL: &str = r#"
Texture2D<float4> color_src : register(t0);
Texture2D<float> depth_src : register(t0);
float4 vs(uint i : SV_VertexID) : SV_Position {
    float2 xy = float2((i << 1) & 2, i & 2);
    return float4(xy * 2.0 - 1.0, 0.0, 1.0);
}
float4 blit(float4 p : SV_Position) : SV_Target { return color_src.Load(int3(p.xy, 0)); }
float depth_copy(float4 p : SV_Position) : SV_Depth { return depth_src.Load(int3(p.xy, 0)); }
"#;

const DRAFT_HLSL: &str = r#"
cbuffer Frame : register(b0) { float4x4 vp; float4 light_dir; float4 light_color; float4 ambient; };
cbuffer Item : register(b1) { float4x4 model; float4 color; float4 st; float4 params; };
Texture2D tex : register(t0);
SamplerState samp : register(s0);
struct VsOut { float4 pos : SV_Position; float3 normal : NORMAL; float2 uv : TEXCOORD0; };
VsOut vs(float3 pos : POSITION, float3 normal : NORMAL, float2 uv : TEXCOORD0) {
    VsOut o;
    float4 world = mul(model, float4(pos, 1.0));
    o.pos = mul(vp, world);
    o.normal = mul(model, float4(normal, 0.0)).xyz;
    o.uv = uv * st.xy + st.zw;
    return o;
}
float4 ps(VsOut i) : SV_Target {
    float4 albedo = tex.Sample(samp, i.uv) * color;
    if (params.x >= 0.0 && albedo.a < params.x) discard;
    float3 n = i.normal;
    float len = length(n);
    float lit = 1.0;
    if (len > 1e-5) {
        n = n / len;
        // Both faces lit as their visible side (double-sided cloth, flipped normals).
        lit = abs(dot(n, light_dir.xyz)) * 0.6 + 0.4;
    }
    float3 rgb = albedo.rgb * (ambient.rgb + light_color.rgb * lit);
    return float4(rgb, albedo.a);
}
"#;

struct DraftDx {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input: ID3D11InputLayout,
    raster: ID3D11RasterizerState,
    /// By mode: (blend, depth).
    states: HashMap<DraftMode, (ID3D11BlendState, ID3D11DepthStencilState)>,
    sampler: ID3D11SamplerState,
    white: Texture,
    frame: ID3D11Buffer,
    /// Per (renderer, slot, material): uniforms and what they last held.
    items: HashMap<(usize, usize, usize), (ID3D11Buffer, Vec<u8>)>,
    targets: Option<((u32, u32), Target, Target)>,
}

/// GPU timestamps between passes.
struct Profile {
    disjoint: ID3D11Query,
    stamps: Vec<ID3D11Query>,
    labels: Vec<&'static str>,
}

pub(crate) struct Dx11 {
    dev: Arc<D3d11>,
    camera: CameraTarget,
    textures: HashMap<String, Texture>,
    light: [Option<Texture>; 2],
    defaults: HashMap<([u8; 4], TexDim), Texture>,
    /// 1×1 textures of zeros, by `DXGI_FORMAT`.
    empty: HashMap<i32, Texture>,
    samplers: HashMap<SamplerKey, ID3D11SamplerState>,
    comparison: ID3D11SamplerState,
    passes: Vec<PassDx>,
    meshes: Vec<MeshDx>,
    channel_defaults: Vec<ID3D11Buffer>,
    draws: [Vec<DrawDx>; 3],
    targets: Option<Targets>,
    shadow: Option<(u32, Target)>,
    collector: Option<CollectorDx>,
    helpers: Option<Helpers>,
    draft: Option<DraftDx>,
    event: ID3D11Query,
    profile: Option<Profile>,
    /// Output copies for the CPU: [blocking reads, reads polled across frames].
    readbacks: [Option<Readback>; 2],
}

/// A staging copy of the output and the query that says when it has landed.
struct Readback {
    staging: ID3D11Texture2D,
    size: (u32, u32),
    done: ID3D11Query,
    pending: bool,
}

impl Dx11 {
    pub fn new(dev: Arc<D3d11>, camera: CameraTarget) -> Result<Self, String> {
        let d = &dev.device;
        // Shadow maps: linear comparison, reversed Z.
        let comparison = sampler(
            d,
            &D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_GREATER_EQUAL,
                MaxLOD: 32.0,
                ..Default::default()
            },
        )?;
        let event = query(d, D3D11_QUERY_EVENT)?;
        Ok(Dx11 {
            camera,
            textures: HashMap::new(),
            light: [None, None],
            defaults: HashMap::new(),
            empty: HashMap::new(),
            samplers: HashMap::new(),
            comparison,
            passes: Vec::new(),
            meshes: Vec::new(),
            channel_defaults: Vec::new(),
            draws: Default::default(),
            targets: None,
            shadow: None,
            collector: None,
            helpers: None,
            draft: None,
            event,
            profile: None,
            readbacks: [None, None],
            dev,
        })
    }

    pub fn upload_texture(&mut self, guid: &str, t: &TextureData) -> Result<(), String> {
        let tex = upload_texture(&self.dev.device, t)?;
        self.textures.insert(guid.to_string(), tex);
        Ok(())
    }

    pub fn channel_defaults(&mut self, most: usize) -> Result<(), String> {
        self.channel_defaults = [[1.0f32; 4], [0.0, 0.0, 0.0, 1.0]]
            .iter()
            .map(|v| {
                let one: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
                immutable_buffer(
                    &self.dev.device,
                    &one.repeat(most),
                    D3D11_BIND_VERTEX_BUFFER,
                )
            })
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    pub fn add_mesh(&mut self, m: &MeshData) -> Result<(), String> {
        let d = &self.dev.device;
        let dynamic = buffer(
            d,
            (m.vertex_count as u64 * DYN_STRIDE).max(4) as u32,
            D3D11_BIND_VERTEX_BUFFER,
        )?;
        let mut vbs: [Option<ID3D11Buffer>; 1 + CHANNELS] = Default::default();
        vbs[0] = Some(dynamic.clone());
        for (c, b) in m.channels.iter().enumerate() {
            vbs[1 + c] = Some(match b {
                Some(b) => immutable_buffer(d, b, D3D11_BIND_VERTEX_BUFFER)?,
                None => self.channel_defaults[usize::from(c > 0)].clone(),
            });
        }
        let indices = immutable_buffer(d, &m.indices, D3D11_BIND_INDEX_BUFFER)?;
        self.meshes.push(MeshDx {
            dynamic,
            vbs,
            indices,
        });
        Ok(())
    }

    pub fn write_vertices(&mut self, renderer: usize, bytes: &[u8]) {
        let ctx = self.dev.ctx.lock().unwrap();
        // SAFETY: the buffer holds exactly the mesh's vertices, which `bytes` has.
        unsafe {
            ctx.UpdateSubresource(
                &self.meshes[renderer].dynamic,
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            );
        }
    }

    fn sampler(&mut self, key: SamplerKey) -> Result<ID3D11SamplerState, String> {
        if let Some(s) = self.samplers.get(&key) {
            return Ok(s.clone());
        }
        let addr = |w: Wrap| match w {
            Wrap::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
            Wrap::Clamp => D3D11_TEXTURE_ADDRESS_CLAMP,
            Wrap::Mirror => D3D11_TEXTURE_ADDRESS_MIRROR,
        };
        // As the D3D12 palette: Unity on D3D11 switches any non-point sampler with anisotropy
        // to D3D11_FILTER_ANISOTROPIC, which also filters between mips.
        let lin = key.filter != Filter::Point;
        let aniso = if lin { key.aniso.clamp(1, 16) } else { 1 };
        let filter = if aniso > 1 {
            D3D11_FILTER_ANISOTROPIC
        } else if key.filter == Filter::Trilinear {
            D3D11_FILTER_MIN_MAG_MIP_LINEAR
        } else if lin {
            D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT
        } else {
            D3D11_FILTER_MIN_MAG_MIP_POINT
        };
        let s = sampler(
            &self.dev.device,
            &D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: addr(key.wrap[0]),
                AddressV: addr(key.wrap[1]),
                AddressW: addr(key.wrap[0]),
                MaxAnisotropy: u32::from(aniso),
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: 32.0,
                ..Default::default()
            },
        )?;
        self.samplers.insert(key, s.clone());
        Ok(s)
    }

    fn view_of(
        &mut self,
        source: &TexSource,
        dim: TexDim,
    ) -> Result<ID3D11ShaderResourceView, String> {
        let d = &self.dev.device;
        Ok(match source {
            TexSource::Asset(g) => self.textures[g].srv.clone(),
            TexSource::Light(t) => {
                let i = match t {
                    LightTex::Atten => 0,
                    LightTex::Cookie => 1,
                };
                if self.light[i].is_none() {
                    let (size, data) = super::light_texture_data(*t);
                    self.light[i] = Some(rgba_texture(d, size, &data, TexDim::D2)?);
                }
                self.light[i].as_ref().expect("made above").srv.clone()
            }
            TexSource::Default(rgba) => {
                if let std::collections::hash_map::Entry::Vacant(e) =
                    self.defaults.entry((*rgba, dim))
                {
                    let layers = match dim {
                        TexDim::Cube | TexDim::CubeArray => 6,
                        _ => 1,
                    };
                    let data: Vec<u8> = (0..layers).flat_map(|_| *rgba).collect();
                    e.insert(rgba_texture(d, (1, 1), &data, dim)?);
                }
                self.defaults[&(*rgba, dim)].srv.clone()
            }
            TexSource::NoDepth => {
                // 0 is the far plane with reversed Z.
                self.empty_view(DXGI_FORMAT_R32_FLOAT)?
            }
            TexSource::NoIntegers(IntegerKind::Signed) => self.empty_view(DXGI_FORMAT_R32_SINT)?,
            TexSource::NoIntegers(IntegerKind::Unsigned) => {
                self.empty_view(DXGI_FORMAT_R32_UINT)?
            }
        })
    }

    /// A 1×1 texture of zeros in a format with four bytes per texel.
    fn empty_view(&mut self, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView, String> {
        if let Some(t) = self.empty.get(&format.0) {
            return Ok(t.srv.clone());
        }
        let d = &self.dev.device;
        let bind = D3D11_BIND_SHADER_RESOURCE;
        let t = texture2d(d, (1, 1), format, 1, bind, Some(&[0; 4]))?;
        let srv = srv(d, &t, None)?;
        let made = Texture {
            srv: srv.clone(),
            _texture: t.cast().map_err(err("texture"))?,
        };
        self.empty.insert(format.0, made);
        Ok(srv)
    }

    /// Creates the shaders and state objects of one laid-out pass; returns its id.
    pub fn build_pass(&mut self, l: &PassLayout) -> Result<usize, String> {
        let dev = self.dev.clone();
        let d = &dev.device;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: valid DXBC slices and out pointers.
        unsafe {
            d.CreateVertexShader(&l.dxbc[0], None, Some(&mut vs))
                .map_err(err("vertex shader"))?;
            d.CreatePixelShader(&l.dxbc[1], None, Some(&mut ps))
                .map_err(err("pixel shader"))?;
        }
        let mut extra = Vec::new();
        for (stage, code) in l.extra.iter().zip(&l.dxbc[2..]) {
            // SAFETY: as above.
            unsafe {
                extra.push(match stage {
                    Stage::Geometry => {
                        let mut s = None;
                        d.CreateGeometryShader(code, None, Some(&mut s))
                            .map_err(err("geometry shader"))?;
                        ExtraStage::Geometry(s.ok_or("no geometry shader")?)
                    }
                    Stage::Hull => {
                        let mut s = None;
                        d.CreateHullShader(code, None, Some(&mut s))
                            .map_err(err("hull shader"))?;
                        ExtraStage::Hull(s.ok_or("no hull shader")?)
                    }
                    Stage::Domain => {
                        let mut s = None;
                        d.CreateDomainShader(code, None, Some(&mut s))
                            .map_err(err("domain shader"))?;
                        ExtraStage::Domain(s.ok_or("no domain shader")?)
                    }
                    Stage::Vertex | Stage::Fragment => unreachable!("the first two programs"),
                });
            }
        }
        let elements: Vec<D3D11_INPUT_ELEMENT_DESC> = l
            .inputs
            .iter()
            .map(|i| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: semantic(i.semantic),
                SemanticIndex: i.semantic_index,
                Format: if i.components == 3 {
                    DXGI_FORMAT_R32G32B32_FLOAT
                } else {
                    DXGI_FORMAT_R32G32B32A32_FLOAT
                },
                InputSlot: i.slot,
                AlignedByteOffset: i.offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            })
            .collect();
        let input = if elements.is_empty() {
            None
        } else {
            let mut il = None;
            // SAFETY: valid element descriptions and shader bytecode.
            unsafe {
                d.CreateInputLayout(&elements, &l.dxbc[0], Some(&mut il))
                    .map_err(err("input layout"))?;
            }
            il
        };
        let st = &l.state;
        let mut blend = D3D11_BLEND_DESC {
            AlphaToCoverageEnable: st.alpha_to_coverage.into(),
            IndependentBlendEnable: FALSE,
            RenderTarget: Default::default(),
        };
        blend.RenderTarget[0] = match st.blend {
            Some([c, a]) => D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: TRUE,
                SrcBlend: blend_factor(c.src, false),
                DestBlend: blend_factor(c.dst, false),
                BlendOp: blend_op(c.op),
                SrcBlendAlpha: blend_factor(a.src, true),
                DestBlendAlpha: blend_factor(a.dst, true),
                BlendOpAlpha: blend_op(a.op),
                RenderTargetWriteMask: st.write_mask,
            },
            None => D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: FALSE,
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_ZERO,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_ZERO,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: st.write_mask,
            },
        };
        let collector = matches!(l.target, PassTarget::Collector);
        let face = |f: layout::StencilFace| D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: stencil_op(f.fail),
            StencilDepthFailOp: stencil_op(f.depth_fail),
            StencilPassOp: stencil_op(f.pass),
            StencilFunc: compare(f.compare),
        };
        let ignore = |f: layout::StencilFace| {
            f.compare == layout::Compare::Always
                && [f.fail, f.depth_fail, f.pass]
                    .iter()
                    .all(|o| *o == layout::StencilOp::Keep)
        };
        let stencil = !(ignore(st.stencil_front) && ignore(st.stencil_back))
            && (st.stencil_read != 0 || st.stencil_write != 0);
        let depth = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: (!collector
                && (st.depth_compare != layout::Compare::Always || st.depth_write))
                .into(),
            DepthWriteMask: if st.depth_write {
                D3D11_DEPTH_WRITE_MASK_ALL
            } else {
                D3D11_DEPTH_WRITE_MASK_ZERO
            },
            DepthFunc: compare(st.depth_compare),
            StencilEnable: (!collector && stencil).into(),
            StencilReadMask: st.stencil_read,
            StencilWriteMask: st.stencil_write,
            FrontFace: face(st.stencil_front),
            BackFace: face(st.stencil_back),
        };
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: match st.cull {
                layout::Cull::None => D3D11_CULL_NONE,
                layout::Cull::Front => D3D11_CULL_FRONT,
                layout::Cull::Back => D3D11_CULL_BACK,
            },
            // Unity's front faces wind clockwise on screen; every pass draws into a flipped
            // render texture, which mirrors that.
            FrontCounterClockwise: TRUE,
            DepthBias: st.depth_bias,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: st.slope_scale,
            DepthClipEnable: TRUE,
            ScissorEnable: FALSE,
            MultisampleEnable: FALSE,
            AntialiasedLineEnable: FALSE,
        };
        let textures: Vec<ID3D11ShaderResourceView> = l
            .textures
            .iter()
            .map(|t| self.view_of(&t.source, t.dim))
            .collect::<Result<_, _>>()?;
        let mut stages = Vec::new();
        for s in &l.stages {
            let mut samplers = Vec::new();
            for (r, u) in &s.samplers {
                let state = match u {
                    SamplerUse::Comparison => self.comparison.clone(),
                    SamplerUse::State(k) => self.sampler(*k)?,
                };
                samplers.push((*r, state));
            }
            stages.push(StageBind {
                cbuffers: table(s.cbuffers.iter().map(|&(r, i)| (r, i as usize))),
                slots: table(s.textures.iter().map(|&(r, i)| (r, i as usize))),
                textures: table(
                    (s.textures.iter()).map(|&(r, i)| (r, textures[i as usize].clone())),
                ),
                samplers: table(samplers),
            });
        }
        self.passes.push(PassDx {
            vs: vs.ok_or("no vertex shader")?,
            ps: ps.ok_or("no pixel shader")?,
            input,
            blend: blend_state(d, &blend)?,
            depth: depth_state(d, &depth)?,
            raster: raster_state(d, &raster)?,
            stencil_ref: st.stencil_ref,
            stages,
            extra,
            textures,
            texture_names: l.texture_names().map(str::to_string).collect(),
        });
        Ok(self.passes.len() - 1)
    }

    pub fn add_draw(&mut self, core: &Core, list: usize, d: &Draw) {
        let pass = core.pass(list, d);
        let buffers = pass
            .layout
            .cbuffers
            .iter()
            .map(|cb| buffer(&self.dev.device, cb_size(cb), D3D11_BIND_CONSTANT_BUFFER))
            .collect::<Result<Vec<_>, _>>()
            .expect("constant buffer");
        let p = &self.passes[pass.id];
        let tables = (p.stages.iter())
            .map(|s| {
                let of = |k: &Option<usize>| k.map(|k| buffers[k].clone());
                s.cbuffers.iter().map(of).collect()
            })
            .collect();
        self.draws[list].push(DrawDx {
            pass: pass.id,
            buffers,
            tables,
        });
    }

    /// Binds draw `i` of `list` (its pass, constant buffers, textures, samplers, vertex and
    /// index buffers) and draws it. `bound` is the pass bound by the previous draw (`None`
    /// after anything else changed the pipeline); its shaders, states, textures and samplers
    /// are not bound again.
    fn record(
        &self,
        ctx: &ID3D11DeviceContext,
        core: &Core,
        list: usize,
        i: usize,
        camera_depth: bool,
        bound: &mut Option<usize>,
    ) {
        let d = &core.draws[list][i];
        let g = &self.draws[list][i];
        let p = &self.passes[g.pass];
        let m = &self.meshes[d.renderer];
        let (first, count, base) = core.renderers[d.renderer].submeshes[d.submesh];
        let screen = |name: &str| {
            self.targets
                .as_ref()
                .filter(|_| camera_depth || name != CAMERA_DEPTH)
                .and_then(|t| t.view(name))
                .cloned()
        };
        // SAFETY: every object belongs to this device; slices outlive the calls.
        unsafe {
            if *bound != Some(g.pass) {
                self.bind_pass(ctx, p, &screen);
                *bound = Some(g.pass);
            }
            bind_cbuffers(ctx, &g.tables);
            ctx.IASetVertexBuffers(
                0,
                m.vbs.len() as u32,
                Some(m.vbs.as_ptr()),
                Some(STRIDES.as_ptr()),
                Some([0u32; 1 + CHANNELS].as_ptr()),
            );
            ctx.IASetIndexBuffer(&m.indices, DXGI_FORMAT_R32_UINT, 0);
            if p.extra.is_empty() {
                ctx.DrawIndexed(count, first, base);
            } else {
                self.draw_extra(ctx, p, &g.tables, &screen, (count, first, base));
            }
        }
    }

    /// Draws with a pass's geometry or tessellation programs, and leaves the pipeline without
    /// them, as every other draw expects it.
    ///
    /// # Safety
    /// [`Self::bind_pass`] and the mesh are bound; `tables` belong to this device.
    unsafe fn draw_extra(
        &self,
        ctx: &ID3D11DeviceContext,
        p: &PassDx,
        tables: &[CbTable],
        screen: &dyn Fn(&str) -> Option<ID3D11ShaderResourceView>,
        (count, first, base): (u32, u32, i32),
    ) {
        // SAFETY: the caller's.
        unsafe {
            for ((e, s), cb) in p.extra.iter().zip(&p.stages[2..]).zip(&tables[2..]) {
                let mut tex = s.textures.clone();
                for (r, slot) in s.slots.iter().enumerate() {
                    if let Some(v) = slot.and_then(|k| screen(&p.texture_names[k])) {
                        tex[r] = Some(v);
                    }
                }
                let some = |n: usize| n != 0;
                macro_rules! bind {
                    ($shader:expr, $set:ident, $cb:ident, $tex:ident, $smp:ident) => {{
                        ctx.$set($shader, None);
                        if some(cb.len()) {
                            ctx.$cb(0, Some(cb));
                        }
                        if some(tex.len()) {
                            ctx.$tex(0, Some(&tex));
                        }
                        if some(s.samplers.len()) {
                            ctx.$smp(0, Some(&s.samplers));
                        }
                    }};
                }
                match e {
                    ExtraStage::Geometry(x) => bind!(
                        x,
                        GSSetShader,
                        GSSetConstantBuffers,
                        GSSetShaderResources,
                        GSSetSamplers
                    ),
                    ExtraStage::Hull(x) => {
                        ctx.IASetPrimitiveTopology(
                            D3D_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST,
                        );
                        bind!(
                            x,
                            HSSetShader,
                            HSSetConstantBuffers,
                            HSSetShaderResources,
                            HSSetSamplers
                        )
                    }
                    ExtraStage::Domain(x) => bind!(
                        x,
                        DSSetShader,
                        DSSetConstantBuffers,
                        DSSetShaderResources,
                        DSSetSamplers
                    ),
                }
            }
            ctx.DrawIndexed(count, first, base);
            ctx.GSSetShader(None, None);
            ctx.HSSetShader(None, None);
            ctx.DSSetShader(None, None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
    }

    /// Sets a pass's shaders, states, textures and samplers; `screen` gives screen textures
    /// by name (bound over the pass's own view of that slot).
    unsafe fn bind_pass(
        &self,
        ctx: &ID3D11DeviceContext,
        p: &PassDx,
        screen: &dyn Fn(&str) -> Option<ID3D11ShaderResourceView>,
    ) {
        // SAFETY: the caller's.
        unsafe {
            ctx.VSSetShader(&p.vs, None);
            ctx.PSSetShader(&p.ps, None);
            ctx.IASetInputLayout(p.input.as_ref());
            ctx.OMSetBlendState(&p.blend, None, u32::MAX);
            ctx.OMSetDepthStencilState(&p.depth, p.stencil_ref);
            ctx.RSSetState(&p.raster);
            for (si, s) in p.stages.iter().take(2).enumerate() {
                let (vs, tex, smp) = (si == 0, &s.textures[..], &s.samplers[..]);
                if !tex.is_empty() {
                    if vs {
                        ctx.VSSetShaderResources(0, Some(tex));
                    } else {
                        ctx.PSSetShaderResources(0, Some(tex));
                    }
                }
                for (r, slot) in s.slots.iter().enumerate() {
                    let Some(v) = slot.and_then(|k| screen(&p.texture_names[k])) else {
                        continue;
                    };
                    let v = [Some(v)];
                    if vs {
                        ctx.VSSetShaderResources(r as u32, Some(&v));
                    } else {
                        ctx.PSSetShaderResources(r as u32, Some(&v));
                    }
                }
                if !smp.is_empty() {
                    if vs {
                        ctx.VSSetSamplers(0, Some(smp));
                    } else {
                        ctx.PSSetSamplers(0, Some(smp));
                    }
                }
            }
        }
    }

    pub fn draw(&mut self, core: &Core, frame: Frame) {
        let dev = self.dev.clone();
        let ctx_guard = dev.ctx.lock().unwrap();
        let ctx = &*ctx_guard;
        let d = &dev.device;
        let (w, h) = frame.size;
        if self.targets.as_ref().is_none_or(|t| t.size != frame.size) {
            self.targets = Some(
                make_targets(d, frame.size, &core.grab_names, self.camera).expect("render targets"),
            );
        }
        // SAFETY: D3D11 calls on objects of this device, under the context lock.
        unsafe {
            ctx.ClearState();
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
        if let Some(p) = &mut self.profile {
            p.labels.clear();
            // SAFETY: as above.
            unsafe { ctx.Begin(&p.disjoint) };
        }
        mark(&mut self.profile, ctx, "start");
        // Constant buffers whose bytes changed.
        for (list, i, k, mut b) in frame.fills {
            let size = (b.len().div_ceil(16) * 16).max(16);
            b.resize(size, 0);
            // SAFETY: `b` is the buffer's whole size.
            unsafe {
                ctx.UpdateSubresource(
                    &self.draws[list][i].buffers[k],
                    0,
                    None,
                    b.as_ptr().cast(),
                    0,
                    0,
                )
            };
        }
        mark(&mut self.profile, ctx, "constant buffers");
        let viewport = |w: u32, h: u32| D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: w as f32,
            Height: h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        if self.helpers.is_none() {
            self.helpers = Some(Helpers::new(d).expect("helper shaders"));
        }
        let t = self.targets.as_ref().expect("made above");
        if frame.camera_depth {
            let dsv = t.depth1.dsv.as_ref().expect("depth");
            // SAFETY: as above.
            unsafe {
                ctx.RSSetViewports(Some(&[viewport(w, h)]));
                ctx.OMSetRenderTargets(None, dsv);
                ctx.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0, 0.0, 0);
            }
            let mut bound = None;
            for &i in &frame.casters[1] {
                self.record(ctx, core, DEPTH_CASTERS, i, frame.camera_depth, &mut bound);
            }
            // `_CameraDepthTexture`: the prepass depth copied into a sampleable format.
            let hp = self.helpers.as_ref().expect("made above");
            let dst = t.camera_depth.dsv.as_ref().expect("depth");
            // SAFETY: as above.
            unsafe {
                ctx.OMSetRenderTargets(None, dst);
                ctx.ClearDepthStencilView(dst, D3D11_CLEAR_DEPTH.0, 0.0, 0);
                ctx.PSSetShaderResources(0, Some(std::slice::from_ref(&t.depth1.srv)));
                hp.full_screen(ctx, &hp.depth_copy, &hp.write_depth, &hp.no_color);
                ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
        mark(&mut self.profile, ctx, "depth prepass");
        let t = self.targets.as_ref().expect("made above");
        let shadow_rtv = t.screen_shadow.rtv.clone().expect("rtv");
        match &frame.shadow {
            Some(s) => {
                if self.shadow.as_ref().is_none_or(|m| m.0 != s.resolution) {
                    let map =
                        depth_target(d, (s.resolution, s.resolution), 1, true).expect("shadow map");
                    self.shadow = Some((s.resolution, map));
                }
                let map = &self.shadow.as_ref().expect("made above").1;
                let dsv = map.dsv.as_ref().expect("depth");
                // SAFETY: as above.
                unsafe {
                    ctx.RSSetViewports(Some(&[viewport(s.resolution, s.resolution)]));
                    ctx.OMSetRenderTargets(None, dsv);
                    ctx.ClearDepthStencilView(
                        dsv,
                        D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                        0.0,
                        0,
                    );
                }
                let mut bound = None;
                for &i in &frame.casters[LIGHT_CASTERS] {
                    self.record(ctx, core, LIGHT_CASTERS, i, frame.camera_depth, &mut bound);
                }
                mark(&mut self.profile, ctx, "shadow map");
                // SAFETY: as above.
                unsafe {
                    ctx.OMSetRenderTargets(Some(&[Some(shadow_rtv.clone())]), None);
                    ctx.ClearRenderTargetView(&shadow_rtv, &[1.0; 4]);
                }
                if let Some((variant, cbs)) = &s.collector {
                    let pass = core.collector[*variant].as_ref().expect("laid out");
                    self.collect(ctx, d, pass.id, *variant, cbs, &s.quad, (w, h));
                }
            }
            None => {
                // No shadows: fully lit.
                // SAFETY: as above.
                unsafe { ctx.ClearRenderTargetView(&shadow_rtv, &[1.0; 4]) };
            }
        }
        mark(&mut self.profile, ctx, "screen shadows");

        let t = self.targets.as_ref().expect("made above");
        let rtv = t.color.rtv.clone().expect("rtv");
        let dsv = t.depth.dsv.clone().expect("dsv");
        let resolve = |ctx: &ID3D11DeviceContext| {
            // SAFETY: as above; same size and format.
            unsafe {
                if self.camera.msaa > 1 {
                    ctx.ResolveSubresource(
                        &t.resolve.texture,
                        0,
                        &t.color.texture,
                        0,
                        camera_format(self.camera),
                    );
                } else {
                    ctx.CopyResource(&t.resolve.texture, &t.color.texture);
                }
            }
        };
        // SAFETY: as above.
        unsafe {
            ctx.RSSetViewports(Some(&[viewport(w, h)]));
            // Unbind the screen shadows from the output merger before reading them.
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), &dsv);
            let bg = frame.background.map(|c| c as f32);
            ctx.ClearRenderTargetView(&rtv, &bg);
            ctx.ClearDepthStencilView(&dsv, D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0, 0.0, 0);
        }
        for step in &frame.steps {
            match step {
                Step::Draws(list) => {
                    // A grab copy in between leaves the bindings alone, but the copied texture
                    // must be bound again: start over each step.
                    let mut bound = None;
                    for &i in list {
                        self.record(ctx, core, FORWARD, i, frame.camera_depth, &mut bound);
                    }
                    resolve(ctx);
                }
                Step::Grab(name) => {
                    // SAFETY: as above; same size and format.
                    unsafe { ctx.CopyResource(&t.grabs[name].texture, &t.resolve.texture) };
                }
            }
        }
        mark(&mut self.profile, ctx, "forward passes and grabs");
        let t = self.targets.as_ref().expect("made above");
        // HDR: the intermediate is blitted into the 8-bit sRGB output (a plain copy: the
        // hardware sRGB-encodes the written value).
        if let Some(out) = &t.output {
            let hp = self.helpers.as_ref().expect("made above");
            // SAFETY: as above.
            unsafe {
                ctx.OMSetRenderTargets(Some(std::slice::from_ref(&out.rtv)), None);
                ctx.PSSetShaderResources(0, Some(std::slice::from_ref(&t.resolve.srv)));
                hp.full_screen(ctx, &hp.blit, &hp.no_depth, &hp.opaque);
                ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
        mark(&mut self.profile, ctx, "output");
        if let Some(p) = &self.profile {
            // SAFETY: as above.
            unsafe { ctx.End(&p.disjoint) };
        }
        // SAFETY: as above.
        unsafe { ctx.Flush() };
    }

    /// Draws the shadow collector into the bound screen-space shadow map.
    #[allow(clippy::too_many_arguments)]
    fn collect(
        &mut self,
        ctx: &ID3D11DeviceContext,
        d: &ID3D11Device,
        pass_id: usize,
        variant: usize,
        cbs: &[Vec<u8>],
        quad: &[Vec<u8>; 3],
        (w, h): (u32, u32),
    ) {
        if self.collector.is_none() {
            let idx: Vec<u8> = COLLECTOR_INDICES
                .iter()
                .flat_map(|i| i.to_le_bytes())
                .collect();
            self.collector = Some(CollectorDx {
                dynamic: buffer(d, 4 * DYN_STRIDE as u32, D3D11_BIND_VERTEX_BUFFER)
                    .expect("buffer"),
                channels: (0..CHANNELS)
                    .map(|_| {
                        buffer(d, 4 * CHANNEL_STRIDE as u32, D3D11_BIND_VERTEX_BUFFER)
                            .expect("buffer")
                    })
                    .collect(),
                indices: immutable_buffer(d, &idx, D3D11_BIND_INDEX_BUFFER).expect("buffer"),
                buffers: [Vec::new(), Vec::new()],
            });
        }
        let c = self.collector.as_mut().expect("made above");
        if c.buffers[variant].is_empty() {
            c.buffers[variant] = cbs
                .iter()
                .map(|b| {
                    buffer(
                        d,
                        (b.len().div_ceil(16) * 16).max(16) as u32,
                        D3D11_BIND_CONSTANT_BUFFER,
                    )
                    .expect("buffer")
                })
                .collect();
        }
        let c = self.collector.as_ref().expect("made above");
        let p = &self.passes[pass_id];
        let t = self.targets.as_ref().expect("made before");
        let map = &self.shadow.as_ref().expect("made before").1;
        let screen = |name: &str| match name {
            SHADOW_MAP => map.srv.clone(),
            CAMERA_DEPTH => t.camera_depth.srv.clone(),
            _ => None,
        };
        // SAFETY: D3D11 calls on objects of this device; data sized to the buffers.
        unsafe {
            ctx.UpdateSubresource(&c.dynamic, 0, None, quad[0].as_ptr().cast(), 0, 0);
            ctx.UpdateSubresource(&c.channels[1], 0, None, quad[1].as_ptr().cast(), 0, 0);
            ctx.UpdateSubresource(&c.channels[2], 0, None, quad[2].as_ptr().cast(), 0, 0);
            for (buf, bytes) in c.buffers[variant].iter().zip(cbs) {
                let mut padded = bytes.clone();
                padded.resize((bytes.len().div_ceil(16) * 16).max(16), 0);
                ctx.UpdateSubresource(buf, 0, None, padded.as_ptr().cast(), 0, 0);
            }
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            self.bind_pass(ctx, p, &screen);
            let tables: [Vec<Option<ID3D11Buffer>>; 2] = std::array::from_fn(|si| {
                p.stages[si]
                    .cbuffers
                    .iter()
                    .map(|k| k.map(|k| c.buffers[variant][k].clone()))
                    .collect()
            });
            bind_cbuffers(ctx, &tables);
            let vbs: Vec<Option<ID3D11Buffer>> = std::iter::once(Some(c.dynamic.clone()))
                .chain(c.channels.iter().map(|b| Some(b.clone())))
                .collect();
            ctx.IASetVertexBuffers(
                0,
                vbs.len() as u32,
                Some(vbs.as_ptr()),
                Some(STRIDES.as_ptr()),
                Some([0u32; 1 + CHANNELS].as_ptr()),
            );
            ctx.IASetIndexBuffer(&c.indices, DXGI_FORMAT_R32_UINT, 0);
            ctx.DrawIndexed(6, 0, 0);
            // The shadow map and camera depth go back to being depth targets next frame.
            ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None, None, None]));
        }
    }

    pub fn draw_draft(&mut self, core: &Core, f: &DraftFrame) {
        let dev = self.dev.clone();
        let ctx_guard = dev.ctx.lock().unwrap();
        let ctx = &*ctx_guard;
        let d = &dev.device;
        if self.draft.is_none() {
            self.draft = Some(DraftDx::new(d).expect("draft shaders"));
        }
        let dr = self.draft.as_mut().expect("made above");
        if dr.targets.as_ref().is_none_or(|(s, _, _)| *s != f.size) {
            let color = color_target(d, f.size, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, 1, false)
                .expect("draft target");
            let depth = depth_target(d, f.size, 1, false).expect("draft depth");
            dr.targets = Some((f.size, color, depth));
        }
        for it in &f.items {
            let e = dr.items.entry(it.key).or_insert_with(|| {
                (
                    buffer(d, 112, D3D11_BIND_CONSTANT_BUFFER).expect("buffer"),
                    Vec::new(),
                )
            });
            if e.1 != it.uniforms {
                // SAFETY: 112 bytes into a 112-byte buffer.
                unsafe { ctx.UpdateSubresource(&e.0, 0, None, it.uniforms.as_ptr().cast(), 0, 0) };
                e.1 = it.uniforms.clone();
            }
        }
        let dr = self.draft.as_ref().expect("made above");
        let (_, color, depth) = dr.targets.as_ref().expect("made above");
        let rtv = color.rtv.as_ref().expect("rtv");
        let dsv = depth.dsv.as_ref().expect("dsv");
        // SAFETY: D3D11 calls on objects of this device, under the context lock.
        unsafe {
            ctx.ClearState();
            if let Some(p) = &self.profile {
                ctx.Begin(&p.disjoint);
            }
        }
        if let Some(p) = &mut self.profile {
            p.labels.clear();
        }
        mark(&mut self.profile, ctx, "start");
        let dr = self.draft.as_ref().expect("made above");
        // SAFETY: as above.
        unsafe {
            ctx.UpdateSubresource(&dr.frame, 0, None, f.frame.as_ptr().cast(), 0, 0);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: f.size.0 as f32,
                Height: f.size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), dsv);
            ctx.ClearRenderTargetView(rtv, &f.background.map(|c| c as f32));
            ctx.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 0.0, 0);
            ctx.VSSetShader(&dr.vs, None);
            ctx.PSSetShader(&dr.ps, None);
            ctx.IASetInputLayout(&dr.input);
            ctx.RSSetState(&dr.raster);
            ctx.VSSetConstantBuffers(0, Some(&[Some(dr.frame.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(dr.frame.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(dr.sampler.clone())]));
            for it in &f.items {
                let (ri, slot, _) = it.key;
                let r = &core.renderers[ri];
                let Some((sub, _)) = r.slots[slot] else {
                    continue;
                };
                let (first, count, base) = r.submeshes[sub];
                if count == 0 {
                    continue;
                }
                let (blend, depth) = &dr.states[&it.mode];
                ctx.OMSetBlendState(blend, None, u32::MAX);
                ctx.OMSetDepthStencilState(depth, 0);
                let item = &dr.items[&it.key].0;
                ctx.VSSetConstantBuffers(1, Some(&[Some(item.clone())]));
                ctx.PSSetConstantBuffers(1, Some(&[Some(item.clone())]));
                let main = it
                    .main
                    .map(|(pass, k)| self.passes[pass].textures[k].clone())
                    .unwrap_or_else(|| dr.white.srv.clone());
                ctx.PSSetShaderResources(0, Some(&[Some(main)]));
                let m = &self.meshes[ri];
                let vbs = [m.vbs[0].clone(), m.vbs[2].clone()];
                let strides = [DYN_STRIDE as u32, CHANNEL_STRIDE as u32];
                ctx.IASetVertexBuffers(
                    0,
                    2,
                    Some(vbs.as_ptr()),
                    Some(strides.as_ptr()),
                    Some([0u32; 2].as_ptr()),
                );
                ctx.IASetIndexBuffer(&m.indices, DXGI_FORMAT_R32_UINT, 0);
                ctx.DrawIndexed(count, first, base);
            }
        }
        mark(&mut self.profile, ctx, "draft");
        // SAFETY: as above.
        unsafe {
            if let Some(p) = &self.profile {
                ctx.End(&p.disjoint);
            }
            ctx.Flush();
        }
    }

    /// Reads the last frame's (or draft's) output back, top row first.
    pub fn read_output(&mut self, draft: bool) -> Vec<u8> {
        self.copy_output(0, draft);
        self.map_output(0, true).expect("copied")
    }

    /// Starts copying the last frame's (or draft's) output for [`Dx11::poll_output`].
    pub fn begin_read(&mut self, draft: bool) {
        self.copy_output(1, draft);
    }

    /// The output copied by [`Dx11::begin_read`], once the GPU has made it.
    pub fn poll_output(&mut self) -> super::FrameRead {
        match &self.readbacks[1] {
            Some(r) if r.pending => match self.map_output(1, false) {
                Some(px) => super::FrameRead::Ready(px),
                None => super::FrameRead::Pending,
            },
            _ => super::FrameRead::Idle,
        }
    }

    /// Copies the output into readback `k`'s staging texture (made or resized as needed).
    fn copy_output(&mut self, k: usize, draft: bool) {
        let dev = self.dev.clone();
        let ctx = dev.ctx.lock().unwrap();
        let tex = if draft {
            &self
                .draft
                .as_ref()
                .expect("drawn")
                .targets
                .as_ref()
                .expect("drawn")
                .1
                .texture
        } else {
            let t = self.targets.as_ref().expect("drawn");
            &t.output.as_ref().unwrap_or(&t.resolve).texture
        };
        // SAFETY: D3D11 calls on objects of this device, under the context lock; the staging
        // texture matches `tex`'s size and format.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let size = (desc.Width, desc.Height);
            if self.readbacks[k].as_ref().is_none_or(|r| r.size != size) {
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                desc.MiscFlags = 0;
                let mut staging = None;
                dev.device
                    .CreateTexture2D(&desc, None, Some(&mut staging))
                    .expect("staging texture");
                self.readbacks[k] = Some(Readback {
                    staging: staging.expect("made"),
                    size,
                    done: query(&dev.device, D3D11_QUERY_EVENT).expect("event query"),
                    pending: false,
                });
            }
            let r = self.readbacks[k].as_mut().expect("made above");
            ctx.CopyResource(&r.staging, tex);
            ctx.End(&r.done);
            ctx.Flush();
            r.pending = true;
        }
    }

    /// Reads readback `k` back, top row first; `None` if not `wait` and the GPU isn't done.
    fn map_output(&mut self, k: usize, wait: bool) -> Option<Vec<u8>> {
        let ctx = self.dev.ctx.lock().unwrap();
        let r = self.readbacks[k].as_mut()?;
        // SAFETY: the staging texture belongs to this device; the mapped rows are read
        // within the map.
        unsafe {
            if !wait && get_data(&ctx, &r.done, std::ptr::null_mut(), 0) != S_OK {
                return None;
            }
            let (w, h) = r.size;
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&r.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .expect("map");
            let row = map.RowPitch as usize;
            let data = std::slice::from_raw_parts(map.pData as *const u8, row * h as usize);
            // The render texture is upside down: return rows top to bottom.
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for y in (0..h as usize).rev() {
                out.extend_from_slice(&data[y * row..y * row + (w * 4) as usize]);
            }
            ctx.Unmap(&r.staging, 0);
            r.pending = false;
            Some(out)
        }
    }

    pub fn wait(&self) {
        let ctx = self.dev.ctx.lock().unwrap();
        // SAFETY: an event query of this device.
        unsafe {
            ctx.End(&self.event);
            ctx.Flush();
            while get_data(&ctx, &self.event, std::ptr::null_mut(), 0) != S_OK {
                std::thread::yield_now();
            }
        }
    }

    pub fn set_profiling(&mut self, on: bool) -> bool {
        if !on {
            self.profile = None;
            return true;
        }
        let d = &self.dev.device;
        let made = (|| -> Result<Profile, String> {
            Ok(Profile {
                disjoint: query(d, D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                stamps: (0..32)
                    .map(|_| query(d, D3D11_QUERY_TIMESTAMP))
                    .collect::<Result<_, _>>()?,
                labels: Vec::new(),
            })
        })();
        self.profile = made.ok();
        self.profile.is_some()
    }

    pub fn profile(&mut self) -> Vec<(&'static str, f64)> {
        let Some(p) = &self.profile else {
            return Vec::new();
        };
        let ctx = self.dev.ctx.lock().unwrap();
        // SAFETY: queries of this device; out data sized to each query's.
        unsafe {
            let mut dj = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
            while get_data(
                &ctx,
                &p.disjoint,
                (&mut dj as *mut D3D11_QUERY_DATA_TIMESTAMP_DISJOINT).cast(),
                size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>() as u32,
            ) != S_OK
            {
                std::thread::yield_now();
            }
            if dj.Disjoint.as_bool() || dj.Frequency == 0 {
                return Vec::new();
            }
            let ticks: Vec<u64> = p.stamps[..p.labels.len()]
                .iter()
                .map(|q| {
                    let mut t = 0u64;
                    while get_data(&ctx, q, (&mut t as *mut u64).cast(), 8) != S_OK {
                        std::thread::yield_now();
                    }
                    t
                })
                .collect();
            ticks
                .windows(2)
                .zip(&p.labels[1..])
                .map(|(w, l)| {
                    (
                        *l,
                        w[1].saturating_sub(w[0]) as f64 * 1e3 / dj.Frequency as f64,
                    )
                })
                .collect()
        }
    }
}

/// A timestamp after the work recorded so far, naming that work.
/// Vertex buffer strides by slot: the skinned stream, then the channels.
const STRIDES: [u32; 1 + CHANNELS] = {
    let mut s = [CHANNEL_STRIDE as u32; 1 + CHANNELS];
    s[0] = DYN_STRIDE as u32;
    s
};

/// Binds per-stage constant buffer tables (vertex, pixel), one call each.
///
/// # Safety
/// The buffers belong to `ctx`'s device.
unsafe fn bind_cbuffers(ctx: &ID3D11DeviceContext, tables: &[CbTable]) {
    // SAFETY: the caller's.
    unsafe {
        if !tables[0].is_empty() {
            ctx.VSSetConstantBuffers(0, Some(&tables[0]));
        }
        if !tables[1].is_empty() {
            ctx.PSSetConstantBuffers(0, Some(&tables[1]));
        }
    }
}

fn mark(profile: &mut Option<Profile>, ctx: &ID3D11DeviceContext, label: &'static str) {
    if let Some(p) = profile {
        let i = p.labels.len();
        if let Some(q) = p.stamps.get(i) {
            // SAFETY: a timestamp query of this device.
            unsafe { ctx.End(q) };
            p.labels.push(label);
        }
    }
}

/// `GetData` returning its `HRESULT`, which tells `S_FALSE` (not ready) from `S_OK`.
unsafe fn get_data(
    ctx: &ID3D11DeviceContext,
    q: &ID3D11Query,
    data: *mut core::ffi::c_void,
    size: u32,
) -> windows::core::HRESULT {
    // SAFETY: the caller's; a direct vtable call so `S_FALSE` is not folded into success.
    unsafe { (Interface::vtable(ctx).GetData)(ctx.as_raw(), q.as_raw(), data, size, 0) }
}

fn cb_size(cb: &ConstantBuffer) -> u32 {
    (cb.size.div_ceil(16) * 16).max(16)
}

impl Helpers {
    fn new(d: &ID3D11Device) -> Result<Self, String> {
        let vs = compile_hlsl(HELPERS_HLSL, "vs", "vs_5_0")?;
        let blit = compile_hlsl(HELPERS_HLSL, "blit", "ps_5_0")?;
        let depth_copy = compile_hlsl(HELPERS_HLSL, "depth_copy", "ps_5_0")?;
        let (mut v, mut b, mut c) = (None, None, None);
        // SAFETY: bytecode from D3DCompile.
        unsafe {
            d.CreateVertexShader(&vs, None, Some(&mut v))
                .map_err(err("helper shader"))?;
            d.CreatePixelShader(&blit, None, Some(&mut b))
                .map_err(err("helper shader"))?;
            d.CreatePixelShader(&depth_copy, None, Some(&mut c))
                .map_err(err("helper shader"))?;
        }
        let ds = |enable: bool| D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: enable.into(),
            DepthWriteMask: if enable {
                D3D11_DEPTH_WRITE_MASK_ALL
            } else {
                D3D11_DEPTH_WRITE_MASK_ZERO
            },
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            ..Default::default()
        };
        let bl = |mask: u8| {
            let mut desc = D3D11_BLEND_DESC::default();
            desc.RenderTarget[0].RenderTargetWriteMask = mask;
            desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
            desc.RenderTarget[0].DestBlend = D3D11_BLEND_ZERO;
            desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
            desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
            desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ZERO;
            desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
            desc
        };
        Ok(Helpers {
            vs: v.ok_or("no shader")?,
            blit: b.ok_or("no shader")?,
            depth_copy: c.ok_or("no shader")?,
            raster: raster_state(
                d,
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: TRUE,
                    ..Default::default()
                },
            )?,
            no_depth: depth_state(d, &ds(false))?,
            write_depth: depth_state(d, &ds(true))?,
            opaque: blend_state(d, &bl(0xf))?,
            no_color: blend_state(d, &bl(0))?,
        })
    }

    /// Draws a full-screen triangle with `ps` into the bound targets.
    unsafe fn full_screen(
        &self,
        ctx: &ID3D11DeviceContext,
        ps: &ID3D11PixelShader,
        depth: &ID3D11DepthStencilState,
        blend: &ID3D11BlendState,
    ) {
        // SAFETY: the caller's.
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(ps, None);
            ctx.RSSetState(&self.raster);
            ctx.OMSetDepthStencilState(depth, 0);
            ctx.OMSetBlendState(blend, None, u32::MAX);
            ctx.Draw(3, 0);
        }
    }
}

impl DraftDx {
    fn new(d: &ID3D11Device) -> Result<Self, String> {
        let vs_code = compile_hlsl(DRAFT_HLSL, "vs", "vs_5_0")?;
        let ps_code = compile_hlsl(DRAFT_HLSL, "ps", "ps_5_0")?;
        let (mut vs, mut ps, mut input) = (None, None, None);
        let elements = [
            (s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0),
            (s!("NORMAL"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 12),
            (s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32_FLOAT, 1, 0),
        ]
        .map(
            |(name, index, format, slot, offset)| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                SemanticIndex: index,
                Format: format,
                InputSlot: slot,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        );
        // SAFETY: bytecode from D3DCompile; valid descriptions.
        unsafe {
            d.CreateVertexShader(&vs_code, None, Some(&mut vs))
                .map_err(err("draft shader"))?;
            d.CreatePixelShader(&ps_code, None, Some(&mut ps))
                .map_err(err("draft shader"))?;
            d.CreateInputLayout(&elements, &vs_code, Some(&mut input))
                .map_err(err("draft input layout"))?;
        }
        let mut states = HashMap::new();
        for mode in [DraftMode::Opaque, DraftMode::Cutout, DraftMode::Blend] {
            let blend = mode == DraftMode::Blend;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: blend.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: 0xf,
            };
            let dd = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: TRUE,
                DepthWriteMask: if blend {
                    D3D11_DEPTH_WRITE_MASK_ZERO
                } else {
                    D3D11_DEPTH_WRITE_MASK_ALL
                },
                // Reversed Z, as Unity on D3D.
                DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
                ..Default::default()
            };
            states.insert(mode, (blend_state(d, &bd)?, depth_state(d, &dd)?));
        }
        Ok(DraftDx {
            vs: vs.ok_or("no shader")?,
            ps: ps.ok_or("no shader")?,
            input: input.ok_or("no input layout")?,
            raster: raster_state(
                d,
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: TRUE,
                    ..Default::default()
                },
            )?,
            states,
            sampler: sampler(
                d,
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                    AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: 32.0,
                    ..Default::default()
                },
            )?,
            white: rgba_texture(d, (1, 1), &[255; 4], TexDim::D2)?,
            frame: buffer(d, 112, D3D11_BIND_CONSTANT_BUFFER)?,
            items: HashMap::new(),
            targets: None,
        })
    }
}

fn compile_hlsl(src: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
    shader_compiler::d3d::compile(
        src,
        "unbound-internal.hlsl",
        &[],
        &Default::default(),
        entry,
        target,
        0,
    )
    .map(|c| c.dxbc)
}

fn semantic(name: &str) -> PCSTR {
    match name {
        "POSITION" => s!("POSITION"),
        "NORMAL" => s!("NORMAL"),
        "TANGENT" => s!("TANGENT"),
        "COLOR" => s!("COLOR"),
        _ => s!("TEXCOORD"),
    }
}

fn blend_factor(f: layout::BlendFactor, alpha: bool) -> D3D11_BLEND {
    use layout::BlendFactor as F;
    match (f, alpha) {
        (F::Zero, _) => D3D11_BLEND_ZERO,
        (F::One, _) => D3D11_BLEND_ONE,
        (F::Src, false) => D3D11_BLEND_SRC_COLOR,
        (F::OneMinusSrc, false) => D3D11_BLEND_INV_SRC_COLOR,
        (F::Src | F::SrcAlpha, _) => D3D11_BLEND_SRC_ALPHA,
        (F::OneMinusSrc | F::OneMinusSrcAlpha, _) => D3D11_BLEND_INV_SRC_ALPHA,
        (F::Dst, false) => D3D11_BLEND_DEST_COLOR,
        (F::OneMinusDst, false) => D3D11_BLEND_INV_DEST_COLOR,
        (F::Dst | F::DstAlpha, _) => D3D11_BLEND_DEST_ALPHA,
        (F::OneMinusDst | F::OneMinusDstAlpha, _) => D3D11_BLEND_INV_DEST_ALPHA,
        (F::SrcAlphaSaturated, _) => D3D11_BLEND_SRC_ALPHA_SAT,
    }
}

fn blend_op(o: layout::BlendOp) -> D3D11_BLEND_OP {
    use layout::BlendOp as O;
    match o {
        O::Add => D3D11_BLEND_OP_ADD,
        O::Subtract => D3D11_BLEND_OP_SUBTRACT,
        O::ReverseSubtract => D3D11_BLEND_OP_REV_SUBTRACT,
        O::Min => D3D11_BLEND_OP_MIN,
        O::Max => D3D11_BLEND_OP_MAX,
    }
}

fn compare(c: layout::Compare) -> D3D11_COMPARISON_FUNC {
    use layout::Compare as C;
    match c {
        C::Never => D3D11_COMPARISON_NEVER,
        C::Less => D3D11_COMPARISON_LESS,
        C::Equal => D3D11_COMPARISON_EQUAL,
        C::LessEqual => D3D11_COMPARISON_LESS_EQUAL,
        C::Greater => D3D11_COMPARISON_GREATER,
        C::NotEqual => D3D11_COMPARISON_NOT_EQUAL,
        C::GreaterEqual => D3D11_COMPARISON_GREATER_EQUAL,
        C::Always => D3D11_COMPARISON_ALWAYS,
    }
}

fn stencil_op(o: layout::StencilOp) -> D3D11_STENCIL_OP {
    use layout::StencilOp as S;
    match o {
        S::Keep => D3D11_STENCIL_OP_KEEP,
        S::Zero => D3D11_STENCIL_OP_ZERO,
        S::Replace => D3D11_STENCIL_OP_REPLACE,
        S::IncrementClamp => D3D11_STENCIL_OP_INCR_SAT,
        S::DecrementClamp => D3D11_STENCIL_OP_DECR_SAT,
        S::Invert => D3D11_STENCIL_OP_INVERT,
        S::IncrementWrap => D3D11_STENCIL_OP_INCR,
        S::DecrementWrap => D3D11_STENCIL_OP_DECR,
    }
}

fn query(d: &ID3D11Device, kind: D3D11_QUERY) -> Result<ID3D11Query, String> {
    let mut q = None;
    // SAFETY: valid description and out pointer.
    unsafe {
        d.CreateQuery(
            &D3D11_QUERY_DESC {
                Query: kind,
                MiscFlags: 0,
            },
            Some(&mut q),
        )
        .map_err(err("query"))?;
    }
    q.ok_or_else(|| "no query".into())
}

fn sampler(d: &ID3D11Device, desc: &D3D11_SAMPLER_DESC) -> Result<ID3D11SamplerState, String> {
    let mut s = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateSamplerState(desc, Some(&mut s)) }.map_err(err("sampler"))?;
    s.ok_or_else(|| "no sampler".into())
}

fn blend_state(d: &ID3D11Device, desc: &D3D11_BLEND_DESC) -> Result<ID3D11BlendState, String> {
    let mut s = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateBlendState(desc, Some(&mut s)) }.map_err(err("blend state"))?;
    s.ok_or_else(|| "no blend state".into())
}

fn depth_state(
    d: &ID3D11Device,
    desc: &D3D11_DEPTH_STENCIL_DESC,
) -> Result<ID3D11DepthStencilState, String> {
    let mut s = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateDepthStencilState(desc, Some(&mut s)) }.map_err(err("depth state"))?;
    s.ok_or_else(|| "no depth state".into())
}

fn raster_state(
    d: &ID3D11Device,
    desc: &D3D11_RASTERIZER_DESC,
) -> Result<ID3D11RasterizerState, String> {
    let mut s = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateRasterizerState(desc, Some(&mut s)) }.map_err(err("rasterizer state"))?;
    s.ok_or_else(|| "no rasterizer state".into())
}

/// A default-usage buffer the CPU updates with `UpdateSubresource`.
fn buffer(d: &ID3D11Device, size: u32, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let mut b = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateBuffer(&desc, None, Some(&mut b)) }.map_err(err("buffer"))?;
    b.ok_or_else(|| "no buffer".into())
}

fn immutable_buffer(
    d: &ID3D11Device,
    data: &[u8],
    bind: D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: data.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    let mut b = None;
    // SAFETY: `data` outlives the call and is `ByteWidth` long.
    unsafe { d.CreateBuffer(&desc, Some(&init), Some(&mut b)) }.map_err(err("buffer"))?;
    b.ok_or_else(|| "no buffer".into())
}

/// A 2D texture of one mip; `data` (tightly packed, 4 bytes per texel) fills it when given.
fn texture2d(
    d: &ID3D11Device,
    (w, h): (u32, u32),
    format: DXGI_FORMAT,
    samples: u32,
    bind: D3D11_BIND_FLAG,
    data: Option<&[u8]>,
) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: samples,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = data.map(|data| D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    });
    let mut t = None;
    // SAFETY: valid description; `data` outlives the call.
    unsafe { d.CreateTexture2D(&desc, init.as_ref().map(|i| i as *const _), Some(&mut t)) }
        .map_err(err("texture"))?;
    t.ok_or_else(|| "no texture".into())
}

fn srv(
    d: &ID3D11Device,
    r: &ID3D11Texture2D,
    desc: Option<&D3D11_SHADER_RESOURCE_VIEW_DESC>,
) -> Result<ID3D11ShaderResourceView, String> {
    let mut v = None;
    // SAFETY: a resource of this device; valid description.
    unsafe { d.CreateShaderResourceView(r, desc.map(|d| d as *const _), Some(&mut v)) }
        .map_err(err("shader resource view"))?;
    v.ok_or_else(|| "no view".into())
}

fn rtv(d: &ID3D11Device, r: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView, String> {
    let mut v = None;
    // SAFETY: a resource of this device.
    unsafe { d.CreateRenderTargetView(r, None, Some(&mut v)) }.map_err(err("render target"))?;
    v.ok_or_else(|| "no view".into())
}

/// A color target with a render target view (and a shader resource view when `sampled`).
fn color_target(
    d: &ID3D11Device,
    size: (u32, u32),
    format: DXGI_FORMAT,
    samples: u32,
    sampled: bool,
) -> Result<Target, String> {
    let bind = if sampled {
        D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0)
    } else {
        D3D11_BIND_RENDER_TARGET
    };
    let texture = texture2d(d, size, format, samples, bind, None)?;
    Ok(Target {
        rtv: Some(rtv(d, &texture)?),
        dsv: None,
        srv: if sampled {
            Some(srv(d, &texture, None)?)
        } else {
            None
        },
        texture,
    })
}

/// A depth-stencil target (24-bit depth, 8-bit stencil); `sampled` adds a view of its depth.
fn depth_target(
    d: &ID3D11Device,
    size: (u32, u32),
    samples: u32,
    sampled: bool,
) -> Result<Target, String> {
    let (format, bind) = if sampled {
        (
            DXGI_FORMAT_R24G8_TYPELESS,
            D3D11_BIND_FLAG(D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0),
        )
    } else {
        (DXGI_FORMAT_D24_UNORM_S8_UINT, D3D11_BIND_DEPTH_STENCIL)
    };
    let texture = texture2d(d, size, format, samples, bind, None)?;
    let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        ViewDimension: if samples > 1 {
            D3D11_DSV_DIMENSION_TEXTURE2DMS
        } else {
            D3D11_DSV_DIMENSION_TEXTURE2D
        },
        Flags: 0,
        Anonymous: Default::default(),
    };
    let mut dsv = None;
    // SAFETY: a resource of this device; valid description.
    unsafe { d.CreateDepthStencilView(&texture, Some(&dsv_desc), Some(&mut dsv)) }
        .map_err(err("depth view"))?;
    let srv = if sampled {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        Some(srv(d, &texture, Some(&desc))?)
    } else {
        None
    };
    Ok(Target {
        texture,
        rtv: None,
        dsv,
        srv,
    })
}

fn make_targets(
    d: &ID3D11Device,
    size: (u32, u32),
    grab_names: &[String],
    camera: CameraTarget,
) -> Result<Targets, String> {
    let format = camera_format(camera);
    // `_CameraDepthTexture`: 32-bit float depth, written by the depth copy, sampled after.
    let camera_depth = {
        let texture = texture2d(
            d,
            size,
            DXGI_FORMAT_R32_TYPELESS,
            1,
            D3D11_BIND_FLAG(D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0),
            None,
        )?;
        let mut dsv = None;
        let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            Flags: 0,
            Anonymous: Default::default(),
        };
        // SAFETY: a resource of this device; valid description.
        unsafe { d.CreateDepthStencilView(&texture, Some(&dsv_desc), Some(&mut dsv)) }
            .map_err(err("depth view"))?;
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        Target {
            srv: Some(srv(d, &texture, Some(&desc))?),
            texture,
            rtv: None,
            dsv,
        }
    };
    let grabs = grab_names
        .iter()
        .map(|n| {
            let texture = texture2d(d, size, format, 1, D3D11_BIND_SHADER_RESOURCE, None)?;
            Ok((
                n.clone(),
                Target {
                    srv: Some(srv(d, &texture, None)?),
                    texture,
                    rtv: None,
                    dsv: None,
                },
            ))
        })
        .collect::<Result<_, String>>()?;
    Ok(Targets {
        size,
        color: color_target(d, size, format, camera.msaa, false)?,
        resolve: color_target(d, size, format, 1, true)?,
        output: if camera.hdr {
            Some(color_target(
                d,
                size,
                DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
                1,
                false,
            )?)
        } else {
            None
        },
        depth: depth_target(d, size, camera.msaa, false)?,
        depth1: depth_target(d, size, 1, true)?,
        camera_depth,
        screen_shadow: color_target(d, size, DXGI_FORMAT_R8G8B8A8_UNORM, 1, true)?,
        grabs,
    })
}

/// A linear RGBA8 texture of one mip (`dim` decides layers and the view).
fn rgba_texture(
    d: &ID3D11Device,
    (w, h): (u32, u32),
    data: &[u8],
    dim: TexDim,
) -> Result<Texture, String> {
    let layers: u32 = match dim {
        TexDim::Cube | TexDim::CubeArray => 6,
        _ => 1,
    };
    let subs: Vec<D3D11_SUBRESOURCE_DATA> = (0..layers as usize)
        .map(|l| D3D11_SUBRESOURCE_DATA {
            pSysMem: data[l * (w * h * 4) as usize..].as_ptr().cast(),
            SysMemPitch: w * 4,
            SysMemSlicePitch: w * h * 4,
        })
        .collect();
    if dim == TexDim::D3 {
        let desc = D3D11_TEXTURE3D_DESC {
            Width: w,
            Height: h,
            Depth: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut t = None;
        let mut v = None;
        // SAFETY: valid description; `data` outlives the call.
        unsafe {
            d.CreateTexture3D(&desc, Some(subs.as_ptr()), Some(&mut t))
                .map_err(err("texture"))?;
            let t = t.ok_or("no texture")?;
            d.CreateShaderResourceView(&t, None, Some(&mut v))
                .map_err(err("view"))?;
            return Ok(Texture {
                _texture: t.cast().map_err(err("texture"))?,
                srv: v.ok_or("no view")?,
            });
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: layers,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: if layers == 6 {
            D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32
        } else {
            0
        },
    };
    let mut t = None;
    // SAFETY: valid description; `data` outlives the call.
    unsafe { d.CreateTexture2D(&desc, Some(subs.as_ptr()), Some(&mut t)) }
        .map_err(err("texture"))?;
    let t = t.ok_or("no texture")?;
    let view = view_desc(DXGI_FORMAT_R8G8B8A8_UNORM, dim, 1);
    Ok(Texture {
        srv: srv(d, &t, Some(&view))?,
        _texture: t.cast().map_err(err("texture"))?,
    })
}

fn view_desc(format: DXGI_FORMAT, dim: TexDim, mips: u32) -> D3D11_SHADER_RESOURCE_VIEW_DESC {
    let (view, anon) = match dim {
        TexDim::Cube => (
            D3D11_SRV_DIMENSION_TEXTURECUBE,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCube: D3D11_TEXCUBE_SRV {
                    MostDetailedMip: 0,
                    MipLevels: mips,
                },
            },
        ),
        TexDim::CubeArray => (
            D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCubeArray: D3D11_TEXCUBE_ARRAY_SRV {
                    MostDetailedMip: 0,
                    MipLevels: mips,
                    First2DArrayFace: 0,
                    NumCubes: 1,
                },
            },
        ),
        TexDim::D2Array => (
            D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_SRV {
                    MostDetailedMip: 0,
                    MipLevels: mips,
                    FirstArraySlice: 0,
                    ArraySize: 1,
                },
            },
        ),
        _ => (
            D3D11_SRV_DIMENSION_TEXTURE2D,
            D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: mips,
                },
            },
        ),
    };
    D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: view,
        Anonymous: anon,
    }
}

/// Uploads a material texture: block-compressed or RGBA8, 2D or cube, every mip.
fn upload_texture(d: &ID3D11Device, t: &TextureData) -> Result<Texture, String> {
    let cube = t.is_cube();
    use wgpu::TextureFormat as F;
    let (size, source_format, levels): ((u32, u32), F, Vec<&[u8]>) = if let Some(e) = &t.encoded {
        (
            e.size,
            e.format,
            e.levels.iter().map(Vec::as_slice).collect(),
        )
    } else {
        let base = &t.layers[0][0];
        let format = if t.settings.srgb {
            F::Rgba8UnormSrgb
        } else {
            F::Rgba8Unorm
        };
        // Layer-major: every mip of layer 0, then layer 1, ...
        (
            (base.width, base.height),
            format,
            t.layers
                .iter()
                .flatten()
                .map(|m| m.rgba.as_slice())
                .collect(),
        )
    };
    let format = match source_format {
        F::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
        F::Rgba8UnormSrgb => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        F::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
        F::Rgba32Float => DXGI_FORMAT_R32G32B32A32_FLOAT,
        F::Bc1RgbaUnorm => DXGI_FORMAT_BC1_UNORM,
        F::Bc1RgbaUnormSrgb => DXGI_FORMAT_BC1_UNORM_SRGB,
        F::Bc3RgbaUnorm => DXGI_FORMAT_BC3_UNORM,
        F::Bc3RgbaUnormSrgb => DXGI_FORMAT_BC3_UNORM_SRGB,
        F::Bc4RUnorm => DXGI_FORMAT_BC4_UNORM,
        F::Bc5RgUnorm => DXGI_FORMAT_BC5_UNORM,
        F::Bc6hRgbUfloat => DXGI_FORMAT_BC6H_UF16,
        F::Bc7RgbaUnorm => DXGI_FORMAT_BC7_UNORM,
        F::Bc7RgbaUnormSrgb => DXGI_FORMAT_BC7_UNORM_SRGB,
        f => return Err(format!("texture format {f:?} not supported on D3D11")),
    };
    let (block_width, _) = source_format.block_dimensions();
    let block_bytes = source_format.block_copy_size(None).expect("color format");
    let layers = t.layer_count() as u32;
    let mips = levels.len() as u32 / layers;
    let subs: Vec<D3D11_SUBRESOURCE_DATA> = levels
        .iter()
        .enumerate()
        .map(|(i, data)| {
            let mip = i as u32 % mips;
            let w = (size.0 >> mip).max(1);
            let pitch = w.div_ceil(block_width) * block_bytes;
            D3D11_SUBRESOURCE_DATA {
                pSysMem: data.as_ptr().cast(),
                SysMemPitch: pitch,
                SysMemSlicePitch: data.len() as u32,
            }
        })
        .collect();
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: mips,
        ArraySize: layers,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: if cube {
            D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32
        } else {
            0
        },
    };
    let mut tex = None;
    // SAFETY: one subresource per mip and layer, each outliving the call.
    unsafe { d.CreateTexture2D(&desc, Some(subs.as_ptr()), Some(&mut tex)) }
        .map_err(err("texture"))?;
    let tex = tex.ok_or("no texture")?;
    let view = view_desc(format, if cube { TexDim::Cube } else { TexDim::D2 }, mips);
    Ok(Texture {
        srv: srv(d, &tex, Some(&view))?,
        _texture: tex.cast().map_err(err("texture"))?,
    })
}
