//! AnimationClip (74) curves from YAML, and their evaluation.
//!
//! YAML clips carry the authoring curves (`m_FloatCurves`, `m_PositionCurves`, …) and the
//! editor-only `m_AnimationClipSettings` ([`Clip::load`]); the runtime `m_MuscleClip` is not
//! read. Curves are Hermite splines like Unity's `AnimationCurve`.

use unity_assets::value::Value;

pub use crate::keyframes::Keyframes;
use crate::project::Project;
use crate::yaml::Document;

/// A keyframe with `N` components.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key<const N: usize> {
    /// Time in seconds.
    pub time: f32,
    /// Value.
    pub value: [f32; N],
    /// Incoming tangent (per second; infinite = step).
    pub in_slope: [f32; N],
    /// Outgoing tangent.
    pub out_slope: [f32; N],
    /// `weightedMode`: bit 0 the incoming tangent is weighted, bit 1 the outgoing one.
    pub weighted: u8,
    /// `inWeight` (used when bit 0 of `weighted` is set; 1/3 is the unweighted Hermite).
    pub in_weight: [f32; N],
    /// `outWeight`.
    pub out_weight: [f32; N],
}

/// Unity's default key weight (a weighted segment with both weights 1/3 is the Hermite).
pub const DEFAULT_WEIGHT: f32 = 1.0 / 3.0;

/// How a compiled clip stores a curve (`BuildMuscleClip`; see [`Clip::apply_quality`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compiled {
    /// Key segments as cubics (`StreamedClip`), clamped outside the keys.
    #[default]
    Streamed,
    /// Samples on the clip's frame grid (`DenseClip`), played by linear interpolation.
    Dense,
    /// The first key's value (`ConstantClip`).
    Constant,
}

/// A clip's dense-curve grid (`DenseClip`): `frames` samples `1/rate` apart from `begin`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dense {
    /// Clip start (the earliest key of any curve, `AnimationClip::GetRange`).
    pub begin: f32,
    /// `m_SampleRate`.
    pub rate: f32,
    /// Sample count.
    pub frames: i32,
}

impl Dense {
    /// The grid over `begin`…`end` (`CreateDenseClip`): ⌈(end − begin)·rate⌉ + 1 samples
    /// (the ceiling as `trunc(x + 0.99999994)`), at least 2.
    pub fn new(begin: f32, end: f32, rate: f32) -> Dense {
        let x = (end - begin) * rate;
        let x = if x >= 0.0 { x + 0.999_999_94 } else { x };
        Dense {
            begin,
            rate,
            frames: cvtt(x).wrapping_add(1).max(2),
        }
    }

    /// Value of `curve` at `t` as the player's `EvaluateClip` reads a dense clip: the
    /// samples (`EvaluateClamp` at `i/rate + begin`) around `(t − begin)·rate`, split by
    /// `modff`, indices clamped to the grid, blended `a + (b − a)·w`. Within one sample
    /// before the grid the first two extrapolate.
    pub fn eval<const N: usize>(&self, curve: &Curve<N>, t: f32) -> [f32; N] {
        let x = (t - self.begin) * self.rate;
        let whole = x.trunc();
        let w = if x.is_infinite() { 0.0 } else { x - whole };
        let i = cvtt(whole);
        let last = self.frames - 1;
        let sample = |i: i32| curve.eval_clamp(i.max(0).min(last) as f32 / self.rate + self.begin);
        let (a, b) = (sample(i), sample(i.wrapping_add(1)));
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * w)
    }
}

/// Unity's `ToFloatRoundUp`: `d` to the nearest float, then one step up when that fell
/// below `d` (the largest finite float stays).
fn to_float_round_up(d: f64) -> f32 {
    let f = d as f32;
    if d <= f64::from(f) || f == f32::MAX {
        f
    } else if f == 0.0 {
        f32::from_bits(1)
    } else if f > 0.0 {
        f32::from_bits(f.to_bits() + 1)
    } else {
        f32::from_bits(f.to_bits() - 1)
    }
}

/// x86 `cvttss2si`: truncation, with out-of-range and NaN giving `i32::MIN`.
fn cvtt(x: f32) -> i32 {
    if !(-2_147_483_648.0..2_147_483_648.0).contains(&x) {
        i32::MIN
    } else {
        x as i32
    }
}

/// Unity's `HandleSteppedTangent`: an infinite tangent on either side of segment
/// `lhs`–`rhs` (component `c`) replaces `slope` (+∞ first, then −∞).
fn stepped<const N: usize>(lhs: &Key<N>, rhs: &Key<N>, c: usize, slope: f32) -> f32 {
    let (out, inn) = (lhs.out_slope[c], rhs.in_slope[c]);
    if out == f32::INFINITY || inn == f32::INFINITY {
        f32::INFINITY
    } else if out == f32::NEG_INFINITY || inn == f32::NEG_INFINITY {
        f32::NEG_INFINITY
    } else {
        slope
    }
}

/// An animation curve.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve<const N: usize> {
    /// Keys in time order.
    pub keys: Vec<Key<N>>,
    /// `m_PreInfinity` (0 ping-pong, 1 repeat, 2 clamp).
    pub pre: i32,
    /// `m_PostInfinity`.
    pub post: i32,
    /// How the clip compiles this curve (set by [`Clip::apply_quality`]).
    pub compiled: Compiled,
}

