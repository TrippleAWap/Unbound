//! Line icons, drawn as strokes from the same SVG geometry the mockups use
//! (`docs/design/editor-mockups/A-final`), plus the Unbound mark
//! (`docs/design/identity/unbound/mark.svg`).

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// One piece of an icon, in its own view box units.
#[derive(Clone, Copy)]
pub enum Part {
    /// SVG path data: M L H V C A Z, absolute or relative.
    Path(&'static str),
    Circle(f32, f32, f32),
    /// x, y, width, height, corner radius.
    Rect(f32, f32, f32, f32, f32),
}

/// An icon: parts on a square view box of `size` units, stroked `stroke` units wide.
pub struct Icon {
    pub size: f32,
    pub stroke: f32,
    pub parts: &'static [Part],
}

use Part::*;

pub const HOME: Icon = rail(&[Path("M4 11l8-7 8 7v9H4z"), Path("M10 20v-6h4v6")]);
pub const SCENE: Icon = rail(&[
    Path("M12 3l8 4.5v9L12 21l-8-4.5v-9z"),
    Path("M12 12l8-4.5M12 12v9M12 12L4 7.5"),
]);
pub const TOGGLES: Icon = rail(&[Circle(12.0, 12.0, 8.0), Path("M12 4v16M4 12h16")]);
pub const PHYSBONES: Icon = rail(&[
    Path("M6 4c0 6 12 6 12 12M18 16v4"),
    Circle(6.0, 4.0, 1.5),
    Circle(12.0, 10.0, 1.5),
    Circle(18.0, 16.0, 1.5),
]);
pub const ANIMATOR: Icon = rail(&[
    Rect(3.0, 5.0, 7.0, 5.0, 1.0),
    Rect(14.0, 14.0, 7.0, 5.0, 1.0),
    Path("M10 7.5h3a2 2 0 012 2V14"),
]);
pub const BUILD: Icon = rail(&[Path(
    "M12 16V4M7 9l5-5 5 5M4 16v3a1 1 0 001 1h14a1 1 0 001-1v-3",
)]);
/// A gear: eight teeth and a hub.
pub const SETTINGS: Icon = rail(&[
    Circle(12.0, 12.0, 3.0),
    Path(
        "M10.56 4.74L10.67 2.09L13.33 2.09L13.44 4.74L16.11 5.85L18.07 4.05L19.95 5.93L18.15 7.89L19.26 10.56L21.91 10.67L21.91 13.33L19.26 13.44L18.15 16.11L19.95 18.07L18.07 19.95L16.11 18.15L13.44 19.26L13.33 21.91L10.67 21.91L10.56 19.26L7.89 18.15L5.93 19.95L4.05 18.07L5.85 16.11L4.74 13.44L2.09 13.33L2.09 10.67L4.74 10.56L5.85 7.89L4.05 5.93L5.93 4.05L7.89 5.85Z",
    ),
]);

pub const WARN: Icon = small(&[Path("M8 2.5l6 11H2z"), Path("M8 7v3M8 11.8v.2")]);
pub const ERROR: Icon = small(&[
    Circle(8.0, 8.0, 6.0),
    Path("M5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4"),
]);
pub const CHECK: Icon = small(&[Path("M3 8.5l3 3 7-7")]);
pub const CHEVRON_RIGHT: Icon = small(&[Path("M6 4l4 4-4 4")]);
pub const CHEVRON_DOWN: Icon = small(&[Path("M4 6l4 4 4-4")]);

/// Windows caption buttons (10-unit glyphs, 1 px strokes).
pub const MINIMIZE: Icon = caption(&[Path("M0 5h10")]);
pub const MAXIMIZE: Icon = caption(&[Rect(0.5, 0.5, 9.0, 9.0, 1.5)]);
pub const RESTORE: Icon = caption(&[
    Rect(0.5, 2.5, 7.0, 7.0, 1.2),
    Path("M2.5 2.5V1.8A1.3 1.3 0 013.8 .5h4.4A1.3 1.3 0 019.5 1.8v4.4A1.3 1.3 0 018.2 7.5H7.5"),
]);
pub const CLOSE: Icon = caption(&[Path("M0 0l10 10M10 0L0 10")]);

/// The Unbound mark: a closed chain link and an open one knocked off its axis.
pub const MARK: Icon = Icon {
    size: 48.0,
    stroke: 4.0,
    parts: &[
        Rect(4.0, 18.0, 24.0, 14.0, 7.0),
        Path("M30.09 18.02L35.43 16.69A7 7 0 0 1 38.81 30.28L33.48 31.61"),
    ],
};

const fn rail(parts: &'static [Part]) -> Icon {
    Icon {
        size: 24.0,
        stroke: 1.8,
        parts,
    }
}
const fn small(parts: &'static [Part]) -> Icon {
    Icon {
        size: 16.0,
        stroke: 1.5,
        parts,
    }
}
const fn caption(parts: &'static [Part]) -> Icon {
    Icon {
        size: 10.0,
        stroke: 1.0,
        parts,
    }
}

impl Icon {
    /// Draws the icon to fill `rect` (its view box scaled uniformly, centered).
    pub fn paint(&self, painter: &Painter, rect: Rect, color: Color32) {
        let scale = rect.width().min(rect.height()) / self.size;
        let origin = rect.center() - vec2(self.size, self.size) * scale / 2.0;
        let map = |x: f32, y: f32| origin + vec2(x, y) * scale;
        // Caption glyphs stay 1 physical-ish pixel; others scale with the icon.
        let width = if self.size <= 10.0 {
            1.0
        } else {
            self.stroke * scale
        };
        let stroke = Stroke::new(width, color);
        for part in self.parts {
            match *part {
                Circle(cx, cy, r) => {
                    painter.circle_stroke(map(cx, cy), r * scale, stroke);
                }
                Rect(x, y, w, h, r) => {
                    painter.rect_stroke(
                        Rect::from_min_max(map(x, y), map(x + w, y + h)),
                        r * scale,
                        stroke,
                        egui::StrokeKind::Middle,
                    );
                }
                Path(d) => {
                    for (pts, closed) in parse_path(d) {
                        let pts: Vec<Pos2> = pts.into_iter().map(|p| map(p.x, p.y)).collect();
                        if closed {
                            painter.add(Shape::closed_line(pts, stroke));
                        } else {
                            // Round caps, as the SVGs use.
                            for p in [pts.first(), pts.last()].into_iter().flatten() {
                                painter.circle_filled(*p, width / 2.0, color);
                            }
                            painter.add(Shape::line(pts, stroke));
                        }
                    }
                }
            }
        }
    }
}

/// Flattens SVG path data into polylines (with whether each is closed).
fn parse_path(d: &str) -> Vec<(Vec<Pos2>, bool)> {
    let mut toks = Tokens::new(d);
    let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
    let mut cur = Vec::new();
    let mut p = pos2(0.0, 0.0);
    let mut start = p;
    let mut cmd = 'M';
    while let Some(c) = toks.command_or(cmd) {
        cmd = c;
        let rel = c.is_ascii_lowercase();
        let off = |q: Pos2, p: Pos2| if rel { pos2(q.x + p.x, q.y + p.y) } else { q };
        match c.to_ascii_uppercase() {
            'M' => {
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), false));
                }
                cur.clear();
                p = off(toks.point(), p);
                start = p;
                cur.push(p);
                // Further pairs after M are line-tos.
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                p = off(toks.point(), p);
                cur.push(p);
            }
            'H' => {
                let x = toks.num();
                p.x = if rel { p.x + x } else { x };
                cur.push(p);
            }
            'V' => {
                let y = toks.num();
                p.y = if rel { p.y + y } else { y };
                cur.push(p);
            }
            'C' => {
                let c1 = off(toks.point(), p);
                let c2 = off(toks.point(), p);
                let e = off(toks.point(), p);
                for i in 1..=12 {
                    let t = i as f32 / 12.0;
                    let u = 1.0 - t;
                    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    cur.push(pos2(
                        w[0] * p.x + w[1] * c1.x + w[2] * c2.x + w[3] * e.x,
                        w[0] * p.y + w[1] * c1.y + w[2] * c2.y + w[3] * e.y,
                    ));
                }
                p = e;
            }
            'A' => {
                let (rx, ry, _rot) = (toks.num(), toks.num(), toks.num());
                let (large, sweep) = (toks.flag(), toks.flag());
                let e = off(toks.point(), p);
                arc(&mut cur, p, e, rx.max(ry), large, sweep);
                p = e;
            }
            'Z' => {
                p = start;
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), true));
                }
                cur.clear();
                cur.push(p);
            }
            _ => break,
        }
    }
    if cur.len() > 1 {
        out.push((cur, false));
    }
    out
}

