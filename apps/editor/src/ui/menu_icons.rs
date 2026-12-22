//! The action menu's own icons, drawn here from distances to simple shapes: white, a little
//! darker towards the bottom, on a square of [`SPAN`] units.

use std::collections::HashMap;

use egui::{Color32, ColorImage, TextureFilter, TextureHandle, TextureOptions, Vec2, vec2};

const SPAN: f32 = 128.0;
const PIXELS: usize = 256;
/// Badges sit in the lower right corner of their square.
const BADGE_CENTER: Vec2 = vec2(99.0, 99.0);
const BADGE_COLOR: [f32; 3] = [57.0, 60.0, 68.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// What a control without an icon shows.
    Person,
    Back,
    Home,
    /// The rings that follow the stick, gray to be tinted.
    Joystick,
    /// Arrows that circle what is on.
    Playing,
    /// Marks a value on a rim.
    Pointer,
    ToggleOff,
    ToggleOn,
    ButtonOff,
    ButtonOn,
    Folder,
    Axis,
    Radial,
}

/// A shape's color at the top and bottom of the icon, and its opacity.
struct Paint {
    top: [f32; 3],
    bottom: [f32; 3],
    alpha: f32,
}

impl Paint {
    fn gray(top: f32, bottom: f32) -> Paint {
        Paint {
            top: [top; 3],
            bottom: [bottom; 3],
            alpha: 1.0,
        }
    }
}

/// How far a point is outside a shape; negative inside.
type Distance = Box<dyn Fn(Vec2) -> f32>;

fn circle(center: Vec2, radius: f32) -> Distance {
    Box::new(move |p| (p - center).length() - radius)
}

fn ring(center: Vec2, radius: f32, width: f32) -> Distance {
    Box::new(move |p| ((p - center).length() - radius).abs() - width / 2.0)
}

fn to_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let (along, from) = (b - a, p - a);
    let length_sq = along.length_sq().max(f32::MIN_POSITIVE);
    let t = (from.dot(along) / length_sq).clamp(0.0, 1.0);
    (from - along * t).length()
}

fn bar(a: Vec2, b: Vec2, width: f32) -> Distance {
    Box::new(move |p| to_segment(p, a, b) - width / 2.0)
}

fn rounded_box(min: Vec2, max: Vec2, rounding: f32) -> Distance {
    let (center, half) = ((min + max) / 2.0, (max - min) / 2.0);
    Box::new(move |p| {
        let q = (p - center).abs() - half + Vec2::splat(rounding);
        q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - rounding
    })
}

fn polygon(corners: Vec<Vec2>, rounding: f32) -> Distance {
    Box::new(move |p| {
        let mut nearest = f32::INFINITY;
        let mut is_inside = false;
        let mut a = corners[corners.len() - 1];
        for &b in &corners {
            nearest = nearest.min(to_segment(p, a, b));
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                is_inside = !is_inside;
            }
            a = b;
        }
        let distance = if is_inside { -nearest } else { nearest };
        distance - rounding
    })
}

/// Part of a ring with round ends, clockwise from 12 o'clock.
fn arc(center: Vec2, radius: f32, width: f32, from: f32, to: f32) -> Distance {
    const STEPS: usize = 24;
    let points: Vec<Vec2> = (0..=STEPS)
        .map(|i| {
            let angle = (from + (to - from) * i as f32 / STEPS as f32).to_radians();
            center + vec2(angle.sin(), -angle.cos()) * radius
        })
        .collect();
    Box::new(move |p| {
        let parts = points.windows(2).map(|w| to_segment(p, w[0], w[1]));
        parts.fold(f32::INFINITY, f32::min) - width / 2.0
    })
}

fn union(parts: Vec<Distance>) -> Distance {
    Box::new(move |p| parts.iter().map(|d| d(p)).fold(f32::INFINITY, f32::min))
}

fn without(whole: Distance, hole: Distance) -> Distance {
    Box::new(move |p| whole(p).max(-hole(p)))
}

/// A shape turned by `quarters` right angles around `center`.
fn turned(shape: Distance, center: Vec2, quarters: usize) -> Distance {
    Box::new(move |p| {
        let turned = (0..quarters).fold(p - center, |q, _| vec2(q.y, -q.x));
        shape(center + turned)
    })
}

/// Points of a cubic curve, both ends included.
fn curve([a, b, c, d]: [Vec2; 4]) -> impl Iterator<Item = Vec2> {
    const STEPS: usize = 16;
    (0..=STEPS).map(move |i| {
        let t = i as f32 / STEPS as f32;
        let s = 1.0 - t;
        a * (s * s * s) + b * (3.0 * s * s * t) + c * (3.0 * s * t * t) + d * (t * t * t)
    })
}