impl<const N: usize> Curve<N> {
    /// Value at `t`.
    pub fn eval(&self, t: f32) -> [f32; N] {
        let Some(first) = self.keys.first() else {
            return [0.0; N];
        };
        let last = self.keys.last().expect("non-empty");
        let span = last.time - first.time;
        let t = if span <= 0.0 {
            first.time
        } else if t < first.time {
            wrap(self.pre, t, first.time, span)
        } else if t > last.time {
            wrap(self.post, t, first.time, span)
        } else {
            t
        };
        let i = self.keys.partition_point(|k| k.time <= t);
        if i == 0 {
            return first.value;
        }
        if i >= self.keys.len() {
            return last.value;
        }
        let (a, b) = (&self.keys[i - 1], &self.keys[i]);
        if a.weighted & 2 != 0 || b.weighted & 1 != 0 {
            return weighted_segment(a, b, t);
        }
        // Unity's segment cubic (`AnimationCurve::CalculateCacheData`, shared by
        // `AnimationCurve.Evaluate` and the streamed clip builder), evaluated by Horner's rule
        // on the time since the left key. An infinite slope steps: +∞ holds the left value,
        // −∞ jumps to the right one.
        let dx = (b.time - a.time).max(1e-4);
        let x = t - a.time;
        let inv = 1.0 / dx;
        let inv2 = inv * inv;
        std::array::from_fn(|c| {
            let (out, inn) = (a.out_slope[c], b.in_slope[c]);
            if let Some(v) = step(a, b, c) {
                return v;
            }
            let dy = b.value[c] - a.value[c];
            let (m1, m2) = (out * dx, dx * inn);
            let c0 = ((m2 + m1 - dy - dy) * inv2) * inv;
            let c1 = (dy + dy + dy - m1 - m1 - m2) * inv2;
            ((c0 * x + c1) * x + out) * x + a.value[c]
        })
    }

    /// Unity's `IsWeightedCurve`: two or more keys and any key with a `weightedMode`.
    pub fn is_weighted(&self) -> bool {
        self.keys.len() >= 2 && self.keys.iter().any(|k| k.weighted != 0)
    }

    /// Unity's `ConvertToHermiteCurve` (editor, `AnimationClip::GenerateMuscleClip`): the
    /// curve a clip compiles in place of one with weighted keys. Each weighted segment (left
    /// out-weighted or right in-weighted) is sampled at the frames strictly between the frames
    /// its keys round to, `trunc(t·rate + 0.5)` (`− 0.99999994` first when negative), and the
    /// samples are joined by secants; an infinite tangent on either side keeps the step. Keys
    /// before the first weighted segment are kept as they are, keys after it as well; when no
    /// segment is weighted the result is empty (the editor then drops the curve).
    pub fn to_hermite(&self, rate: f32) -> Curve<N> {
        let frame = |t: f32| {
            let x = t * rate + 0.5;
            cvtt(if x >= 0.0 { x } else { x - 0.999_999_94 })
        };
        let plain = |time, value, in_slope, out_slope| Key {
            time,
            value,
            in_slope,
            out_slope,
            weighted: 0,
            in_weight: [DEFAULT_WEIGHT; N],
            out_weight: [DEFAULT_WEIGHT; N],
        };
        let mut out: Vec<Key<N>> = Vec::new();
        let mut converted = false;
        for i in 1..self.keys.len() {
            let (lhs, rhs) = (&self.keys[i - 1], &self.keys[i]);
            if lhs.weighted & 2 == 0 && rhs.weighted & 1 == 0 {
                if converted {
                    out.push(*rhs);
                }
                continue;
            }
            if !converted {
                out.extend_from_slice(&self.keys[..i - 1]);
                out.push(plain(lhs.time, lhs.value, lhs.in_slope, [0.0; N]));
                converted = true;
            }
            let next = |out: &mut Vec<Key<N>>, t: f32, v: [f32; N], out_slope| {
                let prev = out.last_mut().expect("left key pushed");
                let slope: [f32; N] = std::array::from_fn(|c| {
                    stepped(lhs, rhs, c, (prev.value[c] - v[c]) / (prev.time - t))
                });
                prev.out_slope = slope;
                out.push(plain(t, v, slope, out_slope));
            };
            let (f0, f1) = (frame(lhs.time), frame(rhs.time));
            for f in f0.saturating_add(1)..f1 {
                let t = f as f32 / rate;
                next(&mut out, t, self.eval(t), [0.0; N]);
            }
            next(&mut out, rhs.time, rhs.value, rhs.out_slope);
        }
        Curve {
            keys: out,
            pre: 2,
            post: 2,
            compiled: Compiled::Streamed,
        }
    }

    /// Value at `t` with `t` clamped to the keys (`AnimationCurve::EvaluateClamp`).
    fn eval_clamp(&self, t: f32) -> [f32; N] {
        match (self.keys.first(), self.keys.last()) {
            (Some(a), Some(b)) => self.eval(t.min(b.time).max(a.time)),
            _ => [0.0; N],
        }
    }

    /// Unity's `GetRange`: the first and last key times.
    fn range(&self) -> Option<(f32, f32)> {
        Some((self.keys.first()?.time, self.keys.last()?.time))
    }

