//! An avatar ready to draw: every material's passes compiled from the real shaders, per-
//! renderer vertex data (CPU-skinned each frame), and Unity's forward-path frame worked out
//! (draw order, constant buffer contents, shadow and GrabPass steps).
//!
//! Everything here is API-free. A backend ([`crate::backend`]) owns the GPU objects, kept in
//! lists parallel to the scene's (renderers, passes, draws), and executes each [`Frame`]:
//! [`dx12`] runs the DXBC through wgpu's D3D12 passthrough (registers renumbered), [`dx11`]
//! hands it to D3D11 unchanged.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use builder::shader::PassVariant;
use import::avatar::{Avatar, MaterialAsset};
use import::project::Project;
use unity_assets::mesh::{IndexFormat, Mesh, Topology};

use crate::animate::AnimState;
use crate::assets::{ShaderFiles, TextureData, load_texture};
use crate::backend::Device;
use crate::gpu::{Anisotropic, SamplerKey};
use crate::math::{self, Mat4};
use crate::pose;
use crate::shaders::{ShaderCompiler, ShaderSource, passes};
use crate::uniforms::{
    self, Camera, LightKind, Lighting, MaterialValues, PixelLight, ShadowView, Val,
};

pub(crate) mod dx11;
pub use dx11::blit;
pub(crate) mod dx12;
mod layout;

pub(crate) use layout::*;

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

/// Unity's collector shader, under the built-in shaders' root.
const COLLECTOR_SHADER: &str = "DefaultResourcesExtra/Internal-ScreenSpaceShadows.shader";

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
pub(crate) enum AddKind {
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

/// Bytes per vertex of the deformed buffer (vertex slot 0): position, normal, tangent.
pub(crate) const DYN_STRIDE: u64 = 40;
/// Static vertex channels, one vertex buffer each (slots 1..=9): color, then texcoords 0–7.
/// A mesh without a channel binds a shared buffer of its default value instead.
pub(crate) const CHANNELS: usize = 9;
pub(crate) const CHANNEL_STRIDE: u64 = 16;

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

/// A compiled pass: its layout and the backend's index of the objects made from it.
pub(crate) struct Pass {
    pub layout: PassLayout,
    pub id: usize,
}

pub(crate) struct Material {
    pub name: String,
    pub values: MaterialValues,
    pub queue: i32,
    pub passes: Vec<Pass>,
    /// `ShadowCaster` passes.
    pub casters: Vec<Pass>,
    /// GrabPasses: (index in `passes` they precede, texture name, grabbed per object).
    pub grabs: Vec<(usize, String, bool)>,
    /// What [`Scene::set_material`] recomputes `values` from: the shader, and the size of the
    /// texture each property binds.
    source: Arc<ShaderSource>,
    texture_sizes: HashMap<String, (u32, u32)>,
}

pub(crate) struct Renderer {
    pub avatar_index: usize,
    pub mesh_guid: String,
    pub submeshes: Vec<(u32, u32, i32)>,
    pub object_to_world: Mat4,
    pub center: [f32; 3],
    pub bounds: ([f32; 3], [f32; 3]),
    pub visible: bool,
    pub props: HashMap<String, [Option<f32>; 4]>,
    /// Bumped whenever `props` changes (invalidates cached constant buffer contents).
    pub props_gen: u64,
    /// Per material slot: the submesh it draws and its current material (`None` = skipped).
    pub slots: Vec<Option<(usize, usize)>>,
}

/// A mesh's vertex and index data as the GPU takes it.
pub(crate) struct MeshData {
    pub vertex_count: usize,
    /// Static channels the mesh has (see [`CHANNELS`]), 16 bytes per vertex.
    pub channels: [Option<Vec<u8>>; CHANNELS],
    /// 32-bit indices (at least 4 bytes).
    pub indices: Vec<u8>,
}

impl MeshData {
    /// GPU bytes of its vertex and index buffers.
    fn bytes(&self) -> u64 {
        (self.vertex_count as u64 * DYN_STRIDE).max(4)
            + self
                .channels
                .iter()
                .flatten()
                .map(|b| b.len() as u64)
                .sum::<u64>()
            + self.indices.len() as u64
    }
}

#[derive(Clone)]
pub(crate) struct Draw {
    pub renderer: usize,
    pub slot: usize,
    pub submesh: usize,
    pub material: usize,
    pub pass: usize,
    /// For `ForwardAdd` passes, the index into [`Lighting::lights`].
    pub light: Option<usize>,
}

/// A draw's constant buffers filled with only the material's (static) values.
struct StaticFill {
    /// (dynamic-name signature, renderer `props_gen`) it was built for.
    key: (u64, u64),
    /// Material values only (dynamic variables at their defaults).
    bytes: Vec<Vec<u8>>,
    /// Per constant buffer: the variables written each frame.
    dynamic: Vec<Vec<usize>>,
    /// What the backend's buffers hold: `bytes` with the last frame's dynamic values.
    live: Vec<Vec<u8>>,
}

/// Draw lists: the light's shadow map casters, the camera depth casters, the forward draws.
pub(crate) const LIGHT_CASTERS: usize = 0;
pub(crate) const DEPTH_CASTERS: usize = 1;
pub(crate) const FORWARD: usize = 2;

/// The scene a backend draws from.
pub(crate) struct Core {
    pub renderers: Vec<Renderer>,
    pub materials: Vec<Material>,
    material_index: HashMap<String, usize>,
    /// [light casters, depth casters, forward draws].
    pub draws: [Vec<Draw>; 3],
    pub grab_names: Vec<String>,
    /// The shadow collector's passes by `Shadows::soft`.
    pub collector: [Option<Pass>; 2],
    fill_cache: [Vec<Option<StaticFill>>; 3],
}

/// One step of the forward pass.
pub(crate) enum Step {
    /// Forward draws (indices into the forward list); the first step clears the target.
    Draws(Vec<usize>),
    /// Copy the frame so far into this GrabPass texture.
    Grab(String),
}

/// The screen-space shadows of a frame.
pub(crate) struct ShadowFrame {
    pub resolution: u32,
    /// The collector variant (`Shadows::soft`) and its constant buffers, when it compiled.
    pub collector: Option<(usize, Vec<Vec<u8>>)>,
    /// The collector quad's vertex data: deformed slot (4 × [`DYN_STRIDE`]), uv0, uv1.
    pub quad: [Vec<u8>; 3],
}

/// Where a frame started with [`Scene::begin_render`] is.
pub enum FrameRead {
    /// Still on the GPU.
    Pending,
    /// Tightly packed sRGB RGBA8, top row first.
    Ready(Vec<u8>),
    /// No frame was started (or it was already read).
    Idle,
}

/// Everything a backend needs to draw one frame.
pub(crate) struct Frame {
    pub size: (u32, u32),
    pub background: [f64; 4],
    /// Draws bind `_CameraDepthTexture` (else the 1×1 "none" texture).
    pub camera_depth: bool,
    /// Caster draws of [`LIGHT_CASTERS`] (when shadowed) and [`DEPTH_CASTERS`] (with camera
    /// depth).
    pub casters: [Vec<usize>; 2],
    pub shadow: Option<ShadowFrame>,
    pub steps: Vec<Step>,
    /// Constant buffers whose contents changed since the backend last got them: (draw list,
    /// draw index, buffer index, bytes).
    pub fills: Vec<(usize, usize, usize, Vec<u8>)>,
}

/// How a material is drawn in a draft.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum DraftMode {
    Opaque,
    Cutout,
    Blend,
}

