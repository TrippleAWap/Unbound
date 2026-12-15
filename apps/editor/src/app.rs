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
                s.editor.on_exit();
                el.exit();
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

        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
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
            &output.textures_delta,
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
