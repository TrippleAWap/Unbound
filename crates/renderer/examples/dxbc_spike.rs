//! Spike: runs FXC-compiled DXBC (as Unity ships it) on wgpu's D3D12 backend through shader
//! passthrough, with the input-semantic and sampler-register patches from
//! `shader_compiler::patch`. Draws a textured quad offscreen and checks the pixels.
//!
//! usage: cargo run -p renderer --example dxbc_spike

use shader_compiler::{d3d, patch};

const SRC: &str = "
cbuffer UnityPerDraw : register(b0) { float4 _Tint; };
cbuffer Material : register(b1) { float4 _Add; };
Texture2D _MainTex : register(t0); SamplerState sampler_MainTex : register(s0);
struct appdata { float4 vertex : POSITION; float2 uv : TEXCOORD0; };
struct v2f { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
v2f vert(appdata v) { v2f o; o.pos = v.vertex; o.uv = v.uv; return o; }
float4 frag(v2f i) : SV_Target { return _MainTex.Sample(sampler_MainTex, i.uv) * _Tint + _Add; }
";

const SIZE: u32 = 64;

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            eprintln!("[{}] {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

fn main() {
    log::set_logger(&Logger).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let inc = d3d::IncludePaths::default();
    let vs = d3d::compile(SRC, "spike.hlsl", &[], &inc, "vert", "vs_5_0", 0).unwrap();
    let ps = d3d::compile(SRC, "spike.hlsl", &[], &inc, "frag", "ps_5_0", 0).unwrap();
    // Sampler palette: slot 0 = linear repeat, slot 1 = point clamp. The shader's s0 goes to
    // slot 1, so a 2×2 texture stays crisp.
    let vs = patch::patch(&vs.dxbc, true, &|_, r| Ok(r)).unwrap();
    let ps = patch::patch(&ps.dxbc, false, &|k, r| {
        Ok(if k == patch::Register::Sampler { 1 } else { r })
    })
    .unwrap();
    println!("vertex inputs: {:?}", vs.inputs);

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: wgpu::InstanceFlags::debugging(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .expect("no DX12 adapter");
    println!("adapter: {:?}", adapter.get_info().name);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: wgpu::Features::PASSTHROUGH_SHADERS,
        ..Default::default()
    }))
    .expect("device with passthrough shaders");

    // Created first so they get heap slots 0 and 1.
    let _linear = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let _point = device.create_sampler(&wgpu::SamplerDescriptor::default());

    let shader = |label: &str, dxbc: &[u8], entry: &str| unsafe {
        device.create_shader_module_passthrough(wgpu::ShaderModuleDescriptorPassthrough {
            label: Some(label),
            entry_points: vec![wgpu::PassthroughShaderEntryPoint {
                name: entry.into(),
                workgroup_size: (0, 0, 0),
            }]
            .into(),
            dxil: Some(dxbc.to_vec().into()),
            ..Default::default()
        })
    };
    let vs_mod = shader("vs", &vs.dxbc, "vert");
    let ps_mod = shader("ps", &ps.dxbc, "frag");

    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty,
        count: None,
    };
    let uniform = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    // Registers follow entry order: CBVs b0, b1; SRV t0.
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            entry(0, uniform),
            entry(1, uniform),
            entry(
                2,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            // Unused by the shader: wgpu only adds the global sampler-heap table (s0–s4095) to
            // the root signature when some bind group has a sampler.
            entry(
                3,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("spike"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vert"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 24,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[
                    // shader_location = the input register (see patch::patch).
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 0,
                        shader_location: 0,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x2,
                        offset: 16,
                        shader_location: 1,
                    },
                ],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &ps_mod,
            entry_point: Some("frag"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });

    // Fullscreen quad (two triangles), uv (0,0) top-left.
    #[rustfmt::skip]
    let verts: [f32; 36] = [
        -1.0, -1.0, 0.0, 1.0, 0.0, 1.0,   1.0, -1.0, 0.0, 1.0, 1.0, 1.0,   1.0, 1.0, 0.0, 1.0, 1.0, 0.0,
        -1.0, -1.0, 0.0, 1.0, 0.0, 1.0,   1.0, 1.0, 0.0, 1.0, 1.0, 0.0,   -1.0, 1.0, 0.0, 1.0, 0.0, 0.0,
    ];
    use wgpu::util::DeviceExt;
    let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &f32_bytes(&verts),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let tint = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &f32_bytes(&[1.0, 0.5, 1.0, 1.0]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let add = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: &f32_bytes(&[0.0, 0.0, 0.25, 0.0]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    // 2×2 checker: white, red / green, black.
    let tex = device.create_texture_with_data(
        &queue,
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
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
        &[
            255, 255, 255, 255, 255, 0, 0, 255, //
            0, 255, 0, 255, 0, 0, 0, 255,
        ],
    );
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: tint.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: add.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&tex.create_view(&Default::default())),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(&_point),
            },
        ],
    });

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIZE * SIZE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let view = target.create_view(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.draw(0..6, 0..1);
    }
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([enc.finish()]);
    readback.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let px = readback.get_mapped_range(..).unwrap().to_vec();
    let at = |x: u32, y: u32| {
        let i = ((y * SIZE + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    // Quadrants: texel × tint(1, .5, 1, 1) + add(0, 0, .25, 0).
    let got = [at(16, 16), at(48, 16), at(16, 48), at(48, 48)];
    let want: [[u8; 4]; 4] = [
        [255, 128, 255, 255],
        [255, 0, 64, 255],
        [0, 128, 64, 255],
        [0, 0, 64, 255],
    ];
    println!("quadrants: {got:?}");
    let close = got
        .iter()
        .zip(want)
        .all(|(g, w)| g.iter().zip(w).all(|(a, b)| a.abs_diff(b) <= 1));
    assert!(close, "expected {want:?}");
    println!("OK: DXBC ran through wgpu DX12 passthrough");
}

fn f32_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}
