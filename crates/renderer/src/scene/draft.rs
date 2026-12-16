//! Draft rendering: every material slot drawn once with a small textured, lit shader instead of
//! the creator's shaders. Far cheaper (no shadow passes, no multi-pass shaders, no 2,000
//! instruction fragment programs), for interactive frames while the camera moves; the editor
//! shows the real render once it stops.
//!
//! Same camera and image layout as [`Scene::render_texture`]: an 8-bit sRGB texture, upside
//! down like a Unity render texture on D3D.

use std::collections::HashMap;

use super::{CHANNEL_STRIDE, DYN_STRIDE, RendererGpu, Scene, channel};
use crate::gpu::Gpu;
use crate::math::{self, Mat4};
use crate::uniforms::{self, Camera, Lighting, Val};

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Bytes of one item's uniforms (a multiple of the uniform offset alignment).
const ITEM_SIZE: u64 = 256;

const SHADER: &str = r#"
struct Frame {
    vp: mat4x4<f32>,
    light_dir: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
};
struct Item {
    model: mat4x4<f32>,
    color: vec4<f32>,
    st: vec4<f32>,
    // x: alpha cutoff (negative = none)
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> item: Item;
@group(1) @binding(1) var tex: texture_2d<f32>;
@group(1) @binding(2) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) uv: vec2<f32>) -> VsOut {
    var o: VsOut;
    let world = item.model * vec4<f32>(pos, 1.0);
    o.pos = frame.vp * world;
    o.normal = (item.model * vec4<f32>(normal, 0.0)).xyz;
    o.uv = uv * item.st.xy + item.st.zw;
    return o;
}

@fragment
fn fs(i: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let albedo = textureSample(tex, samp, i.uv) * item.color;
    if (item.params.x >= 0.0 && albedo.a < item.params.x) {
        discard;
    }
    var n = i.normal;
    let len = length(n);
    var lit = 1.0;
    if (len > 1e-5) {
        n = n / len;
        // Both faces lit as their visible side (double-sided cloth, flipped normals).
        lit = abs(dot(n, frame.light_dir.xyz)) * 0.6 + 0.4;
    }
    let rgb = albedo.rgb * (frame.ambient.rgb + frame.light_color.rgb * lit);
    return vec4<f32>(rgb, albedo.a);
}
"#;

/// How a material is drawn in a draft.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Mode {
    Opaque,
    Cutout,
    Blend,
}

struct Item {
    /// Index into the item uniform buffer.
    slot: u64,
    bind_group: wgpu::BindGroup,
    mode: Mode,
    /// The object matrix last written (rewritten when the renderer moves).
    model: Mat4,
    color: [f32; 4],
    st: [f32; 4],
    cutoff: f32,
}

pub(super) struct Draft {
    pipelines: HashMap<Mode, wgpu::RenderPipeline>,
    item_layout: wgpu::BindGroupLayout,
    frame_buf: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    item_buf: wgpu::Buffer,
    capacity: u64,
    /// Per (renderer, material slot, material).
    items: HashMap<(usize, usize, usize), Item>,
    targets: Option<((u32, u32), wgpu::Texture, wgpu::TextureView)>,
}

