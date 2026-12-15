//! Draws egui's output with wgpu, on the renderer's own device.
//!
//! egui-wgpu targets an older wgpu than the renderer, so the editor paints egui itself. The
//! approach is egui-wgpu's: vertex colors and blending in gamma space (egui's convention),
//! textures stored as sRGB and re-encoded to gamma in the shader, a non-sRGB framebuffer.

use std::collections::HashMap;

use egui::epaint::{ImageDelta, Primitive, Vertex};
use egui::{
    ClippedPrimitive, ImageData, TextureFilter, TextureId, TextureOptions, TextureWrapMode,
};

const SHADER: &str = r#"
struct Locals { screen_size: vec2<f32>, _pad: vec2<f32> };
@group(0) @binding(0) var<uniform> locals: Locals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> Out {
    var o: Out;
    o.pos = vec4<f32>(2.0 * pos.x / locals.screen_size.x - 1.0, 1.0 - 2.0 * pos.y / locals.screen_size.y, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    return o;
}

fn gamma_from_linear(rgb: vec3<f32>) -> vec3<f32> {
    let lower = rgb * 12.92;
    let higher = 1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(higher, lower, rgb < vec3<f32>(0.0031308));
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    let t = textureSample(tex, samp, i.uv);
    return i.color * vec4<f32>(gamma_from_linear(t.rgb), t.a);
}
"#;

struct Tex {
    /// `None` for views the editor registered (it owns those textures).
    texture: Option<wgpu::Texture>,
    bind_group: wgpu::BindGroup,
}

/// egui renderer.
pub struct Painter {
    pipeline: wgpu::RenderPipeline,
    locals: wgpu::Buffer,
    locals_bg: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    textures: HashMap<TextureId, Tex>,
    next_user: u64,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
}

impl Painter {
    /// A painter drawing into `format` (a non-sRGB format: egui blends in gamma space).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("egui"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let locals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("egui locals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("egui texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let locals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("egui locals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let locals_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("egui locals"),
            layout: &locals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: locals.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("egui"),
            bind_group_layouts: &[Some(&locals_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("egui"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Painter {
            pipeline,
            locals,
            locals_bg,
            tex_layout,
            textures: HashMap::new(),
            next_user: 0,
            vertices: None,
            indices: None,
        }
    }

    /// Makes a texture the editor owns (e.g. the 3D viewport) drawable as an egui image.
    pub fn register_view(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        options: TextureOptions,
    ) -> TextureId {
        let id = TextureId::User(self.next_user);
        self.next_user += 1;
        self.update_view(device, id, view, options);
        id
    }

    /// Points a registered id at a new view (after the viewport resized).
    pub fn update_view(
        &mut self,
        device: &wgpu::Device,
        id: TextureId,
        view: &wgpu::TextureView,
        options: TextureOptions,
    ) {
        let bind_group = self.bind_group(device, view, options);
        self.textures.insert(
            id,
            Tex {
                texture: None,
                bind_group,
            },
        );
    }

    fn bind_group(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
        options: TextureOptions,
    ) -> wgpu::BindGroup {
        let filter = |f| match f {
            TextureFilter::Nearest => wgpu::FilterMode::Nearest,
            TextureFilter::Linear => wgpu::FilterMode::Linear,
        };
        let wrap = match options.wrap_mode {
            TextureWrapMode::ClampToEdge => wgpu::AddressMode::ClampToEdge,
            TextureWrapMode::Repeat => wgpu::AddressMode::Repeat,
            TextureWrapMode::MirroredRepeat => wgpu::AddressMode::MirrorRepeat,
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("egui"),
            address_mode_u: wrap,
            address_mode_v: wrap,
            mag_filter: filter(options.magnification),
            min_filter: filter(options.minification),
            ..Default::default()
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("egui texture"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        })
    }

    fn set_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: TextureId,
        delta: &ImageDelta,
    ) {
        let ImageData::Color(image) = &delta.image;
        let [w, h] = image.resolution().map(|s| s as u32);
        let pixels: &[u8] = bytemuck::cast_slice(image.pixels());
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let origin = match delta.pos {
            Some([x, y]) => wgpu::Origin3d {
                x: x as u32,
                y: y as u32,
                z: 0,
            },
            None => {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("egui"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let view = texture.create_view(&Default::default());
                let bind_group = self.bind_group(device, &view, delta.options);
                self.textures.insert(
                    id,
                    Tex {
                        texture: Some(texture),
                        bind_group,
                    },
                );
                wgpu::Origin3d::ZERO
            }
        };
        let Some(texture) = self.textures.get(&id).and_then(|t| t.texture.as_ref()) else {
            return;
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            size,
        );
    }

    /// Uploads texture changes and draws `primitives` into `target`, cleared to `clear`
    /// (gamma-space RGBA).
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size_px: [u32; 2],
        pixels_per_point: f32,
        primitives: &[ClippedPrimitive],
        textures: &egui::TexturesDelta,
        clear: [f64; 4],
    ) {
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.set_texture(device, queue, *id, delta);
            }
        }
        let screen = [
            size_px[0] as f32 / pixels_per_point,
            size_px[1] as f32 / pixels_per_point,
            0.0,
            0.0,
        ];
        queue.write_buffer(&self.locals, 0, bytemuck::cast_slice(&screen));

        // One vertex and one index buffer for the frame; each mesh draws a range of them.
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut draws = Vec::new();
        for p in primitives {
            let Primitive::Mesh(mesh) = &p.primitive else {
                continue;
            };
            if mesh.indices.is_empty() {
                continue;
            }
            let start = indices.len() as u32;
            let base = vertices.len() as i32;
            vertices.extend_from_slice(&mesh.vertices);
            indices.extend_from_slice(&mesh.indices);
            draws.push((
                p.clip_rect,
                mesh.texture_id,
                start..indices.len() as u32,
                base,
            ));
        }
        let vb = grow(
            device,
            &mut self.vertices,
            bytemuck::cast_slice(&vertices),
            wgpu::BufferUsages::VERTEX,
        );
        let ib = grow(
            device,
            &mut self.indices,
            bytemuck::cast_slice(&indices),
            wgpu::BufferUsages::INDEX,
        );
        if let Some(vb) = vb {
            queue.write_buffer(vb, 0, bytemuck::cast_slice(&vertices));
        }
        if let Some(ib) = ib {
            queue.write_buffer(ib, 0, bytemuck::cast_slice(&indices));
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear[0],
                        g: clear[1],
                        b: clear[2],
                        a: clear[3],
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let (Some(vb), Some(ib)) = (self.vertices.as_ref(), self.indices.as_ref()) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.locals_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        let [fw, fh] = size_px;
        for (clip, tex, range, base) in draws {
            let x0 = (clip.min.x * pixels_per_point)
                .round()
                .clamp(0.0, fw as f32) as u32;
            let y0 = (clip.min.y * pixels_per_point)
                .round()
                .clamp(0.0, fh as f32) as u32;
            let x1 = (clip.max.x * pixels_per_point)
                .round()
                .clamp(0.0, fw as f32) as u32;
            let y1 = (clip.max.y * pixels_per_point)
                .round()
                .clamp(0.0, fh as f32) as u32;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let Some(t) = self.textures.get(&tex) else {
                continue;
            };
            pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
            pass.set_bind_group(1, &t.bind_group, &[]);
            pass.draw_indexed(range, base, 0..1);
        }
        drop(pass);
        for id in &textures.free {
            self.textures.remove(id);
        }
    }
}

/// Makes sure `slot` holds a buffer of at least `data.len()` bytes (doubling as it grows).
fn grow<'a>(
    device: &wgpu::Device,
    slot: &'a mut Option<wgpu::Buffer>,
    data: &[u8],
    usage: wgpu::BufferUsages,
) -> Option<&'a wgpu::Buffer> {
    if data.is_empty() {
        return None;
    }
    let need = (data.len() as u64).next_multiple_of(4);
    if slot.as_ref().is_none_or(|b| b.size() < need) {
        let size = need
            .max(slot.as_ref().map_or(0, |b| b.size() * 2))
            .max(64 * 1024);
        *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("egui"),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    slot.as_ref()
}
