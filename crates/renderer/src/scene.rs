//! An avatar on the GPU: per-material pipelines built from the real compiled shaders, per-
//! renderer vertex buffers (CPU-skinned each frame), and Unity's forward-base draw order.
//!
//! Binding model (see `gpu.rs` and `shader_compiler::patch`): each pass gets one bind group
//! whose entries are its constant buffers (registers `b0..`), then its textures (`t0..`),
//! then one placeholder sampler. The DXBC is patched so both stages use those registers, and
//! sampler registers point at palette slots chosen from texture import settings or inline
//! sampler names.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use builder::shader::PassVariant;
use import::avatar::{Avatar, MaterialAsset};
use import::project::Project;
use serde_json::Value as Json;
use shader_compiler::dxbc::{Binding, ConstantBuffer};
use shader_compiler::patch::{self, Register};
use shaderlab::PropertyKind;
use unity_assets::mesh::{IndexFormat, Mesh, Topology};

use crate::animate::AnimState;
use crate::assets::{ShaderFiles, TextureData, load_texture};

mod draft;
use crate::gpu::{Anisotropic, Gpu, SamplerKey};
use crate::math::{self, Mat4};
use crate::pose;
use crate::shaders::{ShaderCompiler, ShaderSource, passes};
use crate::uniforms::{
    self, Camera, LightKind, Lighting, MaterialValues, PixelLight, ShadowView, Val,
};

/// What Unity draws for a material whose shader is missing or broken.
const ERROR_SHADER: &str = r#"Shader "Hidden/InternalErrorShader" {
SubShader {
  Pass {
    CGPROGRAM
    #pragma vertex vert
    #pragma fragment frag
    #include "UnityCG.cginc"
    float4 vert(float4 v : POSITION) : SV_POSITION { return UnityObjectToClipPos(v); }
    fixed4 frag() : SV_Target { return fixed4(1, 0, 1, 1); }
    ENDCG
  }
}
}"#;

/// Light modes drawn by the forward path.
fn drawn(mode: Option<&str>) -> bool {
    matches!(mode, None | Some("ALWAYS" | "FORWARDBASE" | "FORWARDADD"))
}

/// What a compiled pass variant is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum JobKind {
    /// Drawn in the forward pass (`ForwardBase`, `Always`, untagged).
    Main,
    /// `ForwardAdd`, once per matching pixel light.
    Add(AddKind),
    /// `ShadowCaster`: the light's shadow map and the camera depth prepass.
    Caster,
}

/// The light kind a `ForwardAdd` variant was compiled for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum AddKind {
    Point,
    Spot,
}

impl AddKind {
    fn keyword(self) -> &'static str {
        match self {
            AddKind::Point => "POINT",
            AddKind::Spot => "SPOT",
        }
    }

    fn of(global_keywords: &[String]) -> Option<AddKind> {
        [AddKind::Point, AddKind::Spot]
            .into_iter()
            .find(|k| global_keywords.iter().any(|g| g == k.keyword()))
    }

    fn matches(self, l: &PixelLight) -> bool {
        matches!(
            (self, l.kind),
            (AddKind::Point, LightKind::Point) | (AddKind::Spot, LightKind::Spot { .. })
        )
    }
}

/// What [`Scene::render`] returns: 8-bit sRGB, like the shots' `ARGB32` sRGB render texture.
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const DYN_STRIDE: u64 = 40;
/// Static vertex channels, one vertex buffer each (slots 1..=9): color, then texcoords 0–7.
/// A mesh without a channel binds a shared buffer of its default value instead.
const CHANNELS: usize = 9;
const CHANNEL_STRIDE: u64 = 16;

/// The vertex buffer bound for static channel `c` (0 color, 1..=8 texcoord 0..7): the
/// renderer's own, else the shared default (white color, texcoord (0, 0, 0, 1)).
fn channel<'a>(r: &'a RendererGpu, defaults: &'a [wgpu::Buffer; 2], c: usize) -> &'a wgpu::Buffer {
    r.channels[c]
        .as_ref()
        .unwrap_or(&defaults[usize::from(c > 0)])
}

/// Scene settings.
#[derive(Debug, Clone)]
pub struct SceneOptions {
    /// Keywords enabled for ForwardBase passes.
    pub forward_base_keywords: Vec<String>,
    /// Parallel FXC compiles on a cold cache.
    pub compile_threads: usize,
    /// Compile `ForwardAdd` passes (point and spot variants) for [`Lighting::lights`].
    pub forward_add: bool,
    /// Compile `ShadowCaster` passes and ForwardBase `SHADOWS_SCREEN` variants for
    /// [`Lighting::shadows`].
    pub shadows: bool,
    /// Anisotropic filtering of material textures (`QualitySettings.anisotropicTextures`).
    pub anisotropic: Anisotropic,
    /// Dev only: a `tools/unity-ref` RefAvatar dump made with `REF_RAW_TEXTURES`; textures it
    /// holds are drawn from Unity's own imported texel data instead of ours.
    pub unity_textures: Option<std::path::PathBuf>,
    /// The buffer the camera renders into.
    pub camera: CameraTarget,
    /// Block-compress 2D textures (BC1/BC3, as Unity's default PC import): 1/4 to 1/8 of the
    /// GPU memory, but texels no longer exactly those of an uncompressed import. Off for
    /// reference comparisons.
    pub compress_textures: bool,
    /// Where compressed textures are cached between runs (with `compress_textures`).
    pub texture_cache: Option<std::path::PathBuf>,
}

/// The buffer Unity's Built-in pipeline renders a camera into, on D3D.
///
/// It is always a render texture, and Unity renders into render textures upside down there
/// (projection Y negated, `_ProjectionParams.x` = −1, culling winding swapped), so this one is
/// too: it decides which pixels each MSAA sample and `SV_Position` land on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraTarget {
    /// `Camera.allowHDR`: the camera draws into an `ARGBHalf` (`Rgba16Float`) intermediate,
    /// which is blitted into the 8-bit sRGB output at the end; without it, straight into the
    /// 8-bit sRGB target.
    pub hdr: bool,
    /// MSAA samples the camera draws with.
    pub msaa: u32,
}

impl Default for CameraTarget {
    /// An HDR camera at the PC "Ultra" quality level's 2× MSAA.
    fn default() -> Self {
        CameraTarget { hdr: true, msaa: 2 }
    }
}

impl CameraTarget {
    /// What Unity picks for a camera with `allowMSAA` that renders into a target texture with
    /// `target_msaa` samples, at `QualitySettings.antiAliasing` = `quality_msaa`: an HDR camera
    /// draws into its own intermediate with the quality level's samples, an LDR one straight
    /// into the target with the target's (measured: `tools/unity-ref` `-NoHdr`).
    pub fn unity(allow_hdr: bool, quality_msaa: u32, target_msaa: u32) -> Self {
        let msaa = if allow_hdr { quality_msaa } else { target_msaa };
        CameraTarget {
            hdr: allow_hdr,
            msaa: msaa.max(1),
        }
    }

    /// The format the camera draws (and GrabPass copies) in.
    pub fn format(self) -> wgpu::TextureFormat {
        if self.hdr {
            wgpu::TextureFormat::Rgba16Float
        } else {
            OUTPUT_FORMAT
        }
    }
}

impl Default for SceneOptions {
    fn default() -> Self {
        SceneOptions {
            forward_base_keywords: vec!["DIRECTIONAL".into(), "LIGHTPROBE_SH".into()],
            compile_threads: 3,
            forward_add: true,
            shadows: true,
            anisotropic: Anisotropic::default(),
            unity_textures: None,
            camera: CameraTarget::default(),
            compress_textures: false,
            texture_cache: None,
        }
    }
}

struct GpuTexture {
    _texture: wgpu::Texture,
    /// GPU bytes of every mip and layer.
    bytes: u64,
    /// Stored as RGBA8 rather than block-compressed.
    uncompressed: bool,
    view: wgpu::TextureView,
    size: (u32, u32),
    sampler: SamplerKey,
    /// A cubemap (binds to `TextureCube` slots only).
    cube: bool,
}

struct PassGpu {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    cbuffers: Vec<ConstantBuffer>,
    textures: Vec<wgpu::TextureView>,
    stencil_ref: u32,
    /// `ForwardAdd` passes: the light kind; drawn once per matching pixel light.
    light: Option<AddKind>,
    /// Shader names of `textures` (screen textures are rebound when the targets change).
    texture_names: Vec<String>,
}

struct MaterialGpu {
    name: String,
    values: MaterialValues,
    queue: i32,
    passes: Vec<PassGpu>,
    /// `ShadowCaster` passes.
    casters: Vec<PassGpu>,
    /// GrabPasses: (index in `passes` they precede, texture name, grabbed per object).
    grabs: Vec<(usize, String, bool)>,
}

struct RendererGpu {
    avatar_index: usize,
    mesh_guid: String,
    dynamic: wgpu::Buffer,
    /// Static channels the mesh has (see [`CHANNELS`]).
    channels: [Option<wgpu::Buffer>; CHANNELS],
    indices: wgpu::Buffer,
    submeshes: Vec<(u32, u32, i32)>,
    object_to_world: Mat4,
    center: [f32; 3],
    bounds: ([f32; 3], [f32; 3]),
    visible: bool,
    props: HashMap<String, [Option<f32>; 4]>,
    /// GPU bytes of its vertex and index buffers.
    bytes: u64,
    /// Bumped whenever `props` changes (invalidates cached constant buffer contents).
    props_gen: u64,
    /// Per material slot: the submesh it draws and its current material (`None` = skipped).
    slots: Vec<Option<(usize, usize)>>,
}

struct DrawItem {
    renderer: usize,
    slot: usize,
    submesh: usize,
    material: usize,
    pass: usize,
    /// For `ForwardAdd` passes, the index into [`Lighting::lights`].
    light: Option<usize>,
    buffers: Vec<wgpu::Buffer>,
    /// What was last uploaded into each of `buffers`: unchanged ones are not uploaded again.
    written: Vec<Vec<u8>>,
    bind_group: wgpu::BindGroup,
}

struct Targets {
    size: (u32, u32),
    /// What the camera draws into (multisampled), in [`CameraTarget::format`].
    color: wgpu::Texture,
    /// `color` resolved; GrabPass copies come from here.
    resolve: wgpu::Texture,
    /// HDR: `resolve` blitted into [`OUTPUT_FORMAT`].
    output: Option<wgpu::Texture>,
    depth: wgpu::Texture,
    /// Single-sample camera depth from the `ShadowCaster` prepass.
    depth1: wgpu::Texture,
    /// `_CameraDepthTexture`: `depth1` copied into a format shaders can sample.
    camera_depth: wgpu::Texture,
    /// Screen-space shadows.
    screen_shadow: wgpu::Texture,
    /// GrabPass textures by name.
    grabs: HashMap<String, wgpu::Texture>,
    /// Views of screen textures by shader name (`_ShadowMapTexture`, grab names).
    views: HashMap<String, wgpu::TextureView>,
}

