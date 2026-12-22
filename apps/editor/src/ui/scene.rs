//! The Scene page: hierarchy on the left, inspector on the right, the console and materials
//! dock below, the 3D viewport in the middle (mockup F1).

use avatar::Op;
use egui::{Align2, CornerRadius, FontId, Frame, Margin, Rect, RichText, Sense, Stroke, vec2};

use super::widgets::{self, panel_header, short_count};
use super::{Dock, Editor, LogLevel};
use crate::icons;
use crate::painter::Painter;
use crate::project::node_triangles;
use crate::theme::semibold;

impl Editor {
    pub(super) fn scene_page(&mut self, ui: &mut egui::Ui, painter: &mut Painter) {
        let p = self.pal;
        if self.project.is_none() {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.viewport))
                .show(ui, |ui| self.loading_state(ui));
            return;
        }
        self.hierarchy(ui);
        self.inspector(ui);
        self.dock(ui);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.viewport))
            .show(ui, |ui| self.view(ui, ui.max_rect(), painter, true));
    }

    /// Shown in the viewport while an avatar opens (or when none is).
    fn loading_state(&mut self, ui: &mut egui::Ui) {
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
                        RichText::new("Drop a .unitypackage here or press Ctrl+O")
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

    fn hierarchy(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        let (s, av) = (&pr.session, pr.avatar());
        let mut toggle = None;
        egui::Panel::left("hierarchy")
            .exact_size(240.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                panel_header(ui, &p, "Hierarchy", &format!("{} objects", av.nodes.len()));
                Frame::new().inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.scene.filter)
                            .hint_text("Filter…")
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(8, 5)),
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
                    let above = i as f32 * 24.0 - ui.available_height() / 2.0;
                    area = area.vertical_scroll_offset(above.max(0.0));
                }
                area.show_rows(ui, 24.0, rows.len(), |ui, range| {
                    for &(n, depth) in &rows[range] {
                        let node = &av.nodes[n];
                        let (rect, resp) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                        let rect = rect.shrink2(vec2(6.0, 0.0));
                        let on = self.scene.selected == Some(n);
                        if on {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), p.sel);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), p.bg4);
                        }
                        let x = rect.left() + 6.0 + depth as f32 * 14.0;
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
                            if n != 0 && ui.button("Delete").clicked() {
                                self.edits.push(Op::RemoveObject {
                                    object: s.address(n),
                                });
                            }
                        });
                    }
                });
            });
        if let Some(object) = toggle {
            self.new_toggle(vec![object]);
        }
    }

    fn dock(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        egui::Panel::bottom("dock")
            .exact_size(170.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                // Tabs in a header row.
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                ui.painter()
                    .hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0, p.line));
                let mut x = row.left() + 12.0;
                for (tab, label) in [(Dock::Console, "CONSOLE"), (Dock::Materials, "MATERIALS")] {
                    let font = FontId::new(11.0, semibold());
                    let w = widgets::text_width(ui, label, &font);
                    let r = Rect::from_min_size(egui::pos2(x, row.top()), vec2(w, row.height()));
                    let resp =
                        ui.interact(r, egui::Id::unique(("dock tab", label)), Sense::click());
                    let color = if self.scene.dock == tab {
                        p.white
                    } else {
                        p.mute
                    };
                    ui.painter()
                        .text(r.left_center(), Align2::LEFT_CENTER, label, font, color);
                    if resp.clicked() {
                        self.scene.dock = tab;
                    }
                    x += w + 16.0;
                }
                match self.scene.dock {
                    Dock::Console => {
                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                Frame::new().inner_margin(Margin::symmetric(12, 8)).show(
                                    ui,
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        for (level, line) in &self.log {
                                            ui.horizontal(|ui| {
                                                let (r, _) = ui.allocate_exact_size(
                                                    egui::Vec2::splat(14.0),
                                                    Sense::hover(),
                                                );
                                                match level {
                                                    LogLevel::Warning => {
                                                        icons::WARN.paint(ui.painter(), r, p.warn)
                                                    }
                                                    LogLevel::Error => {
                                                        icons::ERROR.paint(ui.painter(), r, p.bad)
                                                    }
                                                    LogLevel::Info => {}
                                                }
                                                ui.label(RichText::new(line).size(12.0).color(
                                                    if *level == LogLevel::Info {
                                                        p.fg2
                                                    } else {
                                                        p.fg
                                                    },
                                                ));
                                            });
                                        }
                                    },
                                );
                            });
                    }
                    Dock::Materials => {
                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| {
                                Frame::new().inner_margin(Margin::symmetric(12, 8)).show(
                                    ui,
                                    |ui| {
                                        egui::Grid::new("materials")
                                            .num_columns(3)
                                            .spacing(vec2(24.0, 4.0))
                                            .show(ui, |ui| {
                                                for h in ["Material", "Queue", "Passes"] {
                                                    ui.label(
                                                        RichText::new(h)
                                                            .size(12.0)
                                                            .family(semibold())
                                                            .color(p.mute),
                                                    );
                                                }
                                                ui.end_row();
                                                for (name, queue, passes) in
                                                    pr.scene.material_summary()
                                                {
                                                    ui.label(
                                                        RichText::new(name).size(12.0).color(p.fg2),
                                                    );
                                                    ui.label(
                                                        RichText::new(queue.to_string())
                                                            .size(12.0)
                                                            .color(p.fg2),
                                                    );
                                                    ui.label(
                                                        RichText::new(passes.to_string())
                                                            .size(12.0)
                                                            .color(p.fg2),
                                                    );
                                                    ui.end_row();
                                                }
                                            });
                                    },
                                );
                            });
                    }
                }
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
