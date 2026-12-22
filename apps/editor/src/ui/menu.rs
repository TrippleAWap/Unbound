//! The action (Expressions) menu: a VRChat-style radial preview that
//! navigates sub-menus and tries controls on the parameters, and an inspector that edits the
//! selected control (mockup F8).

use std::collections::HashMap;
use std::sync::Arc;

use avatar::Session;
use egui::{
    Align2, Color32, FontId, Frame, Margin, Pos2, RichText, Sense, Shape, Stroke, TextureHandle,
    Ui, Vec2, pos2, vec2,
};
use import::controller::ExpressionParameter;
use import::menu::{ControlType, MAX_CONTROLS, Menu, MenuControl, MenuTree};
use import::project::Project;

use super::inspector::{Picker, asset_name};
use super::menu_icons::{Icon, MenuIcons};
use super::toggles::picked_asset;
use super::widgets::{button, elide};
use crate::theme::{Palette, semibold, size};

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
    /// The menu's own icons.
    drawn: MenuIcons,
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

fn badge(ty: ControlType, is_active: bool) -> Icon {
    match ty {
        ControlType::Toggle if is_active => Icon::ToggleOn,
        ControlType::Toggle => Icon::ToggleOff,
        ControlType::Button if is_active => Icon::ButtonOn,
        ControlType::Button => Icon::ButtonOff,
        ControlType::SubMenu => Icon::Folder,
        ControlType::TwoAxisPuppet | ControlType::FourAxisPuppet => Icon::Axis,
        ControlType::RadialPuppet => Icon::Radial,
    }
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

/// Measures of VRChat's action menu, in the units of its canvas, where the disc is 512 across,
/// and its colors.
mod vrc {
    use egui::Color32;

    pub const RIM: f32 = 256.0;
    pub const HUB: f32 = 96.0;
    pub const CONTROL_DISTANCE: f32 = 178.0;
    pub const ICON: f32 = 115.0;
    pub const LABEL_BELOW_ICON: f32 = 57.6;
    pub const LABEL_SIZE: [f32; 2] = [120.0, 43.0];
    pub const LABEL_FONTS: [f32; 4] = [21.6, 19.8, 18.0, 16.2];
    pub const JOYSTICK: f32 = 128.0;
    /// Degrees per second of the arrows around what is on.
    pub const SPIN: f32 = 200.0;

    pub const PUPPET_HUB: f32 = 64.0;
    pub const RADIAL_RIM: f32 = 128.0;
    pub const AXIS_RIM: f32 = 160.0;
    pub const PUPPET_JOYSTICK: f32 = 100.0;
    pub const AXIS_REACH: f32 = 110.0;
    /// Width of the lines along the rims.
    pub const EDGE: f32 = 3.75;
    pub const PUPPET_EDGE: f32 = 3.0;
    pub const TITLE_SIZE: [f32; 2] = [250.0, 75.0];
    /// From a puppet's rim to the middle of its title.
    pub const TITLE_ABOVE: f32 = 41.0;

    pub const DISC: Color32 = Color32::from_rgb(0x20, 0x95, 0x9c);
    pub const CENTER: Color32 = Color32::from_rgb(0x2e, 0x33, 0x3d);
    pub const SELECTION: Color32 = Color32::from_rgb(0x00, 0x83, 0x89);
    pub const HIGHLIGHT: Color32 = Color32::from_rgb(0x2b, 0xaa, 0xc1);
    pub const POINTER: Color32 = Color32::from_rgb(0x6a, 0xe3, 0xf9);
    pub const TITLE: Color32 = Color32::from_rgb(7, 7, 7);
    pub const TITLE_EDGE: Color32 = Color32::from_rgb(15, 15, 15);
    pub const VALUE_BOX: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 200);
}

/// A color dimmed by a gray level of 0 to 255.
fn shade(color: Color32, level: f32) -> Color32 {
    let dim = |v: u8| (f32::from(v) * level / 255.0).round() as u8;
    Color32::from_rgb(dim(color.r()), dim(color.g()), dim(color.b()))
}

/// `over` on `under`, mixed in linear light as the game does.
fn blend(under: Color32, over: Color32, alpha: f32) -> Color32 {
    let (under, over) = (egui::Rgba::from(under), egui::Rgba::from(over));
    (under * (1.0 - alpha) + over * alpha).into()
}