/// An avatar ready to draw.
pub struct Scene {
    renderers: Vec<RendererGpu>,
    materials: Vec<MaterialGpu>,
    material_index: HashMap<String, usize>,
    draws: Vec<DrawItem>,
    /// `ShadowCaster` draws: [into the light's map, into the camera depth].
    casters: [Vec<DrawItem>; 2],
    targets: Option<Targets>,
    grab_names: Vec<String>,
    shadow: Option<ShadowGpu>,
    collector: Option<Collector>,
    /// Whether draws currently bind the camera depth (else the 1×1 "none" texture).
    camera_depth: bool,
    depth_copy: Option<DepthCopy>,
    /// HDR output blit.
    blit: Option<Blit>,
    /// Constant buffer bytes of a frame, copied from here into each draw's buffers.
    staging: Option<wgpu::Buffer>,
    /// Per draw ([light map casters, camera depth casters, draws]): constant buffer bytes of
    /// the material's values, so a frame only rewrites the per-frame/object/light variables.
    fill_cache: [Vec<Option<StaticFill>>; 3],
    /// GPU timestamps between passes, when set (see [`crate::profile`]).
    pub profile: Option<crate::profile::GpuProfile>,
    /// GPU memory the avatar's textures and meshes take.
    pub memory: GpuMemory,
    /// Shared default vertex channels: [white color, texcoord (0, 0, 0, 1)], as long as the
    /// largest mesh.
    channel_defaults: [wgpu::Buffer; 2],
    /// Draft rendering, made on first use.
    draft: Option<draft::Draft>,
    camera: CameraTarget,
    /// Problems found while building (missing shaders, unsupported features…).
    pub warnings: Vec<String>,
    /// Camera background (linear RGBA); Unity's default camera color unless changed.
    pub background: [f64; 4],
}

type CompileKey = (String, usize, Vec<String>);

/// GPU memory taken by an avatar's assets.
#[derive(Debug, Default, Clone, Copy)]
pub struct GpuMemory {
    /// Texture bytes (every mip), as VRChat's "Texture Memory" stat counts them.
    pub textures: u64,
    /// Textures stored as RGBA8 (not block-compressed) and their bytes.
    pub uncompressed_textures: usize,
    pub uncompressed_bytes: u64,
    /// Vertex and index buffers.
    pub meshes: u64,
}

/// A draw's constant buffers filled with only the material's (static) values.
struct StaticFill {
    /// (dynamic-name signature, renderer `props_gen`) it was built for.
    key: (u64, u64),
    bytes: Vec<Vec<u8>>,
    /// Per constant buffer: the variables written each frame.
    dynamic: Vec<Vec<usize>>,
}
/// Key, source, pass index, material keywords, global keywords.
type CompileJob = (
    CompileKey,
    Arc<ShaderSource>,
    usize,
    Vec<String>,
    Vec<String>,
);

