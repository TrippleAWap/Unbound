//! The 3D view with what lies over it: picking, the selection's outline and handles, PhysBone
//! chains and collider sizes, and the option chips.

use avatar::{Op, perf};
use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use import::avatar::Avatar;
use renderer::math;
use serde_json::Value;

use super::Editor;
use super::inspector::InspectorUi;
use super::widgets::{text_width, thousands};
use crate::gizmo::{Change, Tool};
use crate::painter::Painter;
use crate::project::Loaded;
use crate::theme::{Palette, size};
use crate::viewport::Orbit;

type V3 = [f32; 3];

const PHYSICS: Color32 = Color32::from_rgb(0xff, 0xb8, 0x4d);

/// What a click on a chip does.
#[derive(Clone, Copy, PartialEq)]
enum Chip {
    Play,
    AsBuilt,
    Tool(Tool),
    Local,
    Shadows,
    Frame,
}

impl Editor {
    /// Draws the avatar in `rect`. Clicks select objects, and the selected one gets handles
    /// (while the avatar's animators don't move it).
    pub(super) fn view(&mut self, ui: &mut Ui, rect: Rect, painter: &mut Painter) {
        let p = self.pal;
        let gpu = self.gpu.clone();
        let playing = self.playing();
        let Some(pr) = self.project.as_deref_mut() else {
            return;
        };
        self.viewport.simplify_moving = self.settings.simplify_moving;
        let view = &mut self.viewport;
        let response = view.show(ui, rect, painter, &gpu, &mut pr.scene, p.viewport);
        let (av, state) = (pr.shown().avatar(), &pr.live.state);
        let current = pr.live.current(av);
        let orbit = view.orbit.expect("shown");

        if current
            && !view.hold
            && response.clicked()
            && let Some(q) = response.interact_pointer_pos()
        {
            let (from, dir) = orbit.ray(rect, q);
            let hit = pr.scene.pick(av, state, from, dir);
            self.scene.selected = hit.and_then(|(r, _)| pr.edited_node(av.renderers[r].node));
            self.scene.reveal = hit.is_some();
        }

        let keys = !ui.ctx().egui_wants_keyboard_input();
        let pressed = |ui: &Ui, k| keys && ui.input(|i| i.modifiers.is_none() && i.key_pressed(k));
        let mut frame = pressed(ui, Key::F) || response.double_clicked();
        let selected = self.scene.selected.filter(|_| current);
        if let Some(n) = selected
            && let Some(shown) = pr.shown_node(n)
        {
            let overlay = ui.painter_at(rect);
            let bounds = bounds(pr, shown);
            if let Some((lo, hi)) = bounds {
                outline(&overlay, &orbit, rect, lo, hi, p.accent.gamma_multiply(0.7));
            }
            self.inspect.refresh(&pr.session, n);
            physics(&overlay, &orbit, rect, pr, &self.inspect);
            if std::mem::take(&mut frame) {
                let at = origin(pr, shown);
                let near = (at.map(|x| x - 0.1), at.map(|x| x + 0.1));
                let (lo, hi) = bounds.unwrap_or(near);
                self.viewport.frame(lo, hi);
            }
        }
        if frame {
            self.viewport.frame_all(&pr.scene);
        }
        self.viewport.hold = false;
        for (k, tool) in [
            (Key::W, Tool::Move),
            (Key::E, Tool::Rotate),
            (Key::R, Tool::Scale),
        ] {
            if pressed(ui, k) {
                self.gizmo.tool = tool;
                pr.show_as_built(false);
            }
        }
        if pressed(ui, Key::X) {
            self.gizmo.local = !self.gizmo.local;
        }
        if let Some(n) = selected.filter(|_| !playing && !pr.shows_built()) {
            let (av, pose) = (pr.session.avatar(), &pr.live.state.pose);
            let (has, change) = self.gizmo.show(ui, rect, &orbit, av, pose, n);
            self.viewport.hold = has;
            if let Some(c) = change {
                let (mut position, mut rotation, mut scale) = (None, None, None);
                match c {
                    Change::Position(v) => position = Some(v),
                    Change::Rotation(q) => rotation = Some(q),
                    Change::Scale(v) => scale = Some(v),
                }
                self.edits.live(Op::SetTransform {
                    object: pr.session.address(n),
                    position,
                    rotation,
                    scale,
                });
            }
        }

        // Options on the left, facts on the right.
        let shadows = self.viewport.lighting.shadows.is_some();
        let mut chips = Vec::new();
        chips.push((
            Chip::Play,
            if playing { "Stop" } else { "Play" },
            playing,
            "Run the avatar's animators on the values tried in Parameters and the action menu",
        ));
        let as_built = pr.shows_built();
        if pr.built.is_some() {
            chips.push((
                Chip::AsBuilt,
                "As built",
                as_built,
                "With Modular Avatar and VRCFury applied, as a build makes it. Off: as it is edited",
            ));
        }
        if !playing {
            let g = &self.gizmo;
            for (tool, name, help) in [
                (Tool::Move, "Move", "W"),
                (Tool::Rotate, "Rotate", "E"),
                (Tool::Scale, "Scale", "R"),
            ] {
                chips.push((Chip::Tool(tool), name, g.tool == tool && !as_built, help));
            }
            let axes = if g.local { "Local" } else { "World" };
            chips.push((Chip::Local, axes, false, "Handles' axes · X"));
        }
        chips.push((Chip::Shadows, "Shadows", shadows, ""));
        chips.push((
            Chip::Frame,
            "Frame",
            false,
            "The selection, or everything · F",
        ));
        let font = FontId::proportional(12.0);
        let (mut x, y) = (rect.left() + 8.0, rect.top() + 8.0);
        for (i, (chip, label, on, help)) in chips.into_iter().enumerate() {
            let w = text_width(ui, label, &font) + 14.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(w, size::CONTROL));
            let id = egui::Id::unique(("viewport chip", i));
            let mut resp = ui.interact(r, id, Sense::click());
            let fill = match (on, resp.hovered()) {
                (true, _) => p.sel,
                (_, true) => p.bg4,
                _ => p.bg1.gamma_multiply(0.85),
            };
            chip_box(ui, &p, r, fill);
            let color = if on { p.white } else { p.fg2 };
            let at = r.center();
            ui.painter()
                .text(at, Align2::CENTER_CENTER, label, font.clone(), color);
            if !help.is_empty() {
                resp = resp.on_hover_text(help);
            }
            if resp.clicked() {
                match chip {
                    Chip::Play => {
                        self.dock.space().play = !playing;
                        pr.show_as_built(true);
                    }
                    Chip::AsBuilt => pr.show_as_built(!as_built),
                    Chip::Tool(t) => {
                        self.gizmo.tool = t;
                        pr.show_as_built(false);
                    }
                    Chip::Local => self.gizmo.local = !self.gizmo.local,
                    Chip::Shadows => {
                        self.viewport.lighting.shadows = (!shadows).then(Default::default);
                        self.viewport.invalidate();
                    }
                    Chip::Frame => self.viewport.frame_all(&pr.scene),
                }
            }
            x += w + 4.0;
        }
        let facts = match pr.live.status() {
            Some(s) => s.to_string(),
            None => format!(
                "{} tris · {:.0} ms",
                thousands(pr.stat(perf::TRIANGLES)),
                self.viewport.last_render_ms()
            ),
        };
        let mono = FontId::monospace(11.0);
        let w = text_width(ui, &facts, &mono) + 16.0;
        let r = Rect::from_min_size(pos2(rect.right() - 8.0 - w, y), vec2(w, size::CONTROL));
        if r.left() > x {
            chip_box(ui, &p, r, p.bg1.gamma_multiply(0.85));
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, facts, mono, p.fg2);
        }
        let help = "Click to select · Drag to orbit · Shift or middle drag to pan · Scroll to zoom · Double-click to frame";
        let font = FontId::proportional(11.0);
        if text_width(ui, help, &font) + 24.0 < rect.width() {
            let at = rect.left_bottom() + vec2(8.0, -7.0);
            ui.painter()
                .text(at, Align2::LEFT_BOTTOM, help, font, p.mute);
        }
    }
}

