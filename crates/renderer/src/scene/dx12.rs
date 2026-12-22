//! The wgpu (Direct3D 12) backend.
//!
//! Binding model (see `gpu.rs` and `shader_compiler::patch`): each pass gets one bind group
//! whose entries are its constant buffers (registers `b0..`), then its textures (`t0..`),
//! then one placeholder sampler. The DXBC is patched so both stages use those registers, and
//! sampler registers point at palette slots chosen from texture import settings or inline
//! sampler names.

use std::collections::HashMap;
use std::sync::Arc;

use shader_compiler::dxbc::ConstantBuffer;
use shader_compiler::patch::{self, Register};

use super::{
    CAMERA_DEPTH, CHANNEL_STRIDE, CHANNELS, COLLECTOR_INDICES, CameraTarget, Core, DEPTH_CASTERS,
    DYN_STRIDE, DraftFrame, Draw, FORWARD, Frame, IntegerKind, LIGHT_CASTERS, LightTex, MeshData,
    PassLayout, PassTarget, SHADOW_MAP, SamplerUse, Step, TexDim, TexSource, layout,
};
use crate::assets::TextureData;
use crate::gpu::Gpu;
use crate::profile::GpuProfile;
use crate::vkd3d;

mod draft;

/// What the scene's output is: 8-bit sRGB, like the shots' `ARGB32` sRGB render texture.
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
/// The screen-space shadow map's format.
const SCREEN_SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The format a camera draws (and GrabPass copies) in.
fn camera_format(c: CameraTarget) -> wgpu::TextureFormat {
    if c.hdr {
        wgpu::TextureFormat::Rgba16Float
    } else {
        OUTPUT_FORMAT
    }
}

struct GpuTexture {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct PassGpu {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    /// Per texture slot: the view bound when no screen texture of that name is.
    textures: Vec<wgpu::TextureView>,
    /// Shader names of `textures` (screen textures are rebound when the targets change).
    texture_names: Vec<String>,
    /// Sampler palette slots bound after the textures: on D3D12 one placeholder (shaders
    /// index the sampler heap themselves), on Vulkan each sampler state the pass uses.
    samplers: Vec<u32>,
    stencil_ref: u32,
}

struct MeshGpu {
    dynamic: wgpu::Buffer,
    /// Static channels the mesh has (see [`CHANNELS`]).
    channels: [Option<wgpu::Buffer>; CHANNELS],
    indices: wgpu::Buffer,
}

struct DrawGpu {
    pass: usize,
    buffers: Vec<wgpu::Buffer>,
    bind_group: wgpu::BindGroup,
}

struct Targets {
    size: (u32, u32),
    /// What the camera draws into (multisampled), in [`camera_format`].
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

/// The collector's quad and constant buffers.
struct CollectorGpu {
    dynamic: wgpu::Buffer,
    channels: Vec<wgpu::Buffer>,
    indices: wgpu::Buffer,
    /// By variant.
    buffers: [Vec<wgpu::Buffer>; 2],
}

pub(crate) struct Dx12 {
    gpu: Arc<Gpu>,
    /// On wgpu's Vulkan backend: shaders go in as SPIR-V from vkd3d-shader.
    vulkan: bool,
    camera: CameraTarget,
    textures: HashMap<String, GpuTexture>,
    light: [Option<GpuTexture>; 2],
    defaults: Defaults,
    passes: Vec<PassGpu>,
    meshes: Vec<MeshGpu>,
    /// Shared default vertex channels: [white color, texcoord (0, 0, 0, 1)], as long as the
    /// largest mesh.
    channel_defaults: Option<[wgpu::Buffer; 2]>,
    /// Parallel to the scene's draw lists.
    draws: [Vec<DrawGpu>; 3],
    targets: Option<Targets>,
    /// Whether draws currently bind the camera depth (else the 1×1 "none" texture).
    camera_depth: bool,
    shadow: Option<(u32, wgpu::Texture)>,
    collector: Option<CollectorGpu>,
    depth_copy: Option<DepthCopy>,
    /// HDR output blit.
    blit: Option<Blit>,
    /// Constant buffer bytes of a frame, copied from here into each draw's buffers.
    staging: Option<wgpu::Buffer>,
    /// GPU timestamps between passes, when on.
    profile: Option<GpuProfile>,
    /// Draft rendering, made on first use.
    draft: Option<draft::Draft>,
}

impl Dx12 {
    /// On wgpu's Vulkan backend (else D3D12).
    pub fn vulkan(&self) -> bool {
        self.vulkan
    }

