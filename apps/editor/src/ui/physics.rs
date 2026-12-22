//! The PhysBones panel: the avatar's PhysBones, colliders, contacts and constraints in a list.
//! The 3D view draws the selected ones' chains and sizes.

use avatar::{Component, Op};
use egui::{Align2, CornerRadius, FontId, Frame, Margin, RichText, Sense, vec2};

use super::Editor;
use super::inspector::title;
use super::widgets::elide;
use crate::theme::{semibold, size};

fn listed(c: &Component) -> bool {
    c.kind.starts_with("VRCPhysBone")
        || c.kind.starts_with("VRCContact")
        || c.kind.ends_with("Constraint")
}

impl Editor {
    pub(super) fn physics_list(&mut self, ui: &mut egui::Ui) {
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
        let all = s.components().iter().filter(|c| listed(c)).count();
        Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text(format!("Filter {all} components…"))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(6, 3)),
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
                                    id: None,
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
            Frame::new()
                .inner_margin(Margin::same(size::PAD))
                .show(ui, |ui| {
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
            32.0,
            rows.len(),
            |ui, range| {
                for c in &rows[range] {
                    let size = vec2(ui.available_width(), 32.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    let on = selected == Some(c.node);
                    if on || resp.hovered() {
                        let fill = if on { p.sel } else { p.bg4 };
                        let r = rect.shrink2(vec2(6.0, 1.0));
                        ui.painter().rect_filled(r, CornerRadius::same(4), fill);
                    }
                    let shown = c.enabled && av.active_in_hierarchy(c.node);
                    let dim = if shown { 1.0 } else { 0.5 };
                    let at = rect.left_center() + vec2(12.0, -7.0);
                    ui.painter().text(
                        at,
                        Align2::LEFT_CENTER,
                        elide(&av.nodes[c.node].name, 32),
                        FontId::new(12.0, semibold()),
                        if on { p.white } else { p.fg }.gamma_multiply(dim),
                    );
                    ui.painter().text(
                        at + vec2(0.0, 13.0),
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
        if picked.is_some() {
            self.scene.selected = picked;
            self.scene.reveal = true;
        }
    }
}

fn rank(kind: &str) -> usize {
    ["VRCPhysBone", "VRCPhysBoneCollider"]
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(2)
}
