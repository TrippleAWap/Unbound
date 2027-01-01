//! The window, the event loop and the frame: winit events → egui → [`Painter`].
//!
//! Redraws happen only on demand (input, egui's repaint requests, background work), per PLAN §8.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::ViewportId;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{CursorIcon, Icon, ResizeDirection, Window, WindowId};

use renderer::gpu::Gpu;

use crate::painter::Painter;
use crate::ui::{Editor, WindowCmd};

/// Events from other threads.
#[derive(Debug)]
pub enum Wake {
    /// egui asked for a repaint after this delay.
    Repaint(Duration),
}

pub fn run() -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    let mut app = App {
        proxy,
        state: None,
        next_repaint: None,
        error: None,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct App {
    proxy: EventLoopProxy<Wake>,
    state: Option<Running>,
    next_repaint: Option<Instant>,
    error: Option<String>,
}

struct Running {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Arc<Gpu>,
    painter: Painter,
    ctx: egui::Context,
    egui_winit: egui_winit::State,
    editor: Editor,
    /// Edge under the cursor, for resizing the undecorated window.
    resize_edge: Option<ResizeDirection>,
    cursor: PhysicalPosition<f64>,
    shown: bool,
    /// Changes to egui's textures since the last frame that was drawn: a frame without a
    /// surface to draw on must not lose them.
    textures: egui::TexturesDelta,
    /// Dev capture (`UNBOUND_SHOT=<file.png>`): once the editor is idle and has settled, the
    /// frame is painted into an offscreen texture, saved, and the app exits. The window's own
    /// swapchain can't be read back by other processes (PrintWindow gives black on D3D12).
    shot: Option<Shot>,
}

struct Shot {
    path: std::path::PathBuf,
    /// When the editor first went idle plus the settle delay.
    at: Option<Instant>,
}

/// How long the editor must stay idle before `UNBOUND_SHOT` captures (lets the viewport and
/// layout settle). `UNBOUND_SHOT_DELAY` (seconds) overrides it.
fn shot_delay() -> Duration {
    std::env::var("UNBOUND_SHOT_DELAY")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .map_or(Duration::from_secs(2), Duration::from_secs_f32)
}

/// Width of the invisible resize border, in physical pixels at 100% scale.
const RESIZE_BORDER: f64 = 6.0;

impl App {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<Running, String> {
        let attrs = Window::default_attributes()
            .with_title("Unbound")
            .with_inner_size(LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(LogicalSize::new(960.0, 600.0))
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_visible(false)
            .with_window_icon(window_icon())
            .with_taskbar_icon(window_icon());
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("window surface: {e}"))?;
        let gpu = Arc::new(Gpu::with_instance(&instance, Some(&surface))?);
        let caps = surface.get_capabilities(&gpu.wgpu_adapter);
        // egui blends in gamma space: draw into a non-sRGB format.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.remove_srgb_suffix() == *f)
            .unwrap_or(caps.formats[0]);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&gpu.device, &config);
        let painter = Painter::new(&gpu.device, format);

        let ctx = egui::Context::default();
        let proxy = self.proxy.clone();
        ctx.set_request_repaint_callback(move |info| {
            let _ = proxy.send_event(Wake::Repaint(info.delay));
        });
        let max_side = gpu.device.limits().max_texture_dimension_2d as usize;
        let egui_winit = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_side),
        );
        let editor = Editor::new(&ctx, gpu.clone());
        Ok(Running {
            window,
            surface,
            config,
            gpu,
            painter,
            ctx,
            egui_winit,
            editor,
            resize_edge: None,
            cursor: PhysicalPosition::new(0.0, 0.0),
            shown: false,
            textures: egui::TexturesDelta::default(),
            shot: std::env::var_os("UNBOUND_SHOT").map(|p| Shot {
                path: p.into(),
                at: None,
            }),
        })
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match self.start(el) {
            Ok(mut s) => {
                // A hidden window gets no RedrawRequested on Windows: draw the first frame
                // here, which also shows the window.
                if s.frame() {
                    el.exit();
                }
                self.state = Some(s);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: Wake) {
        let Wake::Repaint(delay) = event;
        let at = Instant::now() + delay;
        self.next_repaint = Some(self.next_repaint.map_or(at, |t| t.min(at)));
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(s) = &self.state else {
            return;
        };
        match self.next_repaint {
            Some(t) if t <= Instant::now() => {
                self.next_repaint = None;
                s.window.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(s) = &mut self.state else {
            return;
        };
        // The undecorated window resizes from an invisible border.
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                s.cursor = *position;
                let edge = if s.window.is_maximized() {
                    None
                } else {
                    edge_at(&s.window, *position)
                };
                if edge != s.resize_edge {
                    s.resize_edge = edge;
                    s.window
                        .set_cursor(edge.map_or(CursorIcon::Default, edge_cursor));
                }
                if edge.is_some() {
                    return;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(edge) = s.resize_edge {
                    let _ = s.window.drag_resize_window(edge);
                    return;
                }
            }
            _ => {}
        }

        let response = s.egui_winit.on_window_event(&s.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                if s.editor.may_close() {
                    s.editor.on_exit();
                    el.exit();
                } else {
                    s.window.request_redraw();
                }
                return;
            }
            WindowEvent::Resized(size) => {
                s.config.width = size.width.max(1);
                s.config.height = size.height.max(1);
                s.surface.configure(&s.gpu.device, &s.config);
                s.window.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                s.editor.open(path);
                s.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if s.frame() {
                    s.editor.on_exit();
                    el.exit();
                }
                return;
            }
            _ => {}
        }
        if response.repaint {
            s.window.request_redraw();
        }
    }
}