/// One draw of a draft frame.
pub(crate) struct DraftItem {
    /// (renderer, material slot, material).
    pub key: (usize, usize, usize),
    pub mode: DraftMode,
    /// Object matrix, color, `_MainTex_ST`, (alpha cutoff, 0, 0, 0): 112 bytes, matrices
    /// column-major.
    pub uniforms: Vec<u8>,
    /// The material's `_MainTex`: (pass id, texture index in its layout).
    pub main: Option<(usize, usize)>,
}

/// A draft frame (see [`Scene::render_draft_texture`]).
pub(crate) struct DraftFrame {
    pub size: (u32, u32),
    pub background: [f64; 4],
    /// View-projection, direction to the light, light color, ambient: 112 bytes.
    pub frame: Vec<u8>,
    /// In draw order.
    pub items: Vec<DraftItem>,
}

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

/// The backend drawing a scene.
pub(crate) enum Backend {
    Dx12(Box<dx12::Dx12>),
    Dx11(Box<dx11::Dx11>),
}

macro_rules! backend {
    ($b:expr, $x:ident => $e:expr) => {
        match $b {
            Backend::Dx12($x) => $e,
            Backend::Dx11($x) => $e,
        }
    };
}

/// An avatar ready to draw.
pub struct Scene {
    core: Core,
    backend: Backend,
    /// Problems found while building (missing shaders, unsupported features…).
    pub warnings: Vec<String>,
    /// Camera background (linear RGBA); Unity's default camera color unless changed.
    pub background: [f64; 4],
    /// GPU memory the avatar's textures and meshes take.
    pub memory: GpuMemory,
    /// A [`Scene::begin_render`] frame not yet read on the wgpu backend (whether a draft).
    pending_read: Option<bool>,
}

/// The source's address, pass index and keywords.
type CompileKey = (usize, usize, Vec<String>);

/// Key, source, pass index, material keywords, global keywords.
type CompileJob = (
    CompileKey,
    Arc<ShaderSource>,
    usize,
    Vec<String>,
    Vec<String>,
);

/// A loaded texture's sampler state, cube flag and size.
type TexEntry = (TexInfo, (u32, u32));

/// GPU bytes of a texture's texels.
fn texture_bytes(t: &TextureData) -> u64 {
    match &t.encoded {
        Some(e) => e.levels.iter().map(|l| l.len() as u64).sum(),
        None => t.layers.iter().flatten().map(|m| m.rgba.len() as u64).sum(),
    }
}

