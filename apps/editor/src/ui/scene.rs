//! The panels about the whole avatar: its hierarchy, the console and the materials it draws.

use avatar::Op;
use egui::{Align2, CornerRadius, FontId, Frame, Margin, Rect, RichText, Sense, vec2};

use super::widgets::short_count;
use super::{Editor, LogLevel, dock, inspector};
use crate::icons;
use crate::project::node_triangles;
use crate::theme::{semibold, size};

impl Editor {
    /// Shown instead of a workspace while an avatar opens (or when none is).
    pub(super) fn loading_state(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 2.0 - 60.0);
                if let Some(l) = &self.loading {
                    ui.add(egui::Spinner::new().size(28.0).color(p.accent));
                    ui.add_space(12.0);
                    ui.label(RichText::new(&l.status).size(14.0).color(p.fg));
                    ui.label(
                        RichText::new(format!(
                            "{} · {:.0} s",
                            l.path
                                .file_name()
                                .map(|f| f.to_string_lossy())
                                .unwrap_or_default(),
                            l.started.elapsed().as_secs_f32()
                        ))
                        .size(12.0)
                        .color(p.mute),
                    );
                } else {
                    ui.label(RichText::new("No avatar open").size(14.0).color(p.fg));
                    ui.label(
                        RichText::new("Drop a .unitypackage or model file here or press Ctrl+O")
                            .size(12.0)
                            .color(p.mute),
                    );
                    // Why the last one didn't open: there is no console to look at here.
                    if let Some((LogLevel::Error, e)) = self.log.last() {
                        ui.add_space(12.0);
                        ui.label(RichText::new(e).size(12.0).color(p.bad));
                    }
                }
            });
        });
    }

    pub(super) fn hierarchy(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        let (s, av) = (&pr.session, pr.avatar());
        let mut toggle = None;
        Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.scene.filter)
                    .hint_text(format!("Filter {} objects…", av.nodes.len()))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(6, 3)),
            );
        });
        let reveal = std::mem::take(&mut self.scene.reveal);
        if let Some(n) = self.scene.selected.filter(|_| reveal) {
            let above = std::iter::successors(av.nodes[n].parent, |&p| av.nodes[p].parent);
            self.scene.open.extend(above);
        }
        let rows = visible_rows(av, &self.scene.open, &self.scene.filter);
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        let at = rows.iter().position(|r| Some(r.0) == self.scene.selected);
        if let Some(i) = at.filter(|_| reveal) {
            let above = i as f32 * size::LINE - ui.available_height() / 2.0;
            area = area.vertical_scroll_offset(above.max(0.0));
        }
        area.show_rows(ui, size::LINE, rows.len(), |ui, range| {
            for &(n, depth) in &rows[range] {
                let node = &av.nodes[n];
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), size::LINE), Sense::click());
                let rect = rect.shrink2(vec2(6.0, 0.0));
                let on = self.scene.selected == Some(n);
                if on {
                    ui.painter().rect_filled(rect, CornerRadius::same(4), p.sel);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(4), p.bg4);
                }
                let x = rect.left() + 6.0 + depth as f32 * 12.0;
                let open = self.scene.open.contains(&n);
                let chevron = Rect::from_center_size(
                    egui::pos2(x + 5.0, rect.center().y),
                    egui::Vec2::splat(10.0),
                );
                if !node.children.is_empty() && self.scene.filter.is_empty() {
                    let icon = if open {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    };
                    icon.paint(ui.painter(), chevron, p.mute);
                }
                let active = av.active_in_hierarchy(n);
                let color = match (on, active) {
                    (true, _) => p.white,
                    (false, true) => p.fg2,
                    (false, false) => p.mute.gamma_multiply(0.7),
                };
                // Long names are clipped short of the triangle count.
                let tris = node_triangles(av, n);
                let count_w = if tris.is_some() { 44.0 } else { 0.0 };
                let name_clip = Rect::from_min_max(
                    egui::pos2(x + 16.0, rect.top()),
                    egui::pos2(rect.right() - 6.0 - count_w, rect.bottom()),
                );
                ui.painter().with_clip_rect(name_clip).text(
                    egui::pos2(x + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &node.name,
                    FontId::proportional(12.0),
                    color,
                );
                if let Some(t) = tris {
                    ui.painter().text(
                        rect.right_center() - vec2(6.0, 0.0),
                        Align2::RIGHT_CENTER,
                        short_count(t),
                        FontId::proportional(11.0),
                        p.mute,
                    );
                }
                let on_chevron = resp
                    .interact_pointer_pos()
                    .is_some_and(|q| q.x < chevron.right() + 2.0);
                if (resp.clicked() && on_chevron) || resp.double_clicked() {
                    if open {
                        self.scene.open.remove(&n);
                    } else {
                        self.scene.open.insert(n);
                    }
                } else if resp.clicked() || resp.secondary_clicked() {
                    self.scene.selected = Some(n);
                }
                resp.context_menu(|ui| {
                    let verb = if node.active { "Hide" } else { "Show" };
                    if ui.button(verb).clicked() {
                        self.edits.push(Op::SetActive {
                            object: s.address(n),
                            active: !node.active,
                        });
                    }
                    if n != 0 && ui.button("Make a toggle…").clicked() {
                        toggle = Some(s.address(n));
                    }
                    ui.menu_button("Open as a panel", |ui| {
                        for (label, pin) in inspector::pins(pr, n) {
                            if ui.button(label).clicked() {
                                dock::offer(ui, &pin, false);
                            }
                        }
                    });
                    if n != 0 && ui.button("Delete").clicked() {
                        self.edits.push(Op::RemoveObject {
                            object: s.address(n),
                        });
                    }
                });
            }
        });
        if let Some(object) = toggle {
            self.new_toggle(vec![object]);
        }
    }

    pub(super) fn console(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let area = egui::ScrollArea::both().auto_shrink(false);
        area.stick_to_bottom(true).show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (level, line) in &self.log {
                        ui.horizontal(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(egui::Vec2::splat(14.0), Sense::hover());
                            match level {
                                LogLevel::Warning => icons::WARN.paint(ui.painter(), r, p.warn),
                                LogLevel::Error => icons::ERROR.paint(ui.painter(), r, p.bad),
                                LogLevel::Info => {}
                            }
                            let info = *level == LogLevel::Info;
                            let color = if info { p.fg2 } else { p.fg };
                            let text = RichText::new(line).size(12.0).color(color);
                            ui.add(egui::Label::new(text).extend());
                        });
                    }
                });
        });
    }

    pub(super) fn materials(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        let area = egui::ScrollArea::both().auto_shrink(false);
        area.show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    let grid = egui::Grid::new("materials").num_columns(3);
                    grid.spacing(vec2(24.0, 4.0)).show(ui, |ui| {
                        for h in ["Material", "Queue", "Passes"] {
                            let text = RichText::new(h).size(12.0).family(semibold());
                            ui.label(text.color(p.mute));
                        }
                        ui.end_row();
                        for (name, queue, passes) in pr.scene.material_summary() {
                            for cell in [name, queue.to_string(), passes.to_string()] {
                                ui.label(RichText::new(cell).size(12.0).color(p.fg2));
                            }
                            ui.end_row();
                        }
                    });
                });
        });
    }
}

/// Rows of the hierarchy: open nodes depth-first, or every match of `filter`.
fn visible_rows(
    av: &import::avatar::Avatar,
    open: &std::collections::HashSet<usize>,
    filter: &str,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !filter.is_empty() {
        let f = filter.to_lowercase();
        for (i, n) in av.nodes.iter().enumerate() {
            if n.name.to_lowercase().contains(&f) {
                out.push((i, 0));
            }
        }
        return out;
    }
    let mut stack = vec![(0usize, 0usize)];
    while let Some((n, d)) = stack.pop() {
        out.push((n, d));
        if open.contains(&n) {
            for &c in av.nodes[n].children.iter().rev() {
                stack.push((c, d + 1));
            }
        }
    }
    out
}
