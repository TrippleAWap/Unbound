//! An avatar on the GPU: per-material pipelines built from the real compiled shaders, per-
//! renderer vertex buffers (CPU-skinned each frame), and Unity's forward-base draw order.
//!
//! Binding model (see `gpu.rs` and `shader_compiler::patch`): each pass gets one bind group
//! whose entries are its constant buffers (registers `b0..`), then its textures (`t0..`),
//! then one placeholder sampler. The DXBC is patched so both stages use those registers, and
//! sampler registers point at palette slots chosen from texture import settings or inline
//! sampler names.

use std::collections::HashMap;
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
use crate::assets::{ShaderFiles, load_texture};
use crate::gpu::{Gpu, SamplerKey};
use crate::math::{self, Mat4};
use crate::pose;
use crate::shaders::{ShaderCompiler, ShaderSource, passes};
use crate::uniforms::{self, Camera, LightKind, Lighting, MaterialValues, Val};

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

    fn matches(self, l: &uniforms::PixelLight) -> bool {
        matches!(
            (self, l.kind),
            (AddKind::Point, LightKind::Point) | (AddKind::Spot, LightKind::Spot { .. })
        )
    }
}

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const SAMPLES: u32 = 4;
const DYN_STRIDE: u64 = 40;
const STATIC_STRIDE: u64 = 144;

/// Scene settings.
#[derive(Debug, Clone)]
pub struct SceneOptions {
    /// Keywords enabled for ForwardBase passes.
    pub forward_base_keywords: Vec<String>,
    /// Parallel FXC compiles on a cold cache.
    pub compile_threads: usize,
    /// Compile `ForwardAdd` passes (point and spot variants) for [`Lighting::lights`].
    pub forward_add: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        SceneOptions {
            forward_base_keywords: vec!["DIRECTIONAL".into(), "LIGHTPROBE_SH".into()],
            compile_threads: 3,
            forward_add: true,
        }
    }
}

struct GpuTexture {
    _texture: wgpu::Texture,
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
}

struct MaterialGpu {
    name: String,
    values: MaterialValues,
    queue: i32,
    passes: Vec<PassGpu>,
}

struct RendererGpu {
    avatar_index: usize,
    mesh_guid: String,
    dynamic: wgpu::Buffer,
    _static: wgpu::Buffer,
    indices: wgpu::Buffer,
    submeshes: Vec<(u32, u32, i32)>,
    object_to_world: Mat4,
    center: [f32; 3],
    bounds: ([f32; 3], [f32; 3]),
    visible: bool,
    props: HashMap<String, [Option<f32>; 4]>,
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
    bind_group: wgpu::BindGroup,
}

struct Targets {
    size: (u32, u32),
    color: wgpu::Texture,
    resolve: wgpu::Texture,
    depth: wgpu::Texture,
}

/// An avatar ready to draw.
pub struct Scene {
    renderers: Vec<RendererGpu>,
    materials: Vec<MaterialGpu>,
    material_index: HashMap<String, usize>,
    draws: Vec<DrawItem>,
    targets: Option<Targets>,
    /// Problems found while building (missing shaders, unsupported features…).
    pub warnings: Vec<String>,
}

