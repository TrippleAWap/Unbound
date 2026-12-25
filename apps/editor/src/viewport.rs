//! The 3D viewport: an orbit camera around the avatar, drawn by the preview renderer into a
//! texture that egui shows. It re-renders only when something changed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Sense, TextureId, TextureOptions, pos2, vec2};
use renderer::backend::BackendKind;
use renderer::gpu::Gpu;
use renderer::scene::{FrameRead, Scene};
use renderer::uniforms::{Camera, Lighting, Shadows, euler_deg};

use crate::painter::Painter;

/// Orbit camera, in Unity's conventions (left-handed, Y up, camera looks along +Z).
#[derive(Clone, Copy, Debug)]
pub struct Orbit {
    /// Degrees around Y.
    pub yaw: f32,
    /// Degrees; positive looks down.
    pub pitch: f32,
    pub distance: f32,
    pub target: [f32; 3],
    pub fov: f32,
}

impl Orbit {
    /// Frames bounds from the front (the avatar faces +Z, so the camera looks along −Z).
    pub fn framing(lo: [f32; 3], hi: [f32; 3]) -> Self {
        let fov = 30.0f32;
        let center: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
        let height = (hi[1] - lo[1]).max(0.1);
        Orbit {
            yaw: 180.0,
            pitch: 0.0,
            distance: height * 0.62 / (fov.to_radians() / 2.0).tan(),
            target: center,
            fov,
        }
    }

    /// Forward, right and up.
    pub fn basis(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let forward = [sy * cp, -sp, cy * cp];
        let right = [cy, 0.0, -sy];
        let up = [sy * sp, cp, cy * sp];
        (forward, right, up)
    }

    pub fn camera(&self) -> Camera {
        let (f, _, _) = self.basis();
        Camera {
            position: std::array::from_fn(|k| self.target[k] - f[k] * self.distance),
            rotation: euler_deg([self.pitch, self.yaw, 0.0]),
            fov_y: self.fov,
            near: (self.distance * 0.01).clamp(0.001, 0.05),
            far: 100.0,
            depth_texture: false,
        }
    }

    fn scale(&self, rect: Rect) -> f32 {
        rect.height() / (2.0 * (self.fov.to_radians() / 2.0).tan())
    }

    /// Where a world position shows in a viewport filling `rect`; `None` behind the camera.
    pub fn project(&self, rect: Rect, p: [f32; 3]) -> Option<Pos2> {
        let (f, r, u) = self.basis();
        let eye = self.camera().position;
        let d: [f32; 3] = std::array::from_fn(|k| p[k] - eye[k]);
        let dot = |a: [f32; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let z = dot(f);
        (z > 1e-3).then(|| rect.center() + vec2(dot(r), -dot(u)) * (self.scale(rect) / z))
    }

    /// The world ray (origin, unit direction) through a point of the viewport.
    pub fn ray(&self, rect: Rect, at: Pos2) -> ([f32; 3], [f32; 3]) {
        let (f, r, u) = self.basis();
        let q = (at - rect.center()) / self.scale(rect);
        let d: [f32; 3] = std::array::from_fn(|k| f[k] + r[k] * q.x - u[k] * q.y);
        let len = d.iter().map(|x| x * x).sum::<f32>().sqrt();
        (self.camera().position, d.map(|x| x / len))
    }

    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw += dx * 0.3;
        self.pitch = (self.pitch + dy * 0.3).clamp(-89.0, 89.0);
    }

    /// Moves the target so the point under the cursor follows it (`view_h` in points).
    pub fn pan(&mut self, dx: f32, dy: f32, view_h: f32) {
        let (_, r, u) = self.basis();
        let k = 2.0 * (self.fov.to_radians() / 2.0).tan() * self.distance / view_h.max(1.0);
        for i in 0..3 {
            self.target[i] += (-r[i] * dx + u[i] * dy) * k;
        }
    }

    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * (-scroll * 0.0015).exp()).clamp(0.05, 50.0);
    }
}

/// How much work a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quality {
    /// One cheap textured pass per material slot instead of the avatar's shaders and shadows.
    Draft,
    Full,
    /// [`Quality::Full`] at [`FINE_SCALE`] times the size. Shown smaller, it smooths what
    /// multisampling leaves jagged: thin lines, and edges cut out by shaders such as hair.
    Fine,
}

