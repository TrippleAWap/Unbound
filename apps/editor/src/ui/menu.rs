//! The action (Expressions) menu: a VRChat-style radial preview that
//! navigates sub-menus and tries controls on the parameters, and an inspector that edits the
//! selected control (mockup F8).

use std::collections::HashMap;

use avatar::Session;
use egui::{
    Align2, Color32, FontId, Frame, Margin, Pos2, RichText, Sense, Shape, Stroke, TextureHandle,
    Ui, pos2, vec2,
};
use import::controller::ExpressionParameter;
use import::menu::{ControlType, MAX_CONTROLS, Menu, MenuControl, MenuTree};
use import::project::Project;

use super::inspector::{Picker, asset_name};
use super::toggles::picked_asset;
use super::widgets::{button, elide};
use crate::theme::{Palette, semibold};

/// Menu UI state: the open menu, the selected control and decoded icons.
#[derive(Default)]
pub struct MenuUi {
    /// The menu shown, an index into [`MenuTree::menus`].
    pub at: usize,
    /// The selected control in that menu.
    pub sel: Option<usize>,
    /// Parameter index set by a Button control and when it resets.
    held: Option<(usize, f64)>,
    /// The open puppet control in the shown menu.
    puppet: Option<usize>,
    /// Texture GUID → icon (`None` when it can't be decoded).
    icons: HashMap<String, Option<TextureHandle>>,
    /// It is the menu a build makes, not the one being edited.
    built: bool,
}

impl MenuUi {
    pub fn add_control(&mut self, tree: &mut MenuTree) {
        let controls = &mut tree.menus[self.at].controls;
        let name = format!("Control {}", controls.len() + 1);
        controls.push(MenuControl::new(ControlType::Toggle, name));
        self.sel = Some(controls.len() - 1);
        self.puppet = None;
    }

    pub fn reset(&mut self, tree: &MenuTree) {
        *self = MenuUi {
            at: tree.root,
            built: self.built,
            ..MenuUi::default()
        };
    }

    /// Starts at the root when the other menu is shown.
    pub fn show(&mut self, tree: &MenuTree, built: bool) {
        if self.built != built {
            self.built = built;
            self.reset(tree);
        }
    }

    /// Follows a `/`-separated path of control names from the root: sub-menus are opened,
    /// and a final non-sub-menu control is selected (and opened if it is a puppet).
    pub fn open_path(&mut self, tree: &MenuTree, path: &str) {
        self.reset(tree);
        for name in path.split('/').filter(|s| !s.is_empty()) {
            let Some(i) = tree.menus[self.at]
                .controls
                .iter()
                .position(|c| c.name == name)
            else {
                return;
            };
            match tree.menus[self.at].controls[i].sub_menu {
                Some(s) => self.at = s,
                None => {
                    self.sel = Some(i);
                    let ty = tree.menus[self.at].controls[i].ty;
                    if ty.sub_parameter_count() > 0 {
                        self.puppet = Some(i);
                    }
                    return;
                }
            }
        }
    }
}

/// The parameter values the preview reads and writes.
pub struct Params<'a> {
    pub defs: &'a [ExpressionParameter],
    pub values: &'a mut [f32],
}

impl Params<'_> {
    fn index(&self, name: &str) -> Option<usize> {
        (!name.is_empty())
            .then(|| self.defs.iter().position(|d| d.name == name))
            .flatten()
    }

    fn get(&self, name: &str) -> Option<f32> {
        self.index(name).and_then(|i| self.values.get(i).copied())
    }

    fn set(&mut self, name: &str, v: f32) {
        if let Some(i) = self.index(name)
            && let Some(x) = self.values.get_mut(i)
        {
            *x = v;
        }
    }
}

/// Whether a control currently shows as active (its parameter holds its value).
fn active(c: &MenuControl, params: &Params) -> bool {
    matches!(c.ty, ControlType::Toggle | ControlType::Button)
        && params.get(&c.parameter).is_some_and(|v| v == c.value)
}

fn icon(
    ctx: &egui::Context,
    project: &Project,
    icons: &mut HashMap<String, Option<TextureHandle>>,
    guid: &str,
) -> Option<TextureHandle> {
    icons
        .entry(guid.to_string())
        .or_insert_with(|| {
            let a = project.assets.get(guid)?;
            if !import::texture::is_texture(&a.path) {
                return None;
            }
            let mut img = import::texture::decode(a.data.as_deref()?).ok()?;
            while img.width.max(img.height) > 128 && img.width > 1 && img.height > 1 {
                img = import::texture::half(&img);
            }
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.rgba,
            );
            Some(ctx.load_texture(
                format!("menu-icon-{guid}"),
                ci,
                egui::TextureOptions::LINEAR,
            ))
        })
        .clone()
}