type CompileKey = (String, usize, Vec<String>);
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
         -> Vec<(usize, Vec<String>, Vec<String>)> {
            let sub = src.subshader().expect("checked");
            let mk = m
                .map(|m| m.material.valid_keywords.clone())
                .unwrap_or_default();
            let mut out = Vec::new();
            for (i, _, mode) in passes(sub) {
                match mode.as_deref() {
                    Some("FORWARDBASE") => {
                        out.push((i, mk.clone(), opts.forward_base_keywords.clone()))
                    }
                    Some("FORWARDADD") if opts.forward_add => {
                        for k in [AddKind::Point, AddKind::Spot] {
                            out.push((i, mk.clone(), vec![k.keyword().to_string()]));
                        }
                    }
                    m if drawn(m) && m != Some("FORWARDADD") => {
                        out.push((i, mk.clone(), Vec::new()))
                    }
                    _ => {}
                }
            }
            out
        };
        let mut jobs: Vec<CompileJob> = Vec::new();
        for (guid, src, err) in &mat_src {
            let m = (!err).then(|| &av.materials[guid]);
            for (i, mk, gk) in jobs_for(src, m) {
                let key = (src.text.clone(), i, [mk.clone(), gk.clone()].concat());
                if !jobs.iter().any(|j| j.0 == key) {
                    jobs.push((key, src.clone(), i, mk, gk));
                }
            }
        }
        for (i, mk, gk) in jobs_for(&error_src, None) {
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

        // Textures.
        let mut textures: HashMap<String, Option<Arc<GpuTexture>>> = HashMap::new();
        for m in av.materials.values() {
            for guid in m.textures.values() {
                if textures.contains_key(guid) {
                    continue;
                }
                let t = match load_texture(project, guid) {
                    Ok(t) => Some(Arc::new(upload_texture(gpu, &t))),
                    Err(e) => {
                        warnings.push(format!("{}: {e}", m.material.name));
                        None
                    }
                };
                textures.insert(guid.clone(), t);
            }
        }
        let mut defaults = Defaults::default();
        let light_tex = LightTextures::new(gpu);

        // Materials.
        let mut materials = Vec::new();
        let mut material_index: HashMap<String, usize> = HashMap::new();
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
            };
            for (i, mk, gk) in jobs_for(&error_src, None) {
                let key = (error_src.text.clone(), i, [mk, gk].concat());
                match results.get(&key) {
                    Some(Ok(v)) => {
                        match build_pass(gpu, v, &out.values, &|_, _| None, defaults, shader) {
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
            let queue = if m.material.custom_render_queue >= 0 {
                m.material.custom_render_queue
            } else {
                queue_from_tags(&sub.tags)
            };
            let mut mg = MaterialGpu {
                name: m.material.name.clone(),
                values,
                queue,
                passes: Vec::new(),
            };
            let mut failed = false;
            for (i, mk, gk) in jobs_for(src, Some(m)) {
                let add = AddKind::of(&gk);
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
                    )
                    .map(|p| PassGpu { light: add, ..p }),
                    Some(Err(e)) => Err(e.clone()),
                    None => Err("not compiled".into()),
                };
                match r {
                    Ok(p) => mg.passes.push(p),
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
            if failed {
                material_index.insert(guid.clone(), 0);
            } else {
                material_index.insert(guid.clone(), materials.len());
                materials.push(mg);
            }
        }

        // Renderers and draws.
        let mut scene = Scene {
            renderers: Vec::new(),
            materials,
            material_index,
            draws: Vec::new(),
            targets: None,
            warnings,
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
        let slots_of = |p: &PassGpu| -> Vec<Option<usize>> {
            match p.light {
                Some(_) => (0..uniforms::MAX_PIXEL_LIGHTS).map(Some).collect(),
                None => vec![None],
            }
        };
        for (pi, p, light) in self.materials[mi]
            .passes
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| slots_of(p).into_iter().map(move |l| (pi, p, l)))
        {
            let buffers: Vec<wgpu::Buffer> = p
                .cbuffers
                .iter()
                .map(|cb| {
                    gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(&cb.name),
                        size: (u64::from(cb.size).div_ceil(16) * 16).max(16),
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect();
            let mut entries: Vec<wgpu::BindGroupEntry> = buffers
                .iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect();
            for (j, v) in p.textures.iter().enumerate() {
                entries.push(wgpu::BindGroupEntry {
                    binding: (buffers.len() + j) as u32,
                    resource: wgpu::BindingResource::TextureView(v),
                });
            }
            entries.push(wgpu::BindGroupEntry {
                binding: (buffers.len() + p.textures.len()) as u32,
                resource: wgpu::BindingResource::Sampler(&gpu.samplers.samplers[0]),
            });
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &p.bgl,
                entries: &entries,
            });
            self.draws.push(DrawItem {
                renderer: gi,
                slot,
                submesh,
                material: mi,
                pass: pi,
                light,
                buffers,
                bind_group,
            });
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
            rg.props = state.material_props[ai].clone();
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
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = Some(make_targets(gpu, size));
        }
        let frame = uniforms::frame_values(camera, light, time, w, h);
        // Unity's order: render queue, then (transparent queues) back to front.
        let cam = camera.position;
        let dist = |r: &RendererGpu| {
            let d: [f32; 3] = std::array::from_fn(|k| r.center[k] - cam[k]);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        let mut order: Vec<usize> = (0..self.draws.len())
            .filter(|&i| {
                let d = &self.draws[i];
                let r = &self.renderers[d.renderer];
                let lit = match (d.light, self.materials[d.material].passes[d.pass].light) {
                    (Some(k), Some(kind)) => light.lights.get(k).is_some_and(|l| kind.matches(l)),
                    _ => true,
                };
                lit && r.visible && r.slots[d.slot].is_some_and(|(_, m)| m == d.material)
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
        for &i in &order {
            let d = &self.draws[i];
            let r = &self.renderers[d.renderer];
            let m = &self.materials[d.material];
            let per_draw = uniforms::draw_values(&r.object_to_world);
            let per_light = d
                .light
                .map(|k| light.lights[k].values())
                .unwrap_or_default();
            let look = |name: &str| -> Option<Val> {
                per_light
                    .get(name)
                    .or_else(|| per_draw.get(name))
                    .or_else(|| frame.get(name))
                    .cloned()
                    .or_else(|| {
                        r.props
                            .get(name)
                            .map(|o| Val::V(m.values.animated(name, o)))
                    })
                    .or_else(|| m.values.values.get(name).map(|v| Val::V(v.clone())))
            };
            for (cb, buf) in m.passes[d.pass].cbuffers.iter().zip(&d.buffers) {
                gpu.queue.write_buffer(buf, 0, &uniforms::fill(cb, &look));
            }
        }
        let t = self.targets.as_ref().expect("made above");
        let color_view = t.color.create_view(&Default::default());
        let resolve_view = t.resolve.create_view(&Default::default());
        let depth_view = t.depth.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("forward"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: Some(&resolve_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.19,
                            g: 0.30,
                            b: 0.47,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                ..Default::default()
            });
            for &i in &order {
                let d = &self.draws[i];
                let r = &self.renderers[d.renderer];
                let p = &self.materials[d.material].passes[d.pass];
                let (first, count, base) = r.submeshes[d.submesh];
                pass.set_pipeline(&p.pipeline);
                pass.set_bind_group(0, &d.bind_group, &[]);
                pass.set_vertex_buffer(0, r.dynamic.slice(..));
                pass.set_vertex_buffer(1, r._static.slice(..));
                pass.set_index_buffer(r.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_stencil_reference(p.stencil_ref);
                pass.draw_indexed(first..first + count, base, 0..1);
            }
        }
        let row = (w * 4).div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            t.resolve.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            t.resolve.size(),
        );
        gpu.queue.submit([enc.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("map readback"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let data = readback.get_mapped_range(..).expect("mapped").to_vec();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let s = (y * row) as usize;
            out.extend_from_slice(&data[s..s + (w * 4) as usize]);
        }
        out
    }

    /// Material names with their render queues and pass counts.
    pub fn material_summary(&self) -> Vec<(String, i32, usize)> {
        self.materials
            .iter()
            .map(|m| (m.name.clone(), m.queue, m.passes.len()))
            .collect()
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

fn make_targets(gpu: &Gpu, (w, h): (u32, u32)) -> Targets {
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
    Targets {
        size: (w, h),
        color: tex(
            COLOR_FORMAT,
            SAMPLES,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        ),
        resolve: tex(
            COLOR_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        ),
        depth: tex(
            DEPTH_FORMAT,
            SAMPLES,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        ),
    }
}

fn upload_texture(gpu: &Gpu, t: &crate::assets::TextureData) -> GpuTexture {
    use wgpu::util::DeviceExt;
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
    let cube = t.is_cube();
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: base.width,
                height: base.height,
                depth_or_array_layers: t.layers.len() as u32,
            },
            mip_level_count: t.layers[0].len() as u32,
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
        view: texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if cube {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            }),
            ..Default::default()
        }),
        _texture: texture,
        size: (base.width, base.height),
        sampler: SamplerKey::from_import(s.filter, s.wrap, s.aniso),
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
        view: texture.create_view(&Default::default()),
        _texture: texture,
        size: (w, h),
        sampler,
        cube: false,
    }
}

/// Default textures by (RGBA, view dimension), created on first use.
#[derive(Default)]
struct Defaults {
    made: HashMap<([u8; 4], u32), (wgpu::Texture, wgpu::TextureView)>,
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

type TextureLookup<'a> = &'a dyn Fn(&str, wgpu::TextureViewDimension) -> Option<Arc<GpuTexture>>;

/// Builds the pipeline for one compiled pass of one material.
fn build_pass(
    gpu: &Gpu,
    v: &PassVariant,
    mv: &MaterialValues,
    texture: TextureLookup<'_>,
    defaults: &mut Defaults,
    shader: &shaderlab::Shader,
) -> Result<PassGpu, String> {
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
            _ => [0, 0, 0, 0],
        };
        views.push(defaults.get(gpu, rgba, *dim));
    }
    let bilinear_repeat = SamplerKey::from_import(1, [0, 0], 1);
    for (si, p) in stages.iter().enumerate() {
        for b in p
            .reflection
            .bindings
            .iter()
            .filter(|b| b.input_type == SIT_SAMPLER)
        {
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
    for (j, (_, dim)) in tex_names.iter().enumerate() {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: (cbuffers.len() + j) as u32,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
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
    let mut static_attrs = Vec::new();
    for i in v.vertex.inputs.iter().filter(|i| i.system_value == 0) {
        let (buf, offset, format) =
            match (i.semantic.to_ascii_uppercase().as_str(), i.semantic_index) {
                ("POSITION", 0) => (0, 0, wgpu::VertexFormat::Float32x3),
                ("NORMAL", 0) => (0, 12, wgpu::VertexFormat::Float32x3),
                ("TANGENT", 0) => (0, 24, wgpu::VertexFormat::Float32x4),
                ("COLOR", 0) => (1, 0, wgpu::VertexFormat::Float32x4),
                ("TEXCOORD", n) if n < 8 => {
                    (1, 16 + 16 * u64::from(n), wgpu::VertexFormat::Float32x4)
                }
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
            static_attrs.push(a);
        }
    }

    let st = RenderState { json: &v.state, mv };
    let pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &vs_mod,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: DYN_STRIDE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &dyn_attrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: STATIC_STRIDE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &static_attrs,
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &ps_mod,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: st.blend(),
                    write_mask: st.write_mask(),
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Cw,
                cull_mode: match st.get(&["culling"]) as i32 {
                    1 => Some(wgpu::Face::Front),
                    2 => Some(wgpu::Face::Back),
                    _ => None,
                },
                ..Default::default()
            },
            depth_stencil: Some(st.depth_stencil()),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                mask: !0,
                alpha_to_coverage_enabled: st.get(&["alphaToMask"]) > 0.5,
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
    let mut st: Vec<u8> = Vec::with_capacity(n * STATIC_STRIDE as usize);
    for v in 0..n {
        let color = mesh.colors.get(v).copied().unwrap_or([1.0; 4]);
        let mut row: Vec<f32> = color.to_vec();
        for uv in &mesh.uvs {
            let d = usize::from(uv.dimension);
            let mut c = [0.0, 0.0, 0.0, 1.0];
            for (k, slot) in c.iter_mut().enumerate().take(d.min(4)) {
                *slot = uv.data.get(v * d + k).copied().unwrap_or(0.0);
            }
            row.extend_from_slice(&c);
        }
        for f in row {
            st.extend_from_slice(&f.to_le_bytes());
        }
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
    let stat = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&mesh.name),
            contents: if st.is_empty() { &[0; 4] } else { &st },
            usage: wgpu::BufferUsages::VERTEX,
        });
    let idx: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let indices = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&mesh.name),
            contents: if idx.is_empty() { &[0; 4] } else { &idx },
            usage: wgpu::BufferUsages::INDEX,
        });
    RendererGpu {
        avatar_index,
        mesh_guid: mesh_guid.to_string(),
        dynamic,
        _static: stat,
        indices,
        submeshes,
        object_to_world: math::IDENTITY,
        center: [0.0; 3],
        bounds: ([0.0; 3], [0.0; 3]),
        visible: false,
        props: HashMap::new(),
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