impl Quality {
    /// For a view of `size` whose camera last moved, and which last changed at all, this long
    /// ago.
    fn choose(
        simplify_moving: bool,
        since_input: Duration,
        since_change: Duration,
        size: (u32, u32),
    ) -> Quality {
        let (w, h) = Quality::Fine.render_size(size);
        if simplify_moving && since_input < SETTLE {
            Quality::Draft
        } else if since_change >= SETTLE && u64::from(w) * u64::from(h) <= LARGEST_FINE {
            Quality::Fine
        } else {
            Quality::Full
        }
    }

    fn render_size(self, (w, h): (u32, u32)) -> (u32, u32) {
        match self {
            Quality::Draft | Quality::Full => (w, h),
            Quality::Fine => (w * FINE_SCALE, h * FINE_SCALE),
        }
    }
}

/// Twice, so that egui's linear sampling averages exactly the four texels under each pixel.
const FINE_SCALE: u32 = 2;

/// Pixels of the largest [`Quality::Fine`] frame, which takes about 70 bytes of graphics memory for
/// each. Enough for the view between the panels of a 1920x1080 window.
const LARGEST_FINE: u64 = 5_000_000;

pub struct Viewport {
    pub orbit: Option<Orbit>,
    pub lighting: Lighting,
    /// While the camera moves, show a cheap draft frame instead of the full render.
    pub simplify_moving: bool,
    /// Something drawn over the viewport (a gizmo) takes the pointer: the camera stays.
    pub hold: bool,
    texture: Option<(TextureId, (u32, u32))>,
    dirty: bool,
    /// What the shown image was rendered with: camera, size of the view, and quality.
    shown: Option<(Orbit, (u32, u32), Quality)>,
    /// A render is still running on the GPU. At most one is queued at a time, so a moving
    /// camera never builds up a backlog of frames that the UI then waits behind.
    busy: Arc<AtomicBool>,
    /// GPU time of the last render that wasn't [`Quality::Fine`] in microseconds, for the stats
    /// readout.
    gpu_us: Arc<AtomicU32>,
    /// Last camera input.
    last_input: Option<Instant>,
    /// When the view last had to be drawn anew.
    last_change: Instant,
    /// The shown image is upside down (a render texture straight from the wgpu backend).
    flipped: bool,
    /// Frames read back from another backend's device, uploaded here for egui.
    uploaded: Option<((u32, u32), wgpu::Texture)>,
    /// A frame being read back from another backend's device: its size and start time.
    reading: Option<((u32, u32), Instant)>,
}

/// How long the view must be still before a frame of higher quality.
const SETTLE: Duration = Duration::from_millis(150);

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            orbit: None,
            // Unity's new-scene light, with its soft shadows on.
            lighting: Lighting {
                shadows: Some(Shadows::default()),
                ..Lighting::default()
            },
            simplify_moving: false,
            hold: false,
            texture: None,
            dirty: true,
            shown: None,
            busy: Arc::default(),
            gpu_us: Arc::default(),
            last_input: None,
            last_change: Instant::now(),
            flipped: true,
            uploaded: None,
            reading: None,
        }
    }
}

impl Viewport {
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// GPU time of the last render.
    pub fn last_render_ms(&self) -> f32 {
        self.gpu_us.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// Frames the scene again.
    pub fn frame_all(&mut self, scene: &Scene) {
        let (lo, hi) = scene.bounds();
        if lo[0] > hi[0] {
            // Nothing visible.
            self.orbit = Some(Orbit::framing([-0.5, 0.0, -0.5], [0.5, 1.6, 0.5]));
        } else {
            self.orbit = Some(Orbit::framing(lo, hi));
        }
        self.dirty = true;
    }

    /// Brings the camera to these bounds, looking the way it does.
    pub fn frame(&mut self, lo: [f32; 3], hi: [f32; 3]) {
        let Some(o) = &mut self.orbit else { return };
        let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.05, f32::max);
        o.target = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
        o.distance = size * 0.75 / (o.fov.to_radians() / 2.0).tan();
        self.dirty = true;
    }