impl Scene {
    /// Compiles every material's passes and uploads meshes and textures.
    pub fn new(
        gpu: &Gpu,
        av: &Avatar,
        project: &Project,
        files: &mut ShaderFiles,
        compiler: &ShaderCompiler,
        opts: &SceneOptions,
    ) -> Result<Scene, String> {
        let mut warnings = Vec::new();
        let error_src = Arc::new(ShaderSource::parse(
            ERROR_SHADER,
            &compiler.env.cg_includes,
        )?);

        // Shader sources and the pass variants each material needs.
        let mut mat_src: Vec<(String, Arc<ShaderSource>, bool)> = Vec::new();
        for (guid, m) in &av.materials {
            match files.for_material(project, m) {
                Ok(s) if s.subshader().is_some() => mat_src.push((guid.clone(), s, false)),
                Ok(_) => {
                    warnings.push(format!("{}: shader has no subshader", m.material.name));
                    mat_src.push((guid.clone(), error_src.clone(), true));
                }
                Err(e) => {
                    warnings.push(format!("{}: {e}", m.material.name));
                    mat_src.push((guid.clone(), error_src.clone(), true));
                }
            }
        }
        let jobs_for = |src: &ShaderSource,
                        m: Option<&MaterialAsset>|
         -> Vec<(usize, Vec<String>, Vec<String>, JobKind)> {
            let sub = src.subshader().expect("checked");
            let mk = m
                .map(|m| m.material.valid_keywords.clone())
                .unwrap_or_default();
            // Unity only gives screen-space shadows to opaque queues.
            let receives = opts.shadows && material_queue(sub, m) <= 2500;
            let mut out = Vec::new();
            for (i, _, mode) in passes(sub) {
                match mode.as_deref() {
                    Some("FORWARDBASE") => {
                        let mut gk = opts.forward_base_keywords.clone();
                        if receives {
                            gk.push("SHADOWS_SCREEN".into());
                        }
                        out.push((i, mk.clone(), gk, JobKind::Main))
                    }
                    Some("FORWARDADD") if opts.forward_add => {
                        for k in [AddKind::Point, AddKind::Spot] {
                            out.push((i, mk.clone(), vec![k.keyword().into()], JobKind::Add(k)));
                        }
                    }
                    Some("SHADOWCASTER") if opts.shadows => {
                        out.push((i, mk.clone(), vec!["SHADOWS_DEPTH".into()], JobKind::Caster))
                    }
                    m if drawn(m) && m != Some("FORWARDADD") => {
                        out.push((i, mk.clone(), Vec::new(), JobKind::Main))
                    }
                    _ => {}
                }
            }
            out
        };
        let mut jobs: Vec<CompileJob> = Vec::new();
        for (guid, src, err) in &mat_src {
            let m = (!err).then(|| &av.materials[guid]);
            for (i, mk, gk, _) in jobs_for(src, m) {
                let key = (src.text.clone(), i, [mk.clone(), gk.clone()].concat());
                if !jobs.iter().any(|j| j.0 == key) {
                    jobs.push((key, src.clone(), i, mk, gk));
                }
            }
        }
        for (i, mk, gk, _) in jobs_for(&error_src, None) {
            jobs.push((
                (error_src.text.clone(), i, [mk.clone(), gk.clone()].concat()),
                error_src.clone(),
                i,
                mk,
                gk,
            ));
        }
        let results: Mutex<HashMap<CompileKey, Result<PassVariant, String>>> =
            Mutex::new(HashMap::new());
        let next = Mutex::new(0usize);
        std::thread::scope(|s| {
            for _ in 0..opts.compile_threads.max(1) {
                s.spawn(|| {
                    loop {
                        let j = {
                            let mut n = next.lock().unwrap();
                            let j = *n;
                            *n += 1;
                            j
                        };
                        let Some((key, src, pass, mk, gk)) = jobs.get(j) else {
                            break;
                        };
                        let r = compiler.pass_variant(src, *pass, mk, gk);
                        results.lock().unwrap().insert(key.clone(), r);
                    }
                });
            }
        });
        let results = results.into_inner().unwrap();

        // Textures: decoded in parallel (most of an avatar's load time), uploaded in order.
        let mut guids: Vec<(&str, &str)> = Vec::new();
        for m in av.materials.values() {
            for guid in m.textures.values() {
                if !guids.iter().any(|(g, _)| g == guid) {
                    guids.push((guid, &m.material.name));
                }
            }
        }
        let decoded: Mutex<Vec<Option<Result<TextureData, String>>>> =
            Mutex::new((0..guids.len()).map(|_| None).collect());
        let next = Mutex::new(0usize);
        std::thread::scope(|s| {
            for _ in 0..opts.compile_threads.max(1) {
                s.spawn(|| {
                    loop {
                        let j = {
                            let mut n = next.lock().unwrap();
                            *n += 1;
                            *n - 1
                        };
                        let Some((guid, _)) = guids.get(j) else {
                            break;
                        };
                        let load = |p: &Project, g: &str| {
                            if opts.compress_textures && opts.unity_textures.is_none() {
                                crate::assets::load_texture_compressed(
                                    p,
                                    g,
                                    opts.texture_cache.as_deref(),
                                )
                            } else {
                                load_texture(p, g)
                            }
                        };
                        let loaded = load(project, guid).and_then(|t| {
                            let Some(dir) = &opts.unity_textures else {
                                return Ok(t);
                            };
                            Ok(
                                crate::assets::load_unity_texture(dir, guid, t.settings.clone())?
                                    .unwrap_or(t),
                            )
                        });
                        decoded.lock().unwrap()[j] = Some(loaded);
                    }
                });
            }
        });
        let mut textures: HashMap<String, Option<Arc<GpuTexture>>> = HashMap::new();
        for ((guid, material), loaded) in guids.iter().zip(decoded.into_inner().unwrap()) {
            let t = match loaded.expect("every texture decoded") {
                Ok(t) => Some(Arc::new(upload_texture(gpu, &t, opts.anisotropic))),
                Err(e) => {
                    warnings.push(format!("{material}: {e}"));
                    None
                }
            };
            textures.insert(guid.to_string(), t);
        }
        let mut memory = GpuMemory::default();
        for t in textures.values().flatten() {
            memory.textures += t.bytes;
            if t.uncompressed {
                memory.uncompressed_textures += 1;
                memory.uncompressed_bytes += t.bytes;
            }
        }
        let mut defaults = Defaults::default();
        let light_tex = LightTextures::new(gpu);

        // Materials.
        let mut materials = Vec::new();
        let mut material_index: HashMap<String, usize> = HashMap::new();
        let mut grab_names: Vec<String> = Vec::new();
        let error_material = |gpu: &Gpu, defaults: &mut Defaults, warnings: &mut Vec<String>| {
            let shader = &error_src.shader;
            let empty = MaterialAsset {
                material: Default::default(),
                shader: None,
                textures: Default::default(),
            };
            let values = MaterialValues::new(shader, &empty, &|_| None);
            let mut out = MaterialGpu {
                name: "error".into(),
                values,
                queue: 2000,
                passes: Vec::new(),
                casters: Vec::new(),
                grabs: Vec::new(),
            };
            for (i, mk, gk, kind) in jobs_for(&error_src, None) {
                if kind != JobKind::Main {
                    continue;
                }
                let key = (error_src.text.clone(), i, [mk, gk].concat());
                match results.get(&key) {
                    Some(Ok(v)) => {
                        let none: TextureLookup = &|_, _| None;
                        match build_pass(
                            gpu,
                            v,
                            &out.values,
                            none,
                            defaults,
                            shader,
                            PassTarget::Camera(opts.camera),
                        ) {
                            Ok(p) => out.passes.push(p),
                            Err(e) => warnings.push(format!("error shader: {e}")),
                        }
                    }
                    Some(Err(e)) => warnings.push(format!("error shader: {e}")),
                    None => {}
                }
            }
            out
        };
        materials.push(error_material(gpu, &mut defaults, &mut warnings));
        for (guid, src, err) in &mat_src {
            if *err {
                material_index.insert(guid.clone(), 0);
                continue;
            }
            let m = &av.materials[guid];
            let tex_of = |prop: &str| -> Option<Arc<GpuTexture>> {
                m.textures
                    .get(prop)
                    .and_then(|g| textures.get(g).cloned().flatten())
            };
            let values = MaterialValues::new(&src.shader, m, &|p| tex_of(p).map(|t| t.size));
            let sub = src.subshader().expect("checked");
            let queue = material_queue(sub, Some(m));
            let mut mg = MaterialGpu {
                name: m.material.name.clone(),
                values,
                queue,
                passes: Vec::new(),
                casters: Vec::new(),
                grabs: Vec::new(),
            };
            let mut failed = false;
            // Subshader pass index of each entry in `mg.passes`, to place GrabPasses.
            let mut pass_src: Vec<usize> = Vec::new();
            for (i, mk, gk, kind) in jobs_for(src, Some(m)) {
                let add = AddKind::of(&gk);
                let caster = kind == JobKind::Caster;
                let key = (src.text.clone(), i, [mk, gk].concat());
                let r = match results.get(&key) {
                    Some(Ok(v)) => build_pass(
                        gpu,
                        v,
                        &mg.values,
                        &|name, dim| {
                            if let Some(t) = light_tex.get(add, name) {
                                return Some(t);
                            }
                            tex_of(name).filter(|t| match dim {
                                wgpu::TextureViewDimension::D2 => !t.cube,
                                wgpu::TextureViewDimension::Cube => t.cube,
                                _ => false,
                            })
                        },
                        &mut defaults,
                        &src.shader,
                        if caster {
                            PassTarget::Caster
                        } else {
                            PassTarget::Camera(opts.camera)
                        },
                    )
                    .map(|p| PassGpu { light: add, ..p }),
                    Some(Err(e)) => Err(e.clone()),
                    None => Err("not compiled".into()),
                };
                match r {
                    Ok(p) if caster => mg.casters.push(p),
                    Ok(p) => {
                        mg.passes.push(p);
                        pass_src.push(i);
                    }
                    // Without a caster the material just casts no shadow.
                    Err(e) if caster => {
                        warnings.push(format!("{} shadow caster {i}: {e}", m.material.name));
                    }
                    // A stage wgpu can't run (geometry, tessellation) drops just that pass:
                    // the shader is valid in Unity, so the error shader would be further off.
                    Err(e) if e.contains("not supported yet") => {
                        warnings.push(format!("{} pass {i}: {e}; pass skipped", m.material.name));
                    }
                    Err(e) => {
                        warnings.push(format!("{} pass {i}: {e}", m.material.name));
                        failed = true;
                    }
                }
            }
            for (gi, p) in sub.passes.iter().enumerate() {
                if let shaderlab::Pass::Grab { texture, .. } = p {
                    let at = pass_src.iter().filter(|&&i| i < gi).count();
                    let name = texture.clone().unwrap_or_else(|| "_GrabTexture".into());
                    if !grab_names.contains(&name) {
                        grab_names.push(name.clone());
                    }
                    mg.grabs.push((at, name, texture.is_none()));
                }
            }
            if failed {
                material_index.insert(guid.clone(), 0);
            } else {
                material_index.insert(guid.clone(), materials.len());
                materials.push(mg);
            }
        }

        let collector = opts
            .shadows
            .then(|| Collector::new(gpu, compiler, &mut defaults, &mut warnings));

        // Renderers and draws.
        let most = av
            .meshes
            .values()
            .map(|m| m.vertex_count)
            .max()
            .unwrap_or(1)
            .max(1);
        let channel_defaults = [[1.0f32; 4], [0.0, 0.0, 0.0, 1.0]].map(|v| {
            use wgpu::util::DeviceExt;
            let one: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("default vertex channel"),
                    contents: &one.repeat(most),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        memory.meshes += 2 * most as u64 * CHANNEL_STRIDE;
        let mut scene = Scene {
            renderers: Vec::new(),
            materials,
            material_index,
            draws: Vec::new(),
            casters: [Vec::new(), Vec::new()],
            targets: None,
            grab_names,
            shadow: None,
            collector,
            camera_depth: false,
            depth_copy: None,
            blit: None,
            staging: None,
            fill_cache: Default::default(),
            profile: None,
            memory,
            channel_defaults,
            draft: None,
            camera: opts.camera,
            warnings,
            background: [0.19, 0.30, 0.47, 0.0],
        };
        for (ri, r) in av.renderers.iter().enumerate() {
            let Some((mesh_guid, _)) = &r.mesh else {
                continue;
            };
            let Some(mesh) = av.meshes.get(mesh_guid) else {
                continue;
            };
            let mut rg = upload_mesh(gpu, mesh, ri, mesh_guid, &mut scene.warnings);
            let gi = scene.renderers.len();
            rg.slots = vec![None; r.materials.len()];
            for (slot, mat) in r.materials.iter().enumerate() {
                rg.slots[slot] = rg.submeshes.len().checked_sub(1).and_then(|last| {
                    let submesh = slot.min(last);
                    (rg.submeshes[submesh].1 != 0).then(|| (submesh, scene.material_of(mat)))
                });
            }
            scene.memory.meshes += rg.bytes;
            scene.renderers.push(rg);
            for slot in 0..r.materials.len() {
                scene.ensure_draws(gpu, gi, slot);
            }
        }
        Ok(scene)
    }

    fn material_of(&self, guid: &Option<String>) -> usize {
        guid.as_ref()
            .and_then(|g| self.material_index.get(g).copied())
            .unwrap_or(0)
    }

    /// Creates the draws for a renderer slot's current material if they don't exist yet.
    fn ensure_draws(&mut self, gpu: &Gpu, gi: usize, slot: usize) {
        let Some((submesh, mi)) = self.renderers[gi].slots[slot] else {
            return;
        };
        if self
            .draws
            .iter()
            .any(|d| d.renderer == gi && d.slot == slot && d.material == mi)
        {
            return;
        }
        let m = &self.materials[mi];
        let targets = self.targets.as_ref();
        let camera_depth = self.camera_depth;
        let item = |pi: usize, p: &PassGpu, light: Option<usize>| -> DrawItem {
            let buffers = uniform_buffers(gpu, &p.cbuffers);
            let bind_group = bind_group(gpu, p, &buffers, targets, camera_depth);
            DrawItem {
                renderer: gi,
                slot,
                submesh,
                material: mi,
                pass: pi,
                light,
                written: vec![Vec::new(); buffers.len()],
                buffers,
                bind_group,
            }
        };
        for (pi, p) in m.passes.iter().enumerate() {
            match p.light {
                Some(_) => {
                    for k in 0..uniforms::MAX_PIXEL_LIGHTS {
                        self.draws.push(item(pi, p, Some(k)));
                    }
                }
                None => self.draws.push(item(pi, p, None)),
            }
        }
        for (pi, p) in m.casters.iter().enumerate() {
            for list in &mut self.casters {
                list.push(item(pi, p, None));
            }
        }
    }

    /// Deforms every renderer for `state` and uploads the vertices.
    pub fn update(&mut self, gpu: &Gpu, av: &Avatar, state: &AnimState) {
        // Material swaps.
        for gi in 0..self.renderers.len() {
            let ai = self.renderers[gi].avatar_index;
            for slot in 0..self.renderers[gi].slots.len() {
                let Some(guid) = state.materials[ai].get(slot) else {
                    continue;
                };
                let mi = self.material_of(guid);
                if let Some((_, cur)) = &mut self.renderers[gi].slots[slot]
                    && *cur != mi
                {
                    *cur = mi;
                    self.ensure_draws(gpu, gi, slot);
                }
            }
        }
        let pose = &state.pose;
        let world = pose.world_matrices(av);
        for rg in &mut self.renderers {
            let ai = rg.avatar_index;
            let r = &av.renderers[ai];
            rg.visible = state.renderer_enabled[ai] && pose.active_in_hierarchy(av, r.node);
            if rg.props != state.material_props[ai] {
                rg.props = state.material_props[ai].clone();
                rg.props_gen += 1;
            }
            if !rg.visible {
                continue;
            }
            let mesh = &av.meshes[&rg.mesh_guid];
            let d = pose::deform(r, mesh, &world, &state.blend_weights[ai]);
            let mut bytes = Vec::with_capacity(d.positions.len() * DYN_STRIDE as usize);
            for i in 0..d.positions.len() {
                for f in d.positions[i]
                    .iter()
                    .chain(&d.normals[i])
                    .chain(&d.tangents[i])
                {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
            }
            gpu.queue.write_buffer(&rg.dynamic, 0, &bytes);
            let mut lo = [f32::MAX; 3];
            let mut hi = [f32::MIN; 3];
            for p in &d.positions {
                let w = math::point(&d.object_to_world, *p);
                for k in 0..3 {
                    lo[k] = lo[k].min(w[k]);
                    hi[k] = hi[k].max(w[k]);
                }
            }
            rg.object_to_world = d.object_to_world;
            rg.bounds = (lo, hi);
            rg.center = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
        }
    }

    /// World-space bounds of the visible renderers' deformed vertices, with the renderers
    /// sorted by size (largest first) for spotting stray geometry.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for rg in self.renderers.iter().filter(|r| r.visible) {
            for k in 0..3 {
                lo[k] = lo[k].min(rg.bounds.0[k]);
                hi[k] = hi[k].max(rg.bounds.1[k]);
            }
        }
        (lo, hi)
    }

    /// Visible renderers' bounds by avatar renderer index.
    pub fn renderer_bounds(&self) -> Vec<(usize, [f32; 3], [f32; 3])> {
        self.renderers
            .iter()
            .filter(|r| r.visible)
            .map(|r| (r.avatar_index, r.bounds.0, r.bounds.1))
            .collect()
    }

    /// Draws a frame and reads it back as tightly packed sRGB RGBA8.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
    ) -> Vec<u8> {
        let (w, h) = size;
        let out_tex = self.render_texture(gpu, camera, light, time, size);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let row = (w * 4).div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            out_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            out_tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("map readback"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let data = readback.get_mapped_range(..).expect("mapped").to_vec();
        // The render texture is upside down: return rows top to bottom (as `ReadPixels` into
        // a texture saved as PNG does).
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in (0..h).rev() {
            let s = (y * row) as usize;
            out.extend_from_slice(&data[s..s + (w * 4) as usize]);
        }
        out
    }

    /// Uploads the constant buffers in `fills` (`(list, index, bytes per buffer)`, list 0 and 1
    /// being the casters, 2 the draws) whose bytes differ from what they last held.
    fn upload(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        fills: Vec<(usize, usize, Vec<Vec<u8>>)>,
    ) {
        let mut bytes: Vec<u8> = Vec::new();
        let mut copies: Vec<(u64, wgpu::Buffer, u64)> = Vec::new();
        for (list, i, cbs) in fills {
            let d = match list {
                2 => &mut self.draws[i],
                v => &mut self.casters[v][i],
            };
            for (k, b) in cbs.into_iter().enumerate() {
                if d.written[k] != b {
                    copies.push((bytes.len() as u64, d.buffers[k].clone(), b.len() as u64));
                    bytes.extend_from_slice(&b);
                    d.written[k] = b;
                }
            }
        }
        if copies.is_empty() {
            return;
        }
        let size = bytes.len() as u64;
        if self.staging.as_ref().is_none_or(|s| s.size() < size) {
            self.staging = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("constant buffer staging"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let staging = self.staging.as_ref().expect("made above");
        gpu.queue.write_buffer(staging, 0, &bytes);
        for (offset, buf, len) in copies {
            enc.copy_buffer_to_buffer(staging, offset, &buf, 0, len);
        }
    }

    /// Draws a frame and submits it, leaving it on the GPU: the returned 8-bit sRGB
    /// (`Rgba8UnormSrgb`) texture, sampleable, **upside down** like every Unity render
    /// texture on D3D (row 0 is the bottom of the image). Valid until the next call.
    pub fn render_texture(
        &mut self,
        gpu: &Gpu,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
    ) -> &wgpu::Texture {
        let (w, h) = size;
        let background = self.background;
        let camera_depth = camera.depth_texture || light.shadows.is_some();
        let resized = self.targets.as_ref().is_none_or(|t| t.size != size);
        if resized {
            self.targets = Some(make_targets(gpu, size, &self.grab_names, self.camera));
        }
        if resized || camera_depth != self.camera_depth {
            // Screen textures changed: rebind them.
            self.camera_depth = camera_depth;
            let targets = self.targets.as_ref();
            for d in &mut self.draws {
                let p = &self.materials[d.material].passes[d.pass];
                if p.texture_names
                    .iter()
                    .any(|n| targets.is_some_and(|t| t.views.contains_key(n)))
                {
                    d.bind_group = bind_group(gpu, p, &d.buffers, targets, camera_depth);
                }
            }
        }
        let frame = uniforms::frame_values(camera, light, time, w, h);
        let shadow_view = light
            .shadows
            .map(|s| ShadowView::new(camera, w as f32 / h as f32, light, &s));
        let current = |d: &DrawItem| {
            let r = &self.renderers[d.renderer];
            r.visible && r.slots[d.slot].is_some_and(|(_, m)| m == d.material)
        };
        // Unity's order: render queue, then (transparent queues) back to front.
        let cam = camera.position;
        let dist = |r: &RendererGpu| {
            let d: [f32; 3] = std::array::from_fn(|k| r.center[k] - cam[k]);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        let mut order: Vec<usize> = (0..self.draws.len())
            .filter(|&i| {
                let d = &self.draws[i];
                let lit = match (d.light, self.materials[d.material].passes[d.pass].light) {
                    (Some(k), Some(kind)) => light.lights.get(k).is_some_and(|l| kind.matches(l)),
                    _ => true,
                };
                lit && current(d)
            })
            .collect();
        order.sort_by(|&a, &b| {
            let (da, db) = (&self.draws[a], &self.draws[b]);
            let (qa, qb) = (
                self.materials[da.material].queue,
                self.materials[db.material].queue,
            );
            qa.cmp(&qb).then_with(|| {
                if qa > 2500 {
                    dist(&self.renderers[db.renderer])
                        .total_cmp(&dist(&self.renderers[da.renderer]))
                        .then(a.cmp(&b))
                } else {
                    a.cmp(&b)
                }
            })
        });
        // Constant buffer contents of every draw; only those that changed since the last frame
        // are uploaded (one staging write, then GPU copies), as most hold material values.
        // Variables named by the per-frame, per-object and per-light values are rewritten each
        // frame; the rest come from the material and are cached per draw (as Unity keeps
        // material constant buffers between frames).
        let light_values = shadow_view.map(|sv| sv.caster_values());
        let draw_vals: Vec<HashMap<&'static str, Val>> = self
            .renderers
            .iter()
            .map(|r| uniforms::draw_values(&r.object_to_world))
            .collect();
        let light_vals: Vec<HashMap<&'static str, Val>> =
            light.lights.iter().map(|l| l.values()).collect();
        let mut dynamic: HashSet<&'static str> = frame.keys().copied().collect();
        dynamic.extend(uniforms::draw_values(&math::IDENTITY).keys().copied());
        for m in light_vals.iter().chain(&light_values) {
            dynamic.extend(m.keys().copied());
        }
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut names: Vec<&str> = dynamic.iter().copied().collect();
            names.sort_unstable();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            names.hash(&mut h);
            h.finish()
        };
        let mut cache = std::mem::take(&mut self.fill_cache);
        cache[0].resize_with(self.casters[0].len(), || None);
        cache[1].resize_with(self.casters[1].len(), || None);
        cache[2].resize_with(self.draws.len(), || None);
        let mut fills: Vec<(usize, usize, Vec<Vec<u8>>)> = Vec::new();
        let write = |d: &DrawItem,
                     p: &PassGpu,
                     view: Option<&HashMap<&'static str, Val>>,
                     cached: &mut Option<StaticFill>| {
            let r = &self.renderers[d.renderer];
            let m = &self.materials[d.material];
            let per_draw = &draw_vals[d.renderer];
            let per_light = d.light.map(|k| &light_vals[k]);
            let material = |name: &str| -> Option<Val> {
                r.props
                    .get(name)
                    .map(|o| Val::V(m.values.animated(name, o)))
                    .or_else(|| m.values.values.get(name).map(|v| Val::V(v.clone())))
            };
            let look = |name: &str| -> Option<Val> {
                per_light
                    .and_then(|l| l.get(name))
                    .or_else(|| view.and_then(|v| v.get(name)))
                    .or_else(|| per_draw.get(name))
                    .or_else(|| frame.get(name))
                    .cloned()
                    .or_else(|| material(name))
            };
            let key = (sig, r.props_gen);
            if cached.as_ref().is_none_or(|c| c.key != key) {
                let fixed = |name: &str| {
                    if dynamic.contains(name) {
                        None
                    } else {
                        material(name)
                    }
                };
                *cached = Some(StaticFill {
                    key,
                    bytes: p
                        .cbuffers
                        .iter()
                        .map(|cb| uniforms::fill(cb, &fixed))
                        .collect(),
                    dynamic: p
                        .cbuffers
                        .iter()
                        .map(|cb| {
                            (0..cb.variables.len())
                                .filter(|&i| dynamic.contains(cb.variables[i].name.as_str()))
                                .collect()
                        })
                        .collect(),
                });
            }
            let c = cached.as_ref().expect("filled above");
            p.cbuffers
                .iter()
                .zip(&c.bytes)
                .zip(&c.dynamic)
                .map(|((cb, bytes), dyn_vars)| {
                    let mut out = bytes.clone();
                    for &i in dyn_vars {
                        let v = &cb.variables[i];
                        if let Some(val) = look(&v.name) {
                            uniforms::write(&mut out, v, &val);
                        }
                    }
                    out
                })
                .collect::<Vec<_>>()
        };
        for &i in &order {
            let d = &self.draws[i];
            fills.push((
                2,
                i,
                write(
                    d,
                    &self.materials[d.material].passes[d.pass],
                    None,
                    &mut cache[2][i],
                ),
            ));
        }
        // Casters: every current one into the light's map; opaque ones into the camera depth.
        let casters: [Vec<usize>; 2] = std::array::from_fn(|v| {
            (0..self.casters[v].len())
                .filter(|&i| {
                    let d = &self.casters[v][i];
                    current(d) && (v == 0 || self.materials[d.material].queue <= 2500)
                })
                .collect()
        });
        for (v, list) in casters.iter().enumerate() {
            if (v == 0 && light_values.is_none()) || (v == 1 && !camera_depth) {
                continue;
            }
            for &i in list {
                let d = &self.casters[v][i];
                let p = &self.materials[d.material].casters[d.pass];
                fills.push((
                    v,
                    i,
                    write(
                        d,
                        p,
                        if v == 0 { light_values.as_ref() } else { None },
                        &mut cache[v][i],
                    ),
                ));
            }
        }
        self.fill_cache = cache;

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if let Some(p) = &mut self.profile {
            p.begin(&mut enc);
        }
        self.upload(gpu, &mut enc, fills);
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "constant buffers");
        }
        let draw = |pass: &mut wgpu::RenderPass, d: &DrawItem, p: &PassGpu| {
            let r = &self.renderers[d.renderer];
            let (first, count, base) = r.submeshes[d.submesh];
            pass.set_pipeline(&p.pipeline);
            pass.set_bind_group(0, &d.bind_group, &[]);
            pass.set_vertex_buffer(0, r.dynamic.slice(..));
            for c in 0..CHANNELS {
                let b = channel(r, &self.channel_defaults, c);
                pass.set_vertex_buffer(1 + c as u32, b.slice(..));
            }
            pass.set_index_buffer(r.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_stencil_reference(p.stencil_ref);
            pass.draw_indexed(first..first + count, base, 0..1);
        };
        let depth_pass = |enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, v: usize| {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow casters"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                ..Default::default()
            });
            for &i in &casters[v] {
                let d = &self.casters[v][i];
                draw(&mut pass, d, &self.materials[d.material].casters[d.pass]);
            }
        };
        let t = self.targets.as_ref().expect("made above");
        let shadow_target = t.screen_shadow.create_view(&Default::default());
        if camera_depth {
            depth_pass(&mut enc, &t.depth1.create_view(&Default::default()), 1);
            let copy = self.depth_copy.get_or_insert_with(|| DepthCopy::new(gpu));
            copy.run(gpu, &mut enc, &t.depth1, &t.camera_depth);
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "depth prepass");
        }
        if let (Some(sv), Some(s)) = (&shadow_view, light.shadows) {
            if self
                .shadow
                .as_ref()
                .is_none_or(|g| g.resolution != s.resolution)
            {
                self.shadow = Some(ShadowGpu::new(gpu, s.resolution));
            }
            let g = self.shadow.as_ref().expect("made above");
            let map_view = g.map.create_view(&Default::default());
            depth_pass(&mut enc, &map_view, 0);
            if let Some(p) = &mut self.profile {
                p.mark(&mut enc, "shadow map");
            }
            let own = collector_values(sv, &s);
            let look = |name: &str| own.get(name).or_else(|| frame.get(name)).cloned();
            let rays = collector_rays(camera, w as f32 / h as f32);
            let drawn = self.collector.as_ref().is_some_and(|c| {
                c.collect(
                    gpu,
                    &mut enc,
                    t,
                    &g.map,
                    &shadow_target,
                    s.soft,
                    &rays,
                    &look,
                )
            });
            if !drawn {
                clear_white(&mut enc, &shadow_target);
            }
        } else {
            // No shadows: fully lit.
            clear_white(&mut enc, &shadow_target);
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "screen shadows");
        }

        let color_view = t.color.create_view(&Default::default());
        let resolve_view = t.resolve.create_view(&Default::default());
        let depth_view = t.depth.create_view(&Default::default());
        // Forward passes, split where a GrabPass copies the frame so far.
        let grab_at = |k: usize, grabbed: &[String]| -> Option<&str> {
            let d = &self.draws[order[k]];
            if d.light.is_some_and(|l| l > 0) {
                return None;
            }
            self.materials[d.material]
                .grabs
                .iter()
                .find(|(at, name, per_object)| {
                    *at == d.pass && (*per_object || !grabbed.contains(name))
                })
                .map(|(_, name, _)| name.as_str())
        };
        let mut grabbed: Vec<String> = Vec::new();
        let mut k = 0;
        let mut first = true;
        let mut grab_done = usize::MAX;
        while first || k < order.len() {
            {
                let load = |clear| {
                    if first {
                        wgpu::LoadOp::Clear(clear)
                    } else {
                        wgpu::LoadOp::Load
                    }
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("forward"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: Some(&resolve_view),
                        ops: wgpu::Operations {
                            load: if first {
                                wgpu::LoadOp::Clear(wgpu::Color {
                                    r: background[0],
                                    g: background[1],
                                    b: background[2],
                                    a: background[3],
                                })
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: load(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: Some(wgpu::Operations {
                            load: if first {
                                wgpu::LoadOp::Clear(0)
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        }),
                    }),
                    ..Default::default()
                });
                first = false;
                while k < order.len() {
                    if grab_done != k && grab_at(k, &grabbed).is_some() {
                        break;
                    }
                    let d = &self.draws[order[k]];
                    draw(&mut pass, d, &self.materials[d.material].passes[d.pass]);
                    k += 1;
                }
            }
            if k < order.len() {
                let name = grab_at(k, &grabbed)
                    .expect("stopped for a grab")
                    .to_string();
                enc.copy_texture_to_texture(
                    t.resolve.as_image_copy(),
                    t.grabs[&name].as_image_copy(),
                    t.resolve.size(),
                );
                grabbed.push(name);
                grab_done = k;
            }
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "forward passes and grabs");
        }
        // HDR: the intermediate is blitted into the 8-bit sRGB output (a plain copy: the
        // hardware sRGB-encodes the written value).
        let out_tex = match &t.output {
            Some(o) => {
                let blit = self
                    .blit
                    .get_or_insert_with(|| Blit::new(gpu, OUTPUT_FORMAT));
                blit.run(gpu, &mut enc, &t.resolve, o);
                o
            }
            None => &t.resolve,
        };
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "output");
            p.finish(&mut enc);
        }
        gpu.queue.submit([enc.finish()]);
        out_tex
    }

    /// Material names with their render queues and pass counts.
    pub fn material_summary(&self) -> Vec<(String, i32, usize)> {
        self.materials
            .iter()
            .map(|m| (m.name.clone(), m.queue, m.passes.len()))
            .collect()
    }
}

