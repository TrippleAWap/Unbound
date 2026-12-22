//! Move, rotate and scale handles over the selected object in the 3D viewport.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, Ui, Vec2, vec2};
use import::avatar::Avatar;
use renderer::math::{self, Mat4};
use renderer::pose::Pose;

use crate::viewport::Orbit;

type V3 = [f32; 3];

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tool {
    #[default]
    Move,
    Rotate,
    Scale,
}

/// A new value of the dragged part of the local transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Position(V3),
    Rotation([f32; 4]),
    Scale(V3),
}

/// X, Y and Z, in Unity's colors.
const COLORS: [Color32; 3] = [
    Color32::from_rgb(0xf0, 0x5a, 0x50),
    Color32::from_rgb(0x8c, 0xd1, 0x4b),
    Color32::from_rgb(0x4c, 0x8d, 0xff),
];
const HOT: Color32 = Color32::from_rgb(0xff, 0xd8, 0x4a);

/// Handle length and how close the pointer must come, in points.
const LENGTH: f32 = 84.0;
const REACH: f32 = 8.0;

/// An axis, or all of them (the scale handle's center).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    Axis(usize),
    All,
}

/// Where the object was when the drag began.
struct Drag {
    node: usize,
    handle: Handle,
    from: Pos2,
    at: Placement,
}

/// An object's placement in the world.
#[derive(Clone, Copy)]
struct Placement {
    origin: V3,
    axes: [V3; 3],
    parent: Mat4,
    parent_rotation: [f32; 4],
    rotation: [f32; 4],
    scale: V3,
}

#[derive(Default)]
pub struct Gizmo {
    pub tool: Tool,
    /// Handles along the object's own axes instead of the world's.
    pub local: bool,
    drag: Option<Drag>,
}

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|k| a[k] - b[k])
}