    /// How the editor's `BuildMuscleClip` stores the curve (`m_UseHighQualityCurve` = `hq`):
    /// constant when every key is within 1e-6 of the first key's value and its slopes are
    /// within 1e-6 of zero (Euclidean for vectors; a quaternion may also match the first key
    /// negated); dense in a low-quality clip when every slope is finite, keys are at least a
    /// frame less 2 ms apart, and the frames fit in no more room than the keys would;
    /// streamed otherwise. `None`: no keys, or a key time not finite (the curve is dropped).
    pub fn classify(&self, hq: bool, rate: f32) -> Option<Compiled> {
        let (first, last) = self.range()?;
        if !first.is_finite() || !last.is_finite() {
            return None;
        }
        let k0 = &self.keys[0];
        let eps = 1e-6_f32;
        let near = |d: [f32; N]| {
            if N == 1 {
                eps >= d[0].abs()
            } else {
                eps * eps
                    >= d.iter()
                        .fold(None, |s: Option<f32>, x| {
                            Some(s.map_or(x * x, |s| s + x * x))
                        })
                        .unwrap_or(0.0)
            }
        };
        let constant = self.keys.iter().all(|k| {
            let same = near(std::array::from_fn(|c| k.value[c] - k0.value[c]))
                || (N == 4 && near(std::array::from_fn(|c| k.value[c] + k0.value[c])));
            same && near(k.in_slope) && near(k.out_slope)
        });
        if constant {
            return Some(Compiled::Constant);
        }
        let step = 1.0 / rate;
        // Bytes per sample against bytes per streamed key (a key holds time, index and four
        // coefficients per component).
        let (sample, key) = match N {
            1 => (4.0, 28),
            3 => (12.0, 60),
            _ => (16.0, 76),
        };
        let finite = |k: &Key<N>| k.in_slope.iter().chain(&k.out_slope).all(|x| x.is_finite());
        let dense = !hq
            && finite(k0)
            // As `comiss`/`ja`: a NaN comparison does not reject.
            && ((last - first) / step * sample).partial_cmp(&((self.keys.len() * key) as f32))
                != Some(std::cmp::Ordering::Greater)
            && self
                .keys
                .windows(2)
                .all(|w| {
                    let gap = (w[1].time - w[0].time).abs() - step;
                    finite(&w[1]) && (-0.002f32).partial_cmp(&gap) != Some(std::cmp::Ordering::Greater)
                });
        Some(if dense {
            Compiled::Dense
        } else {
            Compiled::Streamed
        })
    }

    /// Time of the last key.
    pub fn end(&self) -> f32 {
        self.keys.last().map_or(0.0, |k| k.time)
    }
}

/// Unity's step for an infinite tangent on segment `a`–`b`, component `c`: +∞ holds the
/// left value, −∞ jumps to the right one.
fn step<const N: usize>(a: &Key<N>, b: &Key<N>, c: usize) -> Option<f32> {
    let (out, inn) = (a.out_slope[c], b.in_slope[c]);
    if out == f32::INFINITY || inn == f32::INFINITY {
        Some(a.value[c])
    } else if out == f32::NEG_INFINITY || inn == f32::NEG_INFINITY {
        Some(b.value[c])
    } else {
        None
    }
}

/// A segment with a weighted tangent, as `AnimationCurve::InterpolateKeyframe` evaluates it:
/// a cubic Bézier whose control points sit at the weights (1/3 where a side isn't weighted)
/// along the tangents, solved for the curve parameter at `t`.
fn weighted_segment<const N: usize>(a: &Key<N>, b: &Key<N>, t: f32) -> [f32; N] {
    let dx = b.time - a.time;
    std::array::from_fn(|c| {
        let v = if dx == 0.0 {
            a.value[c]
        } else {
            let w1 = if a.weighted & 2 != 0 {
                a.out_weight[c]
            } else {
                DEFAULT_WEIGHT
            };
            let w2 = if b.weighted & 1 != 0 {
                b.in_weight[c]
            } else {
                DEFAULT_WEIGHT
            };
            bezier(
                (t - a.time) / dx,
                a.value[c],
                dx * a.out_slope[c],
                w1,
                b.value[c],
                dx * b.in_slope[c],
                w2,
            )
        };
        step(a, b, c).unwrap_or(v)
    })
}

/// Unity's `BezierInterpolate`: the Bézier value at the parameter where its time is `t`.
fn bezier(t: f32, v1: f32, m1: f32, w1: f32, v2: f32, m2: f32, w2: f32) -> f32 {
    let u = bezier_u(t, w1, 1.0 - w2);
    let nu = 1.0 - u;
    let p1 = m1 * w1 + v1;
    let x = p1 * ((u * 3.0) * (nu * nu)) + (nu * nu) * nu * v1;
    let x = x + (v2 - m2 * w2) * ((u * u) * 3.0 * nu);
    x + (u * u) * u * v2
}

/// Unity's `BezierExtractU`: the parameter u in 0…1 where the Bézier's time,
/// a·u³ + b·u² + c·u, equals `t` (control times `w1` and `w2`), by Cardano's formula through
/// the C runtime's logf/exp/atan2f/cosf, as the player does. Degenerate cubics fall back to
/// the quadratic or linear root; no root in range gives 0 or 1.
fn bezier_u(t: f32, w1: f32, w2: f32) -> f32 {
    let a = (3.0 * w1 - 3.0 * w2) + 1.0;
    let b = 3.0 * w2 - w1 * 6.0;
    let c = 3.0 * w1;
    let d = -t;
    let fallback = if 0.5 > t { 0.0 } else { 1.0 };
    let pick = |roots: &[f32]| {
        roots
            .iter()
            .copied()
            .find(|r| (0.0..=1.0).contains(r))
            .unwrap_or(fallback)
    };
    if a.abs() > 1e-3 {
        let a3 = a * 3.0;
        let p = -b / a3;
        let r0 = (c * b - a3 * d) / ((a * 6.0) * a);
        let q = c / a3 - p * p;
        let r = r0 + (p * p) * p;
        let disc = (q * q) * q + r * r;
        let cbrt = |x: f32| ((f64::from(x.ln())) / 3.0).exp();
        if disc < 0.0 {
            let m = cbrt((r * r - disc).sqrt()) as f32;
            let th = (-disc).sqrt().atan2(r) / 3.0;
            let m2 = m + m;
            let th2 = 2.094_395_2;
            pick(&[
                th.cos() * m2 + p,
                (th + th2).cos() * m2 + p,
                (th - th2).cos() * m2 + p,
            ])
        } else {
            let s = disc.sqrt();
            let signed = |x: f32| if 0.0 > x { -cbrt(-x) } else { cbrt(x) };
            pick(&[(signed(r - s) as f32 + signed(s + r) as f32) + p])
        }
    } else if b.abs() > 1e-3 {
        let sq = (c * c - (b * 4.0) * d).sqrt();
        let b2 = b + b;
        pick(&[(-c - sq) / b2, (sq - c) / b2])
    } else if c.abs() > 1e-3 {
        t / c
    } else {
        0.0
    }
}