/// A material's render queue: its custom queue, else the subshader's `Queue` tag.
fn material_queue(sub: &shaderlab::SubShader, m: Option<&MaterialAsset>) -> i32 {
    match m {
        Some(m) if m.material.custom_render_queue >= 0 => m.material.custom_render_queue,
        _ => queue_from_tags(&sub.tags),
    }
}

fn queue_from_tags(tags: &[(String, String)]) -> i32 {
    let Some((_, q)) = tags.iter().find(|(k, _)| k.eq_ignore_ascii_case("Queue")) else {
        return 2000;
    };
    let (name, off) = match q.find(['+', '-']) {
        Some(i) => (&q[..i], q[i..].trim_start_matches('+').parse().unwrap_or(0)),
        None => (q.as_str(), 0),
    };
    let base = match name.trim().to_ascii_lowercase().as_str() {
        "background" => 1000,
        "geometry" => 2000,
        "alphatest" => 2450,
        "transparent" => 3000,
        "overlay" => 4000,
        other => other.parse().unwrap_or(2000),
    };
    base + off
}

fn make_targets(
    gpu: &Gpu,
    (w, h): (u32, u32),
    grab_names: &[String],
    camera: CameraTarget,
) -> Targets {
    let tex = |format, samples, usage| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    use wgpu::TextureUsages as U;
    let depth1 = tex(DEPTH_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
    let screen_shadow = tex(
        SCREEN_SHADOW_FORMAT,
        1,
        U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
    );
    let grabs: HashMap<String, wgpu::Texture> = grab_names
        .iter()
        .map(|n| {
            (
                n.clone(),
                tex(camera.format(), 1, U::TEXTURE_BINDING | U::COPY_DST),
            )
        })
        .collect();
    let mut views: HashMap<String, wgpu::TextureView> = grabs
        .iter()
        .map(|(n, t)| (n.clone(), t.create_view(&Default::default())))
        .collect();
    let camera_depth = tex(
        wgpu::TextureFormat::Depth32Float,
        1,
        U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
    );
    views.insert(
        CAMERA_DEPTH.into(),
        camera_depth.create_view(&Default::default()),
    );
    views.insert(
        SHADOW_MAP.into(),
        screen_shadow.create_view(&Default::default()),
    );
    Targets {
        size: (w, h),
        color: tex(camera.format(), camera.msaa, U::RENDER_ATTACHMENT),
        resolve: tex(
            camera.format(),
            1,
            U::RENDER_ATTACHMENT | U::COPY_SRC | U::TEXTURE_BINDING,
        ),
        output: camera.hdr.then(|| {
            tex(
                OUTPUT_FORMAT,
                1,
                U::RENDER_ATTACHMENT | U::COPY_SRC | U::TEXTURE_BINDING,
            )
        }),
        depth: tex(DEPTH_FORMAT, camera.msaa, U::RENDER_ATTACHMENT),
        depth1,
        camera_depth,
        screen_shadow,
        grabs,
        views,
    }
}

/// Clears a screen-space shadow map to fully lit.
fn clear_white(enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("no shadows"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
}

/// The camera rays the collector's quad carries (`TEXCOORD1`), for corners (0,0), (1,0),
/// (1,1), (0,1): view-space far-plane corners, z forward. This is `0x18038d000`'s branch for
/// a camera with an implicit projection (`fieldOfView` driven), in its float operation order.
fn collector_rays(camera: &Camera, aspect: f32) -> [[f32; 3]; 4] {
    let half = (camera.fov_y / 360.0) * 2.0 * std::f32::consts::PI * 0.5;
    let far = camera.far;
    let y = half.tan() * far;
    let x = y * aspect;
    [[-x, -y, far], [x, -y, far], [x, y, far], [-x, y, far]]
}

/// What `ComputeScreenSpaceShadowMap` binds for its draw on top of the camera's values:
/// identity model and view, the full-screen ortho projection, the light's shadow matrix and
/// the map's texel size.
fn collector_values(sv: &ShadowView, s: &uniforms::Shadows) -> HashMap<&'static str, Val> {
    // `LoadFullScreenOrthoMatrix` as `0x18038d000` stores it: ortho(0, 1, 0, 1, −1, 100).
    let ortho: Mat4 = [
        [2.0, 0.0, 0.0, -1.0],
        [0.0, 2.0, 0.0, -1.0],
        [
            0.0,
            0.0,
            f32::from_bits(0xbca2_37c3),
            f32::from_bits(0xbf7a_ee42),
        ],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let proj = math::gpu_projection_rt(&ortho);
    let res = s.resolution as f32;
    let mut m = HashMap::new();
    for name in [
        "unity_ObjectToWorld",
        "unity_WorldToObject",
        "unity_MatrixV",
        "unity_MatrixInvV",
    ] {
        m.insert(name, Val::M(math::IDENTITY));
    }
    m.insert("glstate_matrix_projection", Val::M(proj));
    m.insert("unity_MatrixVP", Val::M(proj));
    m.insert("unity_MatrixInvP", Val::M(math::inverse(&proj)));
    m.insert("unity_MatrixInvVP", Val::M(math::inverse(&proj)));
    m.insert("unity_WorldToShadow", Val::M(sv.world_to_shadow));
    m.insert(
        "_ShadowMapTexture_TexelSize",
        Val::V(vec![1.0 / res, 1.0 / res, res, res]),
    );
    m
}

/// One uniform buffer per constant buffer.
fn uniform_buffers(gpu: &Gpu, cbuffers: &[ConstantBuffer]) -> Vec<wgpu::Buffer> {
    cbuffers
        .iter()
        .map(|cb| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&cb.name),
                size: (u64::from(cb.size).div_ceil(16) * 16).max(16),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
        .collect()
}

/// A draw's bind group: its constant buffers, its textures (screen textures from `targets`
/// when they exist) and the placeholder sampler.
fn bind_group(
    gpu: &Gpu,
    p: &PassGpu,
    buffers: &[wgpu::Buffer],
    targets: Option<&Targets>,
    camera_depth: bool,
) -> wgpu::BindGroup {
    let mut entries: Vec<wgpu::BindGroupEntry> = buffers
        .iter()
        .enumerate()
        .map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    for (j, (v, name)) in p.textures.iter().zip(&p.texture_names).enumerate() {
        let v = targets
            .filter(|_| camera_depth || name != CAMERA_DEPTH)
            .and_then(|t| t.views.get(name))
            .unwrap_or(v);
        entries.push(wgpu::BindGroupEntry {
            binding: (buffers.len() + j) as u32,
            resource: wgpu::BindingResource::TextureView(v),
        });
    }
    entries.push(wgpu::BindGroupEntry {
        binding: (buffers.len() + p.textures.len()) as u32,
        resource: wgpu::BindingResource::Sampler(&gpu.samplers.samplers[0]),
    });
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.bgl,
        entries: &entries,
    })
}