/// An arrow to the left whose tail curls down.
fn return_arrow() -> Distance {
    let tail = vec2(88.0, 109.0);
    let above = [vec2(59.0, 44.0), vec2(96.0, 44.0), vec2(115.0, 74.0), tail];
    let below = [tail, vec2(98.0, 84.0), vec2(92.0, 68.0), vec2(59.0, 68.0)];
    let head = [vec2(59.0, 88.0), vec2(27.0, 56.0), vec2(59.0, 24.0)];
    let corners = head.into_iter().chain(curve(above)).chain(curve(below));
    polygon(corners.collect(), 0.0)
}

fn house() -> Distance {
    let roof = vec![vec2(9.0, 59.0), vec2(64.0, 5.0), vec2(119.0, 59.0)];
    union(vec![
        polygon(roof, 1.5),
        rounded_box(vec2(19.0, 50.0), vec2(109.0, 115.0), 2.0),
        rounded_box(vec2(23.0, 21.0), vec2(38.0, 60.0), 2.0),
    ])
}

fn person() -> Distance {
    union(vec![
        circle(vec2(64.0, 24.0), 10.0),
        rounded_box(vec2(53.5, 36.5), vec2(74.5, 78.0), 5.0),
        bar(vec2(53.0, 43.0), vec2(75.0, 43.0), 12.0),
        bar(vec2(51.0, 44.0), vec2(47.0, 68.0), 7.5),
        bar(vec2(77.0, 44.0), vec2(81.0, 68.0), 7.5),
        bar(vec2(58.5, 74.0), vec2(55.5, 109.0), 9.0),
        bar(vec2(69.5, 74.0), vec2(72.5, 109.0), 9.0),
    ])
}

fn circling_arrow() -> Distance {
    let head = vec![vec2(111.0, 17.0), vec2(111.0, 53.0), vec2(74.0, 53.0)];
    union(vec![
        arc(vec2(64.0, 64.0), 40.0, 13.0, -66.0, 40.0),
        polygon(head, 0.0),
    ])
}

fn play() -> Vec<Vec2> {
    let corners = [vec2(-9.0, -17.0), vec2(-9.0, 17.0), vec2(18.0, 0.0)];
    corners.map(|p| BADGE_CENTER + p).to_vec()
}

fn axis_arrow() -> Distance {
    let corners = [
        vec2(0.0, -24.0),
        vec2(7.5, -16.5),
        vec2(2.7, -16.5),
        vec2(2.7, -9.8),
        vec2(-2.7, -9.8),
        vec2(-2.7, -16.5),
        vec2(-7.5, -16.5),
    ];
    polygon(corners.map(|p| BADGE_CENTER + p).to_vec(), 0.4)
}

fn list() -> Distance {
    let rows = [-12.5, 0.0, 12.5].into_iter().flat_map(|y| {
        let cell = |left: f32, right: f32| {
            let min = BADGE_CENTER + vec2(left, y - 4.2);
            rounded_box(min, BADGE_CENTER + vec2(right, y + 4.2), 1.3)
        };
        [cell(-17.0, -8.5), cell(-4.2, 17.0)]
    });
    union(rows.collect())
}

fn turning_arrow() -> Distance {
    let head = [vec2(20.0, -18.0), vec2(20.0, -4.5), vec2(6.5, -4.5)];
    union(vec![
        arc(BADGE_CENTER, 18.0, 4.6, 100.0, 405.0),
        polygon(head.map(|p| BADGE_CENTER + p).to_vec(), 0.0),
    ])
}