impl Running {
    /// Runs one egui frame and presents it. Returns whether the editor asked to quit.
    fn frame(&mut self) -> bool {
        let input = self.egui_winit.take_egui_input(&self.window);
        let maximized = self.window.is_maximized();
        let output = self.ctx.run_ui(input, |ui| {
            self.editor.ui(ui, &mut self.painter, maximized);
        });
        self.egui_winit
            .handle_platform_output(&self.window, output.platform_output);
        let mut quit = false;
        for cmd in self.editor.take_window_cmds() {
            match cmd {
                WindowCmd::Drag => {
                    let _ = self.window.drag_window();
                }
                WindowCmd::Minimize => self.window.set_minimized(true),
                WindowCmd::ToggleMaximize => self.window.set_maximized(!maximized),
                WindowCmd::Close => quit = true,
                WindowCmd::OpenDialog => {
                    if let Some(p) = crate::dialog::open_package(&self.window) {
                        self.editor.open(p);
                    }
                    self.window.request_redraw();
                }
                WindowCmd::SaveBundle => {
                    if let Some(name) = self.editor.bundle_name()
                        && let Some(p) = crate::dialog::save_vrca(&self.window, &name)
                    {
                        self.editor.save_bundle(p);
                    }
                    self.window.request_redraw();
                }
                WindowCmd::ExportPackage => {
                    if let Some(name) = self.editor.bundle_name()
                        && let Some(p) =
                            crate::dialog::save_package(&self.window, &format!("{name} edited"))
                    {
                        self.editor.export_package(p);
                    }
                    self.window.request_redraw();
                }
                WindowCmd::PickPicture => {
                    if let Some(p) = crate::dialog::open_png(&self.window) {
                        self.editor.set_picture(p);
                    }
                    self.window.request_redraw();
                }
                WindowCmd::PickFolder(target) => {
                    if let Some(p) = crate::dialog::pick_folder(&self.window) {
                        self.editor.set_folder(target, p);
                    }
                    self.window.request_redraw();
                }
            }
        }
        if let Some(v) = output.viewport_output.get(&ViewportId::ROOT)
            && v.repaint_delay.is_zero()
        {
            self.window.request_redraw();
        }

        self.textures.append(output.textures_delta);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);

