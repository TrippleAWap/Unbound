//! The Scene page: hierarchy on the left, inspector on the right, the console and materials
//! dock below, the 3D viewport in the middle (mockup F1).

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, Sense,
    Stroke, vec2,
};

use super::widgets::{self, kv, panel_header, short_count, thousands};
use super::{Dock, Editor, LogLevel};
use crate::icons;
use crate::painter::Painter;
use crate::project::{Loaded, node_triangles};
use crate::theme::{Palette, semibold};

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
        let pr = self.project.as_mut().expect("checked");
        let gpu = self.gpu.clone();
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.viewport))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                self.viewport.simplify_moving = self.settings.simplify_moving;
                self.viewport.show(ui, rect, painter, &gpu, &mut pr.scene, p.viewport);
                // Overlay: view options on the left, facts on the right.
                let mut x = rect.left() + 12.0;
                let y = rect.top() + 12.0;
                let shadows = self.viewport.lighting.shadows.is_some();
                let chips = [
                    ("Perspective".to_string(), false),
                    (format!("Shadows: {}", if shadows { "on" } else { "off" }), true),
                    ("Frame (F)".to_string(), true),
                ];
                for (i, (label, clickable)) in chips.into_iter().enumerate() {
                    let font = FontId::proportional(12.0);
                    let w = widgets::text_width(ui, &label, &font) + 16.0;
                    let r = Rect::from_min_size(egui::pos2(x, y), vec2(w, 24.0));
                    let resp = ui.interact(r, egui::Id::unique(("viewport chip", i)), if clickable { Sense::click() } else { Sense::hover() });
                    let fill = if resp.hovered() && clickable { p.bg4 } else { p.bg1.gamma_multiply(0.85) };
                    ui.painter().rect(r, CornerRadius::same(4), fill, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, &label, font, p.fg2);
                    if resp.clicked() {
                        match i {
                            1 => {
                                self.viewport.lighting.shadows = if shadows { None } else { Some(Default::default()) };
                                self.viewport.invalidate();
                            }
                            2 => self.viewport.frame_all(&pr.scene),
                            _ => {}
                        }
                    }
                    x += w + 6.0;
                }
                let facts = format!(
                    "{} tris · {} materials · {:.0} ms",
                    thousands(pr.stats.triangles),
                    pr.avatar.materials.len(),
                    self.viewport.last_render_ms()
                );
                let font = FontId::monospace(11.0);
                let w = widgets::text_width(ui, &facts, &font) + 16.0;
                let r = Rect::from_min_size(egui::pos2(rect.right() - 12.0 - w, y), vec2(w, 24.0));
                ui.painter().rect(r, CornerRadius::same(4), p.bg1.gamma_multiply(0.85), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, facts, font, p.fg2);
                ui.painter().text(
                    rect.left_bottom() + vec2(12.0, -10.0),
                    Align2::LEFT_BOTTOM,
                    "Drag to orbit · Shift or middle drag to pan · Scroll to zoom · Double-click to frame",
                    FontId::proportional(11.0),
                    p.mute,
                );
            });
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
                }
            });
        });
    }

    fn hierarchy(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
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
                panel_header(
                    ui,
                    &p,
                    "Hierarchy",
                    &format!("{} objects", pr.avatar.nodes.len()),
                );
                Frame::new().inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.scene.filter)
                            .hint_text("Filter…")
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(8, 5)),
                    );
                });
                let rows = visible_rows(&pr.avatar, &self.scene.open, &self.scene.filter);
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    24.0,
                    rows.len(),
                    |ui, range| {
                        for &(n, depth) in &rows[range] {
                            let node = &pr.avatar.nodes[n];
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 24.0),
                                Sense::click(),
                            );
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
                            let active = pr.avatar.active_in_hierarchy(n);
                            let color = match (on, active) {
                                (true, _) => p.white,
                                (false, true) => p.fg2,
                                (false, false) => p.mute.gamma_multiply(0.7),
                            };
                            // Long names are clipped short of the triangle count.
                            let tris = node_triangles(&pr.avatar, n);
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
                            } else if resp.clicked() {
                                self.scene.selected = Some(n);
                            }
                        }
                    },
                );
            });
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let p = self.pal;
        let Some(pr) = &self.project else { return };
        egui::Panel::right("inspector")
            .exact_size(300.0)
            .resizable(false)
            .frame(Frame::new().fill(p.bg2))
            .show_separator_line(false)
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter()
                    .vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, p.line));
                ui.spacing_mut().item_spacing.y = 0.0;
                let Some(n) = self.scene.selected else {
                    panel_header(ui, &p, "Inspector", "");
                    Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.label(RichText::new("Select an object in the hierarchy.").color(p.mute));
                    });
                    return;
                };
                let node = &pr.avatar.nodes[n];
                panel_header(ui, &p, "Inspector", &node.name);
                let renderer = pr.avatar.renderers.iter().find(|r| r.node == n);
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        section(ui, &p, |ui| {
                            ui.label(
                                RichText::new(&node.name)
                                    .family(semibold())
                                    .size(14.0)
                                    .color(p.fg),
                            );
                            let comps = 1 + usize::from(renderer.is_some());
                            let state = if pr.avatar.active_in_hierarchy(n) {
                                ""
                            } else {
                                " · inactive"
                            };
                            ui.label(
                                RichText::new(format!("{comps} components{state}"))
                                    .size(12.0)
                                    .color(p.mute),
                            );
                        });
                        let open = component(ui, &p, &mut self.scene.collapsed, "Transform", "");
                        if open {
                            body(ui, |ui| {
                                kv(ui, &p, "Position", mono(&p, vec3(node.position)));
                                kv(
                                    ui,
                                    &p,
                                    "Rotation",
                                    mono(&p, vec3(euler_from_quat(node.rotation))),
                                );
                                kv(ui, &p, "Scale", mono(&p, vec3(node.scale)));
                            });
                        }
                        if let Some(r) = renderer {
                            let mesh = r.mesh.as_ref().and_then(|(g, _)| pr.avatar.meshes.get(g));
                            let tris = mesh.map_or(0, |m| m.indices.len() / 3);
                            if component(
                                ui,
                                &p,
                                &mut self.scene.collapsed,
                                "Skinned Mesh Renderer",
                                &format!("{} tris", thousands(tris)),
                            ) {
                                body(ui, |ui| {
                                    kv(
                                        ui,
                                        &p,
                                        "Mesh",
                                        mesh.map_or("missing".into(), |m| m.name.clone()),
                                    );
                                    let root = r.root_bone.map_or("none".to_string(), |b| {
                                        pr.avatar.nodes[b].name.clone()
                                    });
                                    kv(ui, &p, "Root bone", root);
                                    kv(ui, &p, "Bones", r.bones.len().to_string());
                                    let set =
                                        r.blend_shape_weights.iter().filter(|w| **w != 0.0).count();
                                    kv(
                                        ui,
                                        &p,
                                        "Blend shapes",
                                        format!("{} · {set} set", r.blend_shape_weights.len()),
                                    );
                                    kv(ui, &p, "Enabled", if r.enabled { "yes" } else { "no" });
                                });
                            }
                            for (slot, g) in r.materials.iter().enumerate() {
                                let Some(g) = g else { continue };
                                let Some(m) = pr.avatar.materials.get(g) else {
                                    continue;
                                };
                                let shader = m
                                    .shader
                                    .as_ref()
                                    .map_or("none".into(), |s| asset_name(pr, s));
                                let title = format!("Material {slot} · {}", m.material.name);
                                if component(ui, &p, &mut self.scene.collapsed, &title, &shader) {
                                    body(ui, |ui| material_rows(ui, &p, pr, m));
                                }
                            }
                        }
                    });
            });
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