fn wrap(mode: i32, t: f32, start: f32, span: f32) -> f32 {
    let x = t - start;
    match mode {
        1 => start + x.rem_euclid(span),
        0 => {
            let m = x.rem_euclid(2.0 * span);
            start + if m > span { 2.0 * span - m } else { m }
        }
        _ => start + x.clamp(0.0, span),
    }
}

/// What a float curve drives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Transform path relative to the animated root (`""` = the root).
    pub path: String,
    /// Property, e.g. `m_IsActive`, `blendShape.Smile`, `material._Color.r`.
    pub attribute: String,
    /// Component class ID (1 GameObject, 4 Transform, 95 Animator, 137 SkinnedMeshRenderer…).
    pub class_id: i32,
}

/// A keyframe of an object-reference curve (e.g. a material swap). Values step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PPtrKey {
    /// Time in seconds (bit pattern of the f32, so the key stays `Eq`).
    pub time_bits: u32,
    /// The reference's `m_FileID` in the project's numbering (0 = none or same file).
    pub file_id: i64,
    /// The reference's `m_PathID` (local file ID).
    pub path_id: i64,
    /// The [`crate::avatar::material_key`] of the referenced asset, once [`Clip::resolve`] has run.
    pub material: Option<String>,
}

impl PPtrKey {
    /// Time in seconds.
    pub fn time(&self) -> f32 {
        f32::from_bits(self.time_bits)
    }
}

/// A decoded clip.
#[derive(Debug, Clone, Default)]
pub struct Clip {
    /// `m_Name`.
    pub name: String,
    /// Float properties.
    pub floats: Vec<(Binding, Curve<1>)>,
    /// Local positions by path.
    pub positions: Vec<(String, Curve<3>)>,
    /// Local rotations (quaternion) by path.
    pub rotations: Vec<(String, Curve<4>)>,
    /// Local rotations (Euler degrees) by path.
    pub eulers: Vec<(String, Curve<3>)>,
    /// Local scales by path.
    pub scales: Vec<(String, Curve<3>)>,
    /// Object-reference curves (`m_PPtrCurves`), keys in time order.
    pub pptrs: Vec<(Binding, Vec<PPtrKey>)>,
    /// `m_AnimationClipSettings`: start and stop time.
    pub range: (f32, f32),
    /// `m_LoopTime`.
    pub looping: bool,
    /// Root transform settings (`m_AnimationClipSettings`): how Mecanim bakes root motion.
    pub root: RootMotion,
    /// Animation event times (`m_Events`); they count toward the clip's compiled range.
    pub events: Vec<f32>,
    /// The dense-curve grid over the clip's range before any curve was dropped; every compiled
    /// clip has one, with or without dense curves ([`Clip::apply_quality`]).
    pub dense: Option<Dense>,
}

/// A clip's root transform settings, as Mecanim's `ClipMuscleConstant` carries them (the
/// `m_AnimationClipSettings` fields of the same names). Defaults are Unity's for a new clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RootMotion {
    /// `m_LoopBlendOrientation`: root rotation baked into the pose.
    pub bake_orientation: bool,
    /// `m_LoopBlendPositionY`: root height baked into the pose.
    pub bake_y: bool,
    /// `m_LoopBlendPositionXZ`: root XZ baked into the pose.
    pub bake_xz: bool,
    /// `m_KeepOriginalOrientation`: based upon the original rotation, not the start's.
    pub original_orientation: bool,
    /// `m_KeepOriginalPositionY`: based upon the original height, not the start's.
    pub original_y: bool,
    /// `m_KeepOriginalPositionXZ`: based upon the original XZ, not the start's.
    pub original_xz: bool,
    /// `m_HeightFromFeet`: the start height is the lowest foot's, not the body's.
    pub height_from_feet: bool,
    /// `m_Level`: root height offset (human-normalized units).
    pub level: f32,
    /// `m_OrientationOffsetY`: root yaw offset in degrees.
    pub orientation_offset_y: f32,
}

impl Default for RootMotion {
    fn default() -> Self {
        RootMotion {
            bake_orientation: false,
            bake_y: false,
            bake_xz: false,
            original_orientation: false,
            original_y: true,
            original_xz: false,
            height_from_feet: false,
            level: 0.0,
            orientation_offset_y: 0.0,
        }
    }
}