        // Dev capture: paint this frame offscreen instead of presenting it, save it, and quit.
        let mut capture = false;
        if let Some(shot) = &mut self.shot {
            if self.editor.busy() {
                shot.at = None;
            } else if shot.at.is_none() {
                shot.at = Some(Instant::now() + shot_delay());
            }
            capture = shot.at.is_some_and(|t| Instant::now() >= t);
            if !capture {
                self.window.request_redraw();
            }
        }
        if capture {
            let path = self.shot.take().expect("checked").path;
            let textures = std::mem::take(&mut self.textures);
            if let Err(e) = self.capture(&primitives, &textures, &path) {
                eprintln!("UNBOUND_SHOT: {e}");
            }
            return true;
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                self.window.request_redraw();
                return quit;
            }
            _ => return quit,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        let bg = self.editor.palette().bg1;
        let clear = [bg.r(), bg.g(), bg.b()].map(|c| f64::from(c) / 255.0);
        self.painter.paint(
            &self.gpu.device,
            &self.gpu.queue,
            &mut enc,
            &view,
            [self.config.width, self.config.height],
            output.pixels_per_point,
            &primitives,
            &std::mem::take(&mut self.textures),
            [clear[0], clear[1], clear[2], 1.0],
        );
        self.gpu.queue.submit([enc.finish()]);
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
        if !self.shown {
            // Shown after the first frame so the window never flashes white.
            self.shown = true;
            self.window.set_visible(true);
        }
        quit
    }
}

impl Running {
    /// Paints one frame into an offscreen texture and writes it to `path` as PNG.
    fn capture(
        &mut self,
        primitives: &[egui::ClippedPrimitive],
        textures: &egui::TexturesDelta,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let (w, h) = (self.config.width, self.config.height);
        let format = self.config.format;
        let device = &self.gpu.device;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shot"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&Default::default());
        let bg = self.editor.palette().bg1;
        let clear = [bg.r(), bg.g(), bg.b()].map(|c| f64::from(c) / 255.0);
        self.painter.paint(
            device,
            &self.gpu.queue,
            &mut enc,
            &view,
            [w, h],
            self.ctx.pixels_per_point(),
            primitives,
            textures,
            [clear[0], clear[1], clear[2], 1.0],
        );
        let row = (w * 4).div_ceil(256) * 256;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shot readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            tex.size(),
        );
        self.gpu.queue.submit([enc.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |_| {});
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("poll: {e}"))?;
        let data = readback
            .get_mapped_range(..)
            .map_err(|e| format!("map: {e:?}"))?
            .to_vec();
        let bgra = matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let s = (y * row) as usize;
            for px in data[s..s + (w * 4) as usize].as_chunks::<4>().0 {
                if bgra {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                } else {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .and_then(|mut wr| wr.write_image_data(&rgba))
            .map_err(|e| e.to_string())
    }
}

/// Which resize edge (if any) a cursor position is on.
fn edge_at(window: &Window, p: PhysicalPosition<f64>) -> Option<ResizeDirection> {
    let size = window.inner_size();
    let b = RESIZE_BORDER * window.scale_factor();
    let (w, h) = (f64::from(size.width), f64::from(size.height));
    let (l, r, t, btm) = (p.x < b, p.x >= w - b, p.y < b, p.y >= h - b);
    Some(match (l, r, t, btm) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (.., true) => ResizeDirection::South,
        _ => return None,
    })
}

fn edge_cursor(d: ResizeDirection) -> CursorIcon {
    match d {
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
    }
}

/// The app icon (`docs/design/identity/unbound`, 256 px).
fn window_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/unbound-256.png");
    let mut dec = png::Decoder::new(std::io::Cursor::new(&bytes[..]));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}