fn chip_box(ui: &Ui, p: &Palette, r: Rect, fill: Color32) {
    let line = Stroke::new(1.0, p.line);
    ui.painter()
        .rect(r, CornerRadius::same(4), fill, line, StrokeKind::Inside);
}

/// World bounds of what the object and those below it show.
fn bounds(pr: &Loaded, n: usize) -> Option<(V3, V3)> {
    let av = pr.shown().avatar();
    let below = |mut m: usize| {
        while m != n {
            match av.nodes[m].parent {
                Some(p) => m = p,
                None => return false,
            }
        }
        true
    };
    pr.scene
        .renderer_bounds()
        .into_iter()
        .filter(|(r, lo, hi)| lo[0] <= hi[0] && below(av.renderers[*r].node))
        .map(|(_, lo, hi)| (lo, hi))
        .reduce(|a, b| {
            (
                std::array::from_fn(|k| a.0[k].min(b.0[k])),
                std::array::from_fn(|k| a.1[k].max(b.1[k])),
            )
        })
}

fn origin(pr: &Loaded, n: usize) -> V3 {
    let m = &pr.live.state.pose.world_matrices(pr.shown().avatar())[n];
    [m[0][3], m[1][3], m[2][3]]
}

fn line(painter: &egui::Painter, o: &Orbit, rect: Rect, a: V3, b: V3, stroke: Stroke) {
    if let (Some(a), Some(b)) = (o.project(rect, a), o.project(rect, b)) {
        painter.line_segment([a, b], stroke);
    }
}