/// Appends a circular arc from `a` to `b` (SVG endpoint parameterization, rx = ry = `r`).
fn arc(out: &mut Vec<Pos2>, a: Pos2, b: Pos2, r: f32, large: bool, sweep: bool) {
    let mid = pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let half = (b - a).length() / 2.0;
    if half < 1e-6 {
        return;
    }
    let r = r.max(half);
    let h = (r * r - half * half).max(0.0).sqrt();
    let dir = (b - a) / (2.0 * half);
    let normal = vec2(-dir.y, dir.x);
    // The center sits on the side that gives the requested sweep and size.
    let sign = if large == sweep { -1.0 } else { 1.0 };
    let c = mid + normal * h * sign;
    let a0 = (a.y - c.y).atan2(a.x - c.x);
    let mut a1 = (b.y - c.y).atan2(b.x - c.x);
    // sweep = 1: increasing angle (clockwise on screen, y down).
    if sweep && a1 < a0 {
        a1 += std::f32::consts::TAU;
    }
    if !sweep && a1 > a0 {
        a1 -= std::f32::consts::TAU;
    }
    let n = ((a1 - a0).abs() / 0.2).ceil().max(2.0) as usize;
    for i in 1..=n {
        let t = a0 + (a1 - a0) * i as f32 / n as f32;
        out.push(pos2(c.x + r * t.cos(), c.y + r * t.sin()));
    }
}

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Tokens<'a> {
    fn new(s: &'a str) -> Self {
        Tokens {
            s: s.as_bytes(),
            i: 0,
        }
    }
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n' | b'\t') {
            self.i += 1;
        }
    }
    /// The next command letter, or `implicit` when a number follows (a repeated command).
    fn command_or(&mut self, implicit: char) -> Option<char> {
        self.skip();
        let c = *self.s.get(self.i)? as char;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            Some(implicit)
        }
    }
    fn num(&mut self) -> f32 {
        self.skip();
        let st = self.i;
        let mut seen_dot = false;
        if self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+') {
            self.i += 1;
        }
        while self.i < self.s.len() {
            match self.s[self.i] {
                b'0'..=b'9' => {}
                b'.' if !seen_dot => seen_dot = true,
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[st..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(0.0)
    }
    /// Arc flags may be written without separators ("a2 2 0 012 2").
    fn flag(&mut self) -> bool {
        self.skip();
        let f = self.s.get(self.i) == Some(&b'1');
        self.i += 1;
        f
    }
    fn point(&mut self) -> Pos2 {
        let x = self.num();
        let y = self.num();
        pos2(x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_relative_lines_and_close() {
        let p = parse_path("M4 11l8-7 8 7v9H4z");
        assert_eq!(p.len(), 1);
        let (pts, closed) = &p[0];
        assert!(closed);
        assert_eq!(
            pts[..5],
            [
                pos2(4., 11.),
                pos2(12., 4.),
                pos2(20., 11.),
                pos2(20., 20.),
                pos2(4., 20.)
            ]
        );
    }

    #[test]
    fn compact_arc_flags() {
        // "a1 1 0 001 1": rx ry rot, flags 0 0, then the point (1, 1).
        let p = parse_path("M0 0a1 1 0 001 1");
        let last = *p[0].0.last().unwrap();
        assert!((last - pos2(1.0, 1.0)).length() < 1e-4);
    }

    #[test]
    fn mark_arc_bulges_right() {
        let p = parse_path("M35.43 16.69A7 7 0 0 1 38.81 30.28");
        let max_x = p[0].0.iter().map(|q| q.x).fold(f32::MIN, f32::max);
        assert!(max_x > 43.0, "{max_x}");
    }
}