impl Draft {
    fn new(gpu: &Gpu) -> Draft {
        let d = &gpu.device;
        let uniform = |binding, vis| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        use wgpu::ShaderStages as S;
        let frame_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draft frame"),
            entries: &[uniform(0, S::VERTEX_FRAGMENT)],
        });
        let item_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("draft item"),
            entries: &[
                uniform(0, S::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: S::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: S::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("draft"),
            bind_group_layouts: &[Some(&frame_layout), Some(&item_layout)],
            immediate_size: 0,
        });
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("draft"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let dynamic = wgpu::VertexBufferLayout {
            array_stride: DYN_STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
        };
        // Texcoord 0 (static channel 1).
        let statics = wgpu::VertexBufferLayout {
            array_stride: CHANNEL_STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 2,
            }],
        };
        let pipeline = |mode: Mode| {
            let blend = mode == Mode::Blend;
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("draft"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(dynamic.clone()), Some(statics.clone())],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!blend),
                    // Reversed Z, as Unity on D3D.
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipelines = [Mode::Opaque, Mode::Cutout, Mode::Blend]
            .into_iter()
            .map(|m| (m, pipeline(m)))
            .collect();
        let frame_buf = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draft frame"),
            size: 112,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draft frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buf.as_entire_binding(),
            }],
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("draft"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        use wgpu::util::DeviceExt;
        let white = d
            .create_texture_with_data(
                &gpu.queue,
                &wgpu::TextureDescriptor {
                    label: Some("draft white"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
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
                wgpu::util::TextureDataOrder::LayerMajor,
                &[255; 4],
            )
            .create_view(&Default::default());
        Draft {
            pipelines,
            item_layout,
            frame_buf,
            frame_group,
            sampler,
            white,
            item_buf: item_buffer(gpu, 64),
            capacity: 64,
            items: HashMap::new(),
            targets: None,
        }
    }
}

fn item_buffer(gpu: &Gpu, capacity: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("draft items"),
        size: capacity * ITEM_SIZE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// WGSL matrices are column-major: columns of `m` (`m[row][column]`) in order.
fn push_matrix(out: &mut Vec<u8>, m: &Mat4) {
    for column in math::transpose(m) {
        for v in column {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

fn item_bytes(it: &Item) -> Vec<u8> {
    let mut out = Vec::with_capacity(112);
    push_matrix(&mut out, &it.model);
    for v in it.color.iter().chain(&it.st) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in [it.cutoff, 0.0, 0.0, 0.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

impl Scene {
    /// Draws a quick approximation of the frame (see the module docs) and submits it.
    pub fn render_draft_texture(
        &mut self,
        gpu: &Gpu,
        camera: &Camera,
        light: &Lighting,
        size: (u32, u32),
    ) -> &wgpu::Texture {
        let mut draft = self.draft.take().unwrap_or_else(|| Draft::new(gpu));
        let (w, h) = size;

        // One draw per visible material slot: the first pass drawn for it.
        let mut seen: Vec<(usize, usize, usize)> = Vec::new();
        for d in &self.draws {
            let r = &self.renderers[d.renderer];
            let current = r.visible && r.slots[d.slot].is_some_and(|(_, m)| m == d.material);
            let key = (d.renderer, d.slot, d.material);
            if current && d.light.is_none() && !seen.contains(&key) {
                seen.push(key);
            }
        }
        let mut stale = false;
        for &key in &seen {
            let mi = key.2;
            if draft.items.contains_key(&key) {
                continue;
            }
            let m = &self.materials[mi];
            let pass = self
                .draws
                .iter()
                .find(|d| (d.renderer, d.slot, d.material) == key && d.light.is_none())
                .map(|d| &m.passes[d.pass]);
            let main = pass.and_then(|p| {
                p.texture_names
                    .iter()
                    .position(|n| n == "_MainTex")
                    .map(|k| p.textures[k].clone())
            });
            let value = |name: &str, default: [f32; 4]| -> [f32; 4] {
                m.values.values.get(name).map_or(default, |v| {
                    std::array::from_fn(|k| v.get(k).copied().unwrap_or(default[k]))
                })
            };
            let mode = match m.queue {
                q if q > 2500 => Mode::Blend,
                q if q >= 2450 => Mode::Cutout,
                _ => Mode::Opaque,
            };
            let cutoff = match mode {
                Mode::Cutout => m
                    .values
                    .values
                    .get("_Cutoff")
                    .and_then(|v| v.first())
                    .copied()
                    .unwrap_or(0.5),
                Mode::Blend => 0.004,
                Mode::Opaque => -1.0,
            };
            let slot_index = draft.items.len() as u64;
            if slot_index >= draft.capacity {
                // Grow: every item gets a new bind group below.
                draft.capacity *= 2;
                draft.item_buf = item_buffer(gpu, draft.capacity);
                stale = true;
            }
            let item = Item {
                slot: slot_index,
                bind_group: bind_item(gpu, &draft, slot_index, main.as_ref()),
                mode,
                model: [[f32::NAN; 4]; 4],
                color: value("_Color", [1.0; 4]),
                st: value("_MainTex_ST", [1.0, 1.0, 0.0, 0.0]),
                cutoff,
            };
            draft.items.insert(key, item);
        }
        if stale {
            let keys: Vec<_> = draft.items.keys().copied().collect();
            for key in keys {
                let mi = key.2;
                let m = &self.materials[mi];
                let main = self
                    .draws
                    .iter()
                    .find(|d| (d.renderer, d.slot, d.material) == key && d.light.is_none())
                    .and_then(|d| {
                        let p = &m.passes[d.pass];
                        p.texture_names
                            .iter()
                            .position(|n| n == "_MainTex")
                            .map(|k| p.textures[k].clone())
                    });
                let it = &draft.items[&key];
                let bg = bind_item(gpu, &draft, it.slot, main.as_ref());
                let it = draft.items.get_mut(&key).expect("listed");
                it.bind_group = bg;
                it.model = [[f32::NAN; 4]; 4];
            }
        }
        // Object matrices that changed since they were written.
        for &key in &seen {
            let r: &RendererGpu = &self.renderers[key.0];
            let it = draft.items.get_mut(&key).expect("made above");
            if it.model != r.object_to_world {
                it.model = r.object_to_world;
                gpu.queue
                    .write_buffer(&draft.item_buf, it.slot * ITEM_SIZE, &item_bytes(it));
            }
        }

        // Frame values: Unity's camera matrices; the directional light as the editor's.
        let frame = uniforms::frame_values(camera, light, 0.0, w, h);
        let mut bytes = Vec::with_capacity(112);
        if let Some(Val::M(vp)) = frame.get("unity_MatrixVP") {
            push_matrix(&mut bytes, vp);
        }
        let to_light = math::qrotate(light.rotation, [0.0, 0.0, -1.0]);
        for v in [
            [to_light[0], to_light[1], to_light[2], 0.0],
            [light.color[0], light.color[1], light.color[2], 1.0],
            [light.ambient[0], light.ambient[1], light.ambient[2], 1.0],
        ] {
            for f in v {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        gpu.queue.write_buffer(&draft.frame_buf, 0, &bytes);

        // Order: opaque and cutout by queue, then blended back to front.
        let cam = camera.position;
        let dist = |r: &RendererGpu| {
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

        if draft.targets.as_ref().is_none_or(|(s, _, _)| *s != size) {
            let tex = |format, usage| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("draft"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            use wgpu::TextureUsages as U;
            let color = tex(
                COLOR_FORMAT,
                U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC,
            );
            let depth = tex(DEPTH_FORMAT, U::RENDER_ATTACHMENT).create_view(&Default::default());
            draft.targets = Some((size, color, depth));
        }
        let (_, color, depth) = draft.targets.as_ref().expect("made above");
        let color_view = color.create_view(&Default::default());
        let bg = self.background;
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if let Some(p) = &mut self.profile {
            p.begin(&mut enc);
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("draft"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0],
                            g: bg[1],
                            b: bg[2],
                            a: bg[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &draft.frame_group, &[]);
            for key in &seen {
                let it = &draft.items[key];
                let r = &self.renderers[key.0];
                let Some((sub, _)) = r.slots[key.1] else {
                    continue;
                };
                let (first, count, base) = r.submeshes[sub];
                if count == 0 {
                    continue;
                }
                pass.set_pipeline(&draft.pipelines[&it.mode]);
                pass.set_bind_group(1, &it.bind_group, &[]);
                pass.set_vertex_buffer(0, r.dynamic.slice(..));
                pass.set_vertex_buffer(1, channel(r, &self.channel_defaults, 1).slice(..));
                pass.set_index_buffer(r.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(first..first + count, base, 0..1);
            }
        }
        if let Some(p) = &mut self.profile {
            p.mark(&mut enc, "draft");
            p.finish(&mut enc);
        }
        gpu.queue.submit([enc.finish()]);
        self.draft = Some(draft);
        &self
            .draft
            .as_ref()
            .expect("set above")
            .targets
            .as_ref()
            .expect("made above")
            .1
    }
}

fn bind_item(
    gpu: &Gpu,
    draft: &Draft,
    slot: u64,
    main: Option<&wgpu::TextureView>,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("draft item"),
        layout: &draft.item_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &draft.item_buf,
                    offset: slot * ITEM_SIZE,
                    size: wgpu::BufferSize::new(112),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(main.unwrap_or(&draft.white)),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&draft.sampler),
            },
        ],
    })
}
