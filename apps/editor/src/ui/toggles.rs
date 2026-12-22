//! The Toggles page: expression parameters, the action menu and the avatar running on the
//! values tried (mockup F8); and the form that makes a toggle.

use avatar::{MAX_PARAMETER_BITS, Op, Session, Toggle, ToggleShape, param_bits};
use egui::{
    Align, Align2, CornerRadius, DragValue, FontId, Frame, Layout, Margin, Rect, RichText, Sense,
    Stroke, Ui, UiBuilder, vec2,
};
use import::controller::ExpressionParameter;
use serde_json::Value;

use super::inspector::{Picker, row};
use super::menu::{self, Params};
use super::widgets::{button, elide, panel_header, primary, switch, text_field};
use super::{Editor, Edits};
use crate::painter::Painter;
use crate::theme::{Palette, semibold};

/// Column widths of the parameter table.
const COLS: [f32; 7] = [172.0, 72.0, 76.0, 64.0, 48.0, 48.0, 28.0];
const TYPES: [&str; 3] = ["Int", "Float", "Bool"];

impl Editor {
    /// Starts the form for a toggle of these objects.
    pub(super) fn new_toggle(&mut self, objects: Vec<String>) {
        let name = objects.first().and_then(|o| o.rsplit('/').next());
        self.toggle_form = Some(Toggle {
            name: name.unwrap_or("Toggle").to_string(),
            objects,
            saved: true,
            synced: true,
            ..Toggle::default()
        });
    }

    pub(super) fn toggles_page(&mut self, ui: &mut Ui, painter: &mut Painter) {
        let p = self.pal;
        let Editor {
            project,
            toggles,
            menu: st,
            draft,
            edits,
            ..
        } = self;
        let Some(pr) = project.as_deref() else {
            return;
        };
        let s = &pr.session;
        // The menu is edited in a copy: it becomes one edit when a gesture or a text ends.
        if draft.as_ref().is_none_or(|(r, _)| *r != s.revision()) {
            *draft = Some((s.revision(), s.menu().clone()));
        }
        let tree = &mut draft.as_mut().expect("just made").1;
        let mut form = false;
        egui::Panel::left("parameters")
            .exact_size(COLS.iter().sum::<f32>() + 24.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg1))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                form = parameters(ui, &p, s.parameters(), toggles, edits);
            });
        let mut params = Params {
            defs: s.parameters(),
            values: toggles,
        };
        let picker = &mut self.inspect.picker;
        egui::Panel::right("menu-inspector")
            .exact_size(300.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        menu::inspector(ui, &p, s, tree, st, &mut params, picker);
                        memory(ui, &p, s.parameters());
                    });
            });
        egui::Panel::bottom("menu-preview")
            .exact_size((ui.available_height() * 0.5).clamp(330.0, 480.0))
            .resizable(false)
            .frame(Frame::new().fill(p.bg1))
            .show_separator_line(false)
            .show(ui, |ui| {
                menu::preview(ui, &p, s.project(), tree, st, &mut params);
            });
        let editing = ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input();
        if !editing && tree != s.menu() {
            edits.push(Op::SetMenus {
                menus: tree.clone(),
            });
            // Read back, also when the edit is refused.
            *draft = None;
        }
        if form {
            self.new_toggle(Vec::new());
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.viewport))
            .show(ui, |ui| self.view(ui, ui.max_rect(), painter, false));
    }

    /// The form of [`Self::new_toggle`], over any page.
    pub(super) fn toggle_window(&mut self, ctx: &egui::Context) {
        let p = self.pal;
        let (Some(t), Some(pr)) = (&mut self.toggle_form, self.project.as_deref()) else {
            return;
        };
        let s = &pr.session;
        let picker = &mut self.inspect.picker;
        let (mut create, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("new toggle")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(
                RichText::new("New toggle")
                    .family(semibold())
                    .size(15.0)
                    .color(p.fg),
            );
            ui.label(
                RichText::new(
                    "Makes the animations, an FX layer, a parameter and a menu control for it.",
                )
                .size(12.0)
                .color(p.mute),
            );
            row(ui, &p, "Name", "", |ui| {
                ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(f32::INFINITY))
            });
            objects(ui, &p, s, picker, "Shown while on", &mut t.objects);
            objects(ui, &p, s, picker, "Shown while off", &mut t.hide);
            shapes(ui, &p, s, picker, &mut t.shapes);
            let mut flag = |label: &str, help: &str, v: &mut bool| {
                row(ui, &p, label, help, |ui| switch(ui, &p, v));
            };
            flag("Starts on", "", &mut t.default_on);
            flag("Saved", "Kept when changing worlds", &mut t.saved);
            flag("Synced", "Other players see it; costs 1 bit", &mut t.synced);
            row(ui, &p, "Menu", "Which menu gets the control", |ui| {
                let menus = &s.menu().menus;
                let shown = t
                    .menu
                    .as_ref()
                    .and_then(|g| menus.iter().find(|m| m.guid.as_ref() == Some(g)))
                    .map_or("Main menu", |m| m.name.as_str());
                egui::ComboBox::from_id_salt("toggle-menu")
                    .selected_text(elide(shown, 30))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut t.menu, None, "Main menu");
                        for (i, m) in menus.iter().enumerate() {
                            if i != s.menu().root && m.guid.is_some() {
                                ui.selectable_value(&mut t.menu, m.guid.clone(), &m.name);
                            }
                        }
                    });
            });
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let animates = !(t.objects.is_empty() && t.hide.is_empty() && t.shapes.is_empty());
                let ready = animates && !t.name.trim().is_empty();
                create = primary(ui, &p, "Create", ready).clicked();
                close = button(ui, &p, "Cancel").clicked();
            });
        });
        if create && let Some(t) = self.toggle_form.take() {
            self.edits.push(Op::AddToggle(t));
        } else if close || modal.should_close() {
            self.toggle_form = None;
        }
    }
}