/// Copies a depth texture into a `Depth32Float` one (which shaders can sample).
struct DepthCopy {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

const DEPTH_COPY_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_depth_2d;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) p: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(src, vec2<i32>(p.xy), 0);
}
"#;

impl DepthCopy {
    fn new(gpu: &Gpu) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("depth copy"),
                source: wgpu::ShaderSource::Wgsl(DEPTH_COPY_WGSL.into()),
            });
        let bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("depth copy"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }],
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth copy"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        DepthCopy { pipeline, bgl }
    }

    fn run(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        dst: &wgpu::Texture,
    ) {
        let view = src.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let dst_view = dst.create_view(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth copy"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &dst_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Copies a color texture texel for texel into a render target of another format.
struct Blit {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

const BLIT_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src, vec2<i32>(p.xy), 0);
}
"#;

impl Blit {
    fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("blit"),
                source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
            });
        let bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("blit"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }],
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("blit"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        Blit { pipeline, bgl }
    }

    fn run(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        dst: &wgpu::Texture,
    ) {
        let view = src.create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let dst_view = dst.create_view(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The directional light's shadow map.
struct ShadowGpu {
    resolution: u32,
    map: wgpu::Texture,
}

impl ShadowGpu {
    fn new(gpu: &Gpu, resolution: u32) -> Self {
        let map = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        ShadowGpu { resolution, map }
    }
}

/// `_ShadowMapTexture`: the light's depth map in the collector, the screen-space shadows in
/// `ForwardBase` passes.
const SHADOW_MAP: &str = "_ShadowMapTexture";
/// The screen-space shadow map's format.
const SCREEN_SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Unity's collector shader, under the built-in shaders' root.
const COLLECTOR_SHADER: &str = "DefaultResourcesExtra/Internal-ScreenSpaceShadows.shader";

/// Unity's screen-space shadow collector (`ComputeScreenSpaceShadowMap`): its own
/// `Hidden/Internal-ScreenSpaceShadows` shader drawn over a full-screen quad, turning the
/// camera depth and the light's map into the `_ShadowMapTexture` `ForwardBase` passes sample.
struct Collector {
    /// By `Shadows::soft`: the `HardShadow` and `PCF_SOFT` subshaders.
    passes: [Option<(PassGpu, Vec<wgpu::Buffer>)>; 2],
    /// The quad: positions (`DYN_STRIDE`), static channels ([`CHANNELS`]), indices.
    dynamic: wgpu::Buffer,
    channels: Vec<wgpu::Buffer>,
    indices: wgpu::Buffer,
}

impl Collector {
    /// Compiles both variants a one-cascade stable-fit light uses: `SetShadowsKeywords`
    /// enables `SHADOWS_SPLIT_SPHERES` for stable fit, `SetCascadedShadowShaderParams`
    /// `SHADOWS_SINGLE_CASCADE` for one cascade.
    fn new(
        gpu: &Gpu,
        compiler: &ShaderCompiler,
        defaults: &mut Defaults,
        warnings: &mut Vec<String>,
    ) -> Self {
        let root = compiler.env.cg_includes.parent().unwrap_or(Path::new("."));
        let path = root.join(COLLECTOR_SHADER);
        let src = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|t| ShaderSource::parse(&t, path.parent().unwrap_or(root)));
        let keywords: Vec<String> = vec![
            "SHADOWS_SINGLE_CASCADE".into(),
            "SHADOWS_SPLIT_SPHERES".into(),
        ];
        let passes = ["HardShadow", "PCF_SOFT"].map(|filter| {
            let built = src.as_ref().map_err(Clone::clone).and_then(|src| {
                let mut src = ShaderSource {
                    text: src.text.clone(),
                    shader: src.shader.clone(),
                    dir: src.dir.clone(),
                    sub: 0,
                };
                if !src.select_subshader("ShadowmapFilter", filter) {
                    return Err(format!("no {filter} subshader"));
                }
                let v = compiler.pass_variant(&src, 0, &[], &keywords)?;
                let none: TextureLookup = &|_, _| None;
                let p = build_pass(
                    gpu,
                    &v,
                    &MaterialValues::default(),
                    none,
                    defaults,
                    &src.shader,
                    PassTarget::Collector,
                )?;
                let buffers = uniform_buffers(gpu, &p.cbuffers);
                Ok((p, buffers))
            });
            built
                .map_err(|e| warnings.push(format!("shadow collector ({filter}): {e}")))
                .ok()
        });
        let buffer = |label, size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as B;
        let indices = buffer("collector indices", 24, B::INDEX);
        // [uncertain] Unity's immediate-mode quad split.
        let idx: Vec<u8> = [0u32, 1, 2, 0, 2, 3]
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        gpu.queue.write_buffer(&indices, 0, &idx);
        Collector {
            passes,
            dynamic: buffer("collector positions", 4 * DYN_STRIDE, B::VERTEX),
            channels: (0..CHANNELS)
                .map(|_| buffer("collector channel", 4 * CHANNEL_STRIDE, B::VERTEX))
                .collect(),
            indices,
        }
    }

    /// Draws the soft or hard variant into `out`. `frame` holds the camera's values;
    /// `values` the collector's own (matrices, light shadow matrices).
    #[allow(clippy::too_many_arguments)]
    fn collect(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        t: &Targets,
        map: &wgpu::Texture,
        out: &wgpu::TextureView,
        soft: bool,
        rays: &[[f32; 3]; 4],
        look: &dyn Fn(&str) -> Option<Val>,
    ) -> bool {
        let Some((p, buffers)) = &self.passes[usize::from(soft)] else {
            return false;
        };
        // The quad `0x18038d000` emits: corners (0,0), (1,0), (1,1), (0,1) at z 0.1, uv = the
        // corner, TEXCOORD1 = the camera ray through it.
        let corners = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut dynamic = vec![0u8; (4 * DYN_STRIDE) as usize];
        let mut uv0 = vec![0u8; (4 * CHANNEL_STRIDE) as usize];
        let mut uv1 = vec![0u8; (4 * CHANNEL_STRIDE) as usize];
        let put = |buf: &mut [u8], at: usize, xs: &[f32]| {
            for (k, x) in xs.iter().enumerate() {
                buf[at + 4 * k..at + 4 * k + 4].copy_from_slice(&x.to_le_bytes());
            }
        };
        for (i, ([x, y], r)) in corners.iter().zip(rays).enumerate() {
            put(&mut dynamic, i * DYN_STRIDE as usize, &[*x, *y, 0.1]);
            let s = i * CHANNEL_STRIDE as usize;
            put(&mut uv0, s, &[*x, *y, 0.0, 0.0]);
            put(&mut uv1, s, &[r[0], r[1], r[2], 0.0]);
        }
        gpu.queue.write_buffer(&self.dynamic, 0, &dynamic);
        gpu.queue.write_buffer(&self.channels[1], 0, &uv0);
        gpu.queue.write_buffer(&self.channels[2], 0, &uv1);
        for (cb, buf) in p.cbuffers.iter().zip(buffers) {
            gpu.queue.write_buffer(buf, 0, &uniforms::fill(cb, look));
        }
        let map_view = map.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let camera_depth = t.camera_depth.create_view(&Default::default());
        let mut entries: Vec<wgpu::BindGroupEntry> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        for (j, (v, name)) in p.textures.iter().zip(&p.texture_names).enumerate() {
            let v = match name.as_str() {
                SHADOW_MAP => &map_view,
                CAMERA_DEPTH => &camera_depth,
                _ => v,
            };
            entries.push(wgpu::BindGroupEntry {
                binding: (buffers.len() + j) as u32,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: (buffers.len() + p.textures.len()) as u32,
            resource: wgpu::BindingResource::Sampler(&gpu.samplers.samplers[0]),
        });
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow collector"),
            layout: &p.bgl,
            entries: &entries,
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow collector"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, self.dynamic.slice(..));
        for (c, b) in self.channels.iter().enumerate() {
            pass.set_vertex_buffer(1 + c as u32, b.slice(..));
        }
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..6, 0, 0..1);
        true
    }
}

fn upload_texture(gpu: &Gpu, t: &crate::assets::TextureData, aniso: Anisotropic) -> GpuTexture {
    use wgpu::util::DeviceExt;
    let (size, format, mips, data) = if let Some(e) = &t.encoded {
        (e.size, e.format, e.levels.len(), e.levels.concat())
    } else {
        let base = &t.layers[0][0];
        let format = if t.settings.srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        // Layer-major: every mip of layer 0, then layer 1, ...
        let data: Vec<u8> = t
            .layers
            .iter()
            .flatten()
            .flat_map(|m| m.rgba.iter().copied())
            .collect();
        ((base.width, base.height), format, t.layers[0].len(), data)
    };
    let cube = t.is_cube();
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: t.layers.len().max(1) as u32,
            },
            mip_level_count: mips as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: cube.then_some(wgpu::TextureViewDimension::Cube),
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &data,
    );
    let s = &t.settings;
    GpuTexture {
        bytes: data.len() as u64,
        uncompressed: t.encoded.is_none(),
        view: texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if cube {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            }),
            ..Default::default()
        }),
        _texture: texture,
        size,
        sampler: SamplerKey::from_import(s.filter, s.wrap, i32::from(aniso.level(s.aniso))),
        cube,
    }
}