fn section(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui)) {
    let r = Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui);
    });
    let rect = r.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
}

/// A component header (34 px); returns whether it is expanded.
fn component(
    ui: &mut egui::Ui,
    p: &Palette,
    collapsed: &mut std::collections::HashSet<String>,
    title: &str,
    right: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let open = !collapsed.contains(title);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bg3);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, p.line),
    );
    let chev = Rect::from_center_size(
        egui::pos2(rect.left() + 17.0, rect.center().y),
        egui::Vec2::splat(10.0),
    );
    (if open {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    })
    .paint(ui.painter(), chev, p.mute);
    let right_w = if right.is_empty() {
        0.0
    } else {
        widgets::text_width(ui, right, &FontId::proportional(12.0)) + 12.0
    };
    let title_rect = Rect::from_min_max(
        egui::pos2(rect.left() + 30.0, rect.top()),
        egui::pos2(rect.right() - 12.0 - right_w, rect.bottom()),
    );
    let galley = ui.painter().layout(
        title.to_string(),
        FontId::new(13.0, semibold()),
        p.fg,
        title_rect.width(),
    );
    let galley = if galley.rows.len() > 1 {
        ui.painter()
            .layout_no_wrap(elide(title, 34), FontId::new(13.0, semibold()), p.fg)
    } else {
        galley
    };
    ui.painter().with_clip_rect(title_rect).galley(
        egui::pos2(title_rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        p.fg,
    );
    ui.painter().text(
        rect.right_center() - vec2(12.0, 0.0),
        Align2::RIGHT_CENTER,
        right,
        FontId::proportional(12.0),
        p.mute,
    );
    if resp.clicked() {
        if open {
            collapsed.insert(title.to_string());
        } else {
            collapsed.remove(title);
        }
    }
    open
}