fn outline(painter: &egui::Painter, o: &Orbit, rect: Rect, lo: V3, hi: V3, color: Color32) {
    let corner = |i: usize| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] });
    for i in 0..8usize {
        for k in 0..3 {
            if i >> k & 1 == 0 {
                let s = Stroke::new(1.0, color);
                line(painter, o, rect, corner(i), corner(i | 1 << k), s);
            }
        }
    }
}

/// The selected object's PhysBone chain and the size of its colliders and contacts.
fn physics(painter: &egui::Painter, o: &Orbit, rect: Rect, pr: &Loaded, st: &InspectorUi) {
    let s = &pr.session;
    let av = pr.shown().avatar();
    let mut world = None;
    for (id, fields) in &st.fields {
        let Ok(c) = s.component(*id) else { continue };
        let physbone = c.kind == "VRCPhysBone";
        if !physbone && c.kind != "VRCPhysBoneCollider" && !c.kind.starts_with("VRCContact") {
            continue;
        }
        let value = |name: &str| fields.iter().find(|f| f.name == name).map(|f| &f.value);
        let number = |name: &str| value(name).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let root = value("rootTransform")
            .and_then(|v| v["object"].as_str())
            .and_then(|a| s.find_object(a).ok())
            .unwrap_or(c.node);
        let Some(root) = pr.shown_node(root) else {
            continue;
        };
        let world = world.get_or_insert_with(|| pr.live.state.pose.world_matrices(av));
        let at = |n: usize| [world[n][0][3], world[n][1][3], world[n][2][3]];
        // VRChat scales radii by the transform's largest axis.
        let size = |n: usize| {
            let axis = |k: usize| (0..3).map(|r| world[n][r][k].powi(2)).sum::<f32>().sqrt();
            axis(0).max(axis(1)).max(axis(2))
        };
        if physbone {
            for (a, b) in chain(av, root) {
                line(painter, o, rect, at(a), at(b), Stroke::new(2.0, PHYSICS));
                sphere(painter, o, rect, at(b), number("radius") * size(b));
            }
            continue;
        }
        let part = |k: &str| {
            let v = value("position").and_then(|v| v[k].as_f64());
            v.unwrap_or(0.0) as f32
        };
        let center = math::point(&world[root], [part("x"), part("y"), part("z")]);
        let radius = number("radius") * size(root);
        let q = value("rotation").map_or([0.0, 0.0, 0.0, 1.0], |v| {
            ["x", "y", "z", "w"].map(|k| v[k].as_f64().unwrap_or(0.0) as f32)
        });
        // Capsules run along their local Y; the height includes both caps.
        let half = (number("height") * size(root) / 2.0 - radius).max(0.0);
        if number("shapeType") == 1.0 && half > 0.0 {
            let up = math::qrotate(q, [0.0, 1.0, 0.0]);
            let tip = math::point(
                &world[root],
                [part("x") + up[0], part("y") + up[1], part("z") + up[2]],
            );
            let d: V3 = std::array::from_fn(|k| tip[k] - center[k]);
            let len = d.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
            let end = |t: f32| std::array::from_fn(|k| center[k] + d[k] / len * t);
            let (a, b): (V3, V3) = (end(-half), end(half));
            sphere(painter, o, rect, a, radius);
            sphere(painter, o, rect, b, radius);
            line(painter, o, rect, a, b, Stroke::new(1.0, PHYSICS));
        } else {
            sphere(painter, o, rect, center, radius);
        }
    }
}

/// Parent and child of every bone below `root`.
fn chain(av: &Avatar, root: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        for &c in &av.nodes[n].children {
            out.push((n, c));
            stack.push(c);
        }
    }
    out
}

fn sphere(painter: &egui::Painter, o: &Orbit, rect: Rect, c: V3, r: f32) {
    let (_, right, _) = o.basis();
    let rim = std::array::from_fn(|k| c[k] + right[k] * r);
    if r > 0.0
        && let (Some(c), Some(rim)) = (o.project(rect, c), o.project(rect, rim))
    {
        painter.add(Shape::circle_stroke(
            c,
            (rim - c).length(),
            Stroke::new(1.0, PHYSICS),
        ));
    }
}