/// Points along a circle from angle `a0` to `a1` (radians, clockwise from 12 o'clock).
fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let steps = (((a1 - a0) / 0.06).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / steps as f32;
            c + vec2(a.sin(), -a.cos()) * r
        })
        .collect()
}

/// VRChat's action menu colors, sampled from in-game screenshots: a translucent dark disc,
/// a green selection that brightens toward the rim, and a green ring cursor in the hub.
mod vrc {
    use egui::Color32;

    /// The disc (idle slices and hub), translucent over the scene behind it.
    pub const RIM: Color32 = Color32::from_rgba_premultiplied(12, 10, 15, 205);
    pub const CORE: Color32 = RIM;
    /// The selected slice: darker near the hub, brighter at the rim.
    pub const CORE_SEL: Color32 = Color32::from_rgb(34, 106, 83);
    pub const RIM_SEL: Color32 = Color32::from_rgb(18, 160, 114);
    /// Slice dividers and the hub ring: slightly darker than the disc.
    pub const BORDER: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 110);
    /// The disc's faint outer edge.
    pub const EDGE: Color32 = Color32::from_rgba_premultiplied(22, 22, 24, 22);
    pub const HUB: Color32 = Color32::from_rgba_premultiplied(18, 15, 21, 215);
    /// The hub cursor's rings.
    pub const CURSOR: Color32 = Color32::from_rgb(29, 128, 94);
    /// Type badges behind the small glyphs.
    pub const BADGE: Color32 = Color32::from_rgba_premultiplied(48, 48, 52, 230);
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    // Color32 stores premultiplied alpha, which interpolates linearly.
    Color32::from_rgba_premultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