fn body(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .inner_margin(Margin {
            left: 30,
            right: 12,
            top: 10,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
}

fn material_rows(ui: &mut egui::Ui, p: &Palette, pr: &Loaded, m: &import::avatar::MaterialAsset) {
    let mat = &m.material;
    if let Some((_, c)) = mat.colors.iter().find(|(k, _)| k == "_Color") {
        let rgb = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Main color").color(p.fg2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]))
                        .family(egui::FontFamily::Monospace)
                        .color(p.fg),
                );
                let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
                ui.painter().rect(
                    r,
                    CornerRadius::same(3),
                    Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                    Stroke::new(1.0, p.line2),
                    egui::StrokeKind::Inside,
                );
            });
        });
    }
    if let Some(g) = m.textures.get("_MainTex") {
        kv(ui, p, "Main texture", asset_name(pr, g));
    }
    kv(
        ui,
        p,
        "Render queue",
        if mat.custom_render_queue < 0 {
            "from shader".to_string()
        } else {
            mat.custom_render_queue.to_string()
        },
    );
    kv(ui, p, "Keywords", mat.valid_keywords.len().to_string());
}

/// A package asset's file name, by GUID.
fn asset_name(pr: &Loaded, guid: &str) -> String {
    pr.project
        .assets
        .get(guid)
        .map(|a| a.path.rsplit('/').next().unwrap_or(&a.path).to_string())
        .unwrap_or_else(|| "built-in".into())
}

fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

fn mono(p: &Palette, s: String) -> RichText {
    RichText::new(s)
        .family(egui::FontFamily::Monospace)
        .color(p.fg)
}

fn vec3(v: [f32; 3]) -> String {
    format!("{:.3}  {:.3}  {:.3}", v[0], v[1], v[2])
}

/// Unity's `Quaternion.eulerAngles` (Z, X, Y order), in degrees.
fn euler_from_quat(q: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let sx = (2.0 * (w * x - y * z)).clamp(-1.0, 1.0);
    let ex = sx.asin();
    let ey = (2.0 * (w * y + x * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let ez = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (x * x + z * z));
    [ex, ey, ez].map(|a| {
        let d = a.to_degrees();
        if d.abs() < 0.0005 { 0.0 } else { d }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use renderer::uniforms::euler_deg;

    #[test]
    fn euler_round_trips_unity_order() {
        for e in [
            [10.0, 20.0, 30.0],
            [-45.0, 170.0, 5.0],
            [0.0, -90.0, 0.0],
            [80.0, 0.0, -60.0],
        ] {
            let back = euler_from_quat(euler_deg(e));
            for k in 0..3 {
                assert!((back[k] - e[k]).abs() < 0.01, "{e:?} -> {back:?}");
            }
        }
    }
}