/// Unity's built-in light textures for `ForwardAdd` passes.
struct LightTextures {
    /// `_LightTexture0` (point) / `_LightTextureB0` (spot): attenuation by (distance / range)².
    atten: Arc<GpuTexture>,
    /// `_LightTexture0` (spot): the default soft spot cookie, read from alpha.
    cookie: Arc<GpuTexture>,
}

impl LightTextures {
    fn new(gpu: &Gpu) -> Self {
        // [uncertain] Unity's attenuation lookup: 1 / (1 + 25 d²), faded to 0 over the last
        // 20% of the range so lights end at `range`.
        let n = 1024u32;
        let atten: Vec<u8> = (0..n)
            .flat_map(|i| {
                let d2 = (i as f32 + 0.5) / n as f32;
                let fade = ((1.0 - d2) / (1.0 - 0.64)).clamp(0.0, 1.0);
                let a = 1.0 / (1.0 + 25.0 * d2) * fade.min(1.0);
                let b = (a * 255.0).round() as u8;
                [b; 4]
            })
            .collect();
        // [uncertain] Unity's default spot cookie: a radial soft disc reaching 0 at the UV edge.
        let c = 64u32;
        let cookie: Vec<u8> = (0..c * c)
            .flat_map(|i| {
                let (x, y) = ((i % c) as f32 + 0.5, (i / c) as f32 + 0.5);
                let r = ((x / c as f32 - 0.5).hypot(y / c as f32 - 0.5) * 2.0).min(1.0);
                let a = (1.0 - r * r).clamp(0.0, 1.0);
                let b = (a * 255.0).round() as u8;
                [b; 4]
            })
            .collect();
        let clamp = SamplerKey::from_import(1, [1, 1], 1);
        LightTextures {
            atten: Arc::new(upload_rgba(gpu, (n, 1), &atten, clamp)),
            cookie: Arc::new(upload_rgba(gpu, (c, c), &cookie, clamp)),
        }
    }

