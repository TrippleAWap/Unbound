//! The panels that change what the avatar shows in VRChat: expression parameters and the action
//! menu (mockup F8); and the form that makes a toggle.

use avatar::{MAX_PARAMETER_BITS, Op, Session, Toggle, ToggleShape, param_bits};
use egui::{
    Align, Align2, CornerRadius, DragValue, FontId, Frame, Layout, Margin, Rect, RichText, Sense,
    Stroke, Ui, UiBuilder, vec2,
};
use import::controller::ExpressionParameter;
use import::menu::MenuTree;
use serde_json::Value;

use super::inspector::{Picker, row};
use super::menu::{self, Asked, Params};
use super::widgets::{button, elide, primary, switch, text_field};
use super::{Editor, Edits};
use crate::theme::{Palette, semibold, size};

/// Column widths of the parameter table; the names take what is left.
const COLS: [f32; 7] = [130.0, 72.0, 76.0, 64.0, 48.0, 48.0, 28.0];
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

    pub(super) fn parameters(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(pr) = self.project.as_deref() else {
            return;
        };
        let list = pr.session.parameters();
        // Too narrow for the columns, the table scrolls sideways.
        let least = COLS.iter().sum::<f32>() + 24.0;
        let size = vec2(ui.available_width().max(least), ui.available_height());
        let form = egui::ScrollArea::horizontal()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.set_min_width(size.x);
                ui.set_max_width(size.x);
                let added = pr.tried.get(list.len()..).unwrap_or_default();
                parameters(ui, &p, list, added, &mut self.toggles, &mut self.edits)
            })
            .inner;
        if form {
            self.new_toggle(Vec::new());
        }
    }

    pub(super) fn menu_preview(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(pr) = self.project.as_deref_mut() else {
            return;
        };
        let draft = drafted(&mut self.draft, &pr.session);
        let built = pr.shows_built();
        let shown = pr.shown();
        let tree = if built { shown.menu() } else { &*draft };
        self.menu.show(tree, built);
        let mut params = Params {
            defs: &pr.tried,
            values: &mut self.toggles,
        };
        let (project, st) = (shown.project(), &mut self.menu);
        let asked = menu::preview(ui, &p, project, tree, st, &mut params, pr.built.is_some());
        match asked {
            Some(Asked::AddControl) => self.menu.add_control(draft),
            Some(Asked::AsBuilt(on)) => pr.show_as_built(on),
            None => {}
        }
    }

    /// The selected menu control, and what the parameters cost.
    pub(super) fn menu_control(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(pr) = self.project.as_deref_mut() else {
            return;
        };
        let s = &pr.session;
        let built = pr.built.as_ref().map_or(s, |b| &b.session);
        let tree = drafted(&mut self.draft, s);
        let mut params = Params {
            defs: s.parameters(),
            values: &mut self.toggles,
        };
        let picker = &mut self.inspect.picker;
        let area = egui::ScrollArea::vertical().auto_shrink(false);
        let edit = area.show(ui, |ui| {
            let mut edit = false;
            if pr.shows_built() {
                edit = as_built_note(ui, &p);
            } else {
                menu::inspector(ui, &p, s, tree, &mut self.menu, &mut params, picker);
            }
            memory(ui, &p, built.parameters());
            edit
        });
        if edit.inner {
            pr.show_as_built(false);
        }
    }

    /// Turns the menu's draft into an edit once a gesture or a text ends.
    pub(super) fn commit_menu(&mut self, ctx: &egui::Context) {
        let (Some(pr), Some((revision, tree))) = (&self.project, &self.draft) else {
            return;
        };
        let editing = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if editing || *revision != pr.session.revision() || tree == pr.session.menu() {
            return;
        }
        let menus = tree.clone();
        self.edits.push(Op::SetMenus { menus });
        // Read back, also when the edit is refused.
        self.draft = None;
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
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new("New toggle")
                    .family(semibold())
                    .size(13.0)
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

/// Stands in for the menu's inspector while the built menu shows. Returns whether the
/// avatar's own is asked for.
fn as_built_note(ui: &mut Ui, p: &Palette) -> bool {
    Frame::new()
        .inner_margin(Margin::symmetric(size::PAD, 8))
        .show(ui, |ui| {
            let note = "This is the menu as a build makes it, with what Modular Avatar and \
                        VRCFury add.";
            ui.label(RichText::new(note).color(p.fg2));
            button(ui, p, "Edit the avatar's own menu").clicked()
        })
        .inner
}

/// The menu is edited in a copy, made again after every edit.
fn drafted<'a>(draft: &'a mut Option<(u64, MenuTree)>, s: &Session) -> &'a mut MenuTree {
    if draft.as_ref().is_none_or(|(r, _)| *r != s.revision()) {
        *draft = Some((s.revision(), s.menu().clone()));
    }
    &mut draft.as_mut().expect("just made").1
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
                    if super::widgets::flat(ui, p, "×")
                        .on_hover_text("Remove")
                        .clicked()
                    {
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
                    if super::widgets::flat(ui, p, "×")
                        .on_hover_text("Remove")
                        .clicked()
                    {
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

fn columns(width: f32) -> [f32; 7] {
    let mut cols = COLS;
    cols[0] += (width - 2.0 * f32::from(size::PAD) - COLS.iter().sum::<f32>()).max(0.0);
    cols
}

/// The parameter table. Returns whether a new toggle was asked for.
fn parameters(
    ui: &mut Ui,
    p: &Palette,
    list: &[ExpressionParameter],
    added: &[ExpressionParameter],
    values: &mut [f32],
    edits: &mut Edits,
) -> bool {
    let mut form = false;
    Frame::new()
        .inner_margin(Margin::symmetric(size::PAD, 8))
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
    let (head, _) = ui.allocate_exact_size(vec2(w, size::ROW), Sense::hover());
    let mut x = head.left() + f32::from(size::PAD);
    let titles = ["Name", "Type", "Now", "Default", "Saved", "Synced", ""];
    let cols = columns(w);
    for (t, c) in titles.iter().zip(cols) {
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
    if list.is_empty() && added.is_empty() {
        Frame::new()
            .inner_margin(Margin::same(size::PAD))
            .show(ui, |ui| {
                ui.label(RichText::new("This avatar has no expression parameters.").color(p.mute));
            });
    }
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        size::ROW,
        list.len() + added.len(),
        |ui, range| {
            for i in range {
                let (rect, _) = ui.allocate_exact_size(vec2(w, size::ROW), Sense::hover());
                ui.painter()
                    .hline(rect.x_range(), rect.bottom() - 0.5, line);
                match added.get(i.wrapping_sub(list.len())) {
                    Some(x) => {
                        if let Some(v) = values.get_mut(i) {
                            added_parameter(ui, p, rect, x, v);
                        }
                    }
                    None => parameter(ui, p, rect, i, list, values, edits),
                }
            }
        },
    );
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
    let cols = columns(rect.width());
    let mut x = rect.left() + f32::from(size::PAD);
    let mut cell = |ui: &mut Ui, c: usize, add: &mut dyn FnMut(&mut Ui)| {
        let r = Rect::from_min_size(egui::pos2(x, rect.top()), vec2(cols[c] - 8.0, size::ROW));
        x += cols[c];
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
        removed = super::widgets::flat(ui, p, "×")
            .on_hover_text(help)
            .clicked();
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

/// A row for a parameter the avatar's tools add: only its value can be tried.
fn added_parameter(ui: &mut Ui, p: &Palette, rect: Rect, x: &ExpressionParameter, v: &mut f32) {
    let cols = columns(rect.width());
    let mut left = rect.left() + f32::from(size::PAD);
    let texts = [&x.name, TYPES[x.value_type.clamp(0, 2) as usize]];
    for (text, width) in texts.into_iter().zip(cols) {
        let at = egui::pos2(left, rect.center().y);
        let font = FontId::proportional(12.0);
        ui.painter()
            .text(at, Align2::LEFT_CENTER, elide(text, 40), font, p.mute);
        left += width;
    }
    let cell = Rect::from_min_size(egui::pos2(left, rect.top()), vec2(cols[2] - 8.0, size::ROW));
    let mut now = ui.new_child(
        UiBuilder::new()
            .id_salt(("added", &x.name))
            .max_rect(cell)
            .layout(Layout::left_to_right(Align::Center)),
    );
    value(&mut now, p, x.value_type, v);
    let at = egui::pos2(left + cols[2], rect.center().y);
    let from = "Added by the avatar's tools";
    ui.painter().text(
        at,
        Align2::LEFT_CENTER,
        from,
        FontId::proportional(12.0),
        p.mute,
    );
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
        .inner_margin(Margin::symmetric(size::PAD, 8))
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