    /// Lays out the viewport in `rect`, handles camera input and draws the avatar.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        painter: &mut Painter,
        gpu: &Gpu,
        scene: &mut Scene,
        background: egui::Color32,
    ) -> egui::Response {
        if self.orbit.is_none() {
            self.frame_all(scene);
        }
        let response = ui.interact(rect, egui::Id::unique("viewport"), Sense::click_and_drag());
        let orbit = self.orbit.as_mut().expect("framed above");
        let before = *orbit;
        let d = response.drag_delta();
        let (shift, scroll) = ui.input(|i| (i.modifiers.shift, i.smooth_scroll_delta.y));
        if self.hold {
            // The gizmo's.
        } else if response.dragged_by(egui::PointerButton::Middle)
            || (response.dragged_by(egui::PointerButton::Primary) && shift)
        {
            orbit.pan(d.x, d.y, rect.height());
        } else if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Secondary)
        {
            orbit.rotate(d.x, d.y);
        }
        if response.hovered() && scroll != 0.0 {
            orbit.zoom(scroll);
        }
        let orbit = *orbit;
        let now = Instant::now();
        if (response.dragged() && !self.hold) || !same(&before, &orbit) {
            self.last_input = Some(now);
        }

        let ppp = ui.ctx().pixels_per_point();
        let size = (
            (rect.width() * ppp).round().max(1.0) as u32,
            (rect.height() * ppp).round().max(1.0) as u32,
        );
        let shows = |(o, s, _): (Orbit, (u32, u32), Quality)| same(&o, &orbit) && s == size;
        if self.dirty || !self.shown.is_some_and(shows) {
            self.last_change = now;
        }
        let quality = Quality::choose(
            self.simplify_moving,
            self.last_input
                .map_or(Duration::MAX, |t| now.duration_since(t)),
            now.duration_since(self.last_change),
            size,
        );
        let stale = self.last_change == now || self.shown.is_none_or(|(.., q)| q != quality);
        // Fire completion callbacks of earlier renders.
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        if stale && !self.busy.load(Ordering::Acquire) {
            self.dirty = false;
            self.shown = Some((orbit, size, quality));
            let size = quality.render_size(size);
            let lin = |v: u8| f64::from(renderer::uniforms::srgb_to_linear(f32::from(v) / 255.0));
            let c = background;
            scene.background = [lin(c.r()), lin(c.g()), lin(c.b()), 1.0];
            let camera = orbit.camera();
            if scene.backend() == BackendKind::Dx12 {
                let texture = if quality == Quality::Draft {
                    scene.render_draft_texture(&camera, &self.lighting, size)
                } else {
                    scene.render_texture(&camera, &self.lighting, 0.0, size)
                }
                .expect("a wgpu scene");
                let view = texture.create_view(&Default::default());
                self.show_view(painter, gpu, &view, size);
                self.flipped = true;
                // The egui texture no longer shows the upload texture.
                self.uploaded = None;
                self.busy.store(true, Ordering::Release);
                let (busy, gpu_us, ctx) =
                    (self.busy.clone(), self.gpu_us.clone(), ui.ctx().clone());
                gpu.queue.on_submitted_work_done(move || {
                    if quality != Quality::Fine {
                        gpu_us.store(now.elapsed().as_micros() as u32, Ordering::Relaxed);
                    }
                    busy.store(false, Ordering::Release);
                    ctx.request_repaint();
                });
            } else {
                // Another device (D3D11): the frame comes back as pixels, read on a later UI
                // frame once the GPU has made it (below), so the UI never waits on the GPU.
                scene.begin_render(
                    &camera,
                    &self.lighting,
                    0.0,
                    size,
                    quality == Quality::Draft,
                );
                self.busy.store(true, Ordering::Release);
                self.reading = Some((size, now));
            }
        } else if stale {
            // Waiting for the GPU: look again shortly (the callback only fires on a poll).
            ui.ctx().request_repaint_after(Duration::from_millis(4));
        }
        if let Some((size, started)) = self.reading {
            match scene.poll_render() {
                FrameRead::Ready(px) => {
                    self.upload(painter, gpu, &px, size);
                    self.flipped = false;
                    if !self.shown.is_some_and(|(.., q)| q == Quality::Fine) {
                        self.gpu_us
                            .store(started.elapsed().as_micros() as u32, Ordering::Relaxed);
                    }
                    self.reading = None;
                    self.busy.store(false, Ordering::Release);
                    // A newer frame may be due already.
                    ui.ctx().request_repaint();
                }
                FrameRead::Pending => ui.ctx().request_repaint_after(Duration::from_millis(2)),
                FrameRead::Idle => {
                    self.reading = None;
                    self.busy.store(false, Ordering::Release);
                }
            }
        }
        if quality == Quality::Draft || now.duration_since(self.last_change) < SETTLE {
            // Comes back for the better frame once the view settles.
            ui.ctx().request_repaint_after(SETTLE);
        }
        if let Some((id, _)) = self.texture {
            // A render texture is upside down (Unity on D3D): flip V.
            let uv = if self.flipped {
                Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0))
            } else {
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
            };
            ui.painter().image(id, rect, uv, egui::Color32::WHITE);
        }
        response
    }

    /// Renders what the camera sees into a picture of its own; `None` while a frame is on its
    /// way.
    pub fn picture(&mut self, scene: &mut Scene, size: (u32, u32)) -> Option<Vec<u8>> {
        if self.busy.load(Ordering::Acquire) {
            return None;
        }
        if self.orbit.is_none() {
            self.frame_all(scene);
        }
        let camera = self.orbit.as_ref().expect("framed above").camera();
        let px = scene.render(&camera, &self.lighting, 0.0, size);
        self.dirty = true;
        Some(px)
    }

    /// Points the viewport's egui texture at `view`.
    fn show_view(
        &mut self,
        painter: &mut Painter,
        gpu: &Gpu,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        let opts = TextureOptions::LINEAR;
        match &mut self.texture {
            Some((id, s)) => {
                painter.update_view(&gpu.device, *id, view, opts);
                *s = size;
            }
            None => {
                let id = painter.register_view(&gpu.device, view, opts);
                self.texture = Some((id, size));
            }
        }
    }

    /// Uploads a read-back frame (sRGB RGBA8, top row first) and shows it.
    fn upload(&mut self, painter: &mut Painter, gpu: &Gpu, px: &[u8], (w, h): (u32, u32)) {
        let made = self.uploaded.as_ref().is_some_and(|(s, _)| *s == (w, h));
        if !made {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewport"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.uploaded = Some(((w, h), tex));
        }
        let tex = &self.uploaded.as_ref().expect("made above").1;
        gpu.queue.write_texture(
            tex.as_image_copy(),
            px,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: None,
            },
            tex.size(),
        );
        if !made {
            let view = tex.create_view(&Default::default());
            self.show_view(painter, gpu, &view, (w, h));
        }
    }
}