/// The objects a toggle switches, with a picker for more.
fn objects(
    ui: &mut Ui,
    p: &Palette,
    s: &Session,
    picker: &mut Picker,
    label: &str,
    list: &mut Vec<String>,
) {
    row(ui, p, label, "", |ui| {
        ui.vertical(|ui| {
            let mut gone = None;
            for (i, o) in list.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("×").on_hover_text("Remove").clicked() {
                        gone = Some(i);
                    }
                    let name = o.rsplit('/').next().unwrap_or(o);
                    ui.label(RichText::new(elide(name, 34)).size(12.0).color(p.fg))
                        .on_hover_text(o);
                });
            }
            if let Some(i) = gone {
                list.remove(i);
            }
            if let Some(v) = picker.show(ui, label, s, "GameObject", "+ Add object…", false)
                && let Some(o) = v["object"].as_str()
                && !list.iter().any(|x| x == o)
            {
                list.push(o.to_string());
            }
        });
    });
}

/// The blend shapes a toggle moves.
fn shapes(ui: &mut Ui, p: &Palette, s: &Session, picker: &mut Picker, list: &mut Vec<ToggleShape>) {
    row(ui, p, "Blend shapes", "", |ui| {
        ui.vertical(|ui| {
            let mut gone = None;
            for (i, x) in list.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("×").on_hover_text("Remove").clicked() {
                        gone = Some(i);
                    }
                    let mesh = x.object.rsplit('/').next().unwrap_or(&x.object);
                    ui.label(RichText::new(elide(&x.shape, 20)).size(12.0).color(p.fg))
                        .on_hover_text(format!("{} on {mesh}", x.shape));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let v = |v| DragValue::new(v).max_decimals(0).range(0.0..=100.0);
                        ui.add(v(&mut x.on).prefix("on "));
                        ui.add(v(&mut x.off).prefix("off "));
                    });
                });
            }
            if let Some(i) = gone {
                list.remove(i);
            }
            let list_all = || {
                let mut out = Vec::new();
                for (ri, r) in s.avatar().renderers.iter().enumerate() {
                    let object = s.address(r.node);
                    let mesh = &s.avatar().nodes[r.node].name;
                    for shape in s.blend_shapes(ri) {
                        let label = format!("{mesh}: {shape}");
                        let v = serde_json::json!({ "object": object, "shape": shape });
                        out.push((label, v));
                    }
                }
                out
            };
            let add = "+ Add blend shape…";
            if let Some(v) = picker.choose(ui, "shapes", s.revision(), add, false, list_all)
                && let (Some(object), Some(shape)) = (v["object"].as_str(), v["shape"].as_str())
                && !list.iter().any(|x| x.object == object && x.shape == shape)
            {
                list.push(ToggleShape {
                    object: object.into(),
                    shape: shape.into(),
                    off: 0.0,
                    on: 100.0,
                });
            }
        });
    });
}

/// The parameter table. Returns whether a new toggle was asked for.
fn parameters(
    ui: &mut Ui,
    p: &Palette,
    list: &[ExpressionParameter],
    values: &mut [f32],
    edits: &mut Edits,
) -> bool {
    let mut form = false;
    let count = format!("{} parameters", list.len());
    panel_header(ui, p, "Expression parameters", &count);
    Frame::new()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                form = primary(ui, p, "+ Toggle", true)
                    .on_hover_text("An object or blend shape switched from the menu")
                    .clicked();
                if button(ui, p, "+ Parameter").clicked() {
                    let name = (1..)
                        .map(|i| format!("Parameter {i}"))
                        .find(|n| list.iter().all(|x| x.name != *n))
                        .expect("a free name");
                    let mut all = list.to_vec();
                    all.push(ExpressionParameter {
                        name,
                        value_type: 2,
                        default: 0.0,
                        synced: true,
                        saved: true,
                    });
                    edits.push(Op::SetParameters { parameters: all });
                }
                ui.label(
                    RichText::new("Try values in the Now column.")
                        .size(12.0)
                        .color(p.mute),
                );
            });
        });
    let w = ui.available_width();
    let (head, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    let mut x = head.left() + 12.0;
    let titles = ["Name", "Type", "Now", "Default", "Saved", "Synced", ""];
    for (t, c) in titles.iter().zip(COLS) {
        ui.painter().text(
            egui::pos2(x, head.center().y),
            Align2::LEFT_CENTER,
            *t,
            FontId::new(12.0, semibold()),
            p.mute,
        );
        x += c;
    }
    let line = Stroke::new(1.0, p.line);
    ui.painter()
        .hline(head.x_range(), head.bottom() - 0.5, line);
    if list.is_empty() {
        Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.label(RichText::new("This avatar has no expression parameters.").color(p.mute));
        });
    }
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, 34.0, list.len(), |ui, range| {
            for i in range {
                let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
                ui.painter()
                    .hline(rect.x_range(), rect.bottom() - 0.5, line);
                parameter(ui, p, rect, i, list, values, edits);
            }
        });
    form
}