/// An annulus sector filled with VRChat's centre-to-rim gradient (`core` at the centre,
/// `rim` at radius `r_out`).
#[allow(clippy::too_many_arguments)]
fn gradient_sector(
    painter: &egui::Painter,
    c: Pos2,
    r_in: f32,
    r_out: f32,
    a0: f32,
    a1: f32,
    core: Color32,
    rim: Color32,
) {
    let inner = arc(c, r_in, a0, a1);
    let outer = arc(c, r_out, a0, a1);
    let (ci, co) = (lerp(core, rim, r_in / r_out), rim);
    let mut m = egui::Mesh::default();
    for (a, b) in inner.iter().zip(&outer) {
        m.colored_vertex(*a, ci);
        m.colored_vertex(*b, co);
    }
    for k in 0..inner.len() as u32 - 1 {
        let i = k * 2;
        m.add_triangle(i, i + 1, i + 2);
        m.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(Shape::mesh(m));
}

fn dir(a: f32) -> egui::Vec2 {
    vec2(a.sin(), -a.cos())
}

/// A small type glyph drawn in white, centred on `c`, `s` across.
fn glyph(painter: &egui::Painter, c: Pos2, s: f32, ty: ControlType) {
    let st = Stroke::new((s * 0.12).max(1.2), Color32::WHITE);
    let h = s / 2.0;
    match ty {
        ControlType::Toggle => {
            let pts = vec![
                c + vec2(-h * 0.6, -h * 0.75),
                c + vec2(h * 0.8, 0.0),
                c + vec2(-h * 0.6, h * 0.75),
            ];
            painter.add(Shape::closed_line(pts, st));
        }
        ControlType::SubMenu => {
            for k in -1..=1 {
                let y = c.y + k as f32 * h * 0.6;
                painter.circle_filled(pos2(c.x - h * 0.6, y), st.width * 0.7, Color32::WHITE);
                painter.line_segment([pos2(c.x - h * 0.25, y), pos2(c.x + h * 0.8, y)], st);
            }
        }
        ControlType::TwoAxisPuppet => {
            painter.line_segment([c - vec2(h * 0.8, 0.0), c + vec2(h * 0.8, 0.0)], st);
            painter.line_segment([c - vec2(0.0, h * 0.8), c + vec2(0.0, h * 0.8)], st);
            painter.circle_stroke(c, h * 0.35, st);
        }
        ControlType::FourAxisPuppet => {
            for a in [0.0f32, 90.0, 180.0, 270.0] {
                let d = dir(a.to_radians());
                let tip = c + d * h * 0.85;
                let side = vec2(-d.y, d.x) * h * 0.3;
                painter.add(Shape::convex_polygon(
                    vec![tip, tip - d * h * 0.4 + side, tip - d * h * 0.4 - side],
                    Color32::WHITE,
                    Stroke::NONE,
                ));
            }
        }
        ControlType::RadialPuppet => {
            painter.add(Shape::line(
                arc(c, h * 0.7, 0.6, std::f32::consts::TAU - 0.2),
                st,
            ));
            painter.circle_filled(c, st.width, Color32::WHITE);
        }
        ControlType::Button => {}
    }
}

/// The Back slice icon: a house in the root menu, a return arrow elsewhere.
fn back_icon(painter: &egui::Painter, c: Pos2, s: f32, root: bool) {
    let st = Stroke::new((s * 0.08).max(1.5), Color32::WHITE);
    let h = s / 2.0;
    if root {
        let pts = vec![
            c + vec2(-h * 0.7, -h * 0.05),
            c + vec2(0.0, -h * 0.75),
            c + vec2(h * 0.7, -h * 0.05),
            c + vec2(h * 0.5, -h * 0.05),
            c + vec2(h * 0.5, h * 0.7),
            c + vec2(-h * 0.5, h * 0.7),
            c + vec2(-h * 0.5, -h * 0.05),
        ];
        painter.add(Shape::closed_line(pts, st));
    } else {
        let a = arc(c + vec2(0.0, h * 0.1), h * 0.55, -1.2, 1.9);
        let tip = a[0];
        painter.add(Shape::line(a, st));
        painter.add(Shape::convex_polygon(
            vec![
                tip + vec2(-h * 0.35, -h * 0.05),
                tip + vec2(h * 0.15, -h * 0.3),
                tip + vec2(h * 0.1, h * 0.25),
            ],
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
}

/// The placeholder icon for controls without one.
fn default_icon(painter: &egui::Painter, c: Pos2, s: f32) {
    let st = Stroke::new((s * 0.07).max(1.2), Color32::from_white_alpha(220));
    painter.circle_stroke(c, s * 0.38, st);
    painter.circle_filled(c, s * 0.12, Color32::from_white_alpha(220));
}

/// VRChat's "running" mark on an active toggle or button: two arrows circling the icon.
fn running(painter: &egui::Painter, c: Pos2, r: f32, t: f32) {
    let st = Stroke::new((r * 0.12).max(2.0), Color32::from_white_alpha(215));
    for k in 0..2 {
        let a0 = t + k as f32 * std::f32::consts::PI;
        let a1 = a0 + 2.2;
        painter.add(Shape::line(arc(c, r, a0, a1), st));
        let tip = c + dir(a1) * r;
        let fwd = vec2(a1.cos(), a1.sin());
        let out = dir(a1);
        painter.add(Shape::convex_polygon(
            vec![
                tip + fwd * r * 0.32,
                tip - out * r * 0.24,
                tip + out * r * 0.24,
            ],
            Color32::from_white_alpha(215),
            Stroke::NONE,
        ));
    }
}

/// What the preview's buttons ask for.
#[derive(PartialEq)]
pub enum Asked {
    AddControl,
    /// Shows the menu as built, or as it is edited.
    AsBuilt(bool),
}

/// The radial preview with its breadcrumb, filling the central panel: VRChat's action menu,
/// Back as the top slice and the controls clockwise after it.
pub fn preview(
    ui: &mut Ui,
    p: &Palette,
    project: &Project,
    tree: &MenuTree,
    st: &mut MenuUi,
    params: &mut Params,
    has_built: bool,
) -> Option<Asked> {
    let mut asked = None;
    let tau = std::f32::consts::TAU;
    if st.at >= tree.menus.len() {
        st.at = tree.root;
        st.sel = None;
        st.puppet = None;
    }
    let now = ui.input(|i| i.time);
    // A Button sets its parameter for about a second (VRChat docs), then resets it.
    if let Some((i, until)) = st.held {
        if now >= until {
            if let Some(v) = params.values.get_mut(i) {
                *v = 0.0;
            }
            st.held = None;
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
    }
    let full = ui.max_rect();
    let path = tree.path_to(st.at).unwrap_or_else(|| vec![st.at]);
    let is_root = path.len() <= 1;

    // Header row: hint on the left, add button and count on the right.
    let n = tree.menus[st.at].controls.len();
    ui.scope_builder(egui::UiBuilder::new().max_rect(full.shrink(12.0)), |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Click a control to try it on the avatar")
                    .size(12.0)
                    .color(p.mute),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !st.built {
                    ui.add_enabled_ui(n < MAX_CONTROLS, |ui| {
                        if button(ui, p, "+ Add control").clicked() {
                            asked = Some(Asked::AddControl);
                        }
                    });
                }
                if has_built {
                    let (label, help) = if st.built {
                        ("Edit", "The avatar's own menu, without what its tools add")
                    } else {
                        ("As built", "With what Modular Avatar and VRCFury add")
                    };
                    if button(ui, p, label).on_hover_text(help).clicked() {
                        asked = Some(Asked::AsBuilt(!st.built));
                    }
                }
                ui.label(
                    RichText::new(format!("{n} / {MAX_CONTROLS}"))
                        .family(egui::FontFamily::Monospace)
                        .size(12.0)
                        .color(if n > MAX_CONTROLS { p.bad } else { p.mute }),
                );
            });
        });
    });

    let size = (full.width().min(full.height() - 120.0) * 0.82).clamp(240.0, 480.0);
    let c = full.center() - vec2(0.0, 12.0);
    let r_out = size / 2.0;
    let r_hub = size / 6.0;
    let rect = egui::Rect::from_center_size(c, vec2(size, size));
    let resp = ui.interact(
        rect,
        egui::Id::unique("menu-radial"),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(full);
    let ptr = resp.hover_pos().or(resp.interact_pointer_pos());
    let in_hub = ptr.is_some_and(|q| (q - c).length() < r_hub);

    if let Some(pi) = st.puppet.filter(|&i| i < n) {
        puppet(
            &painter,
            c,
            r_out,
            r_hub,
            &resp,
            &tree.menus[st.at].controls[pi].clone(),
            params,
            in_hub,
        );
        if resp.clicked() && in_hub {
            let ctl = &tree.menus[st.at].controls[pi];
            params.set(&ctl.parameter.clone(), 0.0);
            st.puppet = None;
        }
    } else {
        st.puppet = None;
        let menu = &tree.menus[st.at];
        let slices = n + 1;
        let step = tau / slices as f32;
        let hit = ptr.and_then(|q| {
            let d = q - c;
            let r = d.length();
            (r >= r_hub && r <= r_out).then(|| {
                let a = d.x.atan2(-d.y).rem_euclid(tau);
                ((a / step).round() as usize) % slices
            })
        });
        for k in 0..slices {
            let (a0, a1) = (k as f32 * step - step / 2.0, k as f32 * step + step / 2.0);
            let selected = k > 0 && st.sel == Some(k - 1);
            let hovered = hit == Some(k);
            let (core, rim) = if selected {
                (vrc::CORE_SEL, vrc::RIM_SEL)
            } else if hovered {
                (
                    Color32::from_rgba_premultiplied(17, 53, 41, 220),
                    Color32::from_rgba_premultiplied(9, 80, 57, 220),
                )
            } else {
                (vrc::CORE, vrc::RIM)
            };
            // Split wide slices so each mesh piece stays small.
            let parts = ((a1 - a0) / 0.8).ceil().max(1.0) as usize;
            for j in 0..parts {
                let b0 = a0 + (a1 - a0) * j as f32 / parts as f32;
                let b1 = a0 + (a1 - a0) * (j + 1) as f32 / parts as f32;
                gradient_sector(&painter, c, r_hub, r_out, b0, b1, core, rim);
            }
        }
        for k in 0..slices {
            let a = k as f32 * step - step / 2.0;
            painter.line_segment(
                [c + dir(a) * r_hub, c + dir(a) * r_out],
                Stroke::new(1.5, vrc::BORDER),
            );
        }
        painter.circle_stroke(c, r_out, Stroke::new(1.5, vrc::EDGE));

        let isz = size * 0.14;
        let font = FontId::new((size * 0.036).clamp(11.0, 15.0), semibold());
        let label = |k: usize, name: &str| {
            let at = c + dir(k as f32 * step) * (r_out * 2.0 / 3.0 + r_hub * 0.1);
            let galley = painter.layout(
                name.to_string(),
                font.clone(),
                Color32::WHITE,
                (r_out * step * 0.8).clamp(70.0, 150.0),
            );
            let shadow = painter.layout(
                name.to_string(),
                font.clone(),
                Color32::from_black_alpha(170),
                (r_out * step * 0.8).clamp(70.0, 150.0),
            );
            let icon_c = at - vec2(0.0, galley.size().y / 2.0 + 2.0);
            let text_top = pos2(at.x - galley.size().x / 2.0, icon_c.y + isz / 2.0 + 2.0);
            painter.galley(text_top + vec2(1.0, 1.5), shadow, Color32::BLACK);
            (icon_c, text_top, galley)
        };
        let (ic, tt, g) = label(0, "Back");
        back_icon(&painter, ic, isz * 0.8, is_root);
        painter.galley(tt, g, Color32::WHITE);
        let mut animate = false;
        for (i, ctl) in menu.controls.iter().enumerate() {
            let (ic, tt, g) = label(i + 1, &ctl.name);
            let tex = ctl
                .icon
                .as_deref()
                .and_then(|g| icon(ui.ctx(), project, &mut st.icons, g));
            match &tex {
                Some(t) => {
                    painter.image(
                        t.id(),
                        egui::Rect::from_center_size(ic, vec2(isz, isz)),
                        egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                None => default_icon(&painter, ic, isz),
            }
            if active(ctl, params) {
                running(&painter, ic, isz * 0.62, now as f32 * 2.4);
                animate = true;
            }
            if ctl.ty == ControlType::RadialPuppet
                && let Some(v) = ctl.sub_parameters.first().and_then(|s| params.get(s))
            {
                // VRChat writes the value on a dark box over the icon.
                let text = format!("{:.0}%", v.clamp(0.0, 1.0) * 100.0);
                let g = painter.layout_no_wrap(
                    text,
                    FontId::new(isz * 0.3, semibold()),
                    Color32::WHITE,
                );
                let r = egui::Rect::from_center_size(ic, g.size() + vec2(8.0, 2.0));
                painter.rect_filled(r, 3.0, Color32::from_black_alpha(150));
                painter.galley(r.min + vec2(4.0, 1.0), g, Color32::WHITE);
            }
            if ctl.ty != ControlType::Button {
                let bc = ic + vec2(isz * 0.45, isz * 0.38);
                painter.circle_filled(bc, isz * 0.22, vrc::BADGE);
                glyph(&painter, bc, isz * 0.26, ctl.ty);
            }
            painter.galley(tt, g, Color32::WHITE);
        }
        if animate {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        hub(&painter, c, r_hub, in_hub && hit.is_none());
        if n == 0 {
            painter.text(
                c + vec2(0.0, r_out * 0.66),
                Align2::CENTER_CENTER,
                "Empty menu: add a control",
                FontId::proportional(12.0),
                Color32::from_white_alpha(160),
            );
        }

        // A click on a slice tries its control.
        if resp.clicked()
            && let Some(k) = hit
        {
            if k == 0 {
                if path.len() > 1 {
                    let ctl_param = parent_param(tree, &path);
                    if let Some((name, _)) = ctl_param {
                        params.set(&name, 0.0);
                    }
                    st.at = path[path.len() - 2];
                    st.sel = None;
                }
            } else {
                let i = k - 1;
                let ctl = tree.menus[st.at].controls[i].clone();
                st.sel = Some(i);
                match ctl.ty {
                    ControlType::SubMenu => {
                        if let Some(s) = ctl.sub_menu {
                            params.set(&ctl.parameter, ctl.value);
                            st.at = s;
                            st.sel = None;
                        }
                    }
                    ControlType::Toggle => {
                        let on = params.get(&ctl.parameter) == Some(ctl.value);
                        params.set(&ctl.parameter, if on { 0.0 } else { ctl.value });
                    }
                    ControlType::Button => {
                        params.set(&ctl.parameter, ctl.value);
                        st.held = params.index(&ctl.parameter).map(|i| (i, now + 1.0));
                    }
                    _ => {
                        params.set(&ctl.parameter, ctl.value);
                        st.puppet = Some(i);
                    }
                }
            }
        }
    }
    if resp.hovered() && ptr.is_some_and(|q| (q - c).length() <= r_out) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Breadcrumb under the menu.
    let crumb_y = c.y + r_out + 24.0;
    let mut parts: Vec<(String, usize)> = path
        .iter()
        .map(|&m| (tree.menus[m].name.clone(), m))
        .collect();
    if let Some(pi) = st.puppet {
        parts.push((tree.menus[st.at].controls[pi].name.clone(), st.at));
    }
    let font = FontId::proportional(12.0);
    let widths: Vec<f32> = parts
        .iter()
        .map(|(s, _)| super::widgets::text_width(ui, s, &font))
        .collect();
    let sep = 18.0;
    let total: f32 = widths.iter().sum::<f32>() + sep * parts.len().saturating_sub(1) as f32;
    let mut x = c.x - total / 2.0;
    for (k, ((name, m), w)) in parts.iter().zip(&widths).enumerate() {
        let last = k + 1 == parts.len();
        let r = egui::Rect::from_min_size(pos2(x, crumb_y - 9.0), vec2(*w, 18.0));
        let cr = ui.interact(r, egui::Id::unique(("menu-crumb", k)), Sense::click());
        if cr.clicked() && !last {
            st.at = *m;
            st.sel = None;
            st.puppet = None;
        }
        painter.text(
            pos2(x, crumb_y),
            Align2::LEFT_CENTER,
            name,
            font.clone(),
            if last || cr.hovered() { p.fg } else { p.mute },
        );
        x += w;
        if !last {
            painter.text(
                pos2(x + sep / 2.0, crumb_y),
                Align2::CENTER_CENTER,
                "›",
                font.clone(),
                p.mute,
            );
            x += sep;
        }
    }
    asked
}

/// The parameter of the sub-menu control that opened the last menu in `path`.
fn parent_param(tree: &MenuTree, path: &[usize]) -> Option<(String, f32)> {
    let (&cur, rest) = path.split_last()?;
    let &parent = rest.last()?;
    tree.menus[parent]
        .controls
        .iter()
        .find(|c| c.sub_menu == Some(cur))
        .map(|c| (c.parameter.clone(), c.value))
}

/// The centre hub with VRChat's cursor: green concentric rings.
fn hub(painter: &egui::Painter, c: Pos2, r: f32, hovered: bool) {
    painter.circle(c, r, vrc::HUB, Stroke::new(2.0, vrc::BORDER));
    let ring = if hovered { vrc::RIM_SEL } else { vrc::CURSOR };
    let w = (r * 0.07).max(1.5);
    painter.circle(
        c,
        r * 0.5,
        Color32::from_rgba_premultiplied(6, 22, 17, 200),
        Stroke::new(w, ring),
    );
    painter.circle_stroke(c, r * 0.33, Stroke::new(w, ring));
    painter.circle_stroke(c, r * 0.16, Stroke::new(w, ring));
}

/// An open puppet: radial (one value around the ring) or two/four-axis (a joystick).
#[allow(clippy::too_many_arguments)]
fn puppet(
    painter: &egui::Painter,
    c: Pos2,
    r_out: f32,
    r_hub: f32,
    resp: &egui::Response,
    ctl: &MenuControl,
    params: &mut Params,
    in_hub: bool,
) {
    let tau = std::f32::consts::TAU;
    gradient_sector(
        painter,
        c,
        r_hub,
        r_out,
        0.0,
        tau / 2.0,
        vrc::CORE,
        vrc::RIM,
    );
    gradient_sector(
        painter,
        c,
        r_hub,
        r_out,
        tau / 2.0,
        tau,
        vrc::CORE,
        vrc::RIM,
    );
    painter.circle_stroke(c, r_out, Stroke::new(2.0, vrc::BORDER));
    let dragging = (resp.dragged() || resp.drag_started()) && !in_hub;
    let ptr = resp.interact_pointer_pos();
    let sub = |k: usize| ctl.sub_parameters.get(k).cloned().unwrap_or_default();
    let font = FontId::proportional((r_out * 0.07).clamp(11.0, 15.0));
    match ctl.ty {
        ControlType::RadialPuppet => {
            let name = sub(0);
            if dragging && let Some(q) = ptr {
                let d = q - c;
                params.set(
                    &name,
                    (d.x.atan2(-d.y).rem_euclid(tau) / tau).clamp(0.0, 1.0),
                );
            }
            let v = params.get(&name).unwrap_or(0.0).clamp(0.0, 1.0);
            if v > 0.0 {
                let parts = ((v * tau) / 0.8).ceil().max(1.0) as usize;
                for j in 0..parts {
                    let b0 = v * tau * j as f32 / parts as f32;
                    let b1 = v * tau * (j + 1) as f32 / parts as f32;
                    gradient_sector(
                        painter,
                        c,
                        r_hub,
                        r_out - 1.0,
                        b0,
                        b1,
                        vrc::CORE_SEL,
                        vrc::RIM_SEL,
                    );
                }
            }
            painter.line_segment(
                [c + dir(v * tau) * r_hub, c + dir(v * tau) * r_out],
                Stroke::new(3.0, Color32::WHITE),
            );
            hub(painter, c, r_hub, in_hub);
            painter.text(
                c,
                Align2::CENTER_CENTER,
                format!("{:.0}%", v * 100.0),
                FontId::new(r_hub * 0.32, semibold()),
                Color32::WHITE,
            );
        }
        _ => {
            let four = ctl.ty == ControlType::FourAxisPuppet;
            for a in [0.0f32, 90.0, 180.0, 270.0] {
                let d = dir(a.to_radians());
                painter.line_segment(
                    [c + d * r_hub, c + d * r_out],
                    Stroke::new(1.5, vrc::BORDER),
                );
            }
            let reach = r_out * 0.8;
            // (horizontal, vertical) in -1..1.
            let (mut h, mut v) = if four {
                let g = |k| params.get(&sub(k)).unwrap_or(0.0);
                (g(1) - g(3), g(0) - g(2))
            } else {
                (
                    params.get(&sub(0)).unwrap_or(0.0),
                    params.get(&sub(1)).unwrap_or(0.0),
                )
            };
            if dragging && let Some(q) = ptr {
                let mut d = (q - c) / reach;
                if d.length() > 1.0 {
                    d = d.normalized();
                }
                (h, v) = (d.x, -d.y);
                if four {
                    params.set(&sub(0), v.max(0.0));
                    params.set(&sub(1), h.max(0.0));
                    params.set(&sub(2), (-v).max(0.0));
                    params.set(&sub(3), (-h).max(0.0));
                } else {
                    params.set(&sub(0), h);
                    params.set(&sub(1), v);
                }
            }
            let names = ["Up", "Right", "Down", "Left"];
            for (k, a) in [0.0f32, 90.0, 180.0, 270.0].into_iter().enumerate() {
                let text = ctl
                    .labels
                    .get(k)
                    .map(|l| l.name.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(names[k]);
                painter.text(
                    c + dir(a.to_radians()) * (r_out * 0.88),
                    Align2::CENTER_CENTER,
                    text,
                    font.clone(),
                    Color32::WHITE,
                );
            }
            let cur = c + vec2(h, -v) * reach;
            painter.line_segment([c, cur], Stroke::new(2.0, vrc::RIM_SEL));
            painter.circle(
                cur,
                r_hub * 0.28,
                vrc::RIM_SEL,
                Stroke::new(2.0, Color32::WHITE),
            );
            painter.circle(
                c,
                r_hub * 0.45,
                vrc::HUB,
                Stroke::new(2.0, if in_hub { Color32::WHITE } else { vrc::BORDER }),
            );
            painter.text(
                c,
                Align2::CENTER_CENTER,
                "back",
                FontId::proportional(11.0),
                Color32::from_white_alpha(200),
            );
        }
    }
    if ctl.ty == ControlType::RadialPuppet {
        painter.text(
            c + vec2(0.0, r_hub * 0.45),
            Align2::CENTER_CENTER,
            "back",
            FontId::proportional(11.0),
            Color32::from_white_alpha(170),
        );
    }
}

fn section(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new(title.to_uppercase())
                    .size(11.0)
                    .family(semibold())
                    .color(p.mute),
            );
            add(ui);
        });
    let r = ui.min_rect();
    ui.painter().hline(
        r.x_range(),
        ui.cursor().top() - 0.5,
        Stroke::new(1.0, p.line),
    );
}

/// A label on the left, a widget filling the rest of the row.
fn row<R>(ui: &mut Ui, p: &Palette, key: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(84.0, 22.0), Sense::hover());
        ui.painter().text(
            r.left_center(),
            Align2::LEFT_CENTER,
            key,
            FontId::proportional(12.0),
            p.fg2,
        );
        add(ui)
    })
    .inner
}