fn same(a: &Orbit, b: &Orbit) -> bool {
    a.yaw == b.yaw
        && a.pitch == b.pitch
        && a.distance == b.distance
        && a.target == b.target
        && a.fov == b.fov
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_get_better_once_the_view_is_still() {
        let choose = |simplify, input_ms, change_ms, size| {
            let [input, change] = [input_ms, change_ms].map(Duration::from_millis);
            Quality::choose(simplify, input, change, size)
        };
        let view = (1280, 720);
        assert_eq!(choose(true, 0, 0, view), Quality::Draft);
        assert_eq!(choose(false, 0, 0, view), Quality::Full);
        assert_eq!(choose(true, 9999, 0, view), Quality::Full, "an edit");
        assert_eq!(choose(true, 9999, 9999, view), Quality::Fine);
        assert_eq!(choose(true, 9999, 9999, (3840, 2160)), Quality::Full);
        assert_eq!(Quality::Fine.render_size(view), (2560, 1440));
    }

    #[test]
    fn rays_go_through_what_is_projected() {
        let rect = Rect::from_min_size(pos2(50.0, 20.0), vec2(800.0, 600.0));
        let mut o = Orbit::framing([-0.5, 0.0, -0.2], [0.5, 1.6, 0.2]);
        o.yaw = 217.0;
        o.pitch = 21.0;
        let p = [0.3, 1.1, -0.1];
        let at = o.project(rect, p).unwrap();
        assert!(rect.contains(at));
        let (from, d) = o.ray(rect, at);
        let t: f32 = (0..3).map(|k| (p[k] - from[k]) * d[k]).sum();
        for k in 0..3 {
            assert!((from[k] + d[k] * t - p[k]).abs() < 1e-3);
        }
    }
}