fn parameter(
    ui: &mut Ui,
    p: &Palette,
    rect: Rect,
    i: usize,
    list: &[ExpressionParameter],
    values: &mut [f32],
    edits: &mut Edits,
) {
    let old = &list[i];
    let mut new = old.clone();
    let mut removed = false;
    let mut x = rect.left() + 12.0;
    let mut cell = |ui: &mut Ui, c: usize, add: &mut dyn FnMut(&mut Ui)| {
        let r = Rect::from_min_size(egui::pos2(x, rect.top()), vec2(COLS[c] - 8.0, 34.0));
        x += COLS[c];
        let mut ui = ui.new_child(
            UiBuilder::new()
                .id_salt((i, c))
                .max_rect(r)
                .layout(Layout::left_to_right(Align::Center)),
        );
        add(&mut ui);
    };
    cell(ui, 0, &mut |ui| {
        if let Some(name) = text_field(ui, "name", &old.name) {
            new.name = name.trim().to_string();
        }
    });
    cell(ui, 1, &mut |ui| {
        egui::ComboBox::from_id_salt("type")
            .selected_text(TYPES[new.value_type.clamp(0, 2) as usize])
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (v, name) in (0..).zip(TYPES) {
                    ui.selectable_value(&mut new.value_type, v, name);
                }
            });
    });
    cell(ui, 2, &mut |ui| {
        if let Some(v) = values.get_mut(i) {
            value(ui, p, old.value_type, v);
        }
    });
    cell(ui, 3, &mut |ui| {
        value(ui, p, old.value_type, &mut new.default);
    });
    cell(ui, 4, &mut |ui| {
        switch(ui, p, &mut new.saved).on_hover_text("Kept between worlds");
    });
    cell(ui, 5, &mut |ui| {
        let cost = match param_bits(old) {
            0 => "Local: free, and other players don't see it".to_string(),
            1 => "Other players see it; costs 1 bit".into(),
            b => format!("Other players see it; costs {b} bits"),
        };
        switch(ui, p, &mut new.synced).on_hover_text(cost);
    });
    cell(ui, 6, &mut |ui| {
        let help = "Remove the parameter (its animator layers and menu controls stay)";
        removed = ui.small_button("×").on_hover_text(help).clicked();
    });
    if removed || new != *old {
        let mut all = list.to_vec();
        if removed {
            all.remove(i);
        } else {
            all[i] = new;
        }
        edits.live(Op::SetParameters { parameters: all });
    }
}

fn value(ui: &mut Ui, p: &Palette, value_type: i32, v: &mut f32) {
    if value_type == 2 {
        let mut on = *v != 0.0;
        if switch(ui, p, &mut on).changed() {
            *v = f32::from(u8::from(on));
        }
        return;
    }
    let d = DragValue::new(v).update_while_editing(false);
    ui.add(if value_type == 0 {
        d.range(0.0..=255.0).max_decimals(0).speed(0.1)
    } else {
        d.range(-1.0..=1.0).max_decimals(2).speed(0.01)
    });
}

fn memory(ui: &mut Ui, p: &Palette, list: &[ExpressionParameter]) {
    let bits: u32 = list.iter().map(param_bits).sum();
    let over = bits > MAX_PARAMETER_BITS;
    Frame::new()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("PARAMETER MEMORY")
                    .size(11.0)
                    .family(semibold())
                    .color(p.mute),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Synced").color(p.fg2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{bits} / {MAX_PARAMETER_BITS} bits"))
                            .family(egui::FontFamily::Monospace)
                            .color(if over { p.bad } else { p.fg }),
                    );
                });
            });
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
            ui.painter().rect_filled(bar, CornerRadius::same(2), p.line);
            let part = (bits as f32 / MAX_PARAMETER_BITS as f32).min(1.0);
            ui.painter().rect_filled(
                Rect::from_min_size(bar.min, vec2(bar.width() * part, 4.0)),
                CornerRadius::same(2),
                if over { p.bad } else { p.accent },
            );
            ui.label(
                RichText::new(
                    "Synced bools cost 1 bit, ints and floats 8; local parameters are free.",
                )
                .size(12.0)
                .color(p.mute),
            );
        });
}

/// The GUID of the asset a [`Picker`] returned.
pub(super) fn picked_asset(s: &Session, v: &Value) -> Option<String> {
    avatar::assets::find(s.project(), v["asset"].as_str()?).ok()
}