fn along(a: V3, d: V3, t: f32) -> V3 {
    std::array::from_fn(|k| a[k] + d[k] * t)
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How far along the line `o + t·d` it comes closest to a ray; both directions are unit
/// vectors. `None` when they are parallel.
fn closest(o: V3, d: V3, ray: (V3, V3)) -> Option<f32> {
    let w = sub(o, ray.0);
    let b = dot(d, ray.1);
    let den = 1.0 - b * b;
    (den > 1e-4).then(|| (b * dot(ray.1, w) - dot(d, w)) / den)
}

fn placement(av: &Avatar, pose: &Pose, n: usize, local: bool) -> Placement {
    let world = pose.world_matrices(av);
    let chain = std::iter::successors(av.nodes[n].parent, |&p| av.nodes[p].parent);
    let parent_rotation = chain.fold([0.0, 0.0, 0.0, 1.0], |q, p| math::qmul(pose.rotation[p], q));
    let rotation = pose.rotation[n];
    let q = math::qnorm(math::qmul(parent_rotation, rotation));
    let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let m = &world[n];
    Placement {
        origin: [m[0][3], m[1][3], m[2][3]],
        axes: if local {
            unit.map(|a| math::qrotate(q, a))
        } else {
            unit
        },
        parent: av.nodes[n].parent.map_or(math::IDENTITY, |p| world[p]),
        parent_rotation: math::qnorm(parent_rotation),
        rotation,
        scale: pose.scale[n],
    }
}

/// Points of the ring around `axis`.
fn ring(orbit: &Orbit, rect: Rect, p: &Placement, axis: usize, radius: f32) -> Vec<Pos2> {
    let (a, b) = (p.axes[(axis + 1) % 3], p.axes[(axis + 2) % 3]);
    (0..=48)
        .filter_map(|i| {
            let (s, c) = (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos();
            orbit.project(rect, along(along(p.origin, a, c * radius), b, s * radius))
        })
        .collect()
}

fn distance_to(points: &[Pos2], q: Pos2) -> f32 {
    points
        .windows(2)
        .map(|w| {
            let d = w[1] - w[0];
            let t = ((q - w[0]).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (q - (w[0] + d * t)).length()
        })
        .fold(f32::MAX, f32::min)
}

impl Drag {
    fn change(&self, tool: Tool, orbit: &Orbit, rect: Rect, now: Pos2) -> Option<Change> {
        let p = &self.at;
        match (tool, self.handle) {
            (Tool::Move, Handle::Axis(i)) => {
                let t = |q| closest(p.origin, p.axes[i], orbit.ray(rect, q));
                let world = along(p.origin, p.axes[i], t(now)? - t(self.from)?);
                Some(Change::Position(math::point(
                    &math::inverse(&p.parent),
                    world,
                )))
            }
            (Tool::Rotate, Handle::Axis(i)) => {
                let c = orbit.project(rect, p.origin)?;
                let (a, b) = (self.from - c, now - c);
                let turn = (a.x * b.y - a.y * b.x).atan2(a.dot(b));
                // Clockwise on screen is positive around an axis pointing away from the
                // viewer: Unity's world is left-handed.
                let away = dot(p.axes[i], sub(p.origin, orbit.camera().position)) > 0.0;
                let (s, c) = ((if away { -turn } else { turn }) / 2.0).sin_cos();
                let axis = p.axes[i];
                let q = [axis[0] * s, axis[1] * s, axis[2] * s, c];
                // The world turn seen from the parent.
                let local = math::qmul(
                    math::qconj(p.parent_rotation),
                    math::qmul(q, p.parent_rotation),
                );
                Some(Change::Rotation(math::qnorm(math::qmul(local, p.rotation))))
            }
            (Tool::Scale, Handle::Axis(i)) => {
                let c = orbit.project(rect, p.origin)?;
                let tip = orbit.project(rect, along(p.origin, p.axes[i], 0.01))?;
                let d = (tip - c).normalized();
                let k = 1.0 + (now - self.from).dot(d) / LENGTH;
                let mut scale = p.scale;
                scale[i] *= k.max(0.01);
                Some(Change::Scale(scale))
            }
            (Tool::Scale, Handle::All) => {
                let d = now - self.from;
                let k = (1.0 + (d.x - d.y) / 150.0).max(0.01);
                Some(Change::Scale(p.scale.map(|s| s * k)))
            }
            _ => None,
        }
    }
}

impl Gizmo {
    /// Draws the handles of node `n` and follows a drag. Returns whether the gizmo has the
    /// pointer, and the new local value while it is dragged.
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        orbit: &Orbit,
        av: &Avatar,
        pose: &Pose,
        n: usize,
    ) -> (bool, Option<Change>) {
        // An object is always scaled along its own axes.
        let p = placement(av, pose, n, self.local || self.tool == Tool::Scale);
        let Some(c) = orbit.project(rect, p.origin) else {
            self.drag = None;
            return (false, None);
        };
        let depth = dot(sub(p.origin, orbit.camera().position), orbit.basis().0);
        let per_point = 2.0 * depth * (orbit.fov.to_radians() / 2.0).tan() / rect.height();
        let reach = LENGTH * per_point;
        let shapes: Vec<(Handle, Vec<Pos2>)> = (0..3)
            .map(|i| {
                let points = match self.tool {
                    Tool::Rotate => ring(orbit, rect, &p, i, reach),
                    _ => orbit
                        .project(rect, along(p.origin, p.axes[i], reach))
                        .map_or(Vec::new(), |tip| vec![c, tip]),
                };
                (Handle::Axis(i), points)
            })
            .collect();

        let (pointer, pressed, down) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
            )
        });
        // Not through a window or menu over the viewport.
        let free = pointer.filter(|&q| {
            rect.contains(q) && ui.ctx().layer_id_at(q).is_none_or(|l| l == ui.layer_id())
        });
        let hot = free.and_then(|q| {
            if self.tool == Tool::Scale && (q - c).length() < REACH + 3.0 {
                return Some(Handle::All);
            }
            shapes
                .iter()
                .map(|(h, s)| (*h, distance_to(s, q)))
                .filter(|(_, d)| *d < REACH)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(h, _)| h)
        });
        if !down || self.drag.as_ref().is_some_and(|d| d.node != n) {
            self.drag = None;
        }
        if pressed && let (Some(handle), Some(from)) = (hot, free) {
            self.drag = Some(Drag {
                node: n,
                handle,
                from,
                at: p,
            });
        }
        let lit = self.drag.as_ref().map(|d| d.handle).or(hot);

        let painter = ui.painter_at(rect);
        for (h, points) in &shapes {
            let Handle::Axis(i) = *h else { continue };
            let color = if lit == Some(*h) { HOT } else { COLORS[i] };
            painter.add(egui::Shape::line(points.clone(), Stroke::new(2.5, color)));
            let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
                continue;
            };
            match self.tool {
                Tool::Move => {
                    let d = (b - a).normalized();
                    let side = Vec2::new(-d.y, d.x) * 5.0;
                    painter.add(egui::Shape::convex_polygon(
                        vec![b + d * 12.0, b + side, b - side],
                        color,
                        Stroke::NONE,
                    ));
                }
                Tool::Scale => {
                    painter.rect_filled(Rect::from_center_size(b, Vec2::splat(9.0)), 1.0, color);
                }
                Tool::Rotate => {}
            }
        }
        if self.tool == Tool::Scale {
            let color = if lit == Some(Handle::All) {
                HOT
            } else {
                Color32::from_gray(210)
            };
            painter.rect_filled(Rect::from_center_size(c, Vec2::splat(11.0)), 1.0, color);
        } else {
            painter.circle_filled(c, 3.0, Color32::from_gray(210));
        }

        let change = match (&self.drag, pointer) {
            // A press alone changes nothing.
            (Some(d), Some(now)) if now != d.from => d.change(self.tool, orbit, rect, now),
            _ => None,
        };
        if let Some(c) = change {
            let v = match c {
                Change::Position(v) | Change::Scale(v) => v,
                Change::Rotation(q) => renderer::uniforms::euler_from_quat(q),
            };
            painter.text(
                rect.center_bottom() - vec2(0.0, 34.0),
                Align2::CENTER_CENTER,
                format!("{:.3}  {:.3}  {:.3}", v[0], v[1], v[2]),
                FontId::monospace(12.0),
                HOT,
            );
        }
        (lit.is_some(), change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn rect() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 800.0))
    }

    /// The avatar's front, so world +X points left on screen.
    fn orbit() -> Orbit {
        Orbit {
            yaw: 180.0,
            pitch: 0.0,
            distance: 4.0,
            target: [0.0; 3],
            fov: 30.0,
        }
    }

    fn drag(handle: Handle, from: Pos2) -> Drag {
        Drag {
            node: 0,
            handle,
            from,
            at: Placement {
                origin: [0.0; 3],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                parent: math::IDENTITY,
                parent_rotation: [0.0, 0.0, 0.0, 1.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
            },
        }
    }

    #[test]
    fn moving_follows_the_pointer() {
        let o = orbit();
        let goal = [0.4, 0.0, 0.0];
        let to = o.project(rect(), goal).unwrap();
        let c = drag(Handle::Axis(0), rect().center()).change(Tool::Move, &o, rect(), to);
        let Some(Change::Position(p)) = c else {
            panic!("{c:?}")
        };
        assert!(sub(p, goal).iter().all(|d| d.abs() < 1e-3), "{p:?}");
    }

    #[test]
    fn turning_carries_a_point_with_the_pointer() {
        let o = orbit();
        // Around Z (towards the viewer): a point grabbed at +X ends where the pointer went.
        let on = |p| o.project(rect(), p).unwrap();
        let c = drag(Handle::Axis(2), on([0.5, 0.0, 0.0])).change(
            Tool::Rotate,
            &o,
            rect(),
            on([0.0, 0.5, 0.0]),
        );
        let Some(Change::Rotation(q)) = c else {
            panic!("{c:?}")
        };
        let p = math::qrotate(q, [0.5, 0.0, 0.0]);
        assert!((p[1] - 0.5).abs() < 1e-3 && p[0].abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn scaling_grows_outwards() {
        let o = orbit();
        let up = rect().center() - vec2(0.0, LENGTH);
        let c = drag(Handle::Axis(1), rect().center()).change(Tool::Scale, &o, rect(), up);
        assert_eq!(c, Some(Change::Scale([1.0, 2.0, 1.0])));
    }
}