fn parameter_combo(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    defs: &[ExpressionParameter],
    value: &mut String,
) {
    let known = value.is_empty() || defs.iter().any(|d| &d.name == value);
    let text = if value.is_empty() {
        "None".to_string()
    } else if known {
        value.clone()
    } else {
        format!("{value} (missing)")
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(elide(&text, 26))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), "None");
            for d in defs {
                let ty = match d.value_type {
                    0 => "int",
                    1 => "float",
                    _ => "bool",
                };
                ui.selectable_value(value, d.name.clone(), format!("{}  ·  {ty}", d.name));
            }
        });
}

/// The inspector for the selected control, or for the open menu when none is selected.
pub fn inspector(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    tree: &mut MenuTree,
    st: &mut MenuUi,
    params: &mut Params,
    picker: &mut Picker,
) {
    if st.at >= tree.menus.len() {
        return;
    }
    let sel = st.sel.filter(|&i| i < tree.menus[st.at].controls.len());
    let Some(i) = sel else {
        menu_inspector(ui, p, tree, st);
        return;
    };
    let menus: Vec<String> = tree.menus.iter().map(|m| m.name.clone()).collect();
    let n = tree.menus[st.at].controls.len();
    let mut action = None;
    let mut new_sub = false;
    {
        let ctl = &mut tree.menus[st.at].controls[i];
        section(ui, p, "Control", |ui| {
            row(ui, p, "Name", |ui| {
                ui.add(egui::TextEdit::singleline(&mut ctl.name).desired_width(f32::INFINITY));
            });
            row(ui, p, "Type", |ui| {
                let mut ty = ctl.ty;
                egui::ComboBox::from_id_salt("menu-type")
                    .selected_text(ty.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for t in ControlType::ALL {
                            ui.selectable_value(&mut ty, t, t.label());
                        }
                    });
                if ty != ctl.ty {
                    ctl.set_type(ty);
                }
            });
            row(ui, p, "Icon", |ui| {
                let name = ctl
                    .icon
                    .as_deref()
                    .map_or("None".into(), |g| asset_name(s, g));
                if let Some(v) = picker.show(ui, "menu-icon", s, "Texture2D", &name, true) {
                    ctl.icon = picked_asset(s, &v);
                }
            });
        });
        section(ui, p, "Parameter", |ui| {
            row(ui, p, "Sets", |ui| {
                parameter_combo(ui, "menu-param", params.defs, &mut ctl.parameter)
            });
            row(ui, p, "To", |ui| {
                ui.add(
                    egui::DragValue::new(&mut ctl.value)
                        .speed(0.05)
                        .max_decimals(3),
                );
            });
            ui.label(
                RichText::new(match ctl.ty {
                    ControlType::Toggle => "On while toggled; back to 0 when toggled off.",
                    ControlType::Button => "Held for as long as the slice is pressed.",
                    ControlType::SubMenu => "Set while the sub-menu is open (optional).",
                    _ => "Set while the puppet is open (optional).",
                })
                .size(12.0)
                .color(p.mute),
            );
        });
        if ctl.ty == ControlType::SubMenu {
            section(ui, p, "Sub-menu", |ui| {
                row(ui, p, "Opens", |ui| {
                    egui::ComboBox::from_id_salt("menu-sub")
                        .selected_text(
                            ctl.sub_menu
                                .and_then(|s| menus.get(s))
                                .map(String::as_str)
                                .unwrap_or("None"),
                        )
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut ctl.sub_menu, None, "None");
                            for (k, m) in menus.iter().enumerate() {
                                ui.selectable_value(&mut ctl.sub_menu, Some(k), m);
                            }
                        });
                });
                ui.horizontal(|ui| {
                    if ctl.sub_menu.is_none() {
                        new_sub = button(ui, p, "New sub-menu").clicked();
                    } else if button(ui, p, "Open").clicked() {
                        action = Some(Action::Open(ctl.sub_menu.unwrap_or(0)));
                    }
                });
            });
        }
        let names = ctl.ty.sub_parameter_names();
        if !names.is_empty() {
            section(ui, p, "Puppet", |ui| {
                for (k, name) in names.iter().enumerate() {
                    row(ui, p, name, |ui| {
                        parameter_combo(
                            ui,
                            ("menu-subparam", k),
                            params.defs,
                            &mut ctl.sub_parameters[k],
                        )
                    });
                }
                for (k, l) in ctl.labels.iter_mut().enumerate() {
                    let dir = ["Up label", "Right label", "Down label", "Left label"][k.min(3)];
                    row(ui, p, dir, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut l.name).desired_width(f32::INFINITY),
                        );
                    });
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Try it").size(12.0).color(p.fg2));
                let range = if ctl.ty == ControlType::TwoAxisPuppet {
                    -1.0..=1.0
                } else {
                    0.0..=1.0
                };
                for (k, sp) in ctl.sub_parameters.iter().enumerate() {
                    if let Some(idx) = params.index(sp) {
                        row(ui, p, names[k.min(names.len() - 1)], |ui| {
                            ui.add(
                                egui::Slider::new(&mut params.values[idx], range.clone())
                                    .max_decimals(2),
                            );
                        });
                    }
                }
            });
        }
    }
    section(ui, p, "Order", |ui| {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(i > 0, |ui| {
                if button(ui, p, "Move earlier").clicked() {
                    action = Some(Action::Swap(i, i - 1));
                }
            });
            ui.add_enabled_ui(i + 1 < n, |ui| {
                if button(ui, p, "Move later").clicked() {
                    action = Some(Action::Swap(i, i + 1));
                }
            });
            ui.add_enabled_ui(n < MAX_CONTROLS, |ui| {
                if button(ui, p, "Duplicate").clicked() {
                    action = Some(Action::Duplicate(i));
                }
            });
        });
        if button(ui, p, "Delete control").clicked() {
            action = Some(Action::Delete(i));
        }
    });
    if new_sub {
        let name = tree.menus[st.at].controls[i].name.clone();
        tree.menus.push(Menu {
            guid: None,
            name,
            controls: Vec::new(),
        });
        tree.menus[st.at].controls[i].sub_menu = Some(tree.menus.len() - 1);
    }
    let controls = &mut tree.menus[st.at].controls;
    match action {
        Some(Action::Swap(a, b)) => {
            controls.swap(a, b);
            st.sel = Some(b);
        }
        Some(Action::Duplicate(a)) => {
            let c = controls[a].clone();
            controls.insert(a + 1, c);
            st.sel = Some(a + 1);
        }
        Some(Action::Delete(a)) => {
            controls.remove(a);
            st.sel = None;
        }
        Some(Action::Open(m)) => {
            st.at = m;
            st.sel = None;
        }
        None => {}
    }
}

enum Action {
    Swap(usize, usize),
    Duplicate(usize),
    Delete(usize),
    Open(usize),
}

fn menu_inspector(ui: &mut Ui, p: &Palette, tree: &mut MenuTree, st: &mut MenuUi) {
    let menu = &mut tree.menus[st.at];
    section(ui, p, "Menu", |ui| {
        row(ui, p, "Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut menu.name).desired_width(f32::INFINITY));
        });
        row(ui, p, "Controls", |ui| {
            ui.label(
                RichText::new(format!("{} / {MAX_CONTROLS}", menu.controls.len()))
                    .family(egui::FontFamily::Monospace)
                    .size(12.0)
                    .color(p.fg),
            );
        });
        ui.label(
            RichText::new("Select a slice to edit it. VRChat shows at most 8 controls per menu; use sub-menus for more.")
                .size(12.0)
                .color(p.mute),
        );
    });
    if !tree.warnings.is_empty() {
        section(ui, p, "Import warnings", |ui| {
            for w in &tree.warnings {
                ui.label(RichText::new(w).size(12.0).color(p.warn));
            }
        });
    }
}