/// The menu's disc at `t` from the hub (0) to the rim (1).
fn disc_color(t: f32) -> Color32 {
    shade(vrc::DISC, egui::lerp(145.0..=93.0, t))
}

fn puppet_color() -> Color32 {
    shade(vrc::DISC, 103.0)
}

/// How much of a selected slice's color shows: more towards the rim.
fn selection_alpha(t: f32) -> f32 {
    (t + t * t * (3.0 - 2.0 * t)) / 2.0
}

/// The direction of an angle, clockwise from 12 o'clock.
fn dir(a: f32) -> Vec2 {
    vec2(a.sin(), -a.cos())
}

/// The angle of a direction, from 0 to a full turn.
fn angle_of(d: Vec2) -> f32 {
    d.x.atan2(-d.y).rem_euclid(std::f32::consts::TAU)
}

/// Draws around a center in the units of VRChat's canvas.
struct Dial<'a> {
    painter: &'a egui::Painter,
    icons: &'a mut MenuIcons,
    c: Pos2,
    /// Points per unit.
    unit: f32,
}

impl Dial<'_> {
    fn at(&self, angle: f32, distance: f32) -> Pos2 {
        self.c + dir(angle) * distance * self.unit
    }

    /// The disc between two radii and angles, colored by the way from the inner to the outer.
    fn sector(&self, radii: [f32; 2], angles: [f32; 2], color: impl Fn(f32) -> Color32) {
        const BANDS: u32 = 8;
        const STEP: f32 = 0.05;
        let steps = ((angles[1] - angles[0]) / STEP).ceil().max(1.0) as u32;
        let mut mesh = egui::Mesh::default();
        for band in 0..=BANDS {
            let t = band as f32 / BANDS as f32;
            let (r, color) = (egui::lerp(radii[0]..=radii[1], t), color(t));
            for i in 0..=steps {
                let a = egui::lerp(angles[0]..=angles[1], i as f32 / steps as f32);
                mesh.colored_vertex(self.at(a, r), color);
            }
        }
        let row = steps + 1;
        for i in (0..BANDS).flat_map(|band| (0..steps).map(move |i| band * row + i)) {
            mesh.add_triangle(i, i + 1, i + row);
            mesh.add_triangle(i + 1, i + row + 1, i + row);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    /// A round line inside a radius.
    fn edge(&self, outer: f32, width: f32, color: Color32) {
        let r = (outer - width / 2.0) * self.unit;
        let stroke = Stroke::new(width * self.unit, color);
        self.painter.circle_stroke(self.c, r, stroke);
    }

    /// A line along a radius that fades outwards.
    fn divider(&self, a: f32, radii: [f32; 2]) {
        const HALF_WIDTH: f32 = 2.0;
        let across = vec2(a.cos(), a.sin()) * HALF_WIDTH * self.unit;
        let mut mesh = egui::Mesh::default();
        for (r, alpha) in [(radii[0], 0.21), (radii[1], 0.0)] {
            for side in [-across, across] {
                let color = vrc::HIGHLIGHT.gamma_multiply(alpha);
                mesh.colored_vertex(self.at(a, r) + side, color);
            }
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        self.painter.add(Shape::mesh(mesh));
    }

    fn icon(&mut self, at: Pos2, size: f32, icon: Icon, tint: Color32) {
        self.turned_icon(at, size, icon, tint, 0.0);
    }

    fn turned_icon(&mut self, at: Pos2, size: f32, icon: Icon, tint: Color32, angle: f32) {
        let texture = self.icons.get(self.painter.ctx(), icon);
        let rect = egui::Rect::from_center_size(at, vec2(size, size) * self.unit);
        let whole = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.add_rect_with_uv(rect, whole, tint);
        mesh.rotate(egui::emath::Rot2::from_angle(angle), at);
        self.painter.add(Shape::mesh(mesh));
    }

    /// Centered text in the first of some font sizes that fits, or the last.
    fn label(&self, at: Pos2, text: &str, size: [f32; 2], fonts: &[f32]) {
        let [width, height] = size.map(|v| v * self.unit);
        let layout = |font: &f32| {
            let font = FontId::proportional(font * self.unit);
            let text = text.to_string();
            let mut job = egui::text::LayoutJob::simple(text, font, Color32::WHITE, width);
            job.halign = egui::Align::Center;
            self.painter.layout_job(job)
        };
        let fits = |galley: &Arc<egui::Galley>| galley.size().y <= height;
        let galley = fonts.iter().map(layout).find(fits);
        let Some(galley) = galley.or_else(|| fonts.last().map(layout)) else {
            return;
        };
        let top = at - vec2(0.0, galley.size().y / 2.0);
        let shadow = Color32::from_black_alpha(150);
        let below = top + Vec2::splat(1.5 * self.unit);
        self.painter
            .galley_with_override_text_color(below, galley.clone(), shadow);
        self.painter.galley(top, galley, Color32::WHITE);
    }

    fn value_box(&self, at: Pos2, value: f32, size: [f32; 2], font: f32) {
        let r = egui::Rect::from_center_size(at, Vec2::from(size) * self.unit);
        self.painter
            .rect_filled(r, 16.0 * self.unit, vrc::VALUE_BOX);
        let percent = format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0);
        self.label(at, &percent, size, &[font]);
    }

    /// The round background around a hub, with lines of `edge` (width, gray level) on both rims.
    fn disc(&self, radii: [f32; 2], edge: (f32, f32), color: impl Fn(f32) -> Color32) {
        let [hub, rim] = radii;
        let (width, level) = edge;
        self.painter
            .circle_filled(self.c, hub * self.unit, vrc::CENTER);
        self.sector(radii, [0.0, std::f32::consts::TAU], color);
        self.edge(rim, width, shade(vrc::DISC, level));
        self.edge(hub + width, width, shade(vrc::DISC, level));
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
    ui.scope_builder(egui::UiBuilder::new().max_rect(full.shrink(8.0)), |ui| {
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

    const HEADER: f32 = 36.0;
    const BREADCRUMB: f32 = 32.0;
    let height = full.height() - HEADER - BREADCRUMB;
    let size = (full.width() - 24.0).min(height).clamp(240.0, 540.0);
    let c = full.center() + vec2(0.0, (HEADER - BREADCRUMB) / 2.0);
    let unit = size / (2.0 * vrc::RIM);
    let (r_out, r_hub) = (vrc::RIM * unit, vrc::HUB * unit);
    let rect = egui::Rect::from_center_size(c, vec2(size, size));
    let resp = ui.interact(
        rect,
        egui::Id::unique("menu-radial"),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(full);
    let ptr = resp.hover_pos().or(resp.interact_pointer_pos());
    let mut dial = Dial {
        painter: &painter,
        icons: &mut st.drawn,
        c,
        unit,
    };

    if let Some(pi) = st.puppet.filter(|&i| i < n) {
        let ctl = &tree.menus[st.at].controls[pi];
        if puppet(&mut dial, &resp, ctl, params) {
            params.set(&ctl.parameter, 0.0);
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
            (r >= r_hub && r <= r_out).then(|| ((angle_of(d) / step).round() as usize) % slices)
        });
        let slice = |k: usize| [(k as f32 - 0.5) * step, (k as f32 + 0.5) * step];
        let bounds = [vrc::HUB, vrc::RIM];
        dial.disc(bounds, (vrc::EDGE, 201.0), disc_color);
        if let Some(k) = hit {
            dial.sector(
                [vrc::HUB + vrc::EDGE, vrc::RIM - vrc::EDGE],
                slice(k),
                |t| blend(disc_color(t), vrc::SELECTION, selection_alpha(t)),
            );
        }
        for k in 0..slices {
            dial.divider(slice(k)[0], [100.0, 250.0]);
        }
        if let Some(k) = st.sel.filter(|&k| k < n) {
            // The game has no such mark: it is the control being edited.
            let edge = [vrc::RIM - 5.0, vrc::RIM];
            dial.sector(edge, slice(k + 1), |_| vrc::POINTER);
        }

        let below_icon = vec2(0.0, vrc::LABEL_BELOW_ICON * unit);
        let back = if is_root { Icon::Home } else { Icon::Back };
        let at = dial.at(0.0, vrc::CONTROL_DISTANCE);
        dial.icon(at, vrc::ICON, back, Color32::WHITE);
        dial.label(at + below_icon, "Back", vrc::LABEL_SIZE, &vrc::LABEL_FONTS);
        for (i, ctl) in menu.controls.iter().enumerate() {
            let at = dial.at((i + 1) as f32 * step, vrc::CONTROL_DISTANCE);
            let own = ctl.icon.as_deref();
            match own.and_then(|g| icon(ui.ctx(), project, &mut st.icons, g)) {
                Some(texture) => {
                    let size = texture.resolution_vec2();
                    let size = size * (vrc::ICON * unit / size.max_elem());
                    painter.image(
                        texture.id(),
                        egui::Rect::from_center_size(at, size),
                        egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                None => dial.icon(at, vrc::ICON, Icon::Person, Color32::WHITE),
            }
            let is_active = active(ctl, params);
            if is_active {
                let turn = (now % 360.0) as f32 * vrc::SPIN.to_radians();
                dial.turned_icon(at, vrc::ICON, Icon::Playing, Color32::WHITE, turn);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(33));
            }
            dial.icon(at, vrc::ICON, badge(ctl.ty, is_active), Color32::WHITE);
            if ctl.ty == ControlType::RadialPuppet
                && let Some(v) = ctl.sub_parameters.first().and_then(|s| params.get(s))
            {
                dial.value_box(at, v, [115.0, 45.0], 32.4);
            }
            let (size, fonts) = (vrc::LABEL_SIZE, &vrc::LABEL_FONTS);
            dial.label(at + below_icon, &ctl.name, size, fonts);
        }
        // The rings lean towards the pointer like the stick that moves them.
        const LEAN: f32 = 32.0;
        let lean = ptr.map_or(Vec2::ZERO, |q| (q - c) / unit);
        let lean = lean * (LEAN / lean.length().max(LEAN));
        let rings = vrc::DISC.gamma_multiply(0.666);
        dial.icon(c + lean * unit, vrc::JOYSTICK, Icon::Joystick, rings);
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
    let crumb_y = c.y + r_out + 17.0;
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

/// An open puppet: radial (one value around the ring) or two/four-axis (a joystick), with its
/// name above. Returns whether a click on its hub closes it.
fn puppet(dial: &mut Dial, resp: &egui::Response, ctl: &MenuControl, params: &mut Params) -> bool {
    let is_radial = ctl.ty == ControlType::RadialPuppet;
    let rim = match is_radial {
        true => vrc::RADIAL_RIM,
        false => vrc::AXIS_RIM,
    };
    // As large as fits, title included, where the menu was.
    let above = vrc::TITLE_ABOVE + vrc::TITLE_SIZE[1] / 2.0;
    dial.unit *= vrc::RIM * 2.0 / (rim * 2.0 + above);
    dial.c.y += above / 2.0 * dial.unit;

    let is_in_hub = |q: Pos2| (q - dial.c).length() < vrc::PUPPET_HUB * dial.unit;
    let pointer = resp.interact_pointer_pos();
    let pressed = resp.ctx.input(|i| i.pointer.press_origin());
    let is_closing = resp.clicked() && pointer.is_some_and(is_in_hub);
    let is_held = resp.is_pointer_button_down_on() && !pressed.is_some_and(is_in_hub);
    let held = pointer.filter(|_| is_held);
    let held = held.map(|q| (q - dial.c) / dial.unit);

    dial.disc([vrc::PUPPET_HUB, rim], (vrc::PUPPET_EDGE, 222.0), |_| {
        puppet_color()
    });
    if is_radial {
        radial_puppet(dial, ctl, params, held);
    } else {
        axis_puppet(dial, ctl, params, held);
    }

    let title = dial.at(0.0, rim + vrc::TITLE_ABOVE);
    let r = egui::Rect::from_center_size(title, Vec2::from(vrc::TITLE_SIZE) * dial.unit);
    let edge = Stroke::new(3.0 * dial.unit, vrc::TITLE_EDGE);
    let rounding = 24.0 * dial.unit;
    dial.painter
        .rect(r, rounding, vrc::TITLE, edge, egui::StrokeKind::Inside);
    let line = |y: f32| title + vec2(0.0, y * dial.unit);
    let fonts = [28.0, 24.0, 20.0, 18.0];
    dial.label(line(-8.5), &ctl.name, [227.0, 39.0], &fonts);
    dial.label(
        line(20.0),
        "Click the middle to close",
        [227.0, 18.0],
        &[13.0],
    );
    is_closing
}

fn radial_puppet(dial: &mut Dial, ctl: &MenuControl, params: &mut Params, held: Option<Vec2>) {
    let tau = std::f32::consts::TAU;
    let name = ctl.sub_parameters.first().map_or("", String::as_str);
    if let Some(q) = held {
        params.set(name, angle_of(q) / tau);
    }
    let v = params.get(name).unwrap_or(0.0).clamp(0.0, 1.0);
    let angle = v * tau;
    if v > 0.0 {
        let fill = blend(puppet_color(), vrc::SELECTION, 0.666);
        let inside_edges = [
            vrc::PUPPET_HUB + vrc::PUPPET_EDGE,
            vrc::RADIAL_RIM - vrc::PUPPET_EDGE,
        ];
        dial.sector(inside_edges, [0.0, angle], |_| fill);
    }
    dial.turned_icon(
        dial.at(angle, 120.0),
        50.0,
        Icon::Pointer,
        vrc::POINTER,
        angle,
    );
    let stick = held.map_or(dial.c, |_| dial.at(angle, 48.0));
    dial.icon(stick, vrc::PUPPET_JOYSTICK, Icon::Joystick, vrc::DISC);
    dial.value_box(dial.c, v, [120.0, 60.0], 40.0);
}

fn axis_puppet(dial: &mut Dial, ctl: &MenuControl, params: &mut Params, held: Option<Vec2>) {
    let quarter = std::f32::consts::FRAC_PI_2;
    let is_four = ctl.ty == ControlType::FourAxisPuppet;
    let name = |k: usize| ctl.sub_parameters.get(k).map_or("", String::as_str);
    if let Some(q) = held {
        let q = q / q.length().max(vrc::AXIS_REACH);
        if is_four {
            for (k, side) in [-q.y, q.x, q.y, -q.x].into_iter().enumerate() {
                params.set(name(k), side.max(0.0));
            }
        } else {
            params.set(name(0), q.x);
            params.set(name(1), -q.y);
        }
    }
    let value = |k: usize| params.get(name(k)).unwrap_or(0.0);
    let (right, up) = match is_four {
        true => (value(1) - value(3), value(0) - value(2)),
        false => (value(0), value(1)),
    };
    for (k, amount) in [up, right, -up, -right].into_iter().enumerate() {
        let middle = k as f32 * quarter;
        let slice = [middle - quarter / 2.0, middle + quarter / 2.0];
        if amount > 0.0 {
            dial.sector(
                [
                    vrc::PUPPET_HUB + vrc::PUPPET_EDGE,
                    vrc::AXIS_RIM - vrc::PUPPET_EDGE,
                ],
                slice,
                |t| {
                    let alpha = selection_alpha(t) * amount.min(1.0);
                    blend(puppet_color(), vrc::HIGHLIGHT, alpha)
                },
            );
        }
        dial.divider(
            slice[1],
            [
                vrc::PUPPET_HUB + vrc::PUPPET_EDGE,
                vrc::AXIS_RIM - vrc::PUPPET_EDGE,
            ],
        );
    }
    for (k, side) in ["Up", "Right", "Down", "Left"].into_iter().enumerate() {
        let own = ctl.labels.get(k).map(|l| l.name.as_str());
        let text = own.filter(|name| !name.is_empty()).unwrap_or(side);
        let at = dial.at(k as f32 * quarter, vrc::AXIS_REACH);
        dial.label(at, text, [84.0, 40.0], &[16.0, 14.0, 12.0]);
    }
    let stick = dial.c + vec2(right, -up) * vrc::AXIS_REACH * dial.unit;
    dial.icon(stick, vrc::PUPPET_JOYSTICK, Icon::Joystick, vrc::DISC);
}

fn section(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin::symmetric(size::PAD, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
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
        let (r, _) = ui.allocate_exact_size(vec2(84.0, size::CONTROL), Sense::hover());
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