    fn get(&self, kind: Option<AddKind>, name: &str) -> Option<Arc<GpuTexture>> {
        match (kind?, name) {
            (AddKind::Point, "_LightTexture0") | (AddKind::Spot, "_LightTextureB0") => {
                Some(self.atten.clone())
            }
            (AddKind::Spot, "_LightTexture0") => Some(self.cookie.clone()),
            _ => None,
        }
    }
}

/// A linear RGBA8 2D texture without mips.
fn upload_rgba(gpu: &Gpu, (w, h): (u32, u32), data: &[u8], sampler: SamplerKey) -> GpuTexture {
    use wgpu::util::DeviceExt;
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        Default::default(),
        data,
    );
    GpuTexture {
        bytes: data.len() as u64,
        uncompressed: true,
        view: texture.create_view(&Default::default()),
        _texture: texture,
        size: (w, h),
        sampler,
        cube: false,
    }
}

/// Unity's camera depth texture (`Camera.depthTextureMode`), bound as a depth texture.
const CAMERA_DEPTH: &str = "_CameraDepthTexture";

fn is_camera_depth(name: &str, dim: wgpu::TextureViewDimension) -> bool {
    name == CAMERA_DEPTH && dim == wgpu::TextureViewDimension::D2
}

/// Default textures by (RGBA, view dimension), created on first use.
#[derive(Default)]
struct Defaults {
    made: HashMap<([u8; 4], u32), (wgpu::Texture, wgpu::TextureView)>,
    depth: Option<(wgpu::Texture, wgpu::TextureView)>,
}

fn dim_code(d: wgpu::TextureViewDimension) -> u32 {
    match d {
        wgpu::TextureViewDimension::D1 => 1,
        wgpu::TextureViewDimension::D2 => 2,
        wgpu::TextureViewDimension::D2Array => 3,
        wgpu::TextureViewDimension::Cube => 4,
        wgpu::TextureViewDimension::CubeArray => 5,
        wgpu::TextureViewDimension::D3 => 6,
    }
}

impl Defaults {
    /// A 1×1 depth texture: what `_CameraDepthTexture` is when the camera renders no depth
    /// (shaders test its size to tell).
    fn depth(&mut self, gpu: &Gpu) -> wgpu::TextureView {
        self.depth
            .get_or_insert_with(|| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("no camera depth"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let v = t.create_view(&Default::default());
                (t, v)
            })
            .1
            .clone()
    }

    fn get(
        &mut self,
        gpu: &Gpu,
        rgba: [u8; 4],
        dim: wgpu::TextureViewDimension,
    ) -> wgpu::TextureView {
        use wgpu::util::DeviceExt;
        let key = (rgba, dim_code(dim));
        if let Some((_, v)) = self.made.get(&key) {
            return v.clone();
        }
        let (dimension, layers) = match dim {
            wgpu::TextureViewDimension::D3 => (wgpu::TextureDimension::D3, 1),
            wgpu::TextureViewDimension::Cube | wgpu::TextureViewDimension::CubeArray => {
                (wgpu::TextureDimension::D2, 6)
            }
            _ => (wgpu::TextureDimension::D2, 1),
        };
        let data: Vec<u8> = (0..layers).flat_map(|_| rgba).collect();
        let tex = gpu.device.create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("default"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            Default::default(),
            &data,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(dim),
            ..Default::default()
        });
        self.made.insert(key, (tex, view.clone()));
        view
    }
}

/// Unity's default texture for a property default name.
fn default_color(name: &str) -> [u8; 4] {
    match name.to_ascii_lowercase().as_str() {
        "white" => [255, 255, 255, 255],
        "black" => [0, 0, 0, 0],
        "bump" => [128, 128, 255, 255],
        "red" => [255, 0, 0, 255],
        _ => [128, 128, 128, 128],
    }
}

fn view_dimension(b: &Binding) -> Result<wgpu::TextureViewDimension, String> {
    Ok(match b.dimension {
        4 => wgpu::TextureViewDimension::D2,
        5 => wgpu::TextureViewDimension::D2Array,
        8 => wgpu::TextureViewDimension::D3,
        9 => wgpu::TextureViewDimension::Cube,
        10 => wgpu::TextureViewDimension::CubeArray,
        d => return Err(format!("texture {}: dimension {d} not supported", b.name)),
    })
}

const SIT_CBUFFER: u32 = 0;
const SIT_TEXTURE: u32 = 2;
const SIT_SAMPLER: u32 = 3;
/// `D3D_SIF_COMPARISON_SAMPLER`.
const SIF_COMPARISON_SAMPLER: u32 = 2;
const D2: wgpu::TextureViewDimension = wgpu::TextureViewDimension::D2;

type TextureLookup<'a> = &'a dyn Fn(&str, wgpu::TextureViewDimension) -> Option<Arc<GpuTexture>>;

/// Builds the pipeline for one compiled pass of one material.
/// What a pass draws into.
#[derive(Debug, Clone, Copy)]
enum PassTarget {
    /// Depth only, single-sampled: the light's shadow map or the camera depth.
    Caster,
    /// The camera's color target.
    Camera(CameraTarget),
    /// The screen-space shadow map (Unity's shadow collector): no depth, and
    /// `_ShadowMapTexture` is the light's depth map.
    Collector,
}