impl Scene {
    /// Compiles every material's passes and uploads meshes and textures to `device`.
    pub fn new(
        device: &Device,
        av: &Avatar,
        project: &Project,
        files: &mut ShaderFiles,
        compiler: &ShaderCompiler,
        opts: &SceneOptions,
    ) -> Result<Scene, String> {
        let mut warnings = Vec::new();
        let mut backend = match device {
            Device::Dx12(gpu) | Device::Vulkan(gpu) => {
                Backend::Dx12(Box::new(dx12::Dx12::new(gpu.clone(), opts.camera)))
            }
            Device::Dx11(d) => Backend::Dx11(Box::new(dx11::Dx11::new(d.clone(), opts.camera)?)),
        };
        let error_src = Arc::new(ShaderSource::parse(
            ERROR_SHADER,
            &compiler.env.cg_includes,
            &Default::default(),
        )?);

        // Shader sources and the pass variants each material needs.
        files.parse_all(project, av.materials.values());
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
        let source_id = |src: &Arc<ShaderSource>| Arc::as_ptr(src).addr();
        let mut jobs: Vec<CompileJob> = Vec::new();
        for (guid, src, err) in &mat_src {
            let m = (!err).then(|| &av.materials[guid]);
            for (i, mk, gk, _) in jobs_for(src, m) {
                let key = (source_id(src), i, [mk.clone(), gk.clone()].concat());
                if !jobs.iter().any(|j| j.0 == key) {
                    jobs.push((key, src.clone(), i, mk, gk));
                }
            }
        }
        for (i, mk, gk, _) in jobs_for(&error_src, None) {
            jobs.push((
                (source_id(&error_src), i, [mk.clone(), gk.clone()].concat()),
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
        let mut memory = GpuMemory::default();
        // Each texture's sampler state, cube flag and size.
        let mut textures: HashMap<String, Option<TexEntry>> = HashMap::new();
        for ((guid, material), loaded) in guids.iter().zip(decoded.into_inner().unwrap()) {
            let t = match loaded.expect("every texture decoded") {
                Ok(t) => {
                    let bytes = texture_bytes(&t);
                    memory.textures += bytes;
                    if t.encoded.is_none() {
                        memory.uncompressed_textures += 1;
                        memory.uncompressed_bytes += bytes;
                    }
                    let size = match &t.encoded {
                        Some(e) => e.size,
                        None => (t.layers[0][0].width, t.layers[0][0].height),
                    };
                    let s = &t.settings;
                    let info = TexInfo {
                        sampler: SamplerKey::from_import(
                            s.filter,
                            s.wrap,
                            i32::from(opts.anisotropic.level(s.aniso)),
                        ),
                        cube: t.is_cube(),
                    };
                    backend!(&mut backend, b => b.upload_texture(guid, &t))?;
                    Some((info, size))
                }
                Err(e) => {
                    warnings.push(format!("{material}: {e}"));
                    None
                }
            };
            textures.insert(guid.to_string(), t);
        }

        // Materials.
        let mut materials = Vec::new();
        let mut material_index: HashMap<String, usize> = HashMap::new();
        let mut grab_names: Vec<String> = Vec::new();
        let mut build = |layout: Result<PassLayout, String>| -> Result<Pass, String> {
            let layout = layout?;
            let id = backend!(&mut backend, b => b.build_pass(&layout))?;
            Ok(Pass { layout, id })
        };
        {
            let shader = &error_src.shader;
            let empty = MaterialAsset {
                material: Default::default(),
                shader: None,
                textures: Default::default(),
            };
            let values = MaterialValues::new(shader, &empty, &|_| None);
            let mut out = Material {
                name: "error".into(),
                values,
                queue: 2000,
                passes: Vec::new(),
                casters: Vec::new(),
                grabs: Vec::new(),
                source: error_src.clone(),
                texture_sizes: HashMap::new(),
            };
            for (i, mk, gk, kind) in jobs_for(&error_src, None) {
                if kind != JobKind::Main {
                    continue;
                }
                let key = (source_id(&error_src), i, [mk, gk].concat());
                match results.get(&key) {
                    Some(Ok(v)) => {
                        let none: TextureLookup = &|_, _| None;
                        let l = layout_pass(
                            v,
                            &out.values,
                            none,
                            shader,
                            PassTarget::Camera(opts.camera),
                        );
                        match build(l) {
                            Ok(p) => out.passes.push(p),
                            Err(e) => warnings.push(format!("error shader: {e}")),
                        }
                    }
                    Some(Err(e)) => warnings.push(format!("error shader: {e}")),
                    None => {}
                }
            }
            materials.push(out);
        }
        let light_info = TexInfo {
            sampler: SamplerKey::from_import(1, [1, 1], 1),
            cube: false,
        };
        for (guid, src, err) in &mat_src {
            if *err {
                material_index.insert(guid.clone(), 0);
                continue;
            }
            let m = &av.materials[guid];
            let tex_of = |prop: &str| -> Option<(String, TexInfo, (u32, u32))> {
                let g = m.textures.get(prop)?;
                let (info, size) = textures.get(g).copied().flatten()?;
                Some((g.clone(), info, size))
            };
            let values = MaterialValues::new(&src.shader, m, &|p| tex_of(p).map(|t| t.2));
            let sub = src.subshader().expect("checked");
            let queue = material_queue(sub, Some(m));
            let mut mg = Material {
                name: m.material.name.clone(),
                values,
                queue,
                passes: Vec::new(),
                casters: Vec::new(),
                grabs: Vec::new(),
                source: src.clone(),
                texture_sizes: m
                    .textures
                    .keys()
                    .filter_map(|p| Some((p.clone(), tex_of(p)?.2)))
                    .collect(),
            };
            let mut failed = false;
            // Subshader pass index of each entry in `mg.passes`, to place GrabPasses.
            let mut pass_src: Vec<usize> = Vec::new();
            for (i, mk, gk, kind) in jobs_for(src, Some(m)) {
                let add = AddKind::of(&gk);
                let caster = kind == JobKind::Caster;
                let key = (source_id(src), i, [mk, gk].concat());
                let r = match results.get(&key) {
                    Some(Ok(v)) => build(
                        layout_pass(
                            v,
                            &mg.values,
                            &|name, dim| {
                                if let Some(t) = light_texture(add, name) {
                                    return Some((TexSource::Light(t), light_info));
                                }
                                tex_of(name)
                                    .filter(|(_, info, _)| match dim {
                                        TexDim::D2 => !info.cube,
                                        TexDim::Cube => info.cube,
                                        _ => false,
                                    })
                                    .map(|(g, info, _)| (TexSource::Asset(g), info))
                            },
                            &src.shader,
                            if caster {
                                PassTarget::Caster
                            } else {
                                PassTarget::Camera(opts.camera)
                            },
                        )
                        .map(|l| PassLayout { light: add, ..l }),
                    ),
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
                    // A stage the backend can't run (geometry, tessellation) drops just that
                    // pass: the shader is valid in Unity, so the error shader would be further
                    // off.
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

        let collector = if opts.shadows {
            collector_passes(compiler, &mut warnings).map(|l| {
                l.and_then(|l| {
                    build(Ok(l))
                        .map_err(|e| warnings.push(format!("shadow collector: {e}")))
                        .ok()
                })
            })
        } else {
            [None, None]
        };

        // Renderers and draws.
        let most = av
            .meshes
            .values()
            .map(|m| m.vertex_count)
            .max()
            .unwrap_or(1)
            .max(1);
        backend!(&mut backend, b => b.channel_defaults(most))?;
        memory.meshes += 2 * most as u64 * CHANNEL_STRIDE;
        let mut scene = Scene {
            core: Core {
                renderers: Vec::new(),
                materials,
                material_index,
                draws: Default::default(),
                grab_names,
                collector,
                fill_cache: Default::default(),
            },
            backend,
            memory,
            pending_read: None,
            warnings,
            background: [0.19, 0.30, 0.47, 0.0],
        };
        let drawn: Vec<(usize, &String, &Mesh)> = (av.renderers.iter().enumerate())
            .filter_map(|(ri, r)| {
                let (guid, _) = r.mesh.as_ref()?;
                Some((ri, guid, &**av.meshes.get(guid)?))
            })
            .collect();
        let datas = import::parallel::map(&drawn, |(.., mesh)| {
            let mut warnings = Vec::new();
            (mesh_data(mesh, &mut warnings), warnings)
        });
        for (&(ri, mesh_guid, _), ((data, submeshes), warnings)) in drawn.iter().zip(datas) {
            let r = &av.renderers[ri];
            scene.warnings.extend(warnings);
            backend!(&mut scene.backend, b => b.add_mesh(&data))?;
            scene.memory.meshes += data.bytes();
            let mut rg = Renderer {
                avatar_index: ri,
                mesh_guid: mesh_guid.clone(),
                submeshes,
                object_to_world: math::IDENTITY,
                center: [0.0; 3],
                bounds: ([0.0; 3], [0.0; 3]),
                visible: false,
                props: HashMap::new(),
                props_gen: 0,
                slots: vec![None; r.materials.len()],
            };
            for (slot, mat) in r.materials.iter().enumerate() {
                rg.slots[slot] = rg.submeshes.len().checked_sub(1).and_then(|last| {
                    let submesh = slot.min(last);
                    (rg.submeshes[submesh].1 != 0).then(|| (submesh, scene.core.material_of(mat)))
                });
            }
            let gi = scene.core.renderers.len();
            scene.core.renderers.push(rg);
            for slot in 0..r.materials.len() {
                scene.ensure_draws(gi, slot);
            }
        }
        Ok(scene)
    }

    /// Creates the draws for a renderer slot's current material if they don't exist yet.
    fn ensure_draws(&mut self, gi: usize, slot: usize) {
        let core = &mut self.core;
        let Some((submesh, mi)) = core.renderers[gi].slots[slot] else {
            return;
        };
        if core.draws[FORWARD]
            .iter()
            .any(|d| d.renderer == gi && d.slot == slot && d.material == mi)
        {
            return;
        }
        let item = |pass: usize, light: Option<usize>| Draw {
            renderer: gi,
            slot,
            submesh,
            material: mi,
            pass,
            light,
        };
        let mut new: Vec<(usize, Draw)> = Vec::new();
        let m = &core.materials[mi];
        for (pi, p) in m.passes.iter().enumerate() {
            match p.layout.light {
                Some(_) => {
                    for k in 0..uniforms::MAX_PIXEL_LIGHTS {
                        new.push((FORWARD, item(pi, Some(k))));
                    }
                }
                None => new.push((FORWARD, item(pi, None))),
            }
        }
        for pi in 0..m.casters.len() {
            for list in [LIGHT_CASTERS, DEPTH_CASTERS] {
                new.push((list, item(pi, None)));
            }
        }
        for (list, d) in new {
            backend!(&mut self.backend, b => b.add_draw(core, list, &d));
            core.draws[list].push(d);
        }
    }

    /// Takes a material's edited property values without building the scene again. `false`
    /// when that isn't enough, as the edit changes what the material's passes were built with
    /// (blending, culling or other render state).
    pub fn set_material(&mut self, guid: &str, m: &MaterialAsset) -> bool {
        let Some(mi) = self.core.material_index.get(guid).copied() else {
            return true;
        };
        if mi == 0 {
            // Drawn with the error shader, which has no properties.
            return true;
        }
        let mat = &mut self.core.materials[mi];
        let sizes = &mat.texture_sizes;
        let values = MaterialValues::new(&mat.source.shader, m, &|p: &str| sizes.get(p).copied());
        let same = mat.passes.iter().chain(&mat.casters).all(|p| {
            let l = &p.layout;
            layout::resolve_state(&l.state_source, &values, l.target) == l.state
        });
        mat.values = values;
        for (cache, draws) in self.core.fill_cache.iter_mut().zip(&self.core.draws) {
            for (c, d) in cache.iter_mut().zip(draws) {
                if d.material == mi {
                    *c = None;
                }
            }
        }
        same
    }

    /// The properties the material's compiled passes read: values, textures and render state.
    /// Editing any other changes nothing on screen (a locked shader has most of them compiled
    /// in as constants). `None` when the material isn't drawn with its own shader.
    pub fn material_reads(&self, guid: &str) -> Option<BTreeSet<String>> {
        let mi = *self.core.material_index.get(guid)?;
        if mi == 0 {
            return None;
        }
        let m = &self.core.materials[mi];
        let mut out = BTreeSet::new();
        for p in m.passes.iter().chain(&m.casters) {
            for v in p.layout.cbuffers.iter().flat_map(|c| &c.variables) {
                if !v.used() {
                    continue;
                }
                out.insert(v.name.clone());
                for suffix in ["_ST", "_TexelSize", "_HDR"] {
                    if let Some(texture) = v.name.strip_suffix(suffix) {
                        out.insert(texture.to_string());
                    }
                }
            }
            out.extend(p.layout.texture_names().map(str::to_string));
            layout::state_properties(&p.layout.state_source, &mut out);
        }
        Some(out)
    }

    /// The nearest visible renderer a ray hits: its index in [`Avatar::renderers`] and the
    /// distance in units of `direction`. Tests the deformed triangles on the CPU.
    pub fn pick(
        &self,
        av: &Avatar,
        state: &AnimState,
        origin: [f32; 3],
        direction: [f32; 3],
    ) -> Option<(usize, f32)> {
        let world = state.pose.world_matrices(av);
        let mut best: Option<(usize, f32)> = None;
        for rg in self.core.renderers.iter().filter(|r| r.visible) {
            if !math::ray_box(origin, direction, rg.bounds.0, rg.bounds.1) {
                continue;
            }
            let ai = rg.avatar_index;
            let mesh = &av.meshes[&rg.mesh_guid];
            let d = pose::deform(&av.renderers[ai], mesh, &world, &state.blend_weights[ai]);
            // The ray in object space keeps its parameter, so distances compare.
            let inv = math::inverse(&d.object_to_world);
            let (o, dir) = (math::point(&inv, origin), math::vector(&inv, direction));
            for &(submesh, _) in rg.slots.iter().flatten() {
                let (first, count, base) = rg.submeshes[submesh];
                let Some(indices) = mesh
                    .indices
                    .get(first as usize..first as usize + count as usize)
                else {
                    continue;
                };
                for t in indices.as_chunks::<3>().0 {
                    let v = |i: usize| d.positions.get((t[i] as i64 + i64::from(base)) as usize);
                    let (Some(a), Some(b), Some(c)) = (v(0), v(1), v(2)) else {
                        continue;
                    };
                    if let Some(t) = math::ray_triangle(o, dir, *a, *b, *c)
                        && best.is_none_or(|(_, b)| t < b)
                    {
                        best = Some((ai, t));
                    }
                }
            }
        }
        best
    }

    /// Deforms every renderer for `state` and uploads the vertices.
    pub fn update(&mut self, av: &Avatar, state: &AnimState) {
        // Material swaps.
        for gi in 0..self.core.renderers.len() {
            let ai = self.core.renderers[gi].avatar_index;
            for slot in 0..self.core.renderers[gi].slots.len() {
                let Some(guid) = state.materials[ai].get(slot) else {
                    continue;
                };
                let mi = self.core.material_of(guid);
                if let Some((_, cur)) = &mut self.core.renderers[gi].slots[slot]
                    && *cur != mi
                {
                    *cur = mi;
                    self.ensure_draws(gi, slot);
                }
            }
        }
        let pose = &state.pose;
        let world = pose.world_matrices(av);
        for (gi, rg) in self.core.renderers.iter_mut().enumerate() {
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
            backend!(&mut self.backend, b => b.write_vertices(gi, &bytes));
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

    /// World-space bounds of the visible renderers' deformed vertices.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for rg in self.core.renderers.iter().filter(|r| r.visible) {
            for k in 0..3 {
                lo[k] = lo[k].min(rg.bounds.0[k]);
                hi[k] = hi[k].max(rg.bounds.1[k]);
            }
        }
        (lo, hi)
    }

    /// Visible renderers' bounds by avatar renderer index.
    pub fn renderer_bounds(&self) -> Vec<(usize, [f32; 3], [f32; 3])> {
        self.core
            .renderers
            .iter()
            .filter(|r| r.visible)
            .map(|r| (r.avatar_index, r.bounds.0, r.bounds.1))
            .collect()
    }

    /// The backend drawing this scene.
    pub fn backend(&self) -> crate::backend::BackendKind {
        match &self.backend {
            Backend::Dx12(b) if b.vulkan() => crate::backend::BackendKind::Vulkan,
            Backend::Dx12(_) => crate::backend::BackendKind::Dx12,
            Backend::Dx11(_) => crate::backend::BackendKind::Dx11,
        }
    }

    /// Draws a frame and reads it back as tightly packed sRGB RGBA8, top row first.
    pub fn render(
        &mut self,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
    ) -> Vec<u8> {
        self.draw(camera, light, time, size);
        backend!(&mut self.backend, b => b.read_output(false))
    }

    /// As [`Scene::render`], for a draft frame (see [`Scene::render_draft_texture`]).
    pub fn render_draft(&mut self, camera: &Camera, light: &Lighting, size: (u32, u32)) -> Vec<u8> {
        let f = self.core.draft_frame(camera, light, size, self.background);
        backend!(&mut self.backend, b => {
            b.draw_draft(&self.core, &f);
            b.read_output(true)
        })
    }

    /// Draws a frame (a draft one if `draft`, see [`Scene::render_draft_texture`]) and starts
    /// reading it back without waiting for it: poll [`Scene::poll_render`] on later UI frames.
    /// One frame at a time.
    pub fn begin_render(
        &mut self,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
        draft: bool,
    ) {
        if draft {
            let f = self.core.draft_frame(camera, light, size, self.background);
            backend!(&mut self.backend, b => b.draw_draft(&self.core, &f));
        } else {
            self.draw(camera, light, time, size);
        }
        match &mut self.backend {
            Backend::Dx11(b) => b.begin_read(draft),
            Backend::Dx12(_) => self.pending_read = Some(draft),
        }
    }

    /// The frame [`Scene::begin_render`] started, once the GPU has finished it.
    pub fn poll_render(&mut self) -> FrameRead {
        match &mut self.backend {
            Backend::Dx11(b) => b.poll_output(),
            Backend::Dx12(b) => match self.pending_read.take() {
                Some(draft) => FrameRead::Ready(b.read_output(draft)),
                None => FrameRead::Idle,
            },
        }
    }

    /// Draws a frame and submits it, leaving it on the GPU: the returned 8-bit sRGB
    /// (`Rgba8UnormSrgb`) texture, sampleable, **upside down** like every Unity render
    /// texture on D3D (row 0 is the bottom of the image). Valid until the next call.
    /// `None` on a backend other than wgpu's (use [`Scene::render`]).
    pub fn render_texture(
        &mut self,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
    ) -> Option<&wgpu::Texture> {
        self.draw(camera, light, time, size);
        match &self.backend {
            Backend::Dx12(b) => Some(b.output(false)),
            Backend::Dx11(_) => None,
        }
    }

    /// Draws a quick approximation of the frame: every material slot drawn once with a small
    /// textured, lit shader instead of the creator's shaders (no shadow passes, no multi-pass
    /// shaders), for interactive frames while the camera moves. Same camera and image layout
    /// as [`Scene::render_texture`]; `None` on a backend other than wgpu's.
    pub fn render_draft_texture(
        &mut self,
        camera: &Camera,
        light: &Lighting,
        size: (u32, u32),
    ) -> Option<&wgpu::Texture> {
        let f = self.core.draft_frame(camera, light, size, self.background);
        backend!(&mut self.backend, b => b.draw_draft(&self.core, &f));
        match &self.backend {
            Backend::Dx12(b) => Some(b.output(true)),
            Backend::Dx11(_) => None,
        }
    }

    fn draw(&mut self, camera: &Camera, light: &Lighting, time: f32, size: (u32, u32)) {
        let frame = self.core.frame(camera, light, time, size, self.background);
        backend!(&mut self.backend, b => b.draw(&self.core, frame));
    }

    /// Blocks until the GPU has finished every frame submitted so far.
    pub fn wait(&self) {
        backend!(&self.backend, b => b.wait())
    }

    /// Turns GPU timestamps between passes on or off; `false` when the backend can't.
    pub fn set_profiling(&mut self, on: bool) -> bool {
        backend!(&mut self.backend, b => b.set_profiling(on))
    }

    /// GPU time per pass of the last profiled frame, in ms (see [`Scene::set_profiling`]).
    /// Waits for that frame.
    pub fn profile(&mut self) -> Vec<(&'static str, f64)> {
        backend!(&mut self.backend, b => b.profile())
    }

    /// Material names with their render queues and pass counts.
    pub fn material_summary(&self) -> Vec<(String, i32, usize)> {
        self.core
            .materials
            .iter()
            .map(|m| (m.name.clone(), m.queue, m.passes.len()))
            .collect()
    }
}

impl Core {
    fn material_of(&self, guid: &Option<String>) -> usize {
        guid.as_ref()
            .and_then(|g| self.material_index.get(g).copied())
            .unwrap_or(0)
    }

    /// The pass a draw of `list` draws.
    pub fn pass(&self, list: usize, d: &Draw) -> &Pass {
        let m = &self.materials[d.material];
        if list == FORWARD {
            &m.passes[d.pass]
        } else {
            &m.casters[d.pass]
        }
    }

    fn current(&self, d: &Draw) -> bool {
        let r = &self.renderers[d.renderer];
        r.visible && r.slots[d.slot].is_some_and(|(_, m)| m == d.material)
    }

    /// Works out a frame: what is drawn in which order, with which constant buffer contents.
    fn frame(
        &mut self,
        camera: &Camera,
        light: &Lighting,
        time: f32,
        size: (u32, u32),
        background: [f64; 4],
    ) -> Frame {
        let (w, h) = size;
        let camera_depth = camera.depth_texture || light.shadows.is_some();
        let frame = uniforms::frame_values(camera, light, time, w, h);
        let shadow_view = light
            .shadows
            .map(|s| ShadowView::new(camera, w as f32 / h as f32, light, &s));
        let mut cache = std::mem::take(&mut self.fill_cache);
        let core = &*self;
        let draws = &core.draws[FORWARD];
        // Unity's order: render queue, then (transparent queues) back to front.
        let cam = camera.position;
        let dist = |r: &Renderer| {
            let d: [f32; 3] = std::array::from_fn(|k| r.center[k] - cam[k]);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        let mut order: Vec<usize> = (0..draws.len())
            .filter(|&i| {
                let d = &draws[i];
                let lit = match (d.light, core.pass(FORWARD, d).layout.light) {
                    (Some(k), Some(kind)) => light.lights.get(k).is_some_and(|l| kind.matches(l)),
                    _ => true,
                };
                lit && core.current(d)
            })
            .collect();
        order.sort_by(|&a, &b| {
            let (da, db) = (&draws[a], &draws[b]);
            let (qa, qb) = (
                core.materials[da.material].queue,
                core.materials[db.material].queue,
            );
            qa.cmp(&qb).then_with(|| {
                if qa > 2500 {
                    dist(&core.renderers[db.renderer])
                        .total_cmp(&dist(&core.renderers[da.renderer]))
                        .then(a.cmp(&b))
                } else {
                    a.cmp(&b)
                }
            })
        });
        // Constant buffer contents of every draw (the backend uploads only those that changed
        // since the last frame, as most hold material values). Variables named by the per-
        // frame, per-object and per-light values are rewritten each frame; the rest come from
        // the material and are cached per draw (as Unity keeps material constant buffers
        // between frames).
        let light_values = shadow_view.map(|sv| sv.caster_values());
        let draw_vals: Vec<HashMap<&'static str, Val>> = core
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
        for (c, list) in cache.iter_mut().zip(&core.draws) {
            c.resize_with(list.len(), || None);
        }
        let mut fills: Vec<(usize, usize, usize, Vec<u8>)> = Vec::new();
        let mut scratch: Vec<u8> = Vec::new();
        let mut write = |list: usize,
                         i: usize,
                         d: &Draw,
                         view: Option<&HashMap<&'static str, Val>>,
                         cached: &mut Option<StaticFill>| {
            let p = &core.pass(list, d).layout;
            let r = &core.renderers[d.renderer];
            let m = &core.materials[d.material];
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
            let fresh = cached.as_ref().is_none_or(|c| c.key != key);
            if fresh {
                let fixed = |name: &str| {
                    if dynamic.contains(name) {
                        None
                    } else {
                        material(name)
                    }
                };
                let bytes: Vec<Vec<u8>> = p
                    .cbuffers
                    .iter()
                    .map(|cb| uniforms::fill(cb, &fixed))
                    .collect();
                *cached = Some(StaticFill {
                    key,
                    live: bytes.clone(),
                    bytes,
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
            // Dynamic variables are rewritten in place; a buffer goes to the backend only when
            // its bytes changed (or it was just rebuilt).
            let c = cached.as_mut().expect("filled above");
            for (k, cb) in p.cbuffers.iter().enumerate() {
                let (live, base) = (&mut c.live[k], &c.bytes[k]);
                let mut changed = fresh;
                for &vi in &c.dynamic[k] {
                    let v = &cb.variables[vi];
                    let range = v.offset as usize..(v.offset + v.size) as usize;
                    let Some(at) = live.get(range.clone()) else {
                        continue;
                    };
                    scratch.clear();
                    scratch.extend_from_slice(at);
                    match look(&v.name) {
                        Some(val) => uniforms::write(live, v, &val),
                        None => live[range.clone()].copy_from_slice(&base[range.clone()]),
                    }
                    changed |= live[range] != scratch[..];
                }
                if changed {
                    fills.push((list, i, k, live.clone()));
                }
            }
        };
        for &i in &order {
            write(FORWARD, i, &draws[i], None, &mut cache[FORWARD][i]);
        }
        // Casters: every current one into the light's map; opaque ones into the camera depth.
        let casters: [Vec<usize>; 2] = std::array::from_fn(|v| {
            let used = if v == LIGHT_CASTERS {
                light_values.is_some()
            } else {
                camera_depth
            };
            (0..core.draws[v].len())
                .filter(|&i| {
                    let d = &core.draws[v][i];
                    used && core.current(d)
                        && (v == LIGHT_CASTERS || core.materials[d.material].queue <= 2500)
                })
                .collect()
        });
        for (v, list) in casters.iter().enumerate() {
            let view = if v == LIGHT_CASTERS {
                light_values.as_ref()
            } else {
                None
            };
            for &i in list {
                write(v, i, &core.draws[v][i], view, &mut cache[v][i]);
            }
        }

        let shadow = match (&shadow_view, light.shadows) {
            (Some(sv), Some(s)) => {
                let own = collector_values(sv, &s);
                let look = |name: &str| own.get(name).or_else(|| frame.get(name)).cloned();
                let rays = collector_rays(camera, w as f32 / h as f32);
                let variant = usize::from(s.soft);
                let collector = core.collector[variant].as_ref().map(|p| {
                    (
                        variant,
                        p.layout
                            .cbuffers
                            .iter()
                            .map(|cb| uniforms::fill(cb, &look))
                            .collect(),
                    )
                });
                Some(ShadowFrame {
                    resolution: s.resolution,
                    collector,
                    quad: collector_quad(&rays),
                })
            }
            _ => None,
        };

        // Forward steps, split where a GrabPass copies the frame so far.
        let grab_at = |k: usize, grabbed: &[String]| -> Option<&str> {
            let d = &draws[order[k]];
            if d.light.is_some_and(|l| l > 0) {
                return None;
            }
            core.materials[d.material]
                .grabs
                .iter()
                .find(|(at, name, per_object)| {
                    *at == d.pass && (*per_object || !grabbed.contains(name))
                })
                .map(|(_, name, _)| name.as_str())
        };
        let mut steps = Vec::new();
        let mut grabbed: Vec<String> = Vec::new();
        let mut k = 0;
        let mut first = true;
        let mut grab_done = usize::MAX;
        while first || k < order.len() {
            first = false;
            let mut chunk = Vec::new();
            while k < order.len() {
                if grab_done != k && grab_at(k, &grabbed).is_some() {
                    break;
                }
                chunk.push(order[k]);
                k += 1;
            }
            steps.push(Step::Draws(chunk));
            if k < order.len() {
                let name = grab_at(k, &grabbed)
                    .expect("stopped for a grab")
                    .to_string();
                steps.push(Step::Grab(name.clone()));
                grabbed.push(name);
                grab_done = k;
            }
        }
        self.fill_cache = cache;
        Frame {
            size,
            background,
            camera_depth,
            casters,
            shadow,
            steps,
            fills,
        }
    }

    /// Works out a draft frame: one draw per visible material slot (its first pass), opaque
    /// and cutout by queue, then blended back to front.
    fn draft_frame(
        &self,
        camera: &Camera,
        light: &Lighting,
        size: (u32, u32),
        background: [f64; 4],
    ) -> DraftFrame {
        let (w, h) = size;
        let draws = &self.draws[FORWARD];
        let mut seen: Vec<(usize, usize, usize)> = Vec::new();
        for d in draws {
            let key = (d.renderer, d.slot, d.material);
            if self.current(d) && d.light.is_none() && !seen.contains(&key) {
                seen.push(key);
            }
        }
        let cam = camera.position;
        let dist = |r: &Renderer| {
            let d: [f32; 3] = std::array::from_fn(|k| r.center[k] - cam[k]);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        seen.sort_by(|a, b| {
            let (qa, qb) = (self.materials[a.2].queue, self.materials[b.2].queue);
            qa.cmp(&qb).then_with(|| {
                if qa > 2500 {
                    dist(&self.renderers[b.0]).total_cmp(&dist(&self.renderers[a.0]))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
        let items = seen
            .into_iter()
            .map(|key| {
                let m = &self.materials[key.2];
                let main = draws
                    .iter()
                    .find(|d| (d.renderer, d.slot, d.material) == key && d.light.is_none())
                    .and_then(|d| {
                        let p = &m.passes[d.pass];
                        p.layout
                            .texture_names()
                            .position(|n| n == "_MainTex")
                            .map(|k| (p.id, k))
                    });
                let value = |name: &str, default: [f32; 4]| -> [f32; 4] {
                    m.values.values.get(name).map_or(default, |v| {
                        std::array::from_fn(|k| v.get(k).copied().unwrap_or(default[k]))
                    })
                };
                let mode = match m.queue {
                    q if q > 2500 => DraftMode::Blend,
                    q if q >= 2450 => DraftMode::Cutout,
                    _ => DraftMode::Opaque,
                };
                let cutoff = match mode {
                    DraftMode::Cutout => m
                        .values
                        .values
                        .get("_Cutoff")
                        .and_then(|v| v.first())
                        .copied()
                        .unwrap_or(0.5),
                    DraftMode::Blend => 0.004,
                    DraftMode::Opaque => -1.0,
                };
                let mut uniforms = Vec::with_capacity(112);
                push_matrix(&mut uniforms, &self.renderers[key.0].object_to_world);
                for v in value("_Color", [1.0; 4])
                    .iter()
                    .chain(&value("_MainTex_ST", [1.0, 1.0, 0.0, 0.0]))
                    .chain(&[cutoff, 0.0, 0.0, 0.0])
                {
                    uniforms.extend_from_slice(&v.to_le_bytes());
                }
                DraftItem {
                    key,
                    mode,
                    uniforms,
                    main,
                }
            })
            .collect();
        // Frame values: Unity's camera matrices; the directional light as the editor's.
        let values = uniforms::frame_values(camera, light, 0.0, w, h);
        let mut frame = Vec::with_capacity(112);
        if let Some(Val::M(vp)) = values.get("unity_MatrixVP") {
            push_matrix(&mut frame, vp);
        }
        let to_light = math::qrotate(light.rotation, [0.0, 0.0, -1.0]);
        for v in [
            [to_light[0], to_light[1], to_light[2], 0.0],
            [light.color[0], light.color[1], light.color[2], 1.0],
            [light.ambient[0], light.ambient[1], light.ambient[2], 1.0],
        ] {
            for f in v {
                frame.extend_from_slice(&f.to_le_bytes());
            }
        }
        DraftFrame {
            size,
            background,
            frame,
            items,
        }
    }
}

/// Column-major (WGSL's layout, and HLSL's default packing): columns of `m` (`m[row][column]`)
/// in order.
fn push_matrix(out: &mut Vec<u8>, m: &Mat4) {
    for column in math::transpose(m) {
        for v in column {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// The built-in light texture a `ForwardAdd` pass of `kind` reads as `name`.
fn light_texture(kind: Option<AddKind>, name: &str) -> Option<LightTex> {
    match (kind?, name) {
        (AddKind::Point, "_LightTexture0") | (AddKind::Spot, "_LightTextureB0") => {
            Some(LightTex::Atten)
        }
        (AddKind::Spot, "_LightTexture0") => Some(LightTex::Cookie),
        _ => None,
    }
}

/// Unity's built-in light textures for `ForwardAdd` passes as linear RGBA8: (size, texels).
pub(crate) fn light_texture_data(t: LightTex) -> ((u32, u32), Vec<u8>) {
    match t {
        // [uncertain] Unity's attenuation lookup: 1 / (1 + 25 d²), faded to 0 over the last
        // 20% of the range so lights end at `range`.
        LightTex::Atten => {
            let n = 1024u32;
            let atten = (0..n)
                .flat_map(|i| {
                    let d2 = (i as f32 + 0.5) / n as f32;
                    let fade = ((1.0 - d2) / (1.0 - 0.64)).clamp(0.0, 1.0);
                    let a = 1.0 / (1.0 + 25.0 * d2) * fade.min(1.0);
                    let b = (a * 255.0).round() as u8;
                    [b; 4]
                })
                .collect();
            ((n, 1), atten)
        }
        // [uncertain] Unity's default spot cookie: a radial soft disc reaching 0 at the UV edge.
        LightTex::Cookie => {
            let c = 64u32;
            let cookie = (0..c * c)
                .flat_map(|i| {
                    let (x, y) = ((i % c) as f32 + 0.5, (i / c) as f32 + 0.5);
                    let r = ((x / c as f32 - 0.5).hypot(y / c as f32 - 0.5) * 2.0).min(1.0);
                    let a = (1.0 - r * r).clamp(0.0, 1.0);
                    let b = (a * 255.0).round() as u8;
                    [b; 4]
                })
                .collect();
            ((c, c), cookie)
        }
    }
}

/// Unity's screen-space shadow collector (`ComputeScreenSpaceShadowMap`): its own
/// `Hidden/Internal-ScreenSpaceShadows` shader drawn over a full-screen quad, turning the
/// camera depth and the light's map into the `_ShadowMapTexture` `ForwardBase` passes sample.
/// Lays out both variants a one-cascade stable-fit light uses (by `Shadows::soft`: the
/// `HardShadow` and `PCF_SOFT` subshaders): `SetShadowsKeywords` enables
/// `SHADOWS_SPLIT_SPHERES` for stable fit, `SetCascadedShadowShaderParams`
/// `SHADOWS_SINGLE_CASCADE` for one cascade.
fn collector_passes(
    compiler: &ShaderCompiler,
    warnings: &mut Vec<String>,
) -> [Option<PassLayout>; 2] {
    let root = compiler.env.cg_includes.parent().unwrap_or(Path::new("."));
    let path = root.join(COLLECTOR_SHADER);
    let src = std::fs::read_to_string(&path)
        .map_err(|e| format!("{}: {e}", path.display()))
        .and_then(|t| ShaderSource::parse(&t, path.parent().unwrap_or(root), &Default::default()));
    let keywords: Vec<String> = vec![
        "SHADOWS_SINGLE_CASCADE".into(),
        "SHADOWS_SPLIT_SPHERES".into(),
    ];
    ["HardShadow", "PCF_SOFT"].map(|filter| {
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
            layout_pass(
                &v,
                &MaterialValues::default(),
                none,
                &src.shader,
                PassTarget::Collector,
            )
        });
        built
            .map_err(|e| warnings.push(format!("shadow collector ({filter}): {e}")))
            .ok()
    })
}

/// The quad `0x18038d000` emits for the collector: corners (0,0), (1,0), (1,1), (0,1) at
/// z 0.1, uv = the corner, TEXCOORD1 = the camera ray through it. [deformed slot, uv0, uv1].
fn collector_quad(rays: &[[f32; 3]; 4]) -> [Vec<u8>; 3] {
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
    [dynamic, uv0, uv1]
}

/// The collector quad's indices. [uncertain] Unity's immediate-mode quad split.
pub(crate) const COLLECTOR_INDICES: [u32; 6] = [0, 1, 2, 0, 2, 3];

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
/// [`fullscreen_values`], the light's shadow matrix and the map's texel size.
fn collector_values(sv: &ShadowView, s: &uniforms::Shadows) -> HashMap<&'static str, Val> {
    let res = s.resolution as f32;
    let mut m = fullscreen_values();
    m.insert("unity_WorldToShadow", Val::M(sv.world_to_shadow));
    m.insert(
        "_ShadowMapTexture_TexelSize",
        Val::V(vec![1.0 / res, 1.0 / res, res, res]),
    );
    m
}

/// For drawing a quad from (0, 0) to (1, 1) over all of a render texture: identity model and
/// view, and the full-screen ortho projection.
fn fullscreen_values() -> HashMap<&'static str, Val> {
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
    m
}

/// A mesh's GPU data and its submeshes ((first index, index count, base vertex); non-
/// triangle submeshes are empty).
fn mesh_data(mesh: &Mesh, warnings: &mut Vec<String>) -> (MeshData, Vec<(u32, u32, i32)>) {
    let n = mesh.vertex_count;
    // Static channels the mesh has; absent ones use the scene's shared defaults.
    let mut channels: [Option<Vec<u8>>; CHANNELS] = Default::default();
    if !mesh.colors.is_empty() {
        channels[0] = Some(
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
        channels[k + 1] = Some(bytes);
    }
    let channels = channels.map(|c| c.filter(|b| !b.is_empty()));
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
    let mut indices: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    if indices.is_empty() {
        indices = vec![0; 4];
    }
    let data = MeshData {
        vertex_count: n,
        channels,
        indices,
    };
    (data, submeshes)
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