    pub fn new(gpu: Arc<Gpu>, camera: CameraTarget) -> Self {
        Dx12 {
            vulkan: gpu.vulkan,
            gpu,
            camera,
            textures: HashMap::new(),
            light: [None, None],
            defaults: Defaults::default(),
            passes: Vec::new(),
            meshes: Vec::new(),
            channel_defaults: None,
            draws: Default::default(),
            targets: None,
            camera_depth: false,
            shadow: None,
            collector: None,
            depth_copy: None,
            blit: None,
            staging: None,
            profile: None,
            draft: None,
        }
    }

    pub fn upload_texture(&mut self, guid: &str, t: &TextureData) -> Result<(), String> {
        let tex = upload_texture(&self.gpu, t);
        self.textures.insert(guid.to_string(), tex);
        Ok(())
    }

    pub fn channel_defaults(&mut self, most: usize) -> Result<(), String> {
        use wgpu::util::DeviceExt;
        self.channel_defaults = Some([[1.0f32; 4], [0.0, 0.0, 0.0, 1.0]].map(|v| {
            let one: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
            self.gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("default vertex channel"),
                    contents: &one.repeat(most),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        }));
        Ok(())
    }

    pub fn add_mesh(&mut self, m: &MeshData) -> Result<(), String> {
        use wgpu::util::DeviceExt;
        let d = &self.gpu.device;
        let dynamic = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (m.vertex_count as u64 * DYN_STRIDE).max(4),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let channels = m.channels.each_ref().map(|b| {
            b.as_ref().map(|b| {
                d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: b,
                    usage: wgpu::BufferUsages::VERTEX,
                })
            })
        });
        let indices = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &m.indices,
            usage: wgpu::BufferUsages::INDEX,
        });
        self.meshes.push(MeshGpu {
            dynamic,
            channels,
            indices,
        });
        Ok(())
    }

    pub fn write_vertices(&mut self, renderer: usize, bytes: &[u8]) {
        self.gpu
            .queue
            .write_buffer(&self.meshes[renderer].dynamic, 0, bytes);
    }

    /// The vertex buffer bound for static channel `c` (0 color, 1..=8 texcoord 0..7): the
    /// mesh's own, else the shared default (white color, texcoord (0, 0, 0, 1)).
    fn channel(&self, mesh: usize, c: usize) -> &wgpu::Buffer {
        self.meshes[mesh].channels[c].as_ref().unwrap_or_else(|| {
            &self.channel_defaults.as_ref().expect("made before meshes")[usize::from(c > 0)]
        })
    }

    fn view_of(&mut self, source: &TexSource, dim: TexDim) -> wgpu::TextureView {
        let gpu = &self.gpu;
        match source {
            TexSource::Asset(g) => self.textures[g].view.clone(),
            TexSource::Light(t) => {
                let i = match t {
                    LightTex::Atten => 0,
                    LightTex::Cookie => 1,
                };
                self.light[i]
                    .get_or_insert_with(|| {
                        let (size, data) = super::light_texture_data(*t);
                        upload_rgba(gpu, size, &data)
                    })
                    .view
                    .clone()
            }
            TexSource::Default(rgba) => self.defaults.get(gpu, *rgba, view_dimension(dim)),
            TexSource::NoDepth => (self.defaults).empty(gpu, wgpu::TextureFormat::Depth32Float),
            TexSource::NoIntegers(IntegerKind::Signed) => {
                self.defaults.empty(gpu, wgpu::TextureFormat::R32Sint)
            }
            TexSource::NoIntegers(IntegerKind::Unsigned) => {
                self.defaults.empty(gpu, wgpu::TextureFormat::R32Uint)
            }
        }
    }

    /// Builds the pipeline for one laid-out pass; returns its id.
    pub fn build_pass(&mut self, l: &PassLayout) -> Result<usize, String> {
        let gpu = self.gpu.clone();
        if !l.extra.is_empty() {
            return Err(
                "geometry and tessellation programs are not supported yet on this backend (Direct3D 11 runs them)"
                    .into(),
            );
        }
        let collector = matches!(l.target, PassTarget::Collector);
        let sampler_slot = |u: &SamplerUse| match u {
            SamplerUse::Comparison => 2048 + gpu.samplers.comparison_slot,
            SamplerUse::State(k) => gpu.samplers.slot(*k),
        };
        let ncb = l.cbuffers.len();
        let ntex = l.textures.len();
        // Vulkan: every sampler state used, by palette slot, bound after the textures.
        let mut samplers: Vec<u32> = Vec::new();
        if self.vulkan {
            for st in &l.stages {
                for (_, u) in &st.samplers {
                    let slot = match u {
                        SamplerUse::Comparison => gpu.samplers.comparison_slot,
                        SamplerUse::State(k) => gpu.samplers.slot(*k),
                    };
                    if !samplers.contains(&slot) {
                        samplers.push(slot);
                    }
                }
            }
        } else {
            samplers.push(0);
        }
        let (vs_mod, ps_mod) = if self.vulkan {
            let vk = crate::vkd3d::get()?;
            let bindings: Vec<Vec<vkd3d::Binding>> = l
                .stages
                .iter()
                .map(|st| {
                    let cbs = st.cbuffers.iter().map(|&(r, i)| vkd3d::Binding {
                        kind: vkd3d::Descriptor::ConstantBuffer,
                        register: r,
                        binding: i,
                    });
                    let texs = st.textures.iter().map(|&(r, i)| vkd3d::Binding {
                        kind: vkd3d::Descriptor::Texture,
                        register: r,
                        binding: ncb as u32 + i,
                    });
                    let smps = st.samplers.iter().map(|(r, u)| {
                        let slot = match u {
                            SamplerUse::Comparison => gpu.samplers.comparison_slot,
                            SamplerUse::State(k) => gpu.samplers.slot(*k),
                        };
                        let m = samplers.iter().position(|s| *s == slot).expect("listed");
                        vkd3d::Binding {
                            kind: vkd3d::Descriptor::Sampler,
                            register: *r,
                            binding: (ncb + ntex + m) as u32,
                        }
                    });
                    cbs.chain(texs).chain(smps).collect()
                })
                .collect();
            let [vs, ps] = vk.translate(&l.dxbc[0], &l.dxbc[1], [&bindings[0], &bindings[1]])?;
            let module = |label: &str, spirv: Vec<u32>| unsafe {
                gpu.device.create_shader_module_passthrough(
                    wgpu::ShaderModuleDescriptorPassthrough {
                        label: Some(label),
                        entry_points: vec![wgpu::PassthroughShaderEntryPoint {
                            name: "main".into(),
                            workgroup_size: (0, 0, 0),
                        }]
                        .into(),
                        spirv: Some(spirv.into()),
                        ..Default::default()
                    },
                )
            };
            (module("vs", vs), module("ps", ps))
        } else {
            let patch_stage = |si: usize, rename: bool| -> Result<Vec<u8>, String> {
                let s = &l.stages[si];
                let remap = |k: Register, r: u32| -> Result<u32, String> {
                    let found = match k {
                        Register::ConstantBuffer => s
                            .cbuffers
                            .iter()
                            .find(|(reg, _)| *reg == r)
                            .map(|(_, i)| *i),
                        Register::Texture => s
                            .textures
                            .iter()
                            .find(|(reg, _)| *reg == r)
                            .map(|(_, i)| *i),
                        Register::Sampler => s
                            .samplers
                            .iter()
                            .find(|(reg, _)| *reg == r)
                            .map(|(_, u)| sampler_slot(u)),
                        Register::Uav => return Err("UAVs are not supported".into()),
                    };
                    found.ok_or_else(|| format!("register {k:?} {r} has no binding"))
                };
                Ok(patch::patch(&l.dxbc[si], rename, &remap)?.dxbc)
            };
            let vs = patch_stage(0, true)?;
            let ps = patch_stage(1, false)?;
            let module = |label: &str, dxbc: Vec<u8>| unsafe {
                gpu.device.create_shader_module_passthrough(
                    wgpu::ShaderModuleDescriptorPassthrough {
                        label: Some(label),
                        entry_points: vec![wgpu::PassthroughShaderEntryPoint {
                            name: "main".into(),
                            workgroup_size: (0, 0, 0),
                        }]
                        .into(),
                        dxil: Some(dxbc.into()),
                        ..Default::default()
                    },
                )
            };
            let vs_mod = module("vs", vs);
            let ps_mod = module("ps", ps);
            (vs_mod, ps_mod)
        };

        // Bind group layout: b0.., t0.., samplers.
        let mut entries = Vec::new();
        for i in 0..ncb {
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
        for (j, t) in l.textures.iter().enumerate() {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: (ncb + j) as u32,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: match t.source {
                        TexSource::NoIntegers(IntegerKind::Signed) => wgpu::TextureSampleType::Sint,
                        TexSource::NoIntegers(IntegerKind::Unsigned) => {
                            wgpu::TextureSampleType::Uint
                        }
                        _ if t.depth => wgpu::TextureSampleType::Depth,
                        _ => wgpu::TextureSampleType::Float { filterable: true },
                    },
                    view_dimension: view_dimension(t.dim),
                    multisampled: false,
                },
                count: None,
            });
        }
        for (m, &slot) in samplers.iter().enumerate() {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: (ncb + ntex + m) as u32,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Sampler(
                    if self.vulkan && slot == gpu.samplers.comparison_slot {
                        wgpu::SamplerBindingType::Comparison
                    } else {
                        wgpu::SamplerBindingType::Filtering
                    },
                ),
                count: None,
            });
        }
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

        let mut dyn_attrs = Vec::new();
        let mut channel_attrs: [Vec<wgpu::VertexAttribute>; CHANNELS] = Default::default();
        for i in &l.inputs {
            let a = wgpu::VertexAttribute {
                format: if i.components == 3 {
                    wgpu::VertexFormat::Float32x3
                } else {
                    wgpu::VertexFormat::Float32x4
                },
                offset: u64::from(i.offset),
                shader_location: i.location,
            };
            match i.slot {
                0 => dyn_attrs.push(a),
                s => channel_attrs[s as usize - 1].push(a),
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
        let st = &l.state;
        // Casters write depth only; their color output is dropped.
        let color_format = match l.target {
            PassTarget::Caster => None,
            PassTarget::Camera(c) => Some(camera_format(c)),
            PassTarget::Collector => Some(SCREEN_SHADOW_FORMAT),
        };
        let color_targets: Vec<Option<wgpu::ColorTargetState>> = color_format
            .map(|format| wgpu::ColorTargetState {
                format,
                blend: st.blend.map(|[c, a]| wgpu::BlendState {
                    color: blend_component(c),
                    alpha: blend_component(a),
                }),
                write_mask: wgpu::ColorWrites::from_bits_truncate(u32::from(st.write_mask)),
            })
            .into_iter()
            .map(Some)
            .collect();
        let face = |f: layout::StencilFace| wgpu::StencilFaceState {
            compare: compare(f.compare),
            fail_op: stencil_op(f.fail),
            depth_fail_op: stencil_op(f.depth_fail),
            pass_op: stencil_op(f.pass),
        };
        let depth_stencil = wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(st.depth_write),
            depth_compare: Some(compare(st.depth_compare)),
            stencil: wgpu::StencilState {
                front: face(st.stencil_front),
                back: face(st.stencil_back),
                read_mask: u32::from(st.stencil_read),
                write_mask: u32::from(st.stencil_write),
            },
            bias: wgpu::DepthBiasState {
                constant: st.depth_bias,
                slope_scale: st.slope_scale,
                clamp: 0.0,
            },
        };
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
                    cull_mode: match st.cull {
                        layout::Cull::Front => Some(wgpu::Face::Front),
                        layout::Cull::Back => Some(wgpu::Face::Back),
                        layout::Cull::None => None,
                    },
                    ..Default::default()
                },
                depth_stencil: (!collector).then_some(depth_stencil),
                multisample: wgpu::MultisampleState {
                    count: match l.target {
                        PassTarget::Camera(c) => c.msaa,
                        _ => 1,
                    },
                    mask: !0,
                    alpha_to_coverage_enabled: st.alpha_to_coverage,
                },
                multiview_mask: None,
                cache: None,
            });
        let textures = l
            .textures
            .iter()
            .map(|t| self.view_of(&t.source, t.dim))
            .collect();
        self.passes.push(PassGpu {
            pipeline,
            bgl,
            textures,
            texture_names: l.texture_names().map(str::to_string).collect(),
            samplers,
            stencil_ref: st.stencil_ref,
        });
        Ok(self.passes.len() - 1)
    }

    /// Makes the GPU side of a new draw of `list`.
    pub fn add_draw(&mut self, core: &Core, list: usize, d: &Draw) {
        let pass = core.pass(list, d);
        let buffers = uniform_buffers(&self.gpu, &pass.layout.cbuffers);
        let bind_group = bind_group(
            &self.gpu,
            &self.passes[pass.id],
            &buffers,
            self.targets.as_ref(),
            self.camera_depth,
        );
        self.draws[list].push(DrawGpu {
            pass: pass.id,
            buffers,
            bind_group,
        });
    }

    /// Uploads the constant buffers in `fills` (those whose bytes changed).
    fn upload(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        fills: Vec<(usize, usize, usize, Vec<u8>)>,
    ) {
        let mut bytes: Vec<u8> = Vec::new();
        let mut copies: Vec<(u64, wgpu::Buffer, u64)> = Vec::new();
        for (list, i, k, b) in fills {
            let d = &self.draws[list][i];
            copies.push((bytes.len() as u64, d.buffers[k].clone(), b.len() as u64));
            bytes.extend_from_slice(&b);
        }
        if copies.is_empty() {
            return;
        }
        let size = bytes.len() as u64;
        if self.staging.as_ref().is_none_or(|s| s.size() < size) {
            self.staging = Some(self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("constant buffer staging"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let staging = self.staging.as_ref().expect("made above");
        self.gpu.queue.write_buffer(staging, 0, &bytes);
        for (offset, buf, len) in copies {
            enc.copy_buffer_to_buffer(staging, offset, &buf, 0, len);
        }
    }

    /// Records and submits a frame.
    pub fn draw(&mut self, core: &Core, frame: Frame) {
        let gpu = self.gpu.clone();
        let size = frame.size;
        let resized = self.targets.as_ref().is_none_or(|t| t.size != size);
        if resized {
            self.targets = Some(make_targets(&gpu, size, &core.grab_names, self.camera));
        }
        if resized || frame.camera_depth != self.camera_depth {
            // Screen textures changed: rebind them.
            self.camera_depth = frame.camera_depth;
            let targets = self.targets.as_ref();
            for list in &mut self.draws {
                for d in list {
                    let p = &self.passes[d.pass];
                    if p.texture_names
                        .iter()
                        .any(|n| targets.is_some_and(|t| t.views.contains_key(n)))
                    {
                        d.bind_group = bind_group(&gpu, p, &d.buffers, targets, frame.camera_depth);
                    }
                }
            }
        }

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if let Some(p) = &mut self.profile {
            p.begin(&mut enc);
        }
        self.upload(&mut enc, frame.fills);
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "constant buffers");
        }
        let shadow_target = self
            .targets
            .as_ref()
            .expect("made above")
            .screen_shadow
            .create_view(&Default::default());
        if frame.camera_depth {
            let view = self
                .targets
                .as_ref()
                .expect("made above")
                .depth1
                .create_view(&Default::default());
            self.depth_pass(core, &mut enc, &view, DEPTH_CASTERS, &frame.casters[1]);
            let copy = self.depth_copy.get_or_insert_with(|| DepthCopy::new(&gpu));
            let t = self.targets.as_ref().expect("made above");
            copy.run(&gpu, &mut enc, &t.depth1, &t.camera_depth);
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "depth prepass");
        }
        if let Some(s) = &frame.shadow {
            if self.shadow.as_ref().is_none_or(|g| g.0 != s.resolution) {
                self.shadow = Some((s.resolution, shadow_map(&gpu, s.resolution)));
            }
            let map_view = self
                .shadow
                .as_ref()
                .expect("made above")
                .1
                .create_view(&Default::default());
            self.depth_pass(
                core,
                &mut enc,
                &map_view,
                LIGHT_CASTERS,
                &frame.casters[LIGHT_CASTERS],
            );
            if let Some(p) = &mut self.profile {
                p.mark(&mut enc, "shadow map");
            }
            match &s.collector {
                Some((variant, cbs)) => {
                    let pass = core.collector[*variant].as_ref().expect("laid out");
                    self.collect(&mut enc, pass.id, *variant, cbs, &s.quad, &shadow_target);
                }
                None => clear_white(&mut enc, &shadow_target),
            }
        } else {
            // No shadows: fully lit.
            clear_white(&mut enc, &shadow_target);
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "screen shadows");
        }

        let t = self.targets.as_ref().expect("made above");
        let color_view = t.color.create_view(&Default::default());
        let resolve_view = t.resolve.create_view(&Default::default());
        let depth_view = t.depth.create_view(&Default::default());
        let bg = frame.background;
        let mut first = true;
        for step in &frame.steps {
            match step {
                Step::Draws(list) => {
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
                                load: load(wgpu::Color {
                                    r: bg[0],
                                    g: bg[1],
                                    b: bg[2],
                                    a: bg[3],
                                }),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: if first {
                                    wgpu::LoadOp::Clear(0.0)
                                } else {
                                    wgpu::LoadOp::Load
                                },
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
                    for &i in list {
                        self.record(core, &mut pass, FORWARD, i);
                    }
                }
                Step::Grab(name) => {
                    let t = self.targets.as_ref().expect("made above");
                    enc.copy_texture_to_texture(
                        t.resolve.as_image_copy(),
                        t.grabs[name].as_image_copy(),
                        t.resolve.size(),
                    );
                }
            }
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "forward passes and grabs");
        }
        // HDR: the intermediate is blitted into the 8-bit sRGB output (a plain copy: the
        // hardware sRGB-encodes the written value).
        if self.targets.as_ref().is_some_and(|t| t.output.is_some()) {
            let blit = self
                .blit
                .get_or_insert_with(|| Blit::new(&gpu, OUTPUT_FORMAT));
            let t = self.targets.as_ref().expect("made above");
            blit.run(
                &gpu,
                &mut enc,
                &t.resolve,
                t.output.as_ref().expect("checked"),
            );
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "output");
            p.finish(&mut enc);
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// Records draw `i` of `list`.
    fn record(&self, core: &Core, pass: &mut wgpu::RenderPass, list: usize, i: usize) {
        let d = &core.draws[list][i];
        let g = &self.draws[list][i];
        let p = &self.passes[g.pass];
        let m = &self.meshes[d.renderer];
        let (first, count, base) = core.renderers[d.renderer].submeshes[d.submesh];
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &g.bind_group, &[]);
        pass.set_vertex_buffer(0, m.dynamic.slice(..));
        for c in 0..CHANNELS {
            pass.set_vertex_buffer(1 + c as u32, self.channel(d.renderer, c).slice(..));
        }
        pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_stencil_reference(p.stencil_ref);
        pass.draw_indexed(first..first + count, base, 0..1);
    }

    /// Draws `casters` of `list` into a depth target.
    fn depth_pass(
        &self,
        core: &Core,
        enc: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        list: usize,
        casters: &[usize],
    ) {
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
        for &i in casters {
            self.record(core, &mut pass, list, i);
        }
    }
    /// Draws the collector variant into `out`.
    fn collect(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        pass_id: usize,
        variant: usize,
        cbs: &[Vec<u8>],
        quad: &[Vec<u8>; 3],
        out: &wgpu::TextureView,
    ) {
        let gpu = self.gpu.clone();
        let c = self.collector.get_or_insert_with(|| {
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
            let idx: Vec<u8> = COLLECTOR_INDICES
                .iter()
                .flat_map(|i| i.to_le_bytes())
                .collect();
            gpu.queue.write_buffer(&indices, 0, &idx);
            CollectorGpu {
                dynamic: buffer("collector positions", 4 * DYN_STRIDE, B::VERTEX),
                channels: (0..CHANNELS)
                    .map(|_| buffer("collector channel", 4 * CHANNEL_STRIDE, B::VERTEX))
                    .collect(),
                indices,
                buffers: [Vec::new(), Vec::new()],
            }
        });
        if c.buffers[variant].is_empty() {
            c.buffers[variant] = cbs
                .iter()
                .map(|b| {
                    gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("collector"),
                        size: (b.len() as u64).max(16),
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect();
        }
        gpu.queue.write_buffer(&c.dynamic, 0, &quad[0]);
        gpu.queue.write_buffer(&c.channels[1], 0, &quad[1]);
        gpu.queue.write_buffer(&c.channels[2], 0, &quad[2]);
        let buffers = &c.buffers[variant];
        for (b, bytes) in buffers.iter().zip(cbs) {
            gpu.queue.write_buffer(b, 0, bytes);
        }
        let p = &self.passes[pass_id];
        let t = self.targets.as_ref().expect("made before");
        let map = &self.shadow.as_ref().expect("made before").1;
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
        push_samplers(&gpu, p, buffers.len(), &mut entries);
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
        pass.set_vertex_buffer(0, c.dynamic.slice(..));
        for (k, b) in c.channels.iter().enumerate() {
            pass.set_vertex_buffer(1 + k as u32, b.slice(..));
        }
        pass.set_index_buffer(c.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..6, 0, 0..1);
    }

    /// The last frame's output (or the last draft's).
    pub fn output(&self, draft: bool) -> &wgpu::Texture {
        if draft {
            return self.draft.as_ref().expect("drawn").output();
        }
        let t = self.targets.as_ref().expect("drawn");
        t.output.as_ref().unwrap_or(&t.resolve)
    }

    /// Reads [`Dx12::output`] back, top row first.
    pub fn read_output(&mut self, draft: bool) -> Vec<u8> {
        let gpu = &self.gpu;
        let out_tex = self.output(draft);
        let (w, h) = (out_tex.width(), out_tex.height());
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

    pub fn draw_draft(&mut self, core: &Core, f: &DraftFrame) {
        let mut d = self
            .draft
            .take()
            .unwrap_or_else(|| draft::Draft::new(&self.gpu));
        d.draw(self, core, f);
        self.draft = Some(d);
    }

    pub fn wait(&self) {
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    pub fn set_profiling(&mut self, on: bool) -> bool {
        self.profile = if on { GpuProfile::new(&self.gpu) } else { None };
        self.profile.is_some() == on
    }

    pub fn profile(&mut self) -> Vec<(&'static str, f64)> {
        self.profile
            .as_ref()
            .map(|p| p.read(&self.gpu))
            .unwrap_or_default()
    }
}

fn view_dimension(d: TexDim) -> wgpu::TextureViewDimension {
    match d {
        TexDim::D2 => wgpu::TextureViewDimension::D2,
        TexDim::D2Array => wgpu::TextureViewDimension::D2Array,
        TexDim::D3 => wgpu::TextureViewDimension::D3,
        TexDim::Cube => wgpu::TextureViewDimension::Cube,
        TexDim::CubeArray => wgpu::TextureViewDimension::CubeArray,
    }
}

fn blend_component(c: layout::BlendComponent) -> wgpu::BlendComponent {
    use layout::BlendFactor as F;
    use wgpu::BlendFactor as B;
    let f = |f: F| match f {
        F::Zero => B::Zero,
        F::One => B::One,
        F::Src => B::Src,
        F::OneMinusSrc => B::OneMinusSrc,
        F::SrcAlpha => B::SrcAlpha,
        F::OneMinusSrcAlpha => B::OneMinusSrcAlpha,
        F::Dst => B::Dst,
        F::OneMinusDst => B::OneMinusDst,
        F::DstAlpha => B::DstAlpha,
        F::OneMinusDstAlpha => B::OneMinusDstAlpha,
        F::SrcAlphaSaturated => B::SrcAlphaSaturated,
    };
    use layout::BlendOp as O;
    wgpu::BlendComponent {
        src_factor: f(c.src),
        dst_factor: f(c.dst),
        operation: match c.op {
            O::Add => wgpu::BlendOperation::Add,
            O::Subtract => wgpu::BlendOperation::Subtract,
            O::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
            O::Min => wgpu::BlendOperation::Min,
            O::Max => wgpu::BlendOperation::Max,
        },
    }
}

fn compare(c: layout::Compare) -> wgpu::CompareFunction {
    use layout::Compare as L;
    use wgpu::CompareFunction as C;
    match c {
        L::Never => C::Never,
        L::Less => C::Less,
        L::Equal => C::Equal,
        L::LessEqual => C::LessEqual,
        L::Greater => C::Greater,
        L::NotEqual => C::NotEqual,
        L::GreaterEqual => C::GreaterEqual,
        L::Always => C::Always,
    }
}

fn stencil_op(o: layout::StencilOp) -> wgpu::StencilOperation {
    use layout::StencilOp as L;
    use wgpu::StencilOperation as S;
    match o {
        L::Keep => S::Keep,
        L::Zero => S::Zero,
        L::Replace => S::Replace,
        L::IncrementClamp => S::IncrementClamp,
        L::DecrementClamp => S::DecrementClamp,
        L::Invert => S::Invert,
        L::IncrementWrap => S::IncrementWrap,
        L::DecrementWrap => S::DecrementWrap,
    }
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
    let format = camera_format(camera);
    let depth1 = tex(DEPTH_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
    let screen_shadow = tex(
        SCREEN_SHADOW_FORMAT,
        1,
        U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
    );
    let grabs: HashMap<String, wgpu::Texture> = grab_names
        .iter()
        .map(|n| (n.clone(), tex(format, 1, U::TEXTURE_BINDING | U::COPY_DST)))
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
        color: tex(format, camera.msaa, U::RENDER_ATTACHMENT),
        resolve: tex(
            format,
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

/// The directional light's shadow map.
fn shadow_map(gpu: &Gpu, resolution: u32) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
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
    })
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
/// when they exist) and its samplers.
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
    push_samplers(gpu, p, buffers.len(), &mut entries);
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.bgl,
        entries: &entries,
    })
}

/// Adds a pass's sampler entries (after its `ncb` constant buffers and its textures).
fn push_samplers<'a>(
    gpu: &'a Gpu,
    p: &PassGpu,
    ncb: usize,
    entries: &mut Vec<wgpu::BindGroupEntry<'a>>,
) {
    for (m, &slot) in p.samplers.iter().enumerate() {
        entries.push(wgpu::BindGroupEntry {
            binding: (ncb + p.textures.len() + m) as u32,
            resource: wgpu::BindingResource::Sampler(&gpu.samplers.samplers[slot as usize]),
        });
    }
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

fn upload_texture(gpu: &Gpu, t: &TextureData) -> GpuTexture {
    use wgpu::util::DeviceExt;
    let (size, format, mips, data) = if let Some(e) = &t.encoded {
        (
            e.size,
            e.format,
            e.levels.len() / e.layers,
            e.levels.concat(),
        )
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
                depth_or_array_layers: t.layer_count() as u32,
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
    }
}

/// A linear RGBA8 2D texture without mips.
fn upload_rgba(gpu: &Gpu, (w, h): (u32, u32), data: &[u8]) -> GpuTexture {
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
    }
}

/// Default textures by (RGBA, view dimension), created on first use.
#[derive(Default)]
struct Defaults {
    made: HashMap<([u8; 4], TexDim), (wgpu::Texture, wgpu::TextureView)>,
    empty: HashMap<wgpu::TextureFormat, (wgpu::Texture, wgpu::TextureView)>,
}

impl Defaults {
    /// A 1×1 texture of zeros. Shaders test the size of `_CameraDepthTexture` to tell whether
    /// the camera renders depth.
    fn empty(&mut self, gpu: &Gpu, format: wgpu::TextureFormat) -> wgpu::TextureView {
        self.empty
            .entry(format)
            .or_insert_with(|| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("empty"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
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
        let code = match dim {
            wgpu::TextureViewDimension::D2Array => TexDim::D2Array,
            wgpu::TextureViewDimension::D3 => TexDim::D3,
            wgpu::TextureViewDimension::Cube => TexDim::Cube,
            wgpu::TextureViewDimension::CubeArray => TexDim::CubeArray,
            _ => TexDim::D2,
        };
        if let Some((_, v)) = self.made.get(&(rgba, code)) {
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
        self.made.insert((rgba, code), (tex, view.clone()));
        view
    }
}