impl Clip {
    /// Decodes an AnimationClip value.
    pub fn from_value(v: &Value) -> Result<Clip, String> {
        let mut c = Clip {
            name: v.get("m_Name").and_then(Value::as_str).unwrap_or("").into(),
            ..Default::default()
        };
        let list = |k: &str| v.get(k).and_then(Value::as_array).unwrap_or(&[]);
        let path = |e: &Value| {
            e.get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let binding = |e: &Value| Binding {
            path: path(e),
            attribute: e
                .get("attribute")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
            class_id: e.get("classID").and_then(Value::as_i64).unwrap_or(0) as i32,
        };
        for e in list("m_FloatCurves") {
            c.floats.push((binding(e), curve::<1>(e)?));
        }
        for e in list("m_PositionCurves") {
            c.positions.push((path(e), curve::<3>(e)?));
        }
        for e in list("m_RotationCurves") {
            c.rotations.push((path(e), curve::<4>(e)?));
        }
        for e in list("m_EulerCurves") {
            c.eulers.push((path(e), curve::<3>(e)?));
        }
        for e in list("m_ScaleCurves") {
            c.scales.push((path(e), curve::<3>(e)?));
        }
        c.events = list("m_Events")
            .iter()
            .filter_map(|e| e.get("time").and_then(Value::as_f32))
            .collect();
        for e in list("m_PPtrCurves") {
            let mut keys = Vec::new();
            for k in e.get("curve").and_then(Value::as_array).unwrap_or(&[]) {
                let r = k.get("value");
                let int = |n: &str| r.and_then(|r| r.get(n)).and_then(Value::as_i64);
                keys.push(PPtrKey {
                    time_bits: k
                        .get("time")
                        .and_then(Value::as_f32)
                        .ok_or("key time missing")?
                        .to_bits(),
                    file_id: int("m_FileID").unwrap_or(0),
                    path_id: int("m_PathID").unwrap_or(0),
                    material: None,
                });
            }
            keys.sort_by(|a, b| a.time().total_cmp(&b.time()));
            c.pptrs.push((binding(e), keys));
        }
        c.range = (0.0, c.last_key());
        Ok(c)
    }

    fn last_key(&self) -> f32 {
        self.floats
            .iter()
            .map(|x| x.1.end())
            .chain(self.positions.iter().map(|x| x.1.end()))
            .chain(self.rotations.iter().map(|x| x.1.end()))
            .chain(self.eulers.iter().map(|x| x.1.end()))
            .chain(self.scales.iter().map(|x| x.1.end()))
            .chain((self.pptrs.iter()).filter_map(|x| x.1.last().map(PPtrKey::time)))
            .fold(0.0, f32::max)
    }

    /// The document of an `.anim` with its curves empty, and their keyframes, which are read
    /// much faster this way. `None` for one Unity didn't write.
    pub fn split(project: &Project, guid: &str) -> Option<(Document, Keyframes)> {
        let asset = project.assets.get(guid)?;
        if !asset.path.ends_with(".anim") {
            return None;
        }
        let text = std::str::from_utf8(asset.data.as_deref()?).ok()?;
        let (rest, keyframes) = crate::keyframes::split(text)?;
        let mut docs = crate::yaml::parse(&rest).ok()?;
        let only_a_clip = docs.len() == 1 && docs[0].class_id == 74;
        only_a_clip.then(|| (docs.remove(0), keyframes))
    }

    /// The clip document of asset `guid`, with its keyframes if they are apart.
    pub(crate) fn read(
        project: &Project,
        guid: &str,
    ) -> Result<(Document, Option<Keyframes>), String> {
        if let Some((doc, keyframes)) = Self::split(project, guid) {
            return Ok((doc, Some(keyframes)));
        }
        let docs = project.documents(guid)?.unwrap_or_default();
        let clip = docs.into_iter().find(|d| d.class_id == 74);
        Ok((
            clip.ok_or_else(|| format!("{guid}: no AnimationClip"))?,
            None,
        ))
    }

    /// Loads clip `guid` from a project: curves, object references resolved, and the
    /// editor-only `m_AnimationClipSettings` (range, looping, root transform), which the
    /// runtime type tree [`Self::from_value`] decodes against does not carry.
    pub fn load(project: &mut Project, guid: &str) -> Result<Clip, String> {
        let (doc, keyframes) = Self::read(project, guid)?;
        let v = project
            .convert(&doc)
            .value
            .ok_or_else(|| format!("{guid}: AnimationClip has no type tree"))?;
        Self::from_document(project, &doc, &v, keyframes)
    }

    /// [`Self::load`] for a clip document already parsed (or [`Self::split`]), and `v`, its
    /// conversion.
    pub fn from_document(
        project: &Project,
        doc: &Document,
        v: &Value,
        keyframes: Option<Keyframes>,
    ) -> Result<Clip, String> {
        let mut c = Clip::from_value(v)?;
        if let Some(k) = keyframes {
            k.fill(&mut c)?;
            c.range = (0.0, c.last_key());
        }
        c.resolve(project);
        if let Some(s) = doc.body.get("m_AnimationClipSettings") {
            c.apply_settings(s);
        }
        c.apply_quality(&doc.body);
        Ok(c)
    }

    /// Reads `m_AnimationClipSettings` from a YAML clip.
    pub fn apply_settings(&mut self, s: &crate::yaml::Node) {
        let num = |k: &str| {
            s.get(k)
                .and_then(|n| n.as_str()?.trim().parse::<f32>().ok())
        };
        let flag = |k: &str| {
            s.get(k)
                .and_then(crate::yaml::Node::as_i64)
                .is_some_and(|x| x != 0)
        };
        if let (Some(a), Some(b)) = (num("m_StartTime"), num("m_StopTime")) {
            self.range = (a, b);
        }
        self.looping = flag("m_LoopTime");
        let d = RootMotion::default();
        let opt = |k: &str, def: bool| {
            s.get(k)
                .and_then(crate::yaml::Node::as_i64)
                .map_or(def, |x| x != 0)
        };
        self.root = RootMotion {
            bake_orientation: opt("m_LoopBlendOrientation", d.bake_orientation),
            bake_y: opt("m_LoopBlendPositionY", d.bake_y),
            bake_xz: opt("m_LoopBlendPositionXZ", d.bake_xz),
            original_orientation: opt("m_KeepOriginalOrientation", d.original_orientation),
            original_y: opt("m_KeepOriginalPositionY", d.original_y),
            original_xz: opt("m_KeepOriginalPositionXZ", d.original_xz),
            height_from_feet: opt("m_HeightFromFeet", d.height_from_feet),
            level: num("m_Level").unwrap_or(d.level),
            orientation_offset_y: num("m_OrientationOffsetY").unwrap_or(d.orientation_offset_y),
        };
    }

    /// Compiles the curves as the editor's `AnimationClip::GenerateMuscleClip` does, from a
    /// YAML clip body's `m_UseHighQualityCurve` and `m_SampleRate`: curves with weighted keys
    /// become [`Curve::to_hermite`], then each curve is stored constant, dense or streamed on
    /// its own (`Curve::classify`; dropped when it has no keys left). Dense curves share one
    /// grid over the clip's range: every curve's keys, PPtr keys to a frame past the last, and
    /// event times (`AnimationClip::GetRange`; 0…1 when there are none).
    pub fn apply_quality(&mut self, body: &crate::yaml::Node) {
        let hq = body
            .get("m_UseHighQualityCurve")
            .and_then(crate::yaml::Node::as_i64)
            .is_none_or(|x| x != 0);
        let rate = body
            .get("m_SampleRate")
            .and_then(|n| n.as_str()?.trim().parse::<f32>().ok())
            .unwrap_or(60.0);
        let (begin, end) = self.compiled_range(rate);
        fn compile<K, const N: usize>(list: &mut Vec<(K, Curve<N>)>, hq: bool, rate: f32) {
            list.retain_mut(|(_, c)| {
                if c.is_weighted() {
                    *c = c.to_hermite(rate);
                }
                let Some(kind) = c.classify(hq, rate) else {
                    return false;
                };
                c.compiled = kind;
                true
            });
        }
        compile(&mut self.floats, hq, rate);
        compile(&mut self.positions, hq, rate);
        compile(&mut self.rotations, hq, rate);
        compile(&mut self.eulers, hq, rate);
        compile(&mut self.scales, hq, rate);
        self.dense = Some(Dense::new(begin, end, rate));
    }

    /// `AnimationClip::GetRange`: the earliest and latest key of any curve, PPtr curves to
    /// `1/rate + last`, and event times; (0, 1) when there is nothing.
    pub(crate) fn compiled_range(&self, rate: f32) -> (f32, f32) {
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut add = |r: Option<(f32, f32)>| {
            if let Some((a, b)) = r {
                lo = lo.min(a);
                hi = hi.max(b);
            }
        };
        self.rotations.iter().for_each(|c| add(c.1.range()));
        self.positions.iter().for_each(|c| add(c.1.range()));
        self.scales.iter().for_each(|c| add(c.1.range()));
        self.eulers.iter().for_each(|c| add(c.1.range()));
        self.floats.iter().for_each(|c| add(c.1.range()));
        for (_, keys) in &self.pptrs {
            if let (Some(a), Some(b)) = (keys.first(), keys.last()) {
                add(Some((a.time(), 1.0 / rate + b.time())));
            }
        }
        if let (Some(&a), Some(&b)) = (self.events.first(), self.events.last()) {
            if a.is_finite() {
                lo = lo.min(a);
            }
            if b.is_finite() {
                hi = hi.max(b);
            }
        }
        if lo == f32::INFINITY && hi == f32::NEG_INFINITY {
            (0.0, 1.0)
        } else {
            (lo, hi)
        }
    }

    /// Value of one of this clip's curves at clip-local time `t`, as Unity's runtime plays it.
    pub fn eval<const N: usize>(&self, curve: &Curve<N>, t: f32) -> [f32; N] {
        match (curve.compiled, self.dense) {
            (Compiled::Constant, _) => curve.keys.first().map_or([0.0; N], |k| k.value),
            (Compiled::Dense, Some(d)) => d.eval(curve, t),
            _ => curve.eval_clamp(t),
        }
    }

    /// Clip-local time for playback time `t`, as an `AnimationClipPlayable` maps it: the
    /// normalized time `t / length` in double precision rounded up to a float
    /// (`ToFloatRoundUp`), wrapped (`modff`) when looping or clamped to 0…1, then
    /// `n·(stop − start) + start` (`mecanim::ComputeClipTime`).
    pub fn local_time(&self, t: f32) -> f32 {
        let (a, b) = self.range;
        let len = b - a;
        let n = if len == 0.0 {
            0.0
        } else {
            to_float_round_up(f64::from(t) / f64::from(len))
        };
        let n = if self.looping {
            let f = n - n.trunc();
            if n < 0.0 { f + 1.0 } else { f }
        } else {
            1f32.min(0f32.max(n))
        };
        n * (b - a) + a
    }

    /// Fills in the materials of object-reference keys.
    pub fn resolve(&mut self, project: &crate::project::Project) {
        for (_, keys) in &mut self.pptrs {
            for k in keys {
                k.material = project
                    .guid_for_file_id(k.file_id)
                    .map(|guid| crate::avatar::material_key(guid, k.path_id));
            }
        }
    }

    /// Index of the object-reference key in effect at clip-local time `t` (the last key at or
    /// before `t`, else the first).
    pub fn pptr_key(keys: &[PPtrKey], t: f32) -> Option<usize> {
        if keys.is_empty() {
            return None;
        }
        Some(keys.partition_point(|k| k.time() <= t).saturating_sub(1))
    }

    /// Whether the clip drives humanoid muscles (Animator float curves).
    pub fn is_humanoid(&self) -> bool {
        self.floats.iter().any(|(b, _)| b.class_id == 95)
    }
}

fn components<const N: usize>(v: &Value) -> Option<[f32; N]> {
    if N == 1 {
        return v.as_f32().map(|x| [x; N]);
    }
    let names = ["x", "y", "z", "w"];
    let mut out = [0.0; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = v.get(names[i])?.as_f32()?;
    }
    Some(out)
}

fn curve<const N: usize>(e: &Value) -> Result<Curve<N>, String> {
    let c = e.get("curve").ok_or("curve missing")?;
    let mut out = Curve {
        keys: Vec::new(),
        pre: c.get("m_PreInfinity").and_then(Value::as_i64).unwrap_or(2) as i32,
        post: c.get("m_PostInfinity").and_then(Value::as_i64).unwrap_or(2) as i32,
        compiled: Compiled::Streamed,
    };
    for k in c.get("m_Curve").and_then(Value::as_array).unwrap_or(&[]) {
        let get = |n: &str| k.get(n).and_then(components::<N>);
        out.keys.push(Key {
            time: k
                .get("time")
                .and_then(Value::as_f32)
                .ok_or("key time missing")?,
            value: get("value").ok_or("key value missing")?,
            in_slope: get("inSlope").unwrap_or([0.0; N]),
            out_slope: get("outSlope").unwrap_or([0.0; N]),
            weighted: k.get("weightedMode").and_then(Value::as_i64).unwrap_or(0) as u8,
            in_weight: get("inWeight").unwrap_or([DEFAULT_WEIGHT; N]),
            out_weight: get("outWeight").unwrap_or([DEFAULT_WEIGHT; N]),
        });
    }
    out.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(time: f32, value: f32, slope: f32) -> Key<1> {
        Key {
            time,
            value: [value],
            in_slope: [slope],
            out_slope: [slope],
            weighted: 0,
            in_weight: [DEFAULT_WEIGHT],
            out_weight: [DEFAULT_WEIGHT],
        }
    }

    /// Runtime values Unity 2022.3 played for a `m_UseHighQualityCurve: 0` clip at 30 fps
    /// (`RefClipRules`, case "late start"): before, just before, and inside the keys.
    #[test]
    fn dense_curves_match_unity() {
        let c = Curve {
            keys: [
                (0.35, 0.06651093),
                (0.45, 0.11041709),
                (0.55, 0.870_471_95),
                (0.65, 0.9923452),
                (0.75, 0.413_190_28),
            ]
            .map(|(t, v)| key(t, v, -1.1))
            .to_vec(),
            pre: 2,
            post: 2,
            ..Default::default()
        };
        for (t, unity) in [
            (0.0, 0.06651093),
            (0.31875, 0.06347818),
            (0.33, 0.06456997),
            (0.375, 0.06893714),
            (0.5625, 0.8792652),
            (0.75, 0.413_190_28),
        ] {
            let v = Dense::new(0.35, 0.75, 30.0).eval(&c, t)[0];
            assert_eq!(v, unity, "t={t}");
        }
    }

    #[test]
    fn reads_clip_settings() {
        let s = crate::yaml::parse_mapping(
            "m_StartTime: 0.5\nm_StopTime: 1.5333333\nm_LoopTime: 1\nm_LoopBlendPositionXZ: 1\n\
             m_KeepOriginalPositionXZ: 0\n",
        )
        .unwrap();
        let mut c = Clip::default();
        c.apply_settings(&s);
        assert_eq!(c.range, (0.5, 1.5333333));
        assert!(c.looping && c.root.bake_xz && !c.root.original_xz);
        // Unset fields keep Unity's defaults.
        assert!(c.root.original_y && !c.root.bake_y && c.root.level == 0.0);
    }

    #[test]
    fn hermite_and_clamping() {
        let c = Curve {
            keys: vec![key(0.0, 0.0, 1.0), key(1.0, 1.0, 1.0)],
            pre: 2,
            post: 2,
            ..Default::default()
        };
        // Slope 1 between (0,0) and (1,1) is a straight line.
        assert!((c.eval(0.25)[0] - 0.25).abs() < 1e-6);
        assert_eq!(c.eval(5.0), [1.0]);
        assert_eq!(c.eval(-1.0), [0.0]);
    }

    #[test]
    fn infinite_tangent_steps() {
        let c = Curve {
            keys: vec![key(0.0, 0.0, f32::INFINITY), key(1.0, 1.0, f32::INFINITY)],
            pre: 2,
            post: 2,
            ..Default::default()
        };
        assert_eq!(c.eval(0.99), [0.0]);
        assert_eq!(c.eval(1.0), [1.0]); // A −∞ slope jumps to the next key's value at once.
        let c = Curve {
            keys: vec![key(0.0, 0.0, f32::NEG_INFINITY), key(1.0, 1.0, 0.0)],
            pre: 2,
            post: 2,
            ..Default::default()
        };
        assert_eq!(c.eval(0.01), [1.0]);
    }

    fn weighted_curve(keys: &[[f32; 7]]) -> Curve<1> {
        Curve {
            keys: keys
                .iter()
                .map(|k| Key {
                    time: k[0],
                    value: [k[1]],
                    in_slope: [k[2]],
                    out_slope: [k[3]],
                    in_weight: [k[4]],
                    out_weight: [k[5]],
                    weighted: k[6] as u8,
                })
                .collect(),
            pre: 2,
            post: 2,
            ..Default::default()
        }
    }

    /// A curve with weighted tangents (both sides, `RefClipRules` clip-weighted, 30 fps
    /// high-quality clip): the editor's `AnimationCurve.Evaluate`, and what the compiled clip
    /// played (the weighted segments baked to frame samples). Key 2→3 has both weights 1/3
    /// (the solver's linear case), 3→4 out + in = 2/3 (its quadratic case).
    #[test]
    fn weighted_keys_match_unity() {
        let c = weighted_curve(&[
            [
                0.013_333_334,
                0.3643961,
                -1.049_338_3,
                2.258_392_3,
                0.189_177_77,
                0.090_505_73,
                3.0,
            ],
            [
                0.190_000_01,
                -0.460059,
                -0.656_382_3,
                1.653_784_8,
                0.434_881_06,
                0.892_643_75,
                3.0,
            ],
            [
                0.366_666_68,
                -0.205_206_1,
                3.416_524_4,
                1.020_282_7,
                0.421_977_55,
                DEFAULT_WEIGHT,
                3.0,
            ],
            [
                0.543_333_35,
                -0.269_079_5,
                3.983_533_9,
                -2.525_541_5,
                DEFAULT_WEIGHT,
                0.166_666_67,
                3.0,
            ],
            [
                0.72,
                0.771_143_8,
                3.463_998_3,
                -1.621_585_8,
                0.5,
                0.579_948,
                3.0,
            ],
            [
                0.896_666_7,
                -0.502545,
                3.859_165_2,
                1.859_745_5,
                0.885_149_1,
                0.056_213_528,
                3.0,
            ],
        ]);
        let samples = [
            (0.017_933_333, 0.3592677, 0.344_997_38),
            (0.134_500_01, -0.314_650_74, -0.313_638_4),
            (0.25555, -0.364_888_67, -0.366_317_96),
            (0.345_216_7, -0.275_337_22, -0.271_384_66),
            (0.452_816_7, -0.298_627_97, -0.296_968_16),
            (0.538_000_05, -0.288_731_1, -0.278_986_5),
            (0.717_333_4, 0.761_723_04, 0.760_541_1),
            (0.892_183_36, -0.519_455_6, -0.516_782_46),
        ];
        for (t, editor, _) in samples {
            // Within a float step: the solver goes through the C runtime's logf/cosf.
            let v = c.eval(t)[0];
            assert!(
                (v - editor).abs() <= 1.2e-7,
                "t={t}: {v} vs editor {editor}"
            );
        }
        let c = c.to_hermite(30.0);
        for (t, _, runtime) in samples {
            let v = c.eval(t)[0];
            assert!(
                (v - runtime).abs() < 2e-6,
                "t={t}: {v} vs runtime {runtime}"
            );
        }
    }

    /// Where the bake samples: frames strictly between the frames the keys round to, half up
    /// (a key on frame 22.5 takes frame 23's place, frame 22 stays).
    #[test]
    fn weighted_bake_frames() {
        let c = weighted_curve(&[
            [
                0.566_666_7,
                0.366_994_02,
                -1.504_731_4,
                -2.867_858_4,
                DEFAULT_WEIGHT,
                0.166_666_67,
                3.0,
            ],
            [
                0.75,
                -0.559_892_9,
                -0.370_558_5,
                0.919_625_3,
                0.5,
                0.758_145_8,
                3.0,
            ],
            [
                0.933_333_34,
                0.829_779_86,
                -2.373_315_3,
                3.33049,
                0.041_815_2,
                0.881_901_86,
                3.0,
            ],
        ]);
        let c = c.to_hermite(30.0);
        let frames: Vec<f32> = c.keys.iter().map(|k| k.time * 30.0).collect();
        let want = [
            17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 22.5, 24.0, 25.0, 26.0, 27.0, 28.0,
        ];
        assert_eq!(frames.len(), want.len(), "{frames:?}");
        for (f, w) in frames.iter().zip(want) {
            assert!((f - w).abs() < 1e-4, "{frames:?}");
        }
        // Straight lines: both tangents of a baked key are the secants around it.
        assert!(c.keys.iter().all(|k| k.weighted == 0));
        let k = &c.keys[2];
        let s = (c.keys[3].value[0] - k.value[0]) / (c.keys[3].time - k.time);
        assert_eq!((k.out_slope[0], c.keys[3].in_slope[0]), (s, s));
    }

    #[test]
    fn pptr_key_steps() {
        let k = |t: f32| PPtrKey {
            time_bits: t.to_bits(),
            file_id: 0,
            path_id: 0,
            material: None,
        };
        let keys = [k(0.5), k(1.0)];
        assert_eq!(Clip::pptr_key(&keys, 0.0), Some(0));
        assert_eq!(Clip::pptr_key(&keys, 0.99), Some(0));
        assert_eq!(Clip::pptr_key(&keys, 1.0), Some(1));
        assert_eq!(Clip::pptr_key(&[], 1.0), None);
    }
}