/// What an icon consists of, from the back.
fn shapes(icon: Icon) -> Vec<(Distance, Paint)> {
    let middle = Vec2::splat(SPAN / 2.0);
    let white = || Paint::gray(255.0, 205.0);
    let on_badge = |shape: Distance, paint: Paint| {
        let disc = Paint {
            top: BADGE_COLOR,
            bottom: BADGE_COLOR,
            alpha: 1.0,
        };
        vec![(circle(BADGE_CENTER, 28.5), disc), (shape, paint)]
    };
    match icon {
        Icon::Person => vec![(person(), white())],
        Icon::Back => vec![(return_arrow(), white())],
        Icon::Home => vec![(without(house(), return_arrow()), white())],
        Icon::Joystick => {
            let rings = [17.5, 36.0, 52.0].map(|r| ring(middle, r, 4.0));
            vec![
                (circle(middle, 52.0), Paint::gray(130.0, 66.0)),
                (union(rings.into()), Paint::gray(210.0, 210.0)),
            ]
        }
        Icon::Playing => {
            let arrows = [0, 2].map(|quarters| turned(circling_arrow(), middle, quarters));
            let faint = Paint {
                alpha: 0.41,
                ..Paint::gray(255.0, 255.0)
            };
            vec![(union(arrows.into()), faint)]
        }
        Icon::Pointer => {
            let corners = vec![vec2(64.0, 40.0), vec2(93.0, 89.0), vec2(35.0, 89.0)];
            vec![
                (polygon(corners.clone(), 4.0), Paint::gray(250.0, 250.0)),
                (polygon(corners, 0.0), Paint::gray(205.0, 205.0)),
            ]
        }
        Icon::ToggleOff => on_badge(ring(BADGE_CENTER, 22.0, 6.2), Paint::gray(155.0, 135.0)),
        Icon::ToggleOn => {
            let on = vec![ring(BADGE_CENTER, 22.0, 6.2), circle(BADGE_CENTER, 15.0)];
            on_badge(union(on), white())
        }
        Icon::ButtonOff => {
            let triangle = polygon(play(), 0.0);
            on_badge(Box::new(move |p| triangle(p).abs() - 2.2), white())
        }
        Icon::ButtonOn => on_badge(polygon(play(), 2.0), white()),
        Icon::Folder => on_badge(list(), white()),
        Icon::Axis => {
            let arrows = (0..4).map(|quarters| turned(axis_arrow(), BADGE_CENTER, quarters));
            let parts = std::iter::once(circle(BADGE_CENTER, 7.5)).chain(arrows);
            on_badge(union(parts.collect()), white())
        }
        Icon::Radial => on_badge(turning_arrow(), white()),
    }
}

fn draw(icon: Icon) -> ColorImage {
    let shapes = shapes(icon);
    let unit = SPAN / PIXELS as f32;
    let pixel = |i: usize| {
        let p = (vec2((i % PIXELS) as f32, (i / PIXELS) as f32) + Vec2::splat(0.5)) * unit;
        let mut out = [0.0f32; 4];
        for (distance, paint) in &shapes {
            let alpha = (0.5 - distance(p) / unit).clamp(0.0, 1.0) * paint.alpha;
            for (c, out) in out.iter_mut().enumerate() {
                let color = match c {
                    3 => 255.0,
                    _ => egui::lerp(paint.top[c]..=paint.bottom[c], p.y / SPAN),
                };
                *out = *out * (1.0 - alpha) + color * alpha;
            }
        }
        let [r, g, b, a] = out.map(|v| v.round() as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    };
    let pixels = (0..PIXELS * PIXELS).map(pixel).collect();
    ColorImage::new([PIXELS; 2], pixels)
}

/// The icons drawn so far.
#[derive(Default)]
pub struct MenuIcons(HashMap<Icon, TextureHandle>);

impl MenuIcons {
    pub fn get(&mut self, ctx: &egui::Context, icon: Icon) -> egui::TextureId {
        let drawn = self.0.entry(icon).or_insert_with(|| {
            let options = TextureOptions {
                mipmap_mode: Some(TextureFilter::Linear),
                ..TextureOptions::LINEAR
            };
            ctx.load_texture(format!("action-menu-{icon:?}"), draw(icon), options)
        });
        drawn.id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(image: &ColorImage, x: f32, y: f32) -> u8 {
        let at = |v: f32| (v / SPAN * PIXELS as f32) as usize;
        image.pixels()[at(y) * PIXELS + at(x)].a()
    }

    #[test]
    fn the_house_has_the_arrow_cut_out() {
        let [house, arrow] = [Icon::Home, Icon::Back].map(draw);
        for (x, y, expected) in [(45.0, 56.0, (0, 255)), (30.0, 105.0, (255, 0))] {
            assert_eq!((alpha(&house, x, y), alpha(&arrow, x, y)), expected);
        }
    }

    #[test]
    fn badges_leave_the_icon_visible() {
        for icon in [Icon::ToggleOff, Icon::ButtonOn, Icon::Folder, Icon::Axis] {
            let image = draw(icon);
            assert_eq!(alpha(&image, 60.0, 60.0), 0, "{icon:?}");
            assert_eq!(alpha(&image, 99.0, 76.0), 255, "{icon:?}");
        }
    }

    #[test]
    fn the_arrows_mirror_each_other() {
        let image = draw(Icon::Playing);
        assert!(alpha(&image, 100.0, 45.0) > 0 && alpha(&image, 28.0, 83.0) > 0);
        assert_eq!(alpha(&image, 64.0, 64.0), 0);
    }
}
