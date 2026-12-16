//! The action (Expressions) menu on the Toggles page: a VRChat-style radial preview that
//! navigates sub-menus and tries controls on the parameters, and an inspector that edits the
//! selected control (mockup F8).

use std::collections::HashMap;

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, RichText, Sense, Shape, Stroke,
    TextureHandle, Ui, pos2, vec2,
};
use import::controller::ExpressionParameter;
use import::menu::{ControlType, MAX_CONTROLS, Menu, MenuControl, MenuTree};
use import::project::Project;

use super::widgets::{button, panel_header};
use crate::theme::{Palette, semibold};

/// Menu UI state: the open menu, the selected control and decoded icons.
#[derive(Default)]
pub struct MenuUi {
    /// The menu shown, an index into [`MenuTree::menus`].
    pub at: usize,
    /// The selected control in that menu.
    pub sel: Option<usize>,
    /// Parameter index held by a pressed Button control, reset on release.
    held: Option<usize>,
    /// Texture GUID → icon (`None` when it can't be decoded).
    icons: HashMap<String, Option<TextureHandle>>,
}

impl MenuUi {
    pub fn reset(&mut self, tree: &MenuTree) {
        *self = MenuUi {
            at: tree.root,
            ..MenuUi::default()
        };
    }

    /// Follows a `/`-separated path of control names from the root: sub-menus are opened,
    /// and a final non-sub-menu control is selected.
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
            if !a.path.to_ascii_lowercase().ends_with(".png") {
                return None;
            }
            let mut img = import::texture::decode_png(a.data.as_deref()?).ok()?;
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

/// Points of an annulus sector from angle `a0` to `a1` (radians, clockwise from 12 o'clock).
fn sector(c: Pos2, r_in: f32, r_out: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let mut pts = arc(c, r_out, a0, a1);
    pts.extend(arc(c, r_in, a0, a1).into_iter().rev());
    pts
}

/// The radial preview with its breadcrumb, filling the central panel.
pub fn preview(
    ui: &mut Ui,
    p: &Palette,
    project: &Project,
    tree: &mut MenuTree,
    st: &mut MenuUi,
    params: &mut Params,
) {
    if st.at >= tree.menus.len() {
        st.at = tree.root;
        st.sel = None;
    }
    if let Some(i) = st.held
        && !ui.input(|i| i.pointer.primary_down())
    {
        if let Some(v) = params.values.get_mut(i) {
            *v = 0.0;
        }
        st.held = None;
    }
    let full = ui.max_rect();
    ui.painter()
        .rect_filled(full, CornerRadius::ZERO, p.viewport);
    let path = tree.path_to(st.at).unwrap_or_else(|| vec![st.at]);

    // Header row: hint on the left, add button and count on the right.
    let n = tree.menus[st.at].controls.len();
    ui.scope_builder(egui::UiBuilder::new().max_rect(full.shrink(12.0)), |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Menu preview · click a slice to try it, the centre to go back")
                    .size(12.0)
                    .color(p.mute),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(n < MAX_CONTROLS, |ui| {
                    if button(ui, p, "+ Add control").clicked() {
                        let menu = &mut tree.menus[st.at];
                        menu.controls.push(MenuControl::new(
                            ControlType::Toggle,
                            format!("Control {}", menu.controls.len() + 1),
                        ));
                        st.sel = Some(menu.controls.len() - 1);
                    }
                });
                ui.label(
                    RichText::new(format!("{n} / {MAX_CONTROLS}"))
                        .family(egui::FontFamily::Monospace)
                        .size(12.0)
                        .color(if n > MAX_CONTROLS { p.bad } else { p.mute }),
                );
            });
        });
    });

    let size = (full.width().min(full.height() - 120.0) * 0.8).clamp(220.0, 440.0);
    let c = full.center() - vec2(0.0, 12.0);
    let (r_out, r_in) = (size / 2.0, size * 0.15);
    let rect = egui::Rect::from_center_size(c, vec2(size, size));
    let resp = ui.interact(
        rect,
        egui::Id::unique("menu-radial"),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(full);

    let menu = &tree.menus[st.at];
    let n = menu.controls.len();
    painter.circle(c, r_out, p.bg2, Stroke::new(2.0, p.line2));
    let hit = resp.hover_pos().and_then(|pos| {
        let d = pos - c;
        let r = d.length();
        if r < r_in {
            Some(None)
        } else if r <= r_out && n > 0 {
            let a = d.x.atan2(-d.y).rem_euclid(std::f32::consts::TAU);
            Some(Some(
                ((a / std::f32::consts::TAU * n as f32) as usize).min(n - 1),
            ))
        } else {
            None
        }
    });
    let step = std::f32::consts::TAU / n.max(1) as f32;
    for (i, ctl) in menu.controls.iter().enumerate() {
        let (a0, a1) = (i as f32 * step, (i + 1) as f32 * step);
        let fill = if st.sel == Some(i) {
            Some(p.sel)
        } else if hit == Some(Some(i)) {
            Some(p.bg3)
        } else {
            None
        };
        if let Some(fill) = fill {
            if n == 1 {
                painter.circle_filled(c, r_out - 1.0, fill);
            } else {
                // Split into halves so every polygon stays convex.
                let mid = (a0 + a1) / 2.0;
                for (b0, b1) in [(a0, mid), (mid, a1)] {
                    painter.add(Shape::convex_polygon(
                        sector(c, r_in, r_out - 1.0, b0, b1),
                        fill,
                        Stroke::NONE,
                    ));
                }
            }
        }
        if active(ctl, params) {
            painter.add(Shape::line(
                arc(c, r_out - 5.0, a0 + 0.04, a1 - 0.04),
                Stroke::new(4.0, p.accent),
            ));
        }
        if n > 1 {
            let edge = vec2(a0.sin(), -a0.cos());
            painter.line_segment(
                [c + edge * r_in, c + edge * r_out],
                Stroke::new(2.0, p.line2),
            );
        }
        // Icon above the name, at the middle of the ring.
        let mid = (a0 + a1) / 2.0;
        let rm = if n == 1 {
            r_out * 0.62
        } else {
            (r_in + r_out) / 2.0
        };
        let at = c + vec2(mid.sin(), -mid.cos()) * rm;
        let isz = (size * 0.09).clamp(22.0, 40.0);
        let tex = ctl
            .icon
            .as_deref()
            .and_then(|g| icon(ui.ctx(), project, &mut st.icons, g));
        let name_y = if let Some(t) = &tex {
            painter.image(
                t.id(),
                egui::Rect::from_center_size(at - vec2(0.0, isz * 0.35), vec2(isz, isz)),
                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            at.y + isz * 0.35
        } else {
            at.y
        };
        let wrap = (rm * step * 0.9).clamp(60.0, 140.0);
        let galley = painter.layout(
            ctl.name.clone(),
            FontId::new(
                12.0,
                if st.sel == Some(i) {
                    semibold()
                } else {
                    egui::FontFamily::Proportional
                },
            ),
            p.fg,
            wrap,
        );
        let top = pos2(
            at.x - galley.size().x / 2.0,
            name_y - galley.size().y / 2.0 + if tex.is_some() { 6.0 } else { 0.0 },
        );
        painter.galley(top, galley, p.fg);
        let kind = match ctl.ty {
            ControlType::SubMenu => Some("›"),
            ControlType::Button => None,
            ControlType::Toggle => None,
            _ => Some("◌"),
        };
        if let Some(k) = kind {
            painter.text(
                c + vec2(mid.sin(), -mid.cos()) * (r_out - 14.0),
                Align2::CENTER_CENTER,
                k,
                FontId::proportional(12.0),
                p.mute,
            );
        }
    }
    painter.circle(
        c,
        r_in,
        if hit == Some(None) { p.bg3 } else { p.bg1 },
        Stroke::new(2.0, p.line2),
    );
    painter.text(
        c - vec2(0.0, 8.0),
        Align2::CENTER_CENTER,
        &menu.name,
        FontId::proportional(13.0),
        p.fg2,
    );
    painter.text(
        c + vec2(0.0, 10.0),
        Align2::CENTER_CENTER,
        if path.len() > 1 { "back" } else { "" },
        FontId::proportional(12.0),
        p.mute,
    );
    if n == 0 {
        painter.text(
            c - vec2(0.0, (r_in + r_out) / 2.0),
            Align2::CENTER_CENTER,
            "Empty menu",
            FontId::proportional(12.0),
            p.mute,
        );
    }

    // Clicks: centre goes back, a slice tries the control.
    if resp.drag_started() || resp.clicked() {
        match hit {
            Some(None) if resp.clicked() => {
                if path.len() > 1 {
                    st.at = path[path.len() - 2];
                    st.sel = None;
                }
            }
            Some(Some(i)) => {
                let ctl = tree.menus[st.at].controls[i].clone();
                match ctl.ty {
                    ControlType::SubMenu if resp.clicked() => {
                        if let Some(s) = ctl.sub_menu {
                            params.set(&ctl.parameter, ctl.value);
                            st.at = s;
                            st.sel = None;
                        } else {
                            st.sel = Some(i);
                        }
                    }
                    ControlType::Toggle if resp.clicked() => {
                        let on = params.get(&ctl.parameter) == Some(ctl.value);
                        params.set(&ctl.parameter, if on { 0.0 } else { ctl.value });
                        st.sel = Some(i);
                    }
                    ControlType::Button if resp.drag_started() => {
                        params.set(&ctl.parameter, ctl.value);
                        st.held = params.index(&ctl.parameter);
                        st.sel = Some(i);
                    }
                    ControlType::Button => {}
                    _ if resp.clicked() => st.sel = Some(i),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if resp.hovered() && hit.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // Breadcrumb under the menu.
    let crumb_y = c.y + r_out + 24.0;
    let mut parts: Vec<(String, usize)> = path
        .iter()
        .map(|&m| (tree.menus[m].name.clone(), m))
        .collect();
    if parts.is_empty() {
        parts.push((tree.menus[st.at].name.clone(), st.at));
    }
    let font = FontId::proportional(12.0);
    let widths: Vec<f32> = parts
        .iter()
        .map(|(s, _)| super::widgets::text_width(ui, s, &font))
        .collect();
    let sep = 18.0;
    let total: f32 = widths.iter().sum::<f32>() + sep * (parts.len() - 1) as f32;
    let mut x = c.x - total / 2.0;
    for (k, ((name, m), w)) in parts.iter().zip(&widths).enumerate() {
        let last = k + 1 == parts.len();
        let r = egui::Rect::from_min_size(pos2(x, crumb_y - 9.0), vec2(*w, 18.0));
        let cr = ui.interact(r, egui::Id::unique(("menu-crumb", k)), Sense::click());
        if cr.clicked() && !last {
            st.at = *m;
            st.sel = None;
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
        .selected_text(text)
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
    project: &Project,
    tree: &mut MenuTree,
    st: &mut MenuUi,
    params: &mut Params,
) {
    if st.at >= tree.menus.len() {
        return;
    }
    let sel = st.sel.filter(|&i| i < tree.menus[st.at].controls.len());
    let title = sel
        .map(|i| tree.menus[st.at].controls[i].name.clone())
        .unwrap_or_else(|| tree.menus[st.at].name.clone());
    panel_header(ui, p, "Inspector", &title);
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
                    .and_then(|g| project.assets.get(g))
                    .map(|a| a.path.rsplit('/').next().unwrap_or(&a.path).to_string());
                ui.label(
                    RichText::new(name.as_deref().unwrap_or("None"))
                        .size(12.0)
                        .color(p.fg),
                );
                if ctl.icon.is_some() && ui.small_button("Clear").clicked() {
                    ctl.icon = None;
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
