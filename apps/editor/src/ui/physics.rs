//! The PhysBones page: the avatar's PhysBones, colliders, contacts and constraints in a list,
//! the 3D view with their chains and sizes, and the inspector.

use avatar::{Component, Op};
use egui::{Align2, CornerRadius, FontId, Frame, Margin, RichText, Sense, Stroke, vec2};

use super::Editor;
use super::inspector::title;
use super::widgets::{elide, panel_header};
use crate::painter::Painter;
use crate::theme::semibold;

fn listed(c: &Component) -> bool {
    c.kind.starts_with("VRCPhysBone")
        || c.kind.starts_with("VRCContact")
        || c.kind.ends_with("Constraint")
}

impl Editor {
    pub(super) fn physbones_page(&mut self, ui: &mut egui::Ui, painter: &mut Painter) {
        let p = self.pal;
        let Some(pr) = self.project.as_deref() else {
            return;
        };
        let s = &pr.session;
        let av = s.avatar();
        let mut picked = None;
        let edits = &mut self.edits;
        let selected = self.scene.selected;
        let filter = &mut self.physics_filter;
        egui::Panel::left("physics")
            .exact_size(280.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                let all = s.components().iter().filter(|c| listed(c)).count();
                let count = format!("{all} components");
                panel_header(ui, &p, "PhysBones and contacts", &count);
                Frame::new().inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add(
                        egui::TextEdit::singleline(filter)
                            .hint_text("Filter…")
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(8, 5)),
                    );
                    match selected {
                        Some(n) => {
                            let to = format!("Add to {}", elide(&av.nodes[n].name, 24));
                            ui.menu_button(to, |ui| {
                                for (kind, _) in avatar::ADDABLE {
                                    if ui.button(title(kind)).clicked() {
                                        edits.push(Op::AddComponent {
                                            object: s.address(n),
                                            kind: kind.into(),
                                            fields: Default::default(),
                                        });
                                    }
                                }
                            });
                        }
                        None => {
                            ui.label(
                                RichText::new("Select an object to add a component to it.")
                                    .size(12.0)
                                    .color(p.mute),
                            );
                        }
                    }
                });
                let f = filter.to_lowercase();
                let mut rows: Vec<&Component> = s
                    .components()
                    .iter()
                    .map(|c| &**c)
                    .filter(|c| listed(c))
                    .filter(|c| {
                        av.nodes[c.node].name.to_lowercase().contains(&f)
                            || title(&c.kind).to_lowercase().contains(&f)
                    })
                    .collect();
                rows.sort_by_key(|c| (rank(&c.kind), c.node));
                if rows.is_empty() {
                    Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                        let text = if all == 0 {
                            "This avatar has no PhysBones or contacts."
                        } else {
                            "Nothing matches."
                        };
                        ui.label(RichText::new(text).size(12.0).color(p.mute));
                    });
                }
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    38.0,
                    rows.len(),
                    |ui, range| {
                        for c in &rows[range] {
                            let size = vec2(ui.available_width(), 38.0);
                            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                            let on = selected == Some(c.node);
                            if on || resp.hovered() {
                                let fill = if on { p.sel } else { p.bg4 };
                                let r = rect.shrink2(vec2(6.0, 1.0));
                                ui.painter().rect_filled(r, CornerRadius::same(4), fill);
                            }
                            let shown = c.enabled && av.active_in_hierarchy(c.node);
                            let dim = if shown { 1.0 } else { 0.5 };
                            let at = rect.left_center() + vec2(14.0, -8.0);
                            ui.painter().text(
                                at,
                                Align2::LEFT_CENTER,
                                elide(&av.nodes[c.node].name, 32),
                                FontId::new(12.0, semibold()),
                                if on { p.white } else { p.fg }.gamma_multiply(dim),
                            );
                            ui.painter().text(
                                at + vec2(0.0, 15.0),
                                Align2::LEFT_CENTER,
                                title(&c.kind),
                                FontId::proportional(11.0),
                                p.mute.gamma_multiply(dim),
                            );
                            if resp.clicked() {
                                picked = Some(c.node);
                            }
                        }
                    },
                );
            });
        if picked.is_some() {
            self.scene.selected = picked;
            self.scene.reveal = true;
        }
        self.inspector(ui);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.viewport))
            .show(ui, |ui| self.view(ui, ui.max_rect(), painter, true));
    }
}

fn rank(kind: &str) -> usize {
    ["VRCPhysBone", "VRCPhysBoneCollider"]
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(2)
}