fn build_pass(
    gpu: &Gpu,
    v: &PassVariant,
    mv: &MaterialValues,
    texture: TextureLookup<'_>,
    defaults: &mut Defaults,
    shader: &shaderlab::Shader,
    target: PassTarget,
) -> Result<PassGpu, String> {
    let (caster, camera) = match target {
        PassTarget::Caster | PassTarget::Collector => (true, None),
        PassTarget::Camera(c) => (false, Some(c)),
    };
    let collector = matches!(target, PassTarget::Collector);
    let is_depth = |name: &str, dim| {
        is_camera_depth(name, dim) || (collector && name == SHADOW_MAP && dim == D2)
    };
    let stages = [&v.vertex, &v.fragment];
    let mut cbuffers: Vec<ConstantBuffer> = Vec::new();
    let mut tex_names: Vec<(String, wgpu::TextureViewDimension)> = Vec::new();
    let mut maps: Vec<HashMap<(u8, u32), u32>> = vec![HashMap::new(), HashMap::new()];
    for (si, p) in stages.iter().enumerate() {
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
                    maps[si].insert((0, b.bind_point), i as u32);
                }
                SIT_TEXTURE => {
                    if b.return_type != 5 && b.return_type != 1 {
                        return Err(format!(
                            "texture {}: return type {} not supported",
                            b.name, b.return_type
                        ));
                    }
                    let dim = view_dimension(b)?;
                    let i = match tex_names.iter().position(|t| t.0 == b.name && t.1 == dim) {
                        Some(i) => i,
                        None => {
                            tex_names.push((b.name.clone(), dim));
                            tex_names.len() - 1
                        }
                    };
                    maps[si].insert((1, b.bind_point), i as u32);
                }
                SIT_SAMPLER => {}
                t => return Err(format!("{}: resource type {t} not supported", b.name)),
            }
        }
    }
    // Resolve textures (and their sampler settings).
    let mut views = Vec::new();
    let mut tex_sampler: HashMap<String, SamplerKey> = HashMap::new();
    for (name, dim) in &tex_names {
        if is_depth(name, *dim) {
            views.push(defaults.depth(gpu));
            continue;
        }
        if let Some(t) = texture(name, *dim) {
            views.push(t.view.clone());
            tex_sampler.insert(name.clone(), t.sampler);
            continue;
        }
        let prop = shader.properties.iter().find(|p| p.name == *name);
        let rgba = match prop {
            Some(p) if matches!(p.kind, PropertyKind::Texture(_)) => {
                default_color(&p.default_texture)
            }
            _ if name.starts_with("unity_SpecCube") => [51, 51, 56, 255],
            // Unshadowed until the frame's screen-space shadows are bound.
            _ if name == "_ShadowMapTexture" => [255, 255, 255, 255],
            _ => [0, 0, 0, 0],
        };
        views.push(defaults.get(gpu, rgba, *dim));
    }
    let bilinear_repeat = SamplerKey::from_import(1, [0, 0], 1);
    // `Camera::RenderDepthTexture` sets the depth texture's filter to point (render
    // textures clamp).
    tex_sampler.insert(CAMERA_DEPTH.into(), SamplerKey::from_import(0, [1, 1], 1));
    for (si, p) in stages.iter().enumerate() {
        for b in p
            .reflection
            .bindings
            .iter()
            .filter(|b| b.input_type == SIT_SAMPLER)
        {
            if b.flags & SIF_COMPARISON_SAMPLER != 0 {
                // Shadow map samplers (`UNITY_DECLARE_SHADOWMAP`).
                maps[si].insert((2, b.bind_point), 2048 + gpu.samplers.comparison_slot);
                continue;
            }
            let tex = b.name.strip_prefix("sampler").unwrap_or(&b.name);
            let key = if let Some(k) = tex_sampler.get(tex).or_else(|| tex_sampler.get(&b.name)) {
                *k
            } else if tex_names.iter().any(|t| t.0 == tex || t.0 == b.name) {
                bilinear_repeat
            } else if let Some(k) = SamplerKey::from_inline_name(&b.name) {
                k
            } else {
                bilinear_repeat
            };
            maps[si].insert((2, b.bind_point), gpu.samplers.slot(key));
        }
    }
    let patch_stage = |si: usize, rename: bool| -> Result<Vec<u8>, String> {
        let map = &maps[si];
        let remap = |k: Register, r: u32| -> Result<u32, String> {
            let kind = match k {
                Register::ConstantBuffer => 0,
                Register::Texture => 1,
                Register::Sampler => 2,
                Register::Uav => return Err("UAVs are not supported".into()),
            };
            map.get(&(kind, r))
                .copied()
                .ok_or_else(|| format!("register {k:?} {r} has no binding"))
        };
        Ok(patch::patch(&stages[si].dxbc, rename, &remap)?.dxbc)
    };
    let vs = patch_stage(0, true)?;
    let ps = patch_stage(1, false)?;
    let module = |label: &str, dxbc: Vec<u8>| unsafe {
        gpu.device
            .create_shader_module_passthrough(wgpu::ShaderModuleDescriptorPassthrough {
                label: Some(label),
                entry_points: vec![wgpu::PassthroughShaderEntryPoint {
                    name: "main".into(),
                    workgroup_size: (0, 0, 0),
                }]
                .into(),
                dxil: Some(dxbc.into()),
                ..Default::default()
            })
    };
    let vs_mod = module("vs", vs);
    let ps_mod = module("ps", ps);

    // Bind group layout: b0.., t0.., placeholder sampler.
    let mut entries = Vec::new();
    for i in 0..cbuffers.len() {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    for (j, (name, dim)) in tex_names.iter().enumerate() {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: (cbuffers.len() + j) as u32,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: if is_depth(name, *dim) {
                    wgpu::TextureSampleType::Depth
                } else {
                    wgpu::TextureSampleType::Float { filterable: true }
                },
                view_dimension: *dim,
                multisampled: false,
            },
            count: None,
        });
    }
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: (cbuffers.len() + tex_names.len()) as u32,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    });
    let bgl = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        });
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

    // Vertex inputs by semantic: buffer 0 = deformed (position, normal, tangent),
    // buffer 1 = static (color, uv0..7).
    let mut dyn_attrs = Vec::new();
    let mut channel_attrs: [Vec<wgpu::VertexAttribute>; CHANNELS] = Default::default();
    for i in v.vertex.inputs.iter().filter(|i| i.system_value == 0) {
        let (buf, offset, format) =
            match (i.semantic.to_ascii_uppercase().as_str(), i.semantic_index) {
                ("POSITION", 0) => (0, 0, wgpu::VertexFormat::Float32x3),
                ("NORMAL", 0) => (0, 12, wgpu::VertexFormat::Float32x3),
                ("TANGENT", 0) => (0, 24, wgpu::VertexFormat::Float32x4),
                ("COLOR", 0) => (1, 0, wgpu::VertexFormat::Float32x4),
                ("TEXCOORD", n) if n < 8 => (2 + n as usize, 0, wgpu::VertexFormat::Float32x4),
                (s, n) => return Err(format!("vertex input {s}{n} not supported")),
            };
        let a = wgpu::VertexAttribute {
            format,
            offset,
            shader_location: i.register,
        };
        if buf == 0 {
            dyn_attrs.push(a);
        } else {
            channel_attrs[buf - 1].push(a);
        }
    }

    // Only the channels the shader reads get a layout; the rest stay unbound slots.
    let buffers: Vec<Option<wgpu::VertexBufferLayout>> =
        std::iter::once(Some(wgpu::VertexBufferLayout {
            array_stride: DYN_STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &dyn_attrs,
        }))
        .chain(channel_attrs.iter().map(|attrs| {
            (!attrs.is_empty()).then_some(wgpu::VertexBufferLayout {
                array_stride: CHANNEL_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: attrs,
            })
        }))
        .collect();
    let st = RenderState { json: &v.state, mv };
    // Casters write depth only; their color output is dropped.
    let color_format = match target {
        PassTarget::Caster => None,
        PassTarget::Camera(c) => Some(c.format()),
        PassTarget::Collector => Some(SCREEN_SHADOW_FORMAT),
    };
    let color_targets: Vec<Option<wgpu::ColorTargetState>> = color_format
        .map(|format| wgpu::ColorTargetState {
            format,
            blend: st.blend(),
            write_mask: st.write_mask(),
        })
        .into_iter()
        .map(Some)
        .collect();
    let pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &vs_mod,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: &ps_mod,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &color_targets,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // Unity's front faces wind clockwise on screen; every pass draws into a
                // flipped render texture, which mirrors that.
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: match st.get(&["culling"]) as i32 {
                    1 => Some(wgpu::Face::Front),
                    2 => Some(wgpu::Face::Back),
                    _ => None,
                },
                ..Default::default()
            },
            depth_stencil: (!collector).then(|| st.depth_stencil()),
            multisample: wgpu::MultisampleState {
                count: camera.map_or(1, |c| c.msaa),
                mask: !0,
                alpha_to_coverage_enabled: !caster && st.get(&["alphaToMask"]) > 0.5,
            },
            multiview_mask: None,
            cache: None,
        });
    Ok(PassGpu {
        pipeline,
        bgl,
        cbuffers,
        textures: views,
        stencil_ref: st.get(&["stencilRef"]) as u32 & 0xff,
        light: None,
        texture_names: tex_names.into_iter().map(|(n, _)| n).collect(),
    })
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

    fn blend(&self) -> Option<wgpu::BlendState> {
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
            let operation = blend_op(o);
            let minmax = matches!(
                operation,
                wgpu::BlendOperation::Min | wgpu::BlendOperation::Max
            );
            wgpu::BlendComponent {
                src_factor: if minmax {
                    wgpu::BlendFactor::One
                } else {
                    blend_factor(s)
                },
                dst_factor: if minmax {
                    wgpu::BlendFactor::One
                } else {
                    blend_factor(d)
                },
                operation,
            }
        };
        Some(wgpu::BlendState {
            color: comp(src, dst, op),
            alpha: comp(srca, dsta, opa),
        })
    }

    fn write_mask(&self) -> wgpu::ColorWrites {
        let m = self.get(&["rtBlend0", "colMask"]) as u32;
        let mut w = wgpu::ColorWrites::empty();
        for (bit, c) in [
            (8, wgpu::ColorWrites::RED),
            (4, wgpu::ColorWrites::GREEN),
            (2, wgpu::ColorWrites::BLUE),
            (1, wgpu::ColorWrites::ALPHA),
        ] {
            if m & bit != 0 {
                w |= c;
            }
        }
        w
    }

    fn face(&self, key: &str) -> wgpu::StencilFaceState {
        // The plain `stencilOp` applies to both faces unless per-face state is given.
        let k = if ["comp", "pass", "fail", "zFail"]
            .iter()
            .any(|f| self.named(&[key, f]))
        {
            key
        } else {
            "stencilOp"
        };
        wgpu::StencilFaceState {
            compare: compare(self.get(&[k, "comp"]) as i32, false),
            fail_op: stencil_op(self.get(&[k, "fail"]) as i32),
            depth_fail_op: stencil_op(self.get(&[k, "zFail"]) as i32),
            pass_op: stencil_op(self.get(&[k, "pass"]) as i32),
        }
    }

    fn depth_stencil(&self) -> wgpu::DepthStencilState {
        let units = self.get(&["offsetUnits"]);
        let factor = self.get(&["offsetFactor"]);
        wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(self.get(&["zWrite"]) > 0.5),
            depth_compare: Some(compare(self.get(&["zTest"]) as i32, true)),
            stencil: wgpu::StencilState {
                front: self.face("stencilOpFront"),
                back: self.face("stencilOpBack"),
                read_mask: self.get(&["stencilReadMask"]) as u32 & 0xff,
                write_mask: self.get(&["stencilWriteMask"]) as u32 & 0xff,
            },
            // Reversed Z: Unity negates offsets.
            bias: wgpu::DepthBiasState {
                constant: -(units as i32),
                slope_scale: -factor,
                clamp: 0.0,
            },
        }
    }
}

fn blend_factor(f: i32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as B;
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

fn blend_op(o: i32) -> wgpu::BlendOperation {
    use wgpu::BlendOperation as O;
    match o {
        1 => O::Subtract,
        2 => O::ReverseSubtract,
        3 => O::Min,
        4 => O::Max,
        _ => O::Add,
    }
}

/// Unity `CompareFunction`; depth comparisons are flipped for reversed Z.
fn compare(c: i32, reversed: bool) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as C;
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

fn stencil_op(o: i32) -> wgpu::StencilOperation {
    use wgpu::StencilOperation as S;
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

fn upload_mesh(
    gpu: &Gpu,
    mesh: &Mesh,
    avatar_index: usize,
    mesh_guid: &str,
    warnings: &mut Vec<String>,
) -> RendererGpu {
    use wgpu::util::DeviceExt;
    let n = mesh.vertex_count;
    // Static channels the mesh has; absent ones use the scene's shared defaults.
    let mut channel_bytes: [Option<Vec<u8>>; CHANNELS] = Default::default();
    if !mesh.colors.is_empty() {
        channel_bytes[0] = Some(
            (0..n)
                .flat_map(|v| mesh.colors.get(v).copied().unwrap_or([1.0; 4]))
                .flat_map(f32::to_le_bytes)
                .collect(),
        );
    }
    for (k, uv) in mesh.uvs.iter().enumerate().take(CHANNELS - 1) {
        let d = usize::from(uv.dimension);
        if d == 0 || uv.data.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(n * CHANNEL_STRIDE as usize);
        for v in 0..n {
            let mut c = [0.0, 0.0, 0.0, 1.0];
            for (j, slot) in c.iter_mut().enumerate().take(d.min(4)) {
                *slot = uv.data.get(v * d + j).copied().unwrap_or(0.0);
            }
            bytes.extend(c.iter().flat_map(|f| f.to_le_bytes()));
        }
        channel_bytes[k + 1] = Some(bytes);
    }
    let width = match mesh.index_format {
        Some(IndexFormat::UInt16) => 2,
        _ => 4,
    };
    let mut submeshes = Vec::new();
    for (i, s) in mesh.submeshes.iter().enumerate() {
        if !matches!(s.topology, Topology::Triangles) {
            warnings.push(format!(
                "{}: submesh {i} is not a triangle list; skipped",
                mesh.name
            ));
            submeshes.push((0, 0, 0));
            continue;
        }
        submeshes.push((s.first_byte / width, s.index_count, s.base_vertex as i32));
    }
    let dynamic = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(&mesh.name),
        size: (n as u64 * DYN_STRIDE).max(4),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let channel_len: u64 = channel_bytes.iter().flatten().map(|b| b.len() as u64).sum();
    let channels = channel_bytes.map(|b| {
        b.filter(|b| !b.is_empty()).map(|b| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&mesh.name),
                    contents: &b,
                    usage: wgpu::BufferUsages::VERTEX,
                })
        })
    });
    let idx: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let indices = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&mesh.name),
            contents: if idx.is_empty() { &[0; 4] } else { &idx },
            usage: wgpu::BufferUsages::INDEX,
        });
    let bytes = (n as u64 * DYN_STRIDE).max(4) + channel_len + idx.len() as u64;
    RendererGpu {
        bytes,
        avatar_index,
        mesh_guid: mesh_guid.to_string(),
        dynamic,
        channels,
        indices,
        submeshes,
        object_to_world: math::IDENTITY,
        center: [0.0; 3],
        bounds: ([0.0; 3], [0.0; 3]),
        visible: false,
        props: HashMap::new(),
        props_gen: 0,
        slots: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_queue_tags() {
        let t = |q: &str| queue_from_tags(&[("Queue".into(), q.into())]);
        assert_eq!(t("Geometry"), 2000);
        assert_eq!(t("Transparent+10"), 3010);
        assert_eq!(t("AlphaTest-1"), 2449);
        assert_eq!(queue_from_tags(&[]), 2000);
    }
}
