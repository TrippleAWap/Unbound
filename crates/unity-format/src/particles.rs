//! Shuriken particle systems: typed extractors for `ParticleSystem` (class 198) and
//! `ParticleSystemRenderer` (class 199), read through the type tree by field name, plus the curve
//! and gradient types they are built from ([`AnimationCurve`], [`MinMaxCurve`], [`Gradient`],
//! [`MinMaxGradient`]) with Unity's evaluation rules.
//!
//! Every field is optional and falls back to the value of a newly created Unity particle system,
//! so the Unity 2019 .. 2022.3 layouts (VRChat content is 2022.3) load, and so do the older
//! shapes of a few fields: plain floats that later became `MinMaxCurve`s (`startDelay`,
//! `gravityModifier`) or `MultiModeParameter`s (shape `radius`, `arc`), `ColorRGBA32` colors,
//! `bool moveWithTransform`, `bool randomDirection`, `rate` + `m_Type` emission,
//! `minCount`/`maxCount` and 5.x `time0..3` bursts, `randomRow`, `boxX/Y/Z`. Non-finite floats
//! read as the default.
//!
//! Units are as serialized, which is not always what the inspector shows:
//! - start rotation (`startRotation`, `startRotationX/Y`) and the rotation-over-lifetime angular
//!   velocity are **radians** (per second); the inspector shows degrees;
//! - shape `angle`, `arc` and `m_Rotation` (Euler, Unity Z-X-Y order) are **degrees**;
//! - colors are as authored (gamma for ordinary colors); consumers convert;
//! - gradient key times are serialized as `u16` fractions of 65535 and read here as `0..=1`;
//! - texture-sheet `frameOverTime` is normalized (`0..1` covers the sheet, Unity's default
//!   multiplier is 0.9999 so the last frame is reachable without wrapping).
//!
//! Nothing here simulates; `openvrc-render`'s particle module runs the systems.

use std::collections::HashMap;

use crate::classes::{
    floats, opt_bool, opt_i64, opt_pptr, req_pptr, vec2, vec3, PPtr, RendererBase,
};
use crate::colliders::active_in_hierarchy;
use crate::error::Result;
use crate::loader::{LoadedBundle, ObjectRef};
use crate::scene::Scene;
use crate::value::{Object, Value};

/// `ParticleSystem` class ID.
pub const CLASS_PARTICLE_SYSTEM: i32 = 198;
/// `ParticleSystemRenderer` class ID.
pub const CLASS_PARTICLE_SYSTEM_RENDERER: i32 = 199;

// ---------------------------------------------------------------------------------------------
// Field helpers
// ---------------------------------------------------------------------------------------------

fn f32_or(v: &Value, name: &str, default: f32) -> f32 {
    v.get(name)
        .and_then(Value::as_f32)
        .filter(|x| x.is_finite())
        .unwrap_or(default)
}

fn vec3_or(v: &Value, name: &str, default: [f32; 3]) -> [f32; 3] {
    v.get(name)
        .and_then(vec3)
        .filter(|a| a.iter().all(|x| x.is_finite()))
        .unwrap_or(default)
}

fn u32_or(v: &Value, name: &str, default: u32, max: u32) -> u32 {
    opt_i64(v, name, i64::from(default)).clamp(0, i64::from(max)) as u32
}

fn curve_or(v: &Value, name: &str, default: &MinMaxCurve) -> MinMaxCurve {
    v.get(name)
        .map_or_else(|| default.clone(), MinMaxCurve::from_value)
}

fn gradient_or(v: &Value, name: &str, default: &MinMaxGradient) -> MinMaxGradient {
    v.get(name)
        .map_or_else(|| default.clone(), MinMaxGradient::from_value)
}

/// A float that Unity 2017.1+ wraps in a `MultiModeParameter { value, mode, spread, speed }`
/// (shape `radius` and `arc`); older files store the plain float.
fn param_or(v: &Value, name: &str, default: f32) -> f32 {
    v.get(name)
        .and_then(|p| {
            p.as_f32()
                .or_else(|| p.get("value").and_then(Value::as_f32))
        })
        .filter(|x| x.is_finite())
        .unwrap_or(default)
}

/// `ColorRGBAf { r, g, b, a }`, or the packed `ColorRGBA32 { rgba }` of older files.
fn color_or(v: Option<&Value>, default: [f32; 4]) -> [f32; 4] {
    let Some(v) = v else { return default };
    if let Some(c) = floats(v, ["r", "g", "b", "a"]).filter(|c| c.iter().all(|x| x.is_finite())) {
        return c;
    }
    // SPEC-GAP: `ColorRGBA32` (gradient keys before Unity 5.6, MinMaxGradient colors before 5.4)
    // is taken as red in the low byte, as AssetStudio-family readers decode it; unconfirmed.
    if let Some(p) = v.get("rgba").and_then(Value::as_u64) {
        return (p as u32).to_le_bytes().map(|b| f32::from(b) / 255.0);
    }
    default
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---------------------------------------------------------------------------------------------
// AnimationCurve
// ---------------------------------------------------------------------------------------------

/// Unity's default tangent weight (a third of the segment).
pub const DEFAULT_TANGENT_WEIGHT: f32 = 1.0 / 3.0;

/// [`Keyframe::weighted_mode`] bit: the in tangent is weighted (`WeightedMode.In`).
pub const WEIGHTED_IN: i32 = 1;
/// [`Keyframe::weighted_mode`] bit: the out tangent is weighted (`WeightedMode.Out`).
pub const WEIGHTED_OUT: i32 = 2;

/// One `Keyframe` of an [`AnimationCurve`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe {
    /// `time`.
    pub time: f32,
    /// `value`.
    pub value: f32,
    /// `inSlope`: tangent arriving at the key. Infinite means a constant (stepped) segment.
    pub in_slope: f32,
    /// `outSlope`: tangent leaving the key. Infinite means a constant (stepped) segment.
    pub out_slope: f32,
    /// `weightedMode` (Unity 2018.1+): [`WEIGHTED_IN`] / [`WEIGHTED_OUT`] bits, 0 when absent.
    pub weighted_mode: i32,
    /// `inWeight`: in-tangent length as a fraction of the previous segment.
    pub in_weight: f32,
    /// `outWeight`: out-tangent length as a fraction of the next segment.
    pub out_weight: f32,
}

impl Keyframe {
    /// A key with the given tangents and default (unweighted) tangent weights.
    pub fn new(time: f32, value: f32, in_slope: f32, out_slope: f32) -> Self {
        Self {
            time,
            value,
            in_slope,
            out_slope,
            weighted_mode: 0,
            in_weight: DEFAULT_TANGENT_WEIGHT,
            out_weight: DEFAULT_TANGENT_WEIGHT,
        }
    }

    /// Reads a `Keyframe`; `None` when `time` or `value` is missing or not finite.
    pub fn from_value(v: &Value) -> Option<Self> {
        let f = |n: &str| v.get(n).and_then(Value::as_f32);
        let key = Self {
            time: f("time")?,
            value: f("value")?,
            // Slopes keep infinities: they mark stepped tangents.
            in_slope: f("inSlope").unwrap_or(0.0),
            out_slope: f("outSlope").unwrap_or(0.0),
            weighted_mode: opt_i64(v, "weightedMode", 0) as i32,
            in_weight: f("inWeight").unwrap_or(DEFAULT_TANGENT_WEIGHT),
            out_weight: f("outWeight").unwrap_or(DEFAULT_TANGENT_WEIGHT),
        };
        (key.time.is_finite() && key.value.is_finite()).then_some(key)
    }
}

/// `AnimationCurve` (`m_Curve`, `m_PreInfinity`, `m_PostInfinity`), keys sorted by time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnimationCurve {
    /// Keys in ascending time order.
    pub keys: Vec<Keyframe>,
    /// `m_PreInfinity` (wrap mode before the first key; 2 = clamp). Kept for completeness:
    /// [`Self::evaluate`] always clamps, as particle-system curves do.
    pub pre_infinity: i32,
    /// `m_PostInfinity` (wrap mode after the last key), see [`Self::pre_infinity`].
    pub post_infinity: i32,
}

impl AnimationCurve {
    /// A curve with one key: `value` everywhere.
    pub fn constant(value: f32) -> Self {
        Self {
            keys: vec![Keyframe::new(0.0, value, 0.0, 0.0)],
            pre_infinity: 2,
            post_infinity: 2,
        }
    }

    /// A straight line from `(t0, v0)` to `(t1, v1)`, clamped outside.
    pub fn linear(t0: f32, v0: f32, t1: f32, v1: f32) -> Self {
        let slope = if t1 != t0 { (v1 - v0) / (t1 - t0) } else { 0.0 };
        Self {
            keys: vec![
                Keyframe::new(t0, v0, slope, slope),
                Keyframe::new(t1, v1, slope, slope),
            ],
            pre_infinity: 2,
            post_infinity: 2,
        }
    }

    /// Reads an `AnimationCurve`. Keys with a non-finite time or value are dropped and the rest
    /// sorted by time (stable), so evaluation never depends on file order.
    pub fn from_value(v: &Value) -> Self {
        let mut keys: Vec<Keyframe> = v
            .get("m_Curve")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Keyframe::from_value).collect())
            .unwrap_or_default();
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        Self {
            keys,
            pre_infinity: opt_i64(v, "m_PreInfinity", 2) as i32,
            post_infinity: opt_i64(v, "m_PostInfinity", 2) as i32,
        }
    }

    /// Value at time `t`: Unity's cubic Hermite between the two keys around `t` (out slope of the
    /// left key, in slope of the right key, both scaled by the segment length), the left key's
    /// value on stepped (infinite-slope) segments, and the first / last key's value outside the
    /// key range. No keys evaluate to 0.
    ///
    /// Weighted tangents (`weightedMode`) are evaluated as Unity's cubic Bezier whose time
    /// control points sit at the tangent weights; the Bezier is inverted for time by bisection,
    /// so values match Unity's to about `1e-6` of the segment rather than bit for bit. Weights of
    /// exactly 1/3 reduce to the Hermite form.
    pub fn evaluate(&self, t: f32) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        if t.is_nan() || t <= first.time {
            return first.value;
        }
        if t >= last.time {
            return last.value;
        }
        // First key strictly after `t`; 1..len because first.time < t < last.time.
        let i = self.keys.partition_point(|k| k.time <= t);
        match (self.keys.get(i.wrapping_sub(1)), self.keys.get(i)) {
            (Some(a), Some(b)) => segment(a, b, t),
            _ => last.value,
        }
    }
}

fn bezier(p0: f32, p1: f32, p2: f32, p3: f32, u: f32) -> f32 {
    let v = 1.0 - u;
    v * v * v * p0 + 3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u * p3
}

fn segment(a: &Keyframe, b: &Keyframe, t: f32) -> f32 {
    let dt = b.time - a.time;
    let (m0, m1) = (a.out_slope, b.in_slope);
    if dt <= 0.0 || !m0.is_finite() || !m1.is_finite() {
        return a.value;
    }
    let s = ((t - a.time) / dt).clamp(0.0, 1.0);
    let w0 = if a.weighted_mode & WEIGHTED_OUT != 0 {
        a.out_weight
    } else {
        DEFAULT_TANGENT_WEIGHT
    };
    let w1 = if b.weighted_mode & WEIGHTED_IN != 0 {
        b.in_weight
    } else {
        DEFAULT_TANGENT_WEIGHT
    };
    let unweighted = |w: f32| !w.is_finite() || (w - DEFAULT_TANGENT_WEIGHT).abs() < 1e-6;
    if unweighted(w0) && unweighted(w1) {
        let (s2, s3) = (s * s, s * s * s);
        let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
        let h10 = s3 - 2.0 * s2 + s;
        let h01 = -2.0 * s3 + 3.0 * s2;
        let h11 = s3 - s2;
        return h00 * a.value + h10 * dt * m0 + h01 * b.value + h11 * dt * m1;
    }
    let w0 = if w0.is_finite() {
        w0.clamp(0.0, 1.0)
    } else {
        DEFAULT_TANGENT_WEIGHT
    };
    let w1 = if w1.is_finite() {
        w1.clamp(0.0, 1.0)
    } else {
        DEFAULT_TANGENT_WEIGHT
    };
    // Time control points 0, w0, 1 - w1, 1: monotone in u for weights in 0..=1, so bisection
    // finds the parameter whose time is `s`.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = 0.5 * (lo + hi);
        if bezier(0.0, w0, 1.0 - w1, 1.0, mid) < s {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let u = 0.5 * (lo + hi);
    bezier(
        a.value,
        a.value + w0 * dt * m0,
        b.value - w1 * dt * m1,
        b.value,
        u,
    )
}

// ---------------------------------------------------------------------------------------------
// MinMaxCurve
// ---------------------------------------------------------------------------------------------

/// `MinMaxCurve.minMaxState` (`ParticleSystemCurveMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MinMaxCurveMode {
    /// 0: `scalar`.
    #[default]
    Constant,
    /// 1: `scalar * maxCurve(t)`.
    Curve,
    /// 2: `lerp(minCurve(t), maxCurve(t), random) * scalar`.
    TwoCurves,
    /// 3: `lerp(minScalar, scalar, random)`.
    TwoConstants,
}

impl MinMaxCurveMode {
    /// From the serialized value; unknown values read as [`Self::Constant`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Curve,
            2 => Self::TwoCurves,
            3 => Self::TwoConstants,
            _ => Self::Constant,
        }
    }
}

/// `MinMaxCurve`: a particle-system property that is a constant, a curve, or random between two
/// of either.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MinMaxCurve {
    /// `minMaxState`.
    pub mode: MinMaxCurveMode,
    /// `scalar`: the constant, the upper constant, or the curve multiplier.
    pub scalar: f32,
    /// `minScalar`: the lower constant of [`MinMaxCurveMode::TwoConstants`].
    pub min_scalar: f32,
    /// `maxCurve` (normalized; multiplied by [`Self::scalar`]).
    pub max_curve: AnimationCurve,
    /// `minCurve` (normalized; multiplied by [`Self::scalar`]).
    pub min_curve: AnimationCurve,
}

impl MinMaxCurve {
    /// A constant.
    pub fn constant(value: f32) -> Self {
        Self {
            mode: MinMaxCurveMode::Constant,
            scalar: value,
            min_scalar: value,
            ..Self::default()
        }
    }

    /// Random between two constants.
    pub fn two_constants(min: f32, max: f32) -> Self {
        Self {
            mode: MinMaxCurveMode::TwoConstants,
            scalar: max,
            min_scalar: min,
            ..Self::default()
        }
    }

    /// `multiplier * curve(t)`.
    pub fn curve(multiplier: f32, curve: AnimationCurve) -> Self {
        Self {
            mode: MinMaxCurveMode::Curve,
            scalar: multiplier,
            min_scalar: multiplier,
            min_curve: curve.clone(),
            max_curve: curve,
        }
    }

    /// Reads a `MinMaxCurve`. A bare number (fields that older Unity versions stored as plain
    /// floats) reads as a constant.
    pub fn from_value(v: &Value) -> Self {
        if let Some(x) = v.as_f32() {
            return Self::constant(if x.is_finite() { x } else { 0.0 });
        }
        let scalar = f32_or(v, "scalar", 0.0);
        let max_curve = v
            .get("maxCurve")
            .map(AnimationCurve::from_value)
            .unwrap_or_default();
        let min_curve = v
            .get("minCurve")
            .map(AnimationCurve::from_value)
            .unwrap_or_default();
        let min_scalar = match v
            .get("minScalar")
            .and_then(Value::as_f32)
            .filter(|x| x.is_finite())
        {
            Some(m) => m,
            // SPEC-GAP: files before Unity 5.3 have no `minScalar`; the lower constant of
            // TwoConstants is taken as the first key of `minCurve` times `scalar` (unconfirmed).
            None => min_curve.keys.first().map_or(scalar, |k| k.value * scalar),
        };
        Self {
            mode: MinMaxCurveMode::from_unity(opt_i64(v, "minMaxState", 0)),
            scalar,
            min_scalar,
            max_curve,
            min_curve,
        }
    }

    /// Value at normalized time `t` (`0..=1`) for a particle or system whose random draw for
    /// this property is `rand` (`0..=1`, clamped): constant `scalar`; `scalar * maxCurve(t)`;
    /// `lerp(minCurve(t), maxCurve(t), rand) * scalar`; `lerp(minScalar, scalar, rand)`.
    pub fn evaluate(&self, t: f32, rand: f32) -> f32 {
        let rand = if rand.is_nan() {
            0.0
        } else {
            rand.clamp(0.0, 1.0)
        };
        match self.mode {
            MinMaxCurveMode::Constant => self.scalar,
            MinMaxCurveMode::Curve => self.scalar * self.max_curve.evaluate(t),
            MinMaxCurveMode::TwoCurves => {
                lerp(self.min_curve.evaluate(t), self.max_curve.evaluate(t), rand) * self.scalar
            }
            MinMaxCurveMode::TwoConstants => lerp(self.min_scalar, self.scalar, rand),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Gradient
// ---------------------------------------------------------------------------------------------

/// `Gradient.m_Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradientMode {
    /// 0: linear interpolation between the two keys around `t`.
    #[default]
    Blend,
    /// 1: the first key whose time is greater than `t` (the last key after the end).
    Fixed,
    /// 2 (Unity 2022.2+): perceptual (Oklab) blending. SPEC-GAP: evaluated like
    /// [`Self::Blend`].
    PerceptualBlend,
}

impl GradientMode {
    /// From the serialized value; unknown values read as [`Self::Blend`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Fixed,
            2 => Self::PerceptualBlend,
            _ => Self::Blend,
        }
    }
}

/// One color key of a [`Gradient`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientColorKey {
    /// Time `0..=1` (`ctime<i> / 65535`).
    pub time: f32,
    /// RGB of `key<i>`, as authored.
    pub color: [f32; 3],
}

/// One alpha key of a [`Gradient`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientAlphaKey {
    /// Time `0..=1` (`atime<i> / 65535`).
    pub time: f32,
    /// Alpha of `key<i>`.
    pub alpha: f32,
}

/// `Gradient`: up to 8 color and 8 alpha keys sharing the `key0..key7` colors.
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    /// Color keys (`m_NumColorKeys` of them), ascending time.
    pub color_keys: Vec<GradientColorKey>,
    /// Alpha keys (`m_NumAlphaKeys` of them), ascending time.
    pub alpha_keys: Vec<GradientAlphaKey>,
    /// `m_Mode`.
    pub mode: GradientMode,
}

impl Default for Gradient {
    /// Opaque white (Unity's default gradient).
    fn default() -> Self {
        Self::solid([1.0; 4])
    }
}

impl Gradient {
    /// Unity keeps at most this many color and alpha keys.
    pub const MAX_KEYS: usize = 8;

    /// A gradient that is `color` everywhere.
    pub fn solid(color: [f32; 4]) -> Self {
        let rgb = [color[0], color[1], color[2]];
        Self {
            color_keys: vec![
                GradientColorKey {
                    time: 0.0,
                    color: rgb,
                },
                GradientColorKey {
                    time: 1.0,
                    color: rgb,
                },
            ],
            alpha_keys: vec![
                GradientAlphaKey {
                    time: 0.0,
                    alpha: color[3],
                },
                GradientAlphaKey {
                    time: 1.0,
                    alpha: color[3],
                },
            ],
            mode: GradientMode::Blend,
        }
    }

    /// Reads a `Gradient` (`key0..7` as `ColorRGBAf`, or `ColorRGBA32` before Unity 5.6;
    /// `ctime0..7` / `atime0..7`; `m_Mode`; `m_NumColorKeys`; `m_NumAlphaKeys`). Keys are sorted
    /// by time (stable).
    pub fn from_value(v: &Value) -> Self {
        let count = |name: &str| opt_i64(v, name, 2).clamp(0, Self::MAX_KEYS as i64) as usize;
        let time = |name: String| opt_i64(v, &name, 0).clamp(0, 65535) as f32 / 65535.0;
        let key = |i: usize| color_or(v.get(&format!("key{i}")), [1.0; 4]);
        let mut color_keys: Vec<GradientColorKey> = (0..count("m_NumColorKeys"))
            .map(|i| {
                let c = key(i);
                GradientColorKey {
                    time: time(format!("ctime{i}")),
                    color: [c[0], c[1], c[2]],
                }
            })
            .collect();
        let mut alpha_keys: Vec<GradientAlphaKey> = (0..count("m_NumAlphaKeys"))
            .map(|i| GradientAlphaKey {
                time: time(format!("atime{i}")),
                alpha: key(i)[3],
            })
            .collect();
        color_keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        alpha_keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        Self {
            color_keys,
            alpha_keys,
            mode: GradientMode::from_unity(opt_i64(v, "m_Mode", 0)),
        }
    }

    /// RGBA at time `t` (`0..=1`; clamped to the first / last key outside the keys). Color and
    /// alpha keys are evaluated independently; with no color keys the color is white, with no
    /// alpha keys the alpha is 1.
    pub fn evaluate(&self, t: f32) -> [f32; 4] {
        let t = if t.is_nan() { 0.0 } else { t };
        let rgb = sample(
            &self.color_keys,
            t,
            self.mode,
            |k| k.time,
            |k| k.color,
            |a, b, f| {
                [
                    lerp(a[0], b[0], f),
                    lerp(a[1], b[1], f),
                    lerp(a[2], b[2], f),
                ]
            },
        )
        .unwrap_or([1.0; 3]);
        let a = sample(
            &self.alpha_keys,
            t,
            self.mode,
            |k| k.time,
            |k| k.alpha,
            lerp,
        )
        .unwrap_or(1.0);
        [rgb[0], rgb[1], rgb[2], a]
    }
}

fn sample<K, V: Copy>(
    keys: &[K],
    t: f32,
    mode: GradientMode,
    time: impl Fn(&K) -> f32,
    value: impl Fn(&K) -> V,
    mix: impl Fn(V, V, f32) -> V,
) -> Option<V> {
    let (first, last) = (keys.first()?, keys.last()?);
    if mode == GradientMode::Fixed {
        return Some(value(keys.iter().find(|k| time(k) > t).unwrap_or(last)));
    }
    if t <= time(first) {
        return Some(value(first));
    }
    if t >= time(last) {
        return Some(value(last));
    }
    let i = keys.partition_point(|k| time(k) <= t);
    let (a, b) = (keys.get(i.wrapping_sub(1))?, keys.get(i)?);
    let span = time(b) - time(a);
    let f = if span > 0.0 {
        (t - time(a)) / span
    } else {
        0.0
    };
    Some(mix(value(a), value(b), f))
}

/// `MinMaxGradient.minMaxState` (`ParticleSystemGradientMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MinMaxGradientMode {
    /// 0: `maxColor`.
    #[default]
    Color,
    /// 1: `maxGradient(t)`.
    Gradient,
    /// 2: `lerp(minColor, maxColor, random)`.
    TwoColors,
    /// 3: `lerp(minGradient(t), maxGradient(t), random)`.
    TwoGradients,
    /// 4: `maxGradient(random)`.
    RandomColor,
}

impl MinMaxGradientMode {
    /// From the serialized value; unknown values read as [`Self::Color`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Gradient,
            2 => Self::TwoColors,
            3 => Self::TwoGradients,
            4 => Self::RandomColor,
            _ => Self::Color,
        }
    }
}

/// `MinMaxGradient`: a particle color that is a color, a gradient, or random between two of
/// either.
#[derive(Debug, Clone, PartialEq)]
pub struct MinMaxGradient {
    /// `minMaxState`.
    pub mode: MinMaxGradientMode,
    /// `minColor`, as authored.
    pub min_color: [f32; 4],
    /// `maxColor`, as authored.
    pub max_color: [f32; 4],
    /// `maxGradient`.
    pub max_gradient: Gradient,
    /// `minGradient`.
    pub min_gradient: Gradient,
}

impl Default for MinMaxGradient {
    /// Constant opaque white.
    fn default() -> Self {
        Self::color([1.0; 4])
    }
}

impl MinMaxGradient {
    /// A constant color.
    pub fn color(c: [f32; 4]) -> Self {
        Self {
            mode: MinMaxGradientMode::Color,
            min_color: c,
            max_color: c,
            max_gradient: Gradient::solid(c),
            min_gradient: Gradient::solid(c),
        }
    }

    /// A gradient over normalized time.
    pub fn gradient(g: Gradient) -> Self {
        Self {
            mode: MinMaxGradientMode::Gradient,
            min_gradient: g.clone(),
            max_gradient: g,
            ..Self::default()
        }
    }

    /// Reads a `MinMaxGradient`. A bare color (no `minMaxState`) reads as a constant color.
    pub fn from_value(v: &Value) -> Self {
        if v.get("minMaxState").is_none() && v.get("r").is_some() {
            return Self::color(color_or(Some(v), [1.0; 4]));
        }
        Self {
            mode: MinMaxGradientMode::from_unity(opt_i64(v, "minMaxState", 0)),
            min_color: color_or(v.get("minColor"), [1.0; 4]),
            max_color: color_or(v.get("maxColor"), [1.0; 4]),
            max_gradient: v
                .get("maxGradient")
                .map(Gradient::from_value)
                .unwrap_or_default(),
            min_gradient: v
                .get("minGradient")
                .map(Gradient::from_value)
                .unwrap_or_default(),
        }
    }

    /// RGBA (as authored) at normalized time `t` with the random draw `rand` (`0..=1`).
    pub fn evaluate(&self, t: f32, rand: f32) -> [f32; 4] {
        let rand = if rand.is_nan() {
            0.0
        } else {
            rand.clamp(0.0, 1.0)
        };
        let mix = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| lerp(a[i], b[i], rand));
        match self.mode {
            MinMaxGradientMode::Color => self.max_color,
            MinMaxGradientMode::Gradient => self.max_gradient.evaluate(t),
            MinMaxGradientMode::TwoColors => mix(self.min_color, self.max_color),
            MinMaxGradientMode::TwoGradients => {
                mix(self.min_gradient.evaluate(t), self.max_gradient.evaluate(t))
            }
            MinMaxGradientMode::RandomColor => self.max_gradient.evaluate(rand),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Enumerations
// ---------------------------------------------------------------------------------------------

/// `moveWithTransform` (`ParticleSystemSimulationSpace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SimulationSpace {
    /// 0: particles live in the system's local space and move with its Transform.
    #[default]
    Local,
    /// 1: particles live in world space once emitted.
    World,
    /// 2: relative to `moveWithCustomTransform`.
    Custom,
}

impl SimulationSpace {
    /// From the serialized enum; unknown values read as [`Self::Local`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::World,
            2 => Self::Custom,
            _ => Self::Local,
        }
    }
}

/// `scalingMode` (`ParticleSystemScalingMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScalingMode {
    /// 0: the whole hierarchy's scale.
    Hierarchy,
    /// 1: only the system's own Transform scale (Unity's default).
    #[default]
    Local,
    /// 2: scale applies to emission positions only, not particle sizes.
    Shape,
}

impl ScalingMode {
    /// From the serialized enum; unknown values read as [`Self::Local`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            0 => Self::Hierarchy,
            2 => Self::Shape,
            _ => Self::Local,
        }
    }
}

/// `ShapeModule.type` (`ParticleSystemShapeType`, including the deprecated shell variants that
/// old files may still hold).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShapeType {
    /// 0.
    Sphere,
    /// 1 (deprecated): sphere surface.
    SphereShell,
    /// 2: the +Z half sphere.
    Hemisphere,
    /// 3 (deprecated): hemisphere surface.
    HemisphereShell,
    /// 4: emits from the cone base along the cone (Unity's default shape).
    #[default]
    Cone,
    /// 5: box volume, emitting along +Z.
    Box,
    /// 6: mesh surface.
    Mesh,
    /// 7 (deprecated): cone base edge.
    ConeShell,
    /// 8: cone volume (`length` along +Z).
    ConeVolume,
    /// 9 (deprecated): cone volume surface.
    ConeVolumeShell,
    /// 10: disc in the XY plane, emitting outwards.
    Circle,
    /// 11 (deprecated): circle edge.
    CircleEdge,
    /// 12: line segment along X (`radius` either side), emitting along +Y.
    SingleSidedEdge,
    /// 13: a MeshRenderer's mesh.
    MeshRenderer,
    /// 14: a SkinnedMeshRenderer's mesh.
    SkinnedMeshRenderer,
    /// 15: box surface.
    BoxShell,
    /// 16: box edges.
    BoxEdge,
    /// 17: torus around Z (`radius`, tube `donutRadius`).
    Donut,
    /// 18: unit rectangle in the XY plane, emitting along +Z.
    Rectangle,
    /// 19: sprite.
    Sprite,
    /// 20: a SpriteRenderer's sprite.
    SpriteRenderer,
}

impl ShapeType {
    /// From the serialized enum; unknown values read as [`Self::Sphere`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::SphereShell,
            2 => Self::Hemisphere,
            3 => Self::HemisphereShell,
            4 => Self::Cone,
            5 => Self::Box,
            6 => Self::Mesh,
            7 => Self::ConeShell,
            8 => Self::ConeVolume,
            9 => Self::ConeVolumeShell,
            10 => Self::Circle,
            11 => Self::CircleEdge,
            12 => Self::SingleSidedEdge,
            13 => Self::MeshRenderer,
            14 => Self::SkinnedMeshRenderer,
            15 => Self::BoxShell,
            16 => Self::BoxEdge,
            17 => Self::Donut,
            18 => Self::Rectangle,
            19 => Self::Sprite,
            20 => Self::SpriteRenderer,
            _ => Self::Sphere,
        }
    }

    /// The box family, whose size is the shape scale (`boxX/Y/Z` before Unity 2017.1).
    pub fn is_box(self) -> bool {
        matches!(self, Self::Box | Self::BoxShell | Self::BoxEdge)
    }
}

/// `InheritVelocityModule.m_Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InheritVelocityMode {
    /// 0: the emitter velocity at birth is added once.
    #[default]
    Initial,
    /// 1: the emitter's current velocity is applied every frame.
    Current,
}

/// `UVModule.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SheetMode {
    /// 0: a grid of `tilesX` x `tilesY` tiles in the material's texture.
    #[default]
    Grid,
    /// 1: a list of sprites (not read).
    Sprites,
}

/// `UVModule.timeMode` (Unity 2018.3+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SheetTimeMode {
    /// 0: `frameOverTime` over the particle's lifetime.
    #[default]
    Lifetime,
    /// 1: `frameOverTime` over the particle speed mapped from `speedRange`.
    Speed,
    /// 2: a fixed `fps`.
    Fps,
}

/// `UVModule.animationType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SheetAnimationType {
    /// 0: every tile, left to right, top to bottom.
    #[default]
    WholeSheet,
    /// 1: the tiles of one row.
    SingleRow,
}

/// `UVModule.rowMode` (Unity 2019.1+; `randomRow` before).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SheetRowMode {
    /// 0: `rowIndex`.
    Custom,
    /// 1: a random row per particle.
    #[default]
    Random,
    /// 2: the row of the particle's mesh index.
    MeshIndex,
}

/// `ParticleSystemRenderer.m_RenderMode` (`ParticleSystemRenderMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParticleRenderMode {
    /// 0: camera-facing quads.
    #[default]
    Billboard,
    /// 1: quads stretched along the velocity.
    Stretch,
    /// 2: quads lying in the world XZ plane.
    HorizontalBillboard,
    /// 3: upright quads turning about world Y.
    VerticalBillboard,
    /// 4: `m_Mesh` per particle.
    Mesh,
    /// 5: nothing (trails only).
    None,
}

impl ParticleRenderMode {
    /// From the serialized enum; unknown values read as [`Self::Billboard`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Stretch,
            2 => Self::HorizontalBillboard,
            3 => Self::VerticalBillboard,
            4 => Self::Mesh,
            5 => Self::None,
            _ => Self::Billboard,
        }
    }
}

/// `ParticleSystemRenderer.m_SortMode` (`ParticleSystemSortMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParticleSortMode {
    /// 0: emission order.
    #[default]
    None,
    /// 1: far to near by distance to the camera.
    Distance,
    /// 2: the oldest particles drawn last.
    OldestInFront,
    /// 3: the youngest particles drawn last.
    YoungestInFront,
    /// 4 (Unity 2020.2+): far to near by view depth.
    Depth,
    /// 5 (Unity 2022.3.49+): near to far by distance to the camera.
    DistanceReverse,
    /// 6 (Unity 2022.3.49+): near to far by view depth.
    DepthReverse,
}

impl ParticleSortMode {
    /// From the serialized enum; unknown values read as [`Self::None`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Distance,
            2 => Self::OldestInFront,
            3 => Self::YoungestInFront,
            4 => Self::Depth,
            5 => Self::DistanceReverse,
            6 => Self::DepthReverse,
            _ => Self::None,
        }
    }
}

/// `ParticleSystemRenderer.m_RenderAlignment` (`ParticleSystemRenderSpace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParticleRenderAlignment {
    /// 0: parallel to the camera plane.
    #[default]
    View,
    /// 1: aligned with the world axes.
    World,
    /// 2: aligned with the system's Transform.
    Local,
    /// 3: facing the camera position.
    Facing,
    /// 4: aligned with the particle velocity.
    Velocity,
}

impl ParticleRenderAlignment {
    /// From the serialized enum; unknown values read as [`Self::View`].
    pub fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::World,
            2 => Self::Local,
            3 => Self::Facing,
            4 => Self::Velocity,
            _ => Self::View,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Modules
// ---------------------------------------------------------------------------------------------

/// `InitialModule` (the inspector's main module): start values per particle, evaluated at the
/// system's normalized time when the particle is emitted.
#[derive(Debug, Clone, PartialEq)]
pub struct InitialModule {
    /// `enabled` (always on in practice).
    pub enabled: bool,
    /// `startLifetime`, seconds.
    pub start_lifetime: MinMaxCurve,
    /// `startSpeed`, units per second along the emission direction.
    pub start_speed: MinMaxCurve,
    /// `startColor`, as authored.
    pub start_color: MinMaxGradient,
    /// `startSize` (X, or all axes without [`Self::size_3d`]).
    pub start_size: MinMaxCurve,
    /// `startSizeY`.
    pub start_size_y: MinMaxCurve,
    /// `startSizeZ`.
    pub start_size_z: MinMaxCurve,
    /// `size3D`: per-axis start size.
    pub size_3d: bool,
    /// `startRotationX`, radians.
    pub start_rotation_x: MinMaxCurve,
    /// `startRotationY`, radians.
    pub start_rotation_y: MinMaxCurve,
    /// `startRotation` (Z, the billboard roll), radians.
    pub start_rotation: MinMaxCurve,
    /// `rotation3D`: per-axis start rotation.
    pub rotation_3d: bool,
    /// `randomizeRotationDirection` ("Flip Rotation"): fraction `0..=1` of particles that spin
    /// the other way.
    pub randomize_rotation_direction: f32,
    /// `gravityModifier`: multiplier of Physics gravity (a plain float before Unity 2018.1).
    pub gravity_modifier: MinMaxCurve,
    /// `maxNumParticles`.
    pub max_num_particles: i64,
}

impl Default for InitialModule {
    fn default() -> Self {
        Self {
            enabled: true,
            start_lifetime: MinMaxCurve::constant(5.0),
            start_speed: MinMaxCurve::constant(5.0),
            start_color: MinMaxGradient::default(),
            start_size: MinMaxCurve::constant(1.0),
            start_size_y: MinMaxCurve::constant(1.0),
            start_size_z: MinMaxCurve::constant(1.0),
            size_3d: false,
            start_rotation_x: MinMaxCurve::constant(0.0),
            start_rotation_y: MinMaxCurve::constant(0.0),
            start_rotation: MinMaxCurve::constant(0.0),
            rotation_3d: false,
            randomize_rotation_direction: 0.0,
            gravity_modifier: MinMaxCurve::constant(0.0),
            max_num_particles: 1000,
        }
    }
}

impl InitialModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            start_lifetime: curve_or(v, "startLifetime", &d.start_lifetime),
            start_speed: curve_or(v, "startSpeed", &d.start_speed),
            start_color: gradient_or(v, "startColor", &d.start_color),
            start_size: curve_or(v, "startSize", &d.start_size),
            start_size_y: curve_or(v, "startSizeY", &d.start_size_y),
            start_size_z: curve_or(v, "startSizeZ", &d.start_size_z),
            size_3d: opt_bool(v, "size3D", d.size_3d),
            start_rotation_x: curve_or(v, "startRotationX", &d.start_rotation_x),
            start_rotation_y: curve_or(v, "startRotationY", &d.start_rotation_y),
            start_rotation: curve_or(v, "startRotation", &d.start_rotation),
            rotation_3d: opt_bool(v, "rotation3D", d.rotation_3d),
            randomize_rotation_direction: f32_or(
                v,
                "randomizeRotationDirection",
                d.randomize_rotation_direction,
            ),
            gravity_modifier: curve_or(v, "gravityModifier", &d.gravity_modifier),
            max_num_particles: opt_i64(v, "maxNumParticles", d.max_num_particles),
        }
    }
}

/// `ShapeModule`: where particles are born and which way they start moving, in the shape's
/// space (`m_Position`, `m_Rotation`, `m_Scale` relative to the system's Transform).
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeModule {
    /// `enabled`; when off, particles start at the origin moving along +Z.
    pub enabled: bool,
    /// `type`.
    pub shape_type: ShapeType,
    /// `angle`: cone half angle, degrees.
    pub angle: f32,
    /// `length`: cone volume length.
    pub length: f32,
    /// `radius.value` (a plain float before Unity 2017.1).
    pub radius: f32,
    /// `radiusThickness`: 0 emits from the surface / edge, 1 from the whole volume / area.
    pub radius_thickness: f32,
    /// `arc.value`, degrees (a plain float before Unity 2017.1).
    pub arc: f32,
    /// `boxThickness` of box shells and edges, per axis `0..=1`.
    pub box_thickness: [f32; 3],
    /// `donutRadius`: torus tube radius.
    pub donut_radius: f32,
    /// `m_Position`.
    pub position: [f32; 3],
    /// `m_Rotation`: Euler degrees.
    pub rotation: [f32; 3],
    /// `m_Scale` (the box size for box shapes; `boxX/Y/Z` before Unity 2017.1).
    pub scale: [f32; 3],
    /// `randomDirectionAmount` `0..=1` (before Unity 5.5 the `bool randomDirection`, read as 0
    /// or 1).
    pub random_direction_amount: f32,
    /// `sphericalDirectionAmount`.
    pub spherical_direction_amount: f32,
    /// `randomPositionAmount`.
    pub random_position_amount: f32,
    /// `alignToDirection`.
    pub align_to_direction: bool,
    /// `m_Mesh` of the mesh shapes (null otherwise).
    pub mesh: PPtr,
}

impl Default for ShapeModule {
    fn default() -> Self {
        Self {
            enabled: true,
            shape_type: ShapeType::Cone,
            angle: 25.0,
            length: 5.0,
            radius: 1.0,
            radius_thickness: 1.0,
            arc: 360.0,
            box_thickness: [0.0; 3],
            donut_radius: 0.2,
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
            random_direction_amount: 0.0,
            spherical_direction_amount: 0.0,
            random_position_amount: 0.0,
            align_to_direction: false,
            mesh: PPtr::default(),
        }
    }
}

impl ShapeModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        let shape_type = ShapeType::from_unity(opt_i64(v, "type", 4));
        let scale = match v
            .get("m_Scale")
            .and_then(vec3)
            .filter(|s| s.iter().all(|x| x.is_finite()))
        {
            Some(s) => s,
            None if shape_type.is_box() => floats(v, ["boxX", "boxY", "boxZ"])
                .filter(|s| s.iter().all(|x| x.is_finite()))
                .unwrap_or(d.scale),
            None => d.scale,
        };
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            shape_type,
            angle: f32_or(v, "angle", d.angle),
            length: f32_or(v, "length", d.length),
            radius: param_or(v, "radius", d.radius),
            radius_thickness: f32_or(v, "radiusThickness", d.radius_thickness),
            arc: param_or(v, "arc", d.arc),
            box_thickness: vec3_or(v, "boxThickness", d.box_thickness),
            donut_radius: f32_or(v, "donutRadius", d.donut_radius),
            position: vec3_or(v, "m_Position", d.position),
            rotation: vec3_or(v, "m_Rotation", d.rotation),
            scale,
            random_direction_amount: f32_or(
                v,
                "randomDirectionAmount",
                v.get("randomDirection")
                    .and_then(|x| x.as_f32().or_else(|| x.as_bool().map(f32::from)))
                    .filter(|x| x.is_finite())
                    .unwrap_or(d.random_direction_amount),
            ),
            spherical_direction_amount: f32_or(
                v,
                "sphericalDirectionAmount",
                d.spherical_direction_amount,
            ),
            random_position_amount: f32_or(v, "randomPositionAmount", d.random_position_amount),
            align_to_direction: opt_bool(v, "alignToDirection", d.align_to_direction),
            mesh: opt_pptr(v, "m_Mesh").unwrap_or_default(),
        }
    }
}

/// One emission burst (`ParticleSystemEmissionBurst`).
#[derive(Debug, Clone, PartialEq)]
pub struct Burst {
    /// `time`: seconds into each loop of the system.
    pub time: f32,
    /// `countCurve` (`minCount`/`maxCount` as two constants before Unity 2017.3), evaluated at
    /// the system's normalized time.
    pub count: MinMaxCurve,
    /// `cycleCount`: how many times the burst fires per loop; 0 = every `repeat_interval`
    /// until the loop ends.
    pub cycle_count: u32,
    /// `repeatInterval`, seconds between cycles.
    pub repeat_interval: f32,
    /// `probability` `0..=1` that a cycle fires.
    pub probability: f32,
}

impl Default for Burst {
    fn default() -> Self {
        Self {
            time: 0.0,
            count: MinMaxCurve::constant(30.0),
            cycle_count: 1,
            repeat_interval: 0.01,
            probability: 1.0,
        }
    }
}

impl Burst {
    /// Reads a burst.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        let count = match v.get("countCurve") {
            Some(c) => MinMaxCurve::from_value(c),
            None => {
                let min = opt_i64(v, "minCount", 30) as f32;
                MinMaxCurve::two_constants(min, opt_i64(v, "maxCount", min as i64) as f32)
            }
        };
        Self {
            time: f32_or(v, "time", d.time),
            count,
            cycle_count: u32_or(v, "cycleCount", d.cycle_count, u32::MAX),
            repeat_interval: f32_or(v, "repeatInterval", d.repeat_interval),
            probability: f32_or(v, "probability", d.probability),
        }
    }
}

/// `EmissionModule`.
#[derive(Debug, Clone, PartialEq)]
pub struct EmissionModule {
    /// `enabled`.
    pub enabled: bool,
    /// `rateOverTime`, particles per second over the system's normalized time.
    pub rate_over_time: MinMaxCurve,
    /// `rateOverDistance`, particles per unit the emitter moves.
    pub rate_over_distance: MinMaxCurve,
    /// `m_Bursts` (the first `m_BurstCount`).
    pub bursts: Vec<Burst>,
}

impl Default for EmissionModule {
    fn default() -> Self {
        Self {
            enabled: true,
            rate_over_time: MinMaxCurve::constant(10.0),
            rate_over_distance: MinMaxCurve::constant(0.0),
            bursts: Vec::new(),
        }
    }
}

impl EmissionModule {
    /// Reads the module (also the pre-2017.1 `rate` + `m_Type` and 5.x `time0..3` bursts).
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        let zero = MinMaxCurve::constant(0.0);
        let (rate_over_time, rate_over_distance) = match (
            v.get("rateOverTime"),
            v.get("rateOverDistance"),
            v.get("rate"),
        ) {
            (None, None, Some(rate)) if opt_i64(v, "m_Type", 0) == 1 => {
                (zero, MinMaxCurve::from_value(rate))
            }
            (None, None, Some(rate)) => (MinMaxCurve::from_value(rate), zero),
            _ => (
                curve_or(v, "rateOverTime", &d.rate_over_time),
                curve_or(v, "rateOverDistance", &d.rate_over_distance),
            ),
        };
        let declared = v
            .get("m_BurstCount")
            .and_then(Value::as_i64)
            .map(|c| usize::try_from(c).unwrap_or(0));
        let bursts = match v.get("m_Bursts").and_then(Value::as_array) {
            Some(a) => a[..declared.map_or(a.len(), |c| c.min(a.len()))]
                .iter()
                .map(Burst::from_value)
                .collect(),
            // Unity 5.x: four fixed slots `time<i>`, `cnt<i>` (and `cntmax<i>` from 5.3).
            None => (0..declared.unwrap_or(0).min(4))
                .map(|i| {
                    let min = opt_i64(v, &format!("cnt{i}"), 0) as f32;
                    Burst {
                        time: f32_or(v, &format!("time{i}"), 0.0),
                        count: MinMaxCurve::two_constants(
                            min,
                            opt_i64(v, &format!("cntmax{i}"), min as i64) as f32,
                        ),
                        ..Burst::default()
                    }
                })
                .collect(),
        };
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            rate_over_time,
            rate_over_distance,
            bursts,
        }
    }
}

/// `VelocityModule` ("Velocity over Lifetime"); curves over the particle's normalized age.
#[derive(Debug, Clone, PartialEq)]
pub struct VelocityModule {
    /// `enabled`.
    pub enabled: bool,
    /// `x`, units per second.
    pub x: MinMaxCurve,
    /// `y`.
    pub y: MinMaxCurve,
    /// `z`.
    pub z: MinMaxCurve,
    /// `orbitalX`: angular velocity about the system's X axis.
    pub orbital_x: MinMaxCurve,
    /// `orbitalY`.
    pub orbital_y: MinMaxCurve,
    /// `orbitalZ`.
    pub orbital_z: MinMaxCurve,
    /// `orbitalOffsetX`: orbit centre offset.
    pub orbital_offset_x: MinMaxCurve,
    /// `orbitalOffsetY`.
    pub orbital_offset_y: MinMaxCurve,
    /// `orbitalOffsetZ`.
    pub orbital_offset_z: MinMaxCurve,
    /// `radial`: speed away from the orbit centre.
    pub radial: MinMaxCurve,
    /// `speedModifier`: multiplier of the particle speed.
    pub speed_modifier: MinMaxCurve,
    /// `inWorldSpace`: `x/y/z` are world axes rather than the system's local axes.
    pub in_world_space: bool,
}

impl Default for VelocityModule {
    fn default() -> Self {
        let zero = MinMaxCurve::constant(0.0);
        Self {
            enabled: false,
            x: zero.clone(),
            y: zero.clone(),
            z: zero.clone(),
            orbital_x: zero.clone(),
            orbital_y: zero.clone(),
            orbital_z: zero.clone(),
            orbital_offset_x: zero.clone(),
            orbital_offset_y: zero.clone(),
            orbital_offset_z: zero.clone(),
            radial: zero,
            speed_modifier: MinMaxCurve::constant(1.0),
            in_world_space: false,
        }
    }
}

impl VelocityModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            x: curve_or(v, "x", &d.x),
            y: curve_or(v, "y", &d.y),
            z: curve_or(v, "z", &d.z),
            orbital_x: curve_or(v, "orbitalX", &d.orbital_x),
            orbital_y: curve_or(v, "orbitalY", &d.orbital_y),
            orbital_z: curve_or(v, "orbitalZ", &d.orbital_z),
            orbital_offset_x: curve_or(v, "orbitalOffsetX", &d.orbital_offset_x),
            orbital_offset_y: curve_or(v, "orbitalOffsetY", &d.orbital_offset_y),
            orbital_offset_z: curve_or(v, "orbitalOffsetZ", &d.orbital_offset_z),
            radial: curve_or(v, "radial", &d.radial),
            speed_modifier: curve_or(v, "speedModifier", &d.speed_modifier),
            in_world_space: opt_bool(v, "inWorldSpace", d.in_world_space),
        }
    }
}

/// `InheritVelocityModule`: emitter velocity passed on to world-space particles.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InheritVelocityModule {
    /// `enabled`.
    pub enabled: bool,
    /// `m_Mode`.
    pub mode: InheritVelocityMode,
    /// `m_Curve`: multiplier over the particle's normalized age.
    pub curve: MinMaxCurve,
}

impl InheritVelocityModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        Self {
            enabled: opt_bool(v, "enabled", false),
            mode: if opt_i64(v, "m_Mode", 0) == 1 {
                InheritVelocityMode::Current
            } else {
                InheritVelocityMode::Initial
            },
            curve: curve_or(v, "m_Curve", &MinMaxCurve::constant(0.0)),
        }
    }
}

/// `ForceModule` ("Force over Lifetime"): acceleration over the particle's normalized age.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ForceModule {
    /// `enabled`.
    pub enabled: bool,
    /// `x`, units per second squared.
    pub x: MinMaxCurve,
    /// `y`.
    pub y: MinMaxCurve,
    /// `z`.
    pub z: MinMaxCurve,
    /// `inWorldSpace`.
    pub in_world_space: bool,
    /// `randomizePerFrame`: random modes draw a new value every frame.
    pub randomize_per_frame: bool,
}

impl ForceModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let zero = MinMaxCurve::constant(0.0);
        Self {
            enabled: opt_bool(v, "enabled", false),
            x: curve_or(v, "x", &zero),
            y: curve_or(v, "y", &zero),
            z: curve_or(v, "z", &zero),
            in_world_space: opt_bool(v, "inWorldSpace", false),
            randomize_per_frame: opt_bool(v, "randomizePerFrame", false),
        }
    }
}

/// `ClampVelocityModule` ("Limit Velocity over Lifetime").
#[derive(Debug, Clone, PartialEq)]
pub struct ClampVelocityModule {
    /// `enabled`.
    pub enabled: bool,
    /// `magnitude`: the speed limit over the particle's normalized age.
    pub magnitude: MinMaxCurve,
    /// `separateAxis`: limit each axis with `x/y/z` instead.
    pub separate_axis: bool,
    /// `x` limit.
    pub x: MinMaxCurve,
    /// `y` limit.
    pub y: MinMaxCurve,
    /// `z` limit.
    pub z: MinMaxCurve,
    /// `inWorldSpace` (separate axes only).
    pub in_world_space: bool,
    /// `dampen`: fraction `0..=1` of the excess speed removed.
    pub dampen: f32,
    /// `drag` (Unity 2017.3+): linear drag coefficient.
    pub drag: MinMaxCurve,
    /// `multiplyDragByParticleSize`.
    pub multiply_drag_by_particle_size: bool,
    /// `multiplyDragByParticleVelocity`.
    pub multiply_drag_by_particle_velocity: bool,
}

impl Default for ClampVelocityModule {
    fn default() -> Self {
        let one = MinMaxCurve::constant(1.0);
        Self {
            enabled: false,
            magnitude: one.clone(),
            separate_axis: false,
            x: one.clone(),
            y: one.clone(),
            z: one,
            in_world_space: false,
            dampen: 0.0,
            drag: MinMaxCurve::constant(0.0),
            multiply_drag_by_particle_size: true,
            multiply_drag_by_particle_velocity: true,
        }
    }
}

impl ClampVelocityModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            magnitude: curve_or(v, "magnitude", &d.magnitude),
            separate_axis: opt_bool(v, "separateAxis", d.separate_axis),
            x: curve_or(v, "x", &d.x),
            y: curve_or(v, "y", &d.y),
            z: curve_or(v, "z", &d.z),
            in_world_space: opt_bool(v, "inWorldSpace", d.in_world_space),
            dampen: f32_or(v, "dampen", d.dampen),
            drag: curve_or(v, "drag", &d.drag),
            multiply_drag_by_particle_size: opt_bool(
                v,
                "multiplyDragByParticleSize",
                d.multiply_drag_by_particle_size,
            ),
            multiply_drag_by_particle_velocity: opt_bool(
                v,
                "multiplyDragByParticleVelocity",
                d.multiply_drag_by_particle_velocity,
            ),
        }
    }
}

/// `SizeModule` ("Size over Lifetime"): multiplier of the start size.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeModule {
    /// `enabled`.
    pub enabled: bool,
    /// `curve` (X, or all axes without [`Self::separate_axes`]).
    pub curve: MinMaxCurve,
    /// `y`.
    pub y: MinMaxCurve,
    /// `z`.
    pub z: MinMaxCurve,
    /// `separateAxes`.
    pub separate_axes: bool,
}

impl Default for SizeModule {
    fn default() -> Self {
        let ramp = MinMaxCurve::curve(1.0, AnimationCurve::linear(0.0, 0.0, 1.0, 1.0));
        Self {
            enabled: false,
            curve: ramp.clone(),
            y: ramp.clone(),
            z: ramp,
            separate_axes: false,
        }
    }
}

impl SizeModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            curve: curve_or(v, "curve", &d.curve),
            y: curve_or(v, "y", &d.y),
            z: curve_or(v, "z", &d.z),
            separate_axes: opt_bool(v, "separateAxes", d.separate_axes),
        }
    }
}

/// `RotationModule` ("Rotation over Lifetime"): angular velocity, radians per second.
#[derive(Debug, Clone, PartialEq)]
pub struct RotationModule {
    /// `enabled`.
    pub enabled: bool,
    /// `x` (with [`Self::separate_axes`]).
    pub x: MinMaxCurve,
    /// `y` (with [`Self::separate_axes`]).
    pub y: MinMaxCurve,
    /// `curve`: Z, the billboard roll.
    pub curve: MinMaxCurve,
    /// `separateAxes`.
    pub separate_axes: bool,
}

impl Default for RotationModule {
    fn default() -> Self {
        Self {
            enabled: false,
            x: MinMaxCurve::constant(0.0),
            y: MinMaxCurve::constant(0.0),
            curve: MinMaxCurve::constant(std::f32::consts::FRAC_PI_4),
            separate_axes: false,
        }
    }
}

impl RotationModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            x: curve_or(v, "x", &d.x),
            y: curve_or(v, "y", &d.y),
            curve: curve_or(v, "curve", &d.curve),
            separate_axes: opt_bool(v, "separateAxes", d.separate_axes),
        }
    }
}

/// `ColorModule` ("Color over Lifetime"): multiplier of the start color.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorModule {
    /// `enabled`.
    pub enabled: bool,
    /// `gradient` over the particle's normalized age.
    pub gradient: MinMaxGradient,
}

impl Default for ColorModule {
    fn default() -> Self {
        Self {
            enabled: false,
            gradient: MinMaxGradient::gradient(Gradient::default()),
        }
    }
}

impl ColorModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            gradient: gradient_or(v, "gradient", &d.gradient),
        }
    }
}

/// A "by speed" module: `SizeBySpeedModule`, `RotationBySpeedModule` and `ColorBySpeedModule`
/// hold the fields of their over-lifetime module ([`SizeModule`], [`RotationModule`],
/// [`ColorModule`]), whose curves then run over the particle's speed instead of its age.
#[derive(Debug, Clone, PartialEq)]
pub struct BySpeed<M> {
    /// The module (`enabled` and the curves).
    pub module: M,
    /// `range`: the speeds (units per second) at the curves' 0 and 1.
    pub range: [f32; 2],
}

impl<M: Default> Default for BySpeed<M> {
    fn default() -> Self {
        Self {
            module: M::default(),
            range: [0.0, 1.0],
        }
    }
}

impl<M: Default> BySpeed<M> {
    /// Reads the module, its curves with `read`.
    pub fn from_value(v: &Value, read: impl Fn(&Value) -> M) -> Self {
        let range = v
            .get("range")
            .and_then(vec2)
            .filter(|r| r.iter().all(|x| x.is_finite()));
        Self {
            module: read(v),
            range: range.unwrap_or([0.0, 1.0]),
        }
    }
}

/// `UVModule` ("Texture Sheet Animation").
///
/// Frames are numbered like Unity's sheet: left to right, top to bottom, so frame 0 is the
/// top-left tile (texture `v` near 1).
#[derive(Debug, Clone, PartialEq)]
pub struct UvModule {
    /// `enabled`.
    pub enabled: bool,
    /// `mode`.
    pub mode: SheetMode,
    /// `timeMode`.
    pub time_mode: SheetTimeMode,
    /// `fps` of [`SheetTimeMode::Fps`].
    pub fps: f32,
    /// `frameOverTime`: normalized frame (`0..1` spans the animation).
    pub frame_over_time: MinMaxCurve,
    /// `startFrame`, normalized like [`Self::frame_over_time`]. SPEC-GAP: the inspector shows
    /// it multiplied by the frame count, as it does `frameOverTime`, which suggests normalized
    /// storage; unconfirmed.
    pub start_frame: MinMaxCurve,
    /// `speedRange` of [`SheetTimeMode::Speed`].
    pub speed_range: [f32; 2],
    /// `tilesX`, at least 1.
    pub tiles_x: u32,
    /// `tilesY`, at least 1.
    pub tiles_y: u32,
    /// `animationType`.
    pub animation_type: SheetAnimationType,
    /// `rowIndex` of [`SheetRowMode::Custom`].
    pub row_index: u32,
    /// `rowMode` (`randomRow` before Unity 2019.1).
    pub row_mode: SheetRowMode,
    /// `cycles`: repetitions over the lifetime.
    pub cycles: f32,
    /// `flipU`: fraction `0..=1` of particles mirrored horizontally.
    pub flip_u: f32,
    /// `flipV`: fraction `0..=1` of particles mirrored vertically.
    pub flip_v: f32,
}

impl Default for UvModule {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: SheetMode::Grid,
            time_mode: SheetTimeMode::Lifetime,
            fps: 30.0,
            frame_over_time: MinMaxCurve::curve(0.9999, AnimationCurve::linear(0.0, 0.0, 1.0, 1.0)),
            start_frame: MinMaxCurve::constant(0.0),
            speed_range: [0.0, 1.0],
            tiles_x: 1,
            tiles_y: 1,
            animation_type: SheetAnimationType::WholeSheet,
            row_index: 0,
            row_mode: SheetRowMode::Random,
            cycles: 1.0,
            flip_u: 0.0,
            flip_v: 0.0,
        }
    }
}

impl UvModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        let row_mode = match v.get("rowMode").and_then(Value::as_i64) {
            Some(1) => SheetRowMode::Random,
            Some(2) => SheetRowMode::MeshIndex,
            Some(_) => SheetRowMode::Custom,
            None if opt_bool(v, "randomRow", true) => SheetRowMode::Random,
            None => SheetRowMode::Custom,
        };
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            mode: if opt_i64(v, "mode", 0) == 1 {
                SheetMode::Sprites
            } else {
                SheetMode::Grid
            },
            time_mode: match opt_i64(v, "timeMode", 0) {
                1 => SheetTimeMode::Speed,
                2 => SheetTimeMode::Fps,
                _ => SheetTimeMode::Lifetime,
            },
            fps: f32_or(v, "fps", d.fps),
            frame_over_time: curve_or(v, "frameOverTime", &d.frame_over_time),
            start_frame: curve_or(v, "startFrame", &d.start_frame),
            speed_range: v
                .get("speedRange")
                .and_then(vec2)
                .filter(|r| r.iter().all(|x| x.is_finite()))
                .unwrap_or(d.speed_range),
            tiles_x: u32_or(v, "tilesX", 1, u32::MAX).max(1),
            tiles_y: u32_or(v, "tilesY", 1, u32::MAX).max(1),
            animation_type: if opt_i64(v, "animationType", 0) == 1 {
                SheetAnimationType::SingleRow
            } else {
                SheetAnimationType::WholeSheet
            },
            row_index: u32_or(v, "rowIndex", 0, u32::MAX),
            row_mode,
            cycles: f32_or(v, "cycles", d.cycles),
            flip_u: f32_or(v, "flipU", d.flip_u),
            flip_v: f32_or(v, "flipV", d.flip_v),
        }
    }
}

/// `NoiseModule`: turbulence added to particle movement.
#[derive(Debug, Clone, PartialEq)]
pub struct NoiseModule {
    /// `enabled`.
    pub enabled: bool,
    /// `strength` (X, or all axes without [`Self::separate_axes`]) over the normalized age.
    pub strength: MinMaxCurve,
    /// `strengthY`.
    pub strength_y: MinMaxCurve,
    /// `strengthZ`.
    pub strength_z: MinMaxCurve,
    /// `separateAxes`.
    pub separate_axes: bool,
    /// `frequency`: noise features per unit.
    pub frequency: f32,
    /// `damping`: strength is tied to frequency.
    pub damping: bool,
    /// `octaves` (Unity allows 1..=4).
    pub octaves: u32,
    /// `octaveMultiplier`: strength factor per extra octave.
    pub octave_multiplier: f32,
    /// `octaveScale`: frequency factor per extra octave.
    pub octave_scale: f32,
    /// `scrollSpeed`: how fast the noise field scrolls, per second. Unity's inspector says a
    /// curve here is applied over each particle's lifetime (normalized age).
    pub scroll_speed: MinMaxCurve,
    /// `positionAmount`: share of the noise applied to positions, over the normalized age.
    pub position_amount: MinMaxCurve,
}

impl Default for NoiseModule {
    fn default() -> Self {
        let one = MinMaxCurve::constant(1.0);
        Self {
            enabled: false,
            strength: one.clone(),
            strength_y: one.clone(),
            strength_z: one.clone(),
            separate_axes: false,
            frequency: 0.5,
            damping: true,
            octaves: 1,
            octave_multiplier: 0.5,
            octave_scale: 2.0,
            scroll_speed: MinMaxCurve::constant(0.0),
            position_amount: one,
        }
    }
}

impl NoiseModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            enabled: opt_bool(v, "enabled", d.enabled),
            strength: curve_or(v, "strength", &d.strength),
            strength_y: curve_or(v, "strengthY", &d.strength_y),
            strength_z: curve_or(v, "strengthZ", &d.strength_z),
            separate_axes: opt_bool(v, "separateAxes", d.separate_axes),
            frequency: f32_or(v, "frequency", d.frequency),
            damping: opt_bool(v, "damping", d.damping),
            octaves: u32_or(v, "octaves", d.octaves, 4).max(1),
            octave_multiplier: f32_or(v, "octaveMultiplier", d.octave_multiplier),
            octave_scale: f32_or(v, "octaveScale", d.octave_scale),
            scroll_speed: curve_or(v, "scrollSpeed", &d.scroll_speed),
            position_amount: curve_or(v, "positionAmount", &d.position_amount),
        }
    }
}

/// `ParticleSystemTrailMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrailMode {
    /// 0: each particle leaves a trail of the points it passed.
    #[default]
    PerParticle,
    /// 1: ribbons join the particles in order of age.
    Ribbon,
}

/// `ParticleSystemTrailTextureMode`: how the trail texture's U runs along a trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrailTextureMode {
    /// 0: once over the whole trail.
    #[default]
    Stretch,
    /// 1: once per world unit (times `textureScale`).
    Tile,
    /// 2: once over the whole trail, as if its points were evenly spaced.
    DistributePerSegment,
    /// 3: once per segment.
    RepeatPerSegment,
}

/// `TrailModule` ("Trails"), drawn with the renderer's second material.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailModule {
    /// `enabled`.
    pub enabled: bool,
    /// `mode`.
    pub mode: TrailMode,
    /// `ratio`: the chance that a particle has a trail.
    pub ratio: f32,
    /// `lifetime`: how long a trail point lasts, as a fraction of its particle's lifetime, over
    /// the particle's normalized age.
    pub lifetime: MinMaxCurve,
    /// `minVertexDistance`: how far a particle moves before its trail gets a new point.
    pub min_vertex_distance: f32,
    /// `textureMode`.
    pub texture_mode: TrailTextureMode,
    /// `textureScale` (Unity 2022.2+; `[1, 1]` before).
    pub texture_scale: [f32; 2],
    /// `ribbonCount`: the ribbons of [`TrailMode::Ribbon`].
    pub ribbon_count: u32,
    /// `worldSpace`: a local-space system's trail points stay where they were dropped.
    pub world_space: bool,
    /// `dieWithParticles`: a trail vanishes with its particle (else its points expire).
    pub die_with_particles: bool,
    /// `sizeAffectsWidth`: the width is times the particle's size.
    pub size_affects_width: bool,
    /// `sizeAffectsLifetime`: the point lifetime is times the particle's size.
    pub size_affects_lifetime: bool,
    /// `inheritParticleColor`: the color is times the particle's color.
    pub inherit_particle_color: bool,
    /// `colorOverLifetime`: the whole trail's color over the particle's normalized age.
    pub color_over_lifetime: MinMaxGradient,
    /// `widthOverTrail`: world units, from the particle (0) to the trail's end (1).
    pub width_over_trail: MinMaxCurve,
    /// `colorOverTrail`: from the particle (0) to the trail's end (1).
    pub color_over_trail: MinMaxGradient,
}

impl Default for TrailModule {
    fn default() -> Self {
        let white = MinMaxGradient::color([1.0; 4]);
        Self {
            enabled: false,
            mode: TrailMode::PerParticle,
            ratio: 1.0,
            lifetime: MinMaxCurve::constant(1.0),
            min_vertex_distance: 0.2,
            texture_mode: TrailTextureMode::Stretch,
            texture_scale: [1.0; 2],
            ribbon_count: 1,
            world_space: false,
            die_with_particles: true,
            size_affects_width: true,
            size_affects_lifetime: false,
            inherit_particle_color: true,
            color_over_lifetime: white.clone(),
            width_over_trail: MinMaxCurve::constant(1.0),
            color_over_trail: white,
        }
    }
}

impl TrailModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        let flag = |name: &str, default: bool| opt_bool(v, name, default);
        let texture_scale = v
            .get("textureScale")
            .and_then(vec2)
            .filter(|s| s.iter().all(|x| x.is_finite()));
        Self {
            enabled: flag("enabled", d.enabled),
            mode: if opt_i64(v, "mode", 0) == 1 {
                TrailMode::Ribbon
            } else {
                TrailMode::PerParticle
            },
            ratio: f32_or(v, "ratio", d.ratio).clamp(0.0, 1.0),
            lifetime: curve_or(v, "lifetime", &d.lifetime),
            min_vertex_distance: f32_or(v, "minVertexDistance", d.min_vertex_distance).max(0.0),
            texture_mode: match opt_i64(v, "textureMode", 0) {
                1 => TrailTextureMode::Tile,
                2 => TrailTextureMode::DistributePerSegment,
                3 => TrailTextureMode::RepeatPerSegment,
                _ => TrailTextureMode::Stretch,
            },
            texture_scale: texture_scale.unwrap_or(d.texture_scale),
            ribbon_count: u32_or(v, "ribbonCount", d.ribbon_count, 1 << 16).max(1),
            world_space: flag("worldSpace", d.world_space),
            die_with_particles: flag("dieWithParticles", d.die_with_particles),
            size_affects_width: flag("sizeAffectsWidth", d.size_affects_width),
            size_affects_lifetime: flag("sizeAffectsLifetime", d.size_affects_lifetime),
            inherit_particle_color: flag("inheritParticleColor", d.inherit_particle_color),
            color_over_lifetime: gradient_or(v, "colorOverLifetime", &d.color_over_lifetime),
            width_over_trail: curve_or(v, "widthOverTrail", &d.width_over_trail),
            color_over_trail: gradient_or(v, "colorOverTrail", &d.color_over_trail),
        }
    }
}

/// `ParticleSystemSubEmitterType`: what makes a parent particle fire a sub-emitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubEmitterType {
    /// 0: every parent particle emits over its life, by the sub-emitter's whole emission
    /// module (rates and bursts).
    #[default]
    Birth,
    /// 1: a parent particle collides (the sub-emitter's first burst).
    Collision,
    /// 2: a parent particle dies (the sub-emitter's first burst).
    Death,
    /// 3: a parent particle meets a trigger condition (the sub-emitter's first burst).
    Trigger,
    /// 4: a script calls `TriggerSubEmitter` (the sub-emitter's first burst).
    Manual,
}

/// One sub-emitter of a [`SubModule`]: a child `ParticleSystem` that emits from the parent's
/// particles instead of playing on its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubEmitter {
    /// `emitter`: the child `ParticleSystem` (never null).
    pub emitter: PPtr,
    /// `type`.
    pub kind: SubEmitterType,
    /// `properties`: the `INHERIT_*` bits of what the new particles take from their parent.
    pub properties: u32,
    /// `emitProbability`: the chance that a parent particle fires it, 0..=1.
    pub probability: f32,
}

impl SubEmitter {
    /// Start color times the parent's color.
    pub const INHERIT_COLOR: u32 = 1;
    /// Start size times the parent's size.
    pub const INHERIT_SIZE: u32 = 2;
    /// Start rotation plus the parent's rotation.
    pub const INHERIT_ROTATION: u32 = 4;
    /// Start lifetime times the parent's remaining lifetime.
    pub const INHERIT_LIFETIME: u32 = 8;
    /// The parent's lifetime as the sub-emitter's duration.
    pub const INHERIT_DURATION: u32 = 16;
}

/// `SubModule` ("Sub Emitters").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubModule {
    /// `enabled`.
    pub enabled: bool,
    /// `subEmitters` with an emitter, in order; before Unity 2017.1 (no list) the
    /// `subEmitterBirth`, `subEmitterBirth1`, `subEmitterCollision`, `subEmitterCollision1`,
    /// `subEmitterDeath` and `subEmitterDeath1` emitters, inheriting nothing.
    pub sub_emitters: Vec<SubEmitter>,
}

impl SubModule {
    /// Reads the module.
    pub fn from_value(v: &Value) -> Self {
        use SubEmitterType::*;
        let emitter = |v: &Value, name: &str| opt_pptr(v, name).filter(|p| !p.is_null());
        let sub_emitters = match v.get("subEmitters").and_then(Value::as_array) {
            Some(list) => list
                .iter()
                .filter_map(|e| {
                    let kind = match opt_i64(e, "type", 0) {
                        0 => Birth,
                        1 => Collision,
                        2 => Death,
                        3 => Trigger,
                        4 => Manual,
                        _ => return None,
                    };
                    Some(SubEmitter {
                        emitter: emitter(e, "emitter")?,
                        kind,
                        properties: u32_or(e, "properties", 0, 31),
                        probability: f32_or(e, "emitProbability", 1.0).clamp(0.0, 1.0),
                    })
                })
                .collect(),
            None => [
                ("subEmitterBirth", Birth),
                ("subEmitterBirth1", Birth),
                ("subEmitterCollision", Collision),
                ("subEmitterCollision1", Collision),
                ("subEmitterDeath", Death),
                ("subEmitterDeath1", Death),
            ]
            .into_iter()
            .filter_map(|(name, kind)| {
                Some(SubEmitter {
                    emitter: emitter(v, name)?,
                    kind,
                    properties: 0,
                    probability: 1.0,
                })
            })
            .collect(),
        };
        Self {
            enabled: opt_bool(v, "enabled", false),
            sub_emitters,
        }
    }
}

/// `enabled` of the modules that are read for diagnostics only (not simulated).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OtherModules {
    /// `CollisionModule`.
    pub collision: bool,
    /// `TriggerModule`.
    pub trigger: bool,
    /// `LightsModule`.
    pub lights: bool,
    /// `CustomDataModule`.
    pub custom_data: bool,
    /// `ExternalForcesModule`.
    pub external_forces: bool,
    /// `LifetimeByEmitterSpeedModule` (Unity 2021.2+).
    pub lifetime_by_emitter_speed: bool,
}

impl OtherModules {
    /// Reads the flags from a `ParticleSystem` value.
    pub fn from_value(v: &Value) -> Self {
        let on = |m: &str| v.get(m).is_some_and(|m| opt_bool(m, "enabled", false));
        Self {
            collision: on("CollisionModule"),
            trigger: on("TriggerModule"),
            lights: on("LightsModule"),
            custom_data: on("CustomDataModule"),
            external_forces: on("ExternalForcesModule"),
            lifetime_by_emitter_speed: on("LifetimeByEmitterSpeedModule"),
        }
    }

    /// Whether any of these unsimulated modules is enabled.
    pub fn any(&self) -> bool {
        let Self {
            collision,
            trigger,
            lights,
            custom_data,
            external_forces,
            lifetime_by_emitter_speed,
        } = *self;
        collision
            || trigger
            || lights
            || custom_data
            || external_forces
            || lifetime_by_emitter_speed
    }
}

// ---------------------------------------------------------------------------------------------
// ParticleSystem / ParticleSystemRenderer
// ---------------------------------------------------------------------------------------------

/// `ParticleSystem` (class 198).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystem {
    /// Owning GameObject.
    pub game_object: PPtr,
    /// `lengthInSec`: duration of one loop, seconds.
    pub duration: f32,
    /// `simulationSpeed`: time multiplier.
    pub simulation_speed: f32,
    /// `looping`.
    pub looping: bool,
    /// `prewarm`: a looping system starts as if one loop had already run.
    pub prewarm: bool,
    /// `playOnAwake`.
    pub play_on_awake: bool,
    /// `startDelay`, seconds (a plain float in old files).
    pub start_delay: MinMaxCurve,
    /// `moveWithTransform` (a bool before Unity 5.5: true = local).
    pub simulation_space: SimulationSpace,
    /// `moveWithCustomTransform` of [`SimulationSpace::Custom`].
    pub custom_simulation_space: PPtr,
    /// `scalingMode`.
    pub scaling_mode: ScalingMode,
    /// `randomSeed`, used when [`Self::auto_random_seed`] is off.
    pub random_seed: u32,
    /// `autoRandomSeed`.
    pub auto_random_seed: bool,
    /// `InitialModule`.
    pub initial: InitialModule,
    /// `ShapeModule`.
    pub shape: ShapeModule,
    /// `EmissionModule`.
    pub emission: EmissionModule,
    /// `VelocityModule`.
    pub velocity: VelocityModule,
    /// `InheritVelocityModule`.
    pub inherit_velocity: InheritVelocityModule,
    /// `ForceModule`.
    pub force: ForceModule,
    /// `ClampVelocityModule` (limit velocity).
    pub clamp_velocity: ClampVelocityModule,
    /// `SizeModule`.
    pub size: SizeModule,
    /// `RotationModule`.
    pub rotation: RotationModule,
    /// `ColorModule`.
    pub color: ColorModule,
    /// `SizeBySpeedModule`.
    pub size_by_speed: BySpeed<SizeModule>,
    /// `RotationBySpeedModule`.
    pub rotation_by_speed: BySpeed<RotationModule>,
    /// `ColorBySpeedModule`.
    pub color_by_speed: BySpeed<ColorModule>,
    /// `UVModule`.
    pub uv: UvModule,
    /// `TrailModule`.
    pub trails: TrailModule,
    /// `NoiseModule`.
    pub noise: NoiseModule,
    /// `SubModule`.
    pub sub_emitters: SubModule,
    /// Modules read for diagnostics only.
    pub other: OtherModules,
}

impl Default for ParticleSystem {
    /// A newly created Unity particle system on a null GameObject.
    fn default() -> Self {
        Self {
            game_object: PPtr::default(),
            duration: 5.0,
            simulation_speed: 1.0,
            looping: true,
            prewarm: false,
            play_on_awake: true,
            start_delay: MinMaxCurve::constant(0.0),
            simulation_space: SimulationSpace::Local,
            custom_simulation_space: PPtr::default(),
            scaling_mode: ScalingMode::Local,
            random_seed: 0,
            auto_random_seed: true,
            initial: InitialModule::default(),
            shape: ShapeModule::default(),
            emission: EmissionModule::default(),
            velocity: VelocityModule::default(),
            inherit_velocity: InheritVelocityModule::default(),
            force: ForceModule::default(),
            clamp_velocity: ClampVelocityModule::default(),
            size: SizeModule::default(),
            rotation: RotationModule::default(),
            color: ColorModule::default(),
            size_by_speed: BySpeed::default(),
            rotation_by_speed: BySpeed::default(),
            color_by_speed: BySpeed::default(),
            uv: UvModule::default(),
            trails: TrailModule::default(),
            noise: NoiseModule::default(),
            sub_emitters: SubModule::default(),
            other: OtherModules::default(),
        }
    }
}

fn module<T: Default>(v: &Value, name: &str, read: impl Fn(&Value) -> T) -> T {
    v.get(name).map(read).unwrap_or_default()
}

impl ParticleSystem {
    /// Extracts from a decoded value. Only `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "ParticleSystem";
        let d = Self::default();
        let simulation_space = match v.get("moveWithTransform") {
            // Unity < 5.5: `bool moveWithTransform`, true = local space.
            Some(Value::Bool(local)) => {
                if *local {
                    SimulationSpace::Local
                } else {
                    SimulationSpace::World
                }
            }
            Some(x) => x
                .as_i64()
                .map_or(d.simulation_space, SimulationSpace::from_unity),
            None => d.simulation_space,
        };
        Ok(Self {
            game_object: req_pptr(v, C, "m_GameObject")?,
            duration: f32_or(v, "lengthInSec", d.duration),
            simulation_speed: f32_or(v, "simulationSpeed", d.simulation_speed),
            looping: opt_bool(v, "looping", d.looping),
            prewarm: opt_bool(v, "prewarm", d.prewarm),
            play_on_awake: opt_bool(v, "playOnAwake", d.play_on_awake),
            start_delay: curve_or(v, "startDelay", &d.start_delay),
            simulation_space,
            custom_simulation_space: opt_pptr(v, "moveWithCustomTransform").unwrap_or_default(),
            scaling_mode: ScalingMode::from_unity(opt_i64(v, "scalingMode", 1)),
            // The 32-bit pattern is kept when a version stores the seed signed.
            random_seed: opt_i64(v, "randomSeed", 0) as u32,
            auto_random_seed: opt_bool(v, "autoRandomSeed", d.auto_random_seed),
            initial: module(v, "InitialModule", InitialModule::from_value),
            shape: module(v, "ShapeModule", ShapeModule::from_value),
            emission: module(v, "EmissionModule", EmissionModule::from_value),
            velocity: module(v, "VelocityModule", VelocityModule::from_value),
            inherit_velocity: module(
                v,
                "InheritVelocityModule",
                InheritVelocityModule::from_value,
            ),
            force: module(v, "ForceModule", ForceModule::from_value),
            clamp_velocity: module(v, "ClampVelocityModule", ClampVelocityModule::from_value),
            size: module(v, "SizeModule", SizeModule::from_value),
            rotation: module(v, "RotationModule", RotationModule::from_value),
            color: module(v, "ColorModule", ColorModule::from_value),
            size_by_speed: module(v, "SizeBySpeedModule", |m| {
                BySpeed::from_value(m, SizeModule::from_value)
            }),
            rotation_by_speed: module(v, "RotationBySpeedModule", |m| {
                BySpeed::from_value(m, RotationModule::from_value)
            }),
            color_by_speed: module(v, "ColorBySpeedModule", |m| {
                BySpeed::from_value(m, ColorModule::from_value)
            }),
            uv: module(v, "UVModule", UvModule::from_value),
            trails: module(v, "TrailModule", TrailModule::from_value),
            noise: module(v, "NoiseModule", NoiseModule::from_value),
            sub_emitters: module(v, "SubModule", SubModule::from_value),
            other: OtherModules::from_value(v),
        })
    }
}

/// `ParticleSystemRenderer` (class 199).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemRenderer {
    /// Shared renderer fields; `materials[0]` draws the particles, `materials[1]` the trails.
    pub base: RendererBase,
    /// `m_RenderMode`.
    pub render_mode: ParticleRenderMode,
    /// `m_SortMode`.
    pub sort_mode: ParticleSortMode,
    /// `m_MinParticleSize`: smallest on-screen size, as a fraction of the viewport.
    pub min_particle_size: f32,
    /// `m_MaxParticleSize`: largest on-screen size, as a fraction of the viewport.
    pub max_particle_size: f32,
    /// `m_LengthScale` of stretched billboards: length relative to the particle size.
    pub length_scale: f32,
    /// `m_VelocityScale` of stretched billboards: extra length per unit of speed.
    pub velocity_scale: f32,
    /// `m_CameraVelocityScale` of stretched billboards: extra length per unit of camera speed.
    pub camera_velocity_scale: f32,
    /// `m_SortingFudge`: bias when sorting against other transparent renderers.
    pub sorting_fudge: f32,
    /// `m_RenderAlignment`.
    pub render_alignment: ParticleRenderAlignment,
    /// `m_Pivot`: pivot offset in particle sizes.
    pub pivot: [f32; 3],
    /// `m_Flip` (Unity 2018.3+): fraction `0..=1` of particles mirrored per axis.
    pub flip: [f32; 3],
    /// `m_Mesh` of [`ParticleRenderMode::Mesh`].
    pub mesh: PPtr,
    /// The non-null of `m_Mesh`, `m_Mesh1`, `m_Mesh2`, `m_Mesh3`, in that order.
    pub meshes: Vec<PPtr>,
    /// `m_ApplyActiveColorSpace`: particle colors are converted to linear in linear projects.
    /// SPEC-GAP: absent in older files, read as `false` (no conversion, the behavior before the
    /// option existed); unconfirmed.
    pub apply_active_color_space: bool,
}

impl Default for ParticleSystemRenderer {
    /// The renderer of a newly created Unity particle system on a null GameObject.
    fn default() -> Self {
        let null = Value::Object(Object {
            type_name: "PPtr<GameObject>".into(),
            fields: vec![
                ("m_FileID".into(), Value::Int(0)),
                ("m_PathID".into(), Value::Int(0)),
            ],
        });
        let v = Value::Object(Object {
            type_name: "ParticleSystemRenderer".into(),
            fields: vec![
                ("m_GameObject".into(), null),
                ("m_Enabled".into(), Value::Bool(true)),
                ("m_Materials".into(), Value::Array(Vec::new())),
                ("m_ApplyActiveColorSpace".into(), Value::Bool(true)),
            ],
        });
        // A constant, well-formed value: `from_value` only fails on a missing or malformed
        // `m_GameObject` / `m_Materials`, which this value has.
        Self::from_value(&v).unwrap_or_else(|_| unreachable!("constant renderer value decodes"))
    }
}

impl ParticleSystemRenderer {
    /// Extracts from a decoded value. Only `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "ParticleSystemRenderer";
        Ok(Self {
            base: RendererBase::from_value(v, C)?,
            render_mode: ParticleRenderMode::from_unity(opt_i64(v, "m_RenderMode", 0)),
            sort_mode: ParticleSortMode::from_unity(opt_i64(v, "m_SortMode", 0)),
            min_particle_size: f32_or(v, "m_MinParticleSize", 0.0),
            max_particle_size: f32_or(v, "m_MaxParticleSize", 0.5),
            length_scale: f32_or(v, "m_LengthScale", 2.0),
            velocity_scale: f32_or(v, "m_VelocityScale", 0.0),
            camera_velocity_scale: f32_or(v, "m_CameraVelocityScale", 0.0),
            sorting_fudge: f32_or(v, "m_SortingFudge", 0.0),
            render_alignment: ParticleRenderAlignment::from_unity(opt_i64(
                v,
                "m_RenderAlignment",
                0,
            )),
            pivot: vec3_or(v, "m_Pivot", [0.0; 3]),
            flip: vec3_or(v, "m_Flip", [0.0; 3]),
            mesh: opt_pptr(v, "m_Mesh").unwrap_or_default(),
            meshes: ["m_Mesh", "m_Mesh1", "m_Mesh2", "m_Mesh3"]
                .into_iter()
                .filter_map(|n| opt_pptr(v, n))
                .filter(|p| !p.is_null())
                .collect(),
            apply_active_color_space: opt_bool(v, "m_ApplyActiveColorSpace", false),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Bundle-level lookup
// ---------------------------------------------------------------------------------------------

/// One `ParticleSystem` component resolved to its scene node, with the
/// `ParticleSystemRenderer` of the same GameObject.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemInfo {
    /// The `ParticleSystem` component.
    pub object: ObjectRef,
    /// Scene node of its GameObject (index into [`Scene::nodes`]); its world matrix is the
    /// system's Transform.
    pub node: usize,
    /// The system.
    pub system: ParticleSystem,
    /// The renderer on the same GameObject; `None` when there is none or it failed to decode
    /// (Unity then draws nothing).
    pub renderer: Option<(ObjectRef, ParticleSystemRenderer)>,
    /// The GameObject and all its ancestors are active.
    pub active_in_hierarchy: bool,
}

fn node_of(bundle: &LoadedBundle, scene: &Scene, file: usize, go: PPtr) -> Option<usize> {
    bundle
        .resolve(file, go)
        .and_then(|g| scene.node_for_game_object(g))
}

/// Every `ParticleSystem` whose GameObject is in `scene`, in object order. Systems and renderers
/// that fail to decode, or whose GameObject has no node, are logged and skipped.
pub fn read_particle_systems(bundle: &LoadedBundle, scene: &Scene) -> Vec<ParticleSystemInfo> {
    let active = active_in_hierarchy(scene);
    let mut renderers: HashMap<usize, (ObjectRef, ParticleSystemRenderer)> = HashMap::new();
    for r in bundle.objects_of_class(CLASS_PARTICLE_SYSTEM_RENDERER) {
        match bundle.particle_system_renderer(r) {
            Ok(pr) => match node_of(bundle, scene, r.file, pr.base.game_object) {
                Some(node) => {
                    renderers.entry(node).or_insert((r, pr));
                }
                None => tracing::debug!(?r, "ParticleSystemRenderer without a scene GameObject"),
            },
            Err(e) => tracing::warn!(?r, error = %e, "skipping undecodable ParticleSystemRenderer"),
        }
    }
    let mut out = Vec::new();
    for r in bundle.objects_of_class(CLASS_PARTICLE_SYSTEM) {
        let system = match bundle.particle_system(r) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(?r, error = %e, "skipping undecodable ParticleSystem");
                continue;
            }
        };
        let Some(node) = node_of(bundle, scene, r.file, system.game_object) else {
            tracing::debug!(?r, "ParticleSystem without a scene GameObject");
            continue;
        };
        out.push(ParticleSystemInfo {
            object: r,
            node,
            renderer: renderers.get(&node).cloned(),
            active_in_hierarchy: active.get(node).copied().unwrap_or(false),
            system,
        });
    }
    out.sort_by_key(|p| p.object);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::test_build::{build as build_bundle, Comp};
    use crate::classes::test_values::{obj, pptr, s, v3};
    use crate::serialized::test_build::{build as build_file, TypeSpec};
    use crate::typetree::{TypeTree, TypeTreeNode, ALIGN_BYTES};
    use crate::value::test_write::write_object;
    use crate::{Error, LoadOptions};

    fn f(x: f32) -> Value {
        Value::Float(x)
    }

    fn int(x: i64) -> Value {
        Value::Int(x)
    }

    fn key(t: f32, v: f32, in_slope: f32, out_slope: f32) -> Value {
        obj(
            "Keyframe",
            vec![
                ("time", f(t)),
                ("value", f(v)),
                ("inSlope", f(in_slope)),
                ("outSlope", f(out_slope)),
                ("weightedMode", int(0)),
                ("inWeight", f(DEFAULT_TANGENT_WEIGHT)),
                ("outWeight", f(DEFAULT_TANGENT_WEIGHT)),
            ],
        )
    }

    fn curve(keys: Vec<Value>) -> Value {
        obj(
            "AnimationCurve",
            vec![
                ("m_Curve", Value::Array(keys)),
                ("m_PreInfinity", int(2)),
                ("m_PostInfinity", int(2)),
                ("m_RotationOrder", int(4)),
            ],
        )
    }

    fn mmc(state: u64, scalar: f32, min_scalar: f32, max: Value, min: Value) -> Value {
        obj(
            "MinMaxCurve",
            vec![
                ("minMaxState", Value::UInt(state)),
                ("scalar", f(scalar)),
                ("minScalar", f(min_scalar)),
                ("maxCurve", max),
                ("minCurve", min),
            ],
        )
    }

    fn constant(x: f32) -> Value {
        mmc(
            0,
            x,
            x,
            curve(vec![key(0.0, x, 0.0, 0.0)]),
            curve(vec![key(0.0, x, 0.0, 0.0)]),
        )
    }

    fn rgba(c: [f32; 4]) -> Value {
        obj(
            "ColorRGBA",
            vec![
                ("r", f(c[0])),
                ("g", f(c[1])),
                ("b", f(c[2])),
                ("a", f(c[3])),
            ],
        )
    }

    /// `colors` / `alphas` as `(time, value)`; unused slots are zero like Unity writes them.
    fn gradient(colors: &[(f32, [f32; 3])], alphas: &[(f32, f32)], mode: i64) -> Value {
        let mut fields: Vec<(String, Value)> = Vec::new();
        for i in 0..8 {
            let c = colors.get(i).map_or([0.0; 3], |c| c.1);
            let a = alphas.get(i).map_or(0.0, |a| a.1);
            fields.push((format!("key{i}"), rgba([c[0], c[1], c[2], a])));
        }
        for i in 0..8 {
            let t = colors.get(i).map_or(0.0, |c| c.0);
            fields.push((
                format!("ctime{i}"),
                Value::UInt((t * 65535.0).round() as u64),
            ));
        }
        for i in 0..8 {
            let t = alphas.get(i).map_or(0.0, |a| a.0);
            fields.push((
                format!("atime{i}"),
                Value::UInt((t * 65535.0).round() as u64),
            ));
        }
        fields.push(("m_Mode".into(), int(mode)));
        fields.push(("m_NumColorKeys".into(), Value::UInt(colors.len() as u64)));
        fields.push(("m_NumAlphaKeys".into(), Value::UInt(alphas.len() as u64)));
        Value::Object(Object {
            type_name: "Gradient".into(),
            fields,
        })
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn curve_hermite_clamp_and_steps() {
        // Slopes of 1 at both ends of a 0..1 ramp: the Hermite is the straight line.
        let line = AnimationCurve::from_value(&curve(vec![
            key(0.0, 0.0, 1.0, 1.0),
            key(1.0, 1.0, 1.0, 1.0),
        ]));
        for t in [0.1, 0.25, 0.5, 0.9] {
            assert!(close(line.evaluate(t), t), "{t}");
        }
        // Clamped outside the keys, NaN reads the first key.
        assert_eq!(line.evaluate(-3.0), 0.0);
        assert_eq!(line.evaluate(7.0), 1.0);
        assert_eq!(line.evaluate(f32::NAN), 0.0);

        // Flat tangents: smoothstep 3s^2 - 2s^3, over a 2-second segment scaled by the values.
        let ease = AnimationCurve::from_value(&curve(vec![
            key(0.0, 1.0, 0.0, 0.0),
            key(2.0, 3.0, 0.0, 0.0),
        ]));
        let s: f32 = 0.25;
        assert!(close(
            ease.evaluate(0.5),
            1.0 + 2.0 * (3.0 * s * s - 2.0 * s * s * s)
        ));
        // Tangents are scaled by the segment length: slope 2 over 2 s from 0 overshoots nothing
        // at the ends but adds h10 * dt * m0 inside.
        let sloped = AnimationCurve::from_value(&curve(vec![
            key(0.0, 0.0, 0.0, 2.0),
            key(2.0, 0.0, 0.0, 0.0),
        ]));
        let h10 = s * s * s - 2.0 * s * s + s;
        assert!(close(sloped.evaluate(0.5), h10 * 2.0 * 2.0));

        // Infinite slope = constant (stepped) segment holding the left key.
        let step = AnimationCurve::from_value(&curve(vec![
            key(0.0, 5.0, 0.0, f32::INFINITY),
            key(1.0, 9.0, f32::INFINITY, 0.0),
        ]));
        assert_eq!(step.evaluate(0.99), 5.0);
        assert_eq!(step.evaluate(1.0), 9.0);

        // Keys out of order and non-finite keys are tolerated.
        let messy = AnimationCurve::from_value(&curve(vec![
            key(1.0, 1.0, 1.0, 1.0),
            key(f32::NAN, 4.0, 0.0, 0.0),
            key(0.0, 0.0, 1.0, 1.0),
        ]));
        assert_eq!(messy.keys.len(), 2);
        assert!(close(messy.evaluate(0.5), 0.5));
        // Empty and single-key curves.
        assert_eq!(
            AnimationCurve::from_value(&curve(vec![])).evaluate(0.5),
            0.0
        );
        assert_eq!(
            AnimationCurve::from_value(&curve(vec![key(0.3, 7.0, 0.0, 0.0)])).evaluate(0.9),
            7.0
        );
        assert_eq!(
            AnimationCurve::from_value(&obj("AnimationCurve", vec![]))
                .keys
                .len(),
            0
        );
    }

    #[test]
    fn weighted_tangents() {
        let weighted = |w_out: f32, w_in: f32| {
            let mut a = Keyframe::new(0.0, 0.0, 0.0, 3.0);
            a.weighted_mode = WEIGHTED_OUT;
            a.out_weight = w_out;
            let mut b = Keyframe::new(1.0, 1.0, 3.0, 0.0);
            b.weighted_mode = WEIGHTED_IN;
            b.in_weight = w_in;
            AnimationCurve {
                keys: vec![a, b],
                pre_infinity: 2,
                post_infinity: 2,
            }
        };
        let hermite = AnimationCurve {
            keys: vec![
                Keyframe::new(0.0, 0.0, 0.0, 3.0),
                Keyframe::new(1.0, 1.0, 3.0, 0.0),
            ],
            pre_infinity: 2,
            post_infinity: 2,
        };
        // Weights of 1/3 are the Hermite curve; slightly different weights stay close to it.
        let third = weighted(DEFAULT_TANGENT_WEIGHT, DEFAULT_TANGENT_WEIGHT);
        let near = weighted(0.3334, 0.3333);
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            assert!(close(third.evaluate(t), hermite.evaluate(t)), "{t}");
            assert!((near.evaluate(t) - hermite.evaluate(t)).abs() < 1e-3, "{t}");
        }
        // Heavier weights pull the curve towards the tangent lines; ends stay fixed.
        let heavy = weighted(0.9, 0.9);
        assert_eq!(heavy.evaluate(0.0), 0.0);
        assert_eq!(heavy.evaluate(1.0), 1.0);
        assert!(heavy.evaluate(0.5).is_finite());
        assert!(
            (heavy.evaluate(0.5) - 0.5).abs() < 1e-3,
            "symmetric weights keep the midpoint"
        );
        assert!(heavy.evaluate(0.2) > hermite.evaluate(0.2));
        // Weights outside 0..=1 are clamped instead of producing a non-monotone time.
        assert!(weighted(5.0, -2.0).evaluate(0.4).is_finite());
    }

    #[test]
    fn min_max_curve_modes() {
        let ramp = || curve(vec![key(0.0, 0.0, 1.0, 1.0), key(1.0, 1.0, 1.0, 1.0)]);
        let flat = |x: f32| curve(vec![key(0.0, x, 0.0, 0.0), key(1.0, x, 0.0, 0.0)]);

        let c = MinMaxCurve::from_value(&constant(4.0));
        assert_eq!(c.mode, MinMaxCurveMode::Constant);
        assert_eq!(c.evaluate(0.7, 0.3), 4.0);

        let c = MinMaxCurve::from_value(&mmc(1, 2.0, 2.0, ramp(), ramp()));
        assert!(close(c.evaluate(0.5, 0.9), 1.0));

        let c = MinMaxCurve::from_value(&mmc(2, 3.0, 3.0, flat(1.0), flat(0.0)));
        assert!(close(c.evaluate(0.5, 0.25), 0.75));

        let c = MinMaxCurve::from_value(&mmc(3, 10.0, 2.0, flat(1.0), flat(1.0)));
        assert_eq!(c.mode, MinMaxCurveMode::TwoConstants);
        assert!(close(c.evaluate(0.0, 0.0), 2.0));
        assert!(close(c.evaluate(0.0, 1.0), 10.0));
        assert!(close(c.evaluate(0.0, 0.5), 6.0));
        // rand outside 0..=1 is clamped.
        assert!(close(c.evaluate(0.0, 9.0), 10.0));

        // Before Unity 5.3: no minScalar; the lower constant is minCurve's first key * scalar.
        let old = obj(
            "MinMaxCurve",
            vec![
                ("scalar", f(4.0)),
                ("maxCurve", flat(1.0)),
                ("minCurve", flat(0.25)),
                ("minMaxState", int(3)),
            ],
        );
        let c = MinMaxCurve::from_value(&old);
        assert_eq!(c.min_scalar, 1.0);
        assert!(close(c.evaluate(0.0, 0.0), 1.0));
        // A bare float (e.g. gravityModifier before 2018.1) is a constant.
        assert_eq!(MinMaxCurve::from_value(&f(0.5)), MinMaxCurve::constant(0.5));
        assert_eq!(
            MinMaxCurve::from_value(&f(f32::NAN)),
            MinMaxCurve::constant(0.0)
        );
    }

    #[test]
    fn gradient_blend_fixed_and_alpha() {
        let red_to_blue = gradient(
            &[(0.0, [1.0, 0.0, 0.0]), (1.0, [0.0, 0.0, 1.0])],
            &[(0.0, 1.0), (0.5, 0.0)],
            0,
        );
        let g = Gradient::from_value(&red_to_blue);
        assert_eq!(g.color_keys.len(), 2);
        let c = g.evaluate(0.5);
        assert!(close(c[0], 0.5) && close(c[2], 0.5), "{c:?}");
        assert!(close(g.evaluate(0.25)[3], 0.5));
        assert!(close(g.evaluate(0.9)[3], 0.0));
        assert_eq!(g.evaluate(-1.0), [1.0, 0.0, 0.0, 1.0]);

        // Fixed: the first key whose time is greater than t.
        let fixed = gradient(
            &[
                (0.25, [1.0, 0.0, 0.0]),
                (0.75, [0.0, 1.0, 0.0]),
                (1.0, [0.0, 0.0, 1.0]),
            ],
            &[(1.0, 1.0)],
            1,
        );
        let g = Gradient::from_value(&fixed);
        assert_eq!(g.mode, GradientMode::Fixed);
        assert_eq!(g.evaluate(0.1), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(g.evaluate(0.5), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(g.evaluate(0.8), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(g.evaluate(1.0), [0.0, 0.0, 1.0, 1.0]);

        // Key counts are clamped to 8; unsorted keys are sorted.
        let mut v = gradient(&[(1.0, [0.0; 3]), (0.0, [1.0; 3])], &[(0.0, 1.0)], 0);
        if let Value::Object(o) = &mut v {
            for (n, val) in &mut o.fields {
                if n == "m_NumColorKeys" {
                    *val = Value::UInt(200);
                }
            }
        }
        let g = Gradient::from_value(&v);
        assert_eq!(g.color_keys.len(), Gradient::MAX_KEYS);
        assert!(g.color_keys.windows(2).all(|w| w[0].time <= w[1].time));

        // Unity < 5.6 keys are ColorRGBA32.
        let old = obj(
            "Gradient",
            vec![
                (
                    "key0",
                    obj("ColorRGBA", vec![("rgba", Value::UInt(0xFF00_00FF))]),
                ),
                ("ctime0", Value::UInt(0)),
                ("atime0", Value::UInt(0)),
                ("m_NumColorKeys", Value::UInt(1)),
                ("m_NumAlphaKeys", Value::UInt(1)),
            ],
        );
        assert_eq!(
            Gradient::from_value(&old).evaluate(0.3),
            [1.0, 0.0, 0.0, 1.0]
        );
        // No keys: opaque white.
        let empty = Gradient {
            color_keys: vec![],
            alpha_keys: vec![],
            mode: GradientMode::Blend,
        };
        assert_eq!(empty.evaluate(0.5), [1.0; 4]);
    }

    #[test]
    fn min_max_gradient_modes() {
        let g = |mode: u64| {
            obj(
                "MinMaxGradient",
                vec![
                    ("minMaxState", Value::UInt(mode)),
                    ("minColor", rgba([0.0, 0.0, 0.0, 0.0])),
                    ("maxColor", rgba([1.0, 1.0, 1.0, 1.0])),
                    (
                        "maxGradient",
                        gradient(
                            &[(0.0, [1.0, 0.0, 0.0]), (1.0, [0.0, 1.0, 0.0])],
                            &[(0.0, 1.0)],
                            0,
                        ),
                    ),
                    (
                        "minGradient",
                        gradient(&[(0.0, [0.0, 0.0, 1.0])], &[(0.0, 0.0)], 0),
                    ),
                ],
            )
        };
        let eval = |mode: u64, t: f32, r: f32| MinMaxGradient::from_value(&g(mode)).evaluate(t, r);
        assert_eq!(eval(0, 0.3, 0.3), [1.0; 4]);
        assert_eq!(eval(1, 1.0, 0.3), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(eval(2, 0.0, 0.25), [0.25; 4]);
        let two = eval(3, 0.0, 0.5);
        assert!(
            close(two[0], 0.5) && close(two[2], 0.5) && close(two[3], 0.5),
            "{two:?}"
        );
        // RandomColor samples the max gradient at the random draw.
        assert_eq!(eval(4, 0.0, 1.0), [0.0, 1.0, 0.0, 1.0]);
        // A bare color reads as a constant.
        assert_eq!(
            MinMaxGradient::from_value(&rgba([0.5, 0.5, 0.5, 1.0])).evaluate(0.0, 0.0),
            [0.5, 0.5, 0.5, 1.0]
        );
    }

    fn sample_system() -> Value {
        let burst = obj(
            "ParticleSystemEmissionBurst",
            vec![
                ("time", f(0.5)),
                ("countCurve", constant(12.0)),
                ("cycleCount", int(3)),
                ("repeatInterval", f(0.25)),
                ("probability", f(0.5)),
            ],
        );
        let module = |name: &str, fields: Vec<(&str, Value)>| obj(name, fields);
        obj(
            "ParticleSystem",
            vec![
                ("m_GameObject", pptr(0, 5)),
                ("lengthInSec", f(2.0)),
                ("simulationSpeed", f(1.5)),
                ("looping", Value::Bool(false)),
                ("prewarm", Value::Bool(true)),
                ("playOnAwake", Value::Bool(false)),
                (
                    "startDelay",
                    mmc(3, 0.5, 0.25, curve(vec![]), curve(vec![])),
                ),
                ("moveWithTransform", int(1)),
                ("moveWithCustomTransform", pptr(0, 0)),
                ("scalingMode", int(0)),
                ("randomSeed", int(-1)),
                ("autoRandomSeed", Value::Bool(false)),
                (
                    "InitialModule",
                    module(
                        "InitialModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("startLifetime", constant(3.0)),
                            ("startSpeed", mmc(3, 4.0, 2.0, curve(vec![]), curve(vec![]))),
                            (
                                "startColor",
                                obj(
                                    "MinMaxGradient",
                                    vec![
                                        ("minMaxState", Value::UInt(0)),
                                        ("minColor", rgba([1.0; 4])),
                                        ("maxColor", rgba([1.0, 0.5, 0.25, 0.8])),
                                        (
                                            "maxGradient",
                                            gradient(&[(0.0, [1.0; 3])], &[(0.0, 1.0)], 0),
                                        ),
                                        (
                                            "minGradient",
                                            gradient(&[(0.0, [1.0; 3])], &[(0.0, 1.0)], 0),
                                        ),
                                    ],
                                ),
                            ),
                            ("startSize", constant(0.5)),
                            ("startRotation", constant(1.0)),
                            ("rotation3D", Value::Bool(false)),
                            ("randomizeRotationDirection", f(0.5)),
                            ("gravityModifier", constant(0.75)),
                            ("maxNumParticles", int(64)),
                        ],
                    ),
                ),
                (
                    "ShapeModule",
                    module(
                        "ShapeModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("type", int(0)),
                            ("angle", f(10.0)),
                            ("radiusThickness", f(0.0)),
                            ("m_Position", v3(1.0, 2.0, 3.0)),
                            ("m_Rotation", v3(-90.0, 0.0, 0.0)),
                            ("m_Scale", v3(2.0, 2.0, 2.0)),
                            ("alignToDirection", Value::Bool(true)),
                            (
                                "radius",
                                obj(
                                    "MultiModeParameter",
                                    vec![
                                        ("value", f(3.0)),
                                        ("mode", int(0)),
                                        ("spread", f(0.0)),
                                        ("speed", constant(1.0)),
                                    ],
                                ),
                            ),
                            (
                                "arc",
                                obj(
                                    "MultiModeParameter",
                                    vec![
                                        ("value", f(180.0)),
                                        ("mode", int(0)),
                                        ("spread", f(0.0)),
                                        ("speed", constant(1.0)),
                                    ],
                                ),
                            ),
                        ],
                    ),
                ),
                (
                    "EmissionModule",
                    module(
                        "EmissionModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("rateOverTime", constant(20.0)),
                            ("rateOverDistance", constant(1.0)),
                            ("m_BurstCount", int(1)),
                            ("m_Bursts", Value::Array(vec![burst.clone(), burst])),
                        ],
                    ),
                ),
                (
                    "UVModule",
                    module(
                        "UVModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("tilesX", int(4)),
                            ("tilesY", int(0)),
                            ("animationType", int(1)),
                            ("rowMode", int(0)),
                            ("rowIndex", int(2)),
                            ("cycles", f(2.0)),
                            ("flipU", f(0.5)),
                        ],
                    ),
                ),
                (
                    "TrailModule",
                    module(
                        "TrailModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("mode", int(1)),
                            ("ratio", f(2.0)),
                            ("lifetime", constant(0.5)),
                            ("minVertexDistance", f(-1.0)),
                            ("textureMode", int(3)),
                            ("ribbonCount", int(0)),
                            ("dieWithParticles", Value::Bool(false)),
                            ("widthOverTrail", constant(0.25)),
                        ],
                    ),
                ),
                (
                    "LightsModule",
                    module("LightsModule", vec![("enabled", Value::Bool(true))]),
                ),
                (
                    "CollisionModule",
                    module("CollisionModule", vec![("enabled", Value::Bool(false))]),
                ),
                (
                    "SizeBySpeedModule",
                    module(
                        "SizeBySpeedModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("curve", constant(2.0)),
                            ("range", obj("Vector2f", vec![("x", f(1.0)), ("y", f(4.0))])),
                        ],
                    ),
                ),
                (
                    "ColorBySpeedModule",
                    module(
                        "ColorBySpeedModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            (
                                "range",
                                obj("Vector2f", vec![("x", f(f32::NAN)), ("y", f(2.0))]),
                            ),
                        ],
                    ),
                ),
                (
                    "SubModule",
                    module(
                        "SubModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            (
                                "subEmitters",
                                Value::Array(vec![
                                    sub_emitter(
                                        7,
                                        2,
                                        vec![("properties", int(3)), ("emitProbability", f(0.5))],
                                    ),
                                    // A null emitter and an unknown type are left out.
                                    sub_emitter(0, 0, vec![]),
                                    sub_emitter(8, 9, vec![]),
                                    // Out-of-range values are clamped.
                                    sub_emitter(
                                        9,
                                        0,
                                        vec![("properties", int(99)), ("emitProbability", f(2.0))],
                                    ),
                                ]),
                            ),
                        ],
                    ),
                ),
            ],
        )
    }

    fn sub_emitter(emitter: i64, kind: i64, more: Vec<(&str, Value)>) -> Value {
        let mut fields = vec![("emitter", pptr(0, emitter)), ("type", int(kind))];
        fields.extend(more);
        obj("SubEmitterData", fields)
    }

    #[test]
    fn particle_system_fields_and_defaults() {
        let ps = ParticleSystem::from_value(&sample_system()).unwrap();
        assert_eq!(
            ps.game_object,
            PPtr {
                file_id: 0,
                path_id: 5
            }
        );
        assert_eq!(ps.duration, 2.0);
        assert_eq!(ps.simulation_speed, 1.5);
        assert!(!ps.looping && ps.prewarm && !ps.play_on_awake);
        assert!(close(ps.start_delay.evaluate(0.0, 0.0), 0.25));
        assert_eq!(ps.simulation_space, SimulationSpace::World);
        assert_eq!(ps.scaling_mode, ScalingMode::Hierarchy);
        assert_eq!(ps.random_seed, u32::MAX);
        assert!(!ps.auto_random_seed);

        let i = &ps.initial;
        assert_eq!(i.start_lifetime.evaluate(0.0, 0.0), 3.0);
        assert!(close(i.start_speed.evaluate(0.0, 0.5), 3.0));
        assert_eq!(i.start_color.evaluate(0.0, 0.0), [1.0, 0.5, 0.25, 0.8]);
        assert_eq!(i.start_size.evaluate(0.0, 0.0), 0.5);
        // Missing size Y/Z fall back to the defaults.
        assert_eq!(i.start_size_y, MinMaxCurve::constant(1.0));
        assert_eq!(i.start_rotation.evaluate(0.0, 0.0), 1.0);
        assert_eq!(i.randomize_rotation_direction, 0.5);
        assert_eq!(i.gravity_modifier.evaluate(0.0, 0.0), 0.75);
        assert_eq!(i.max_num_particles, 64);

        let sh = &ps.shape;
        assert_eq!(sh.shape_type, ShapeType::Sphere);
        assert_eq!((sh.radius, sh.arc, sh.radius_thickness), (3.0, 180.0, 0.0));
        assert_eq!(sh.position, [1.0, 2.0, 3.0]);
        assert_eq!(sh.rotation, [-90.0, 0.0, 0.0]);
        assert_eq!(sh.scale, [2.0; 3]);
        assert!(sh.align_to_direction);
        assert_eq!(sh.length, 5.0, "default");

        let em = &ps.emission;
        assert_eq!(em.rate_over_time.evaluate(0.0, 0.0), 20.0);
        assert_eq!(em.rate_over_distance.evaluate(0.0, 0.0), 1.0);
        assert_eq!(em.bursts.len(), 1, "m_BurstCount limits the bursts");
        let b = &em.bursts[0];
        assert_eq!(
            (b.time, b.cycle_count, b.repeat_interval, b.probability),
            (0.5, 3, 0.25, 0.5)
        );
        assert_eq!(b.count.evaluate(0.0, 0.0), 12.0);

        let uv = &ps.uv;
        assert!(uv.enabled);
        assert_eq!((uv.tiles_x, uv.tiles_y), (4, 1), "tiles are at least 1");
        assert_eq!(uv.animation_type, SheetAnimationType::SingleRow);
        assert_eq!((uv.row_mode, uv.row_index), (SheetRowMode::Custom, 2));
        assert_eq!((uv.cycles, uv.flip_u), (2.0, 0.5));
        assert!(
            close(uv.frame_over_time.evaluate(1.0, 0.0), 0.9999),
            "default frame curve"
        );

        // Absent modules are disabled with Unity's defaults.
        assert!(
            !ps.velocity.enabled && !ps.force.enabled && !ps.noise.enabled && !ps.color.enabled
        );
        assert_eq!(ps.velocity.speed_modifier.evaluate(0.0, 0.0), 1.0);
        assert_eq!(ps.noise.frequency, 0.5);
        assert!(ps.other.lights && !ps.other.collision && ps.other.any());

        // Trails: out-of-range values are clamped; the rest are Unity's defaults.
        let t = &ps.trails;
        assert!(t.enabled && t.mode == TrailMode::Ribbon && !t.die_with_particles);
        assert_eq!(
            (t.ratio, t.min_vertex_distance, t.ribbon_count),
            (1.0, 0.0, 1)
        );
        assert_eq!(
            (
                t.lifetime.evaluate(0.0, 0.0),
                t.width_over_trail.evaluate(1.0, 0.0)
            ),
            (0.5, 0.25)
        );
        assert_eq!(
            (t.texture_mode, t.texture_scale),
            (TrailTextureMode::RepeatPerSegment, [1.0; 2])
        );
        assert!(
            t.size_affects_width
                && !t.size_affects_lifetime
                && t.inherit_particle_color
                && !t.world_space
        );
        assert_eq!(t.color_over_trail.evaluate(0.5, 0.0), [1.0; 4]);

        // The by-speed modules: their over-lifetime module's fields and a speed range; a range
        // that is not finite falls back to Unity's 0..1.
        let by_size = &ps.size_by_speed;
        assert!(by_size.module.enabled && by_size.range == [1.0, 4.0]);
        assert_eq!(by_size.module.curve.evaluate(0.5, 0.0), 2.0);
        assert_eq!(by_size.module.y, SizeModule::default().y);
        assert!(ps.color_by_speed.module.enabled && ps.color_by_speed.range == [0.0, 1.0]);
        assert_eq!(
            ps.color_by_speed.module.gradient,
            ColorModule::default().gradient
        );
        assert_eq!(ps.rotation_by_speed, BySpeed::default());

        let sub = &ps.sub_emitters;
        assert!(sub.enabled);
        let at = |path_id| PPtr {
            file_id: 0,
            path_id,
        };
        let death = SubEmitter {
            emitter: at(7),
            kind: SubEmitterType::Death,
            properties: 3,
            probability: 0.5,
        };
        let birth = SubEmitter {
            emitter: at(9),
            kind: SubEmitterType::Birth,
            properties: 31,
            probability: 1.0,
        };
        assert_eq!(sub.sub_emitters, [death, birth]);
        assert!(close(
            ps.rotation_by_speed.module.curve.evaluate(0.0, 0.0),
            std::f32::consts::FRAC_PI_4
        ));

        // Only m_GameObject is required.
        let bare =
            ParticleSystem::from_value(&obj("ParticleSystem", vec![("m_GameObject", pptr(0, 1))]))
                .unwrap();
        assert_eq!(bare.initial, InitialModule::default());
        assert_eq!(bare.shape.shape_type, ShapeType::Cone);
        assert_eq!(bare.emission.rate_over_time.evaluate(0.0, 0.0), 10.0);
        assert!(!bare.other.any());
        assert_eq!(bare.sub_emitters, SubModule::default());
        assert_eq!(bare.trails, TrailModule::default());
        assert!(ParticleSystem::from_value(&obj("ParticleSystem", vec![])).is_err());
    }

    #[test]
    fn legacy_field_shapes() {
        let v = obj(
            "ParticleSystem",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("moveWithTransform", Value::Bool(false)),
                ("startDelay", f(1.5)),
                (
                    "InitialModule",
                    obj("InitialModule", vec![("gravityModifier", f(2.0))]),
                ),
                (
                    "ShapeModule",
                    obj(
                        "ShapeModule",
                        vec![
                            ("type", int(5)),
                            ("radius", f(0.5)),
                            ("boxX", f(1.0)),
                            ("boxY", f(2.0)),
                            ("boxZ", f(3.0)),
                            ("randomDirection", Value::Bool(true)),
                        ],
                    ),
                ),
                (
                    "EmissionModule",
                    obj(
                        "EmissionModule",
                        vec![
                            ("m_Type", int(1)),
                            ("rate", constant(4.0)),
                            ("m_BurstCount", int(2)),
                            ("time0", f(0.0)),
                            ("cnt0", Value::UInt(5)),
                            ("cntmax0", Value::UInt(9)),
                            ("time1", f(1.0)),
                            ("cnt1", Value::UInt(3)),
                        ],
                    ),
                ),
                (
                    "UVModule",
                    obj("UVModule", vec![("randomRow", Value::Bool(false))]),
                ),
                (
                    "SubModule",
                    obj(
                        "SubModule",
                        vec![
                            ("enabled", Value::Bool(true)),
                            ("subEmitterBirth", pptr(0, 3)),
                            ("subEmitterBirth1", pptr(0, 0)),
                            ("subEmitterCollision", pptr(0, 4)),
                            ("subEmitterDeath1", pptr(0, 5)),
                        ],
                    ),
                ),
            ],
        );
        let ps = ParticleSystem::from_value(&v).unwrap();
        assert_eq!(
            ps.simulation_space,
            SimulationSpace::World,
            "bool false = world"
        );
        assert_eq!(ps.start_delay, MinMaxCurve::constant(1.5));
        assert_eq!(ps.initial.gravity_modifier, MinMaxCurve::constant(2.0));
        assert_eq!(ps.shape.shape_type, ShapeType::Box);
        assert_eq!(ps.shape.radius, 0.5);
        assert_eq!(ps.shape.scale, [1.0, 2.0, 3.0], "boxX/Y/Z size the box");
        assert_eq!(
            ps.shape.random_direction_amount, 1.0,
            "bool randomDirection (Unity < 5.5)"
        );
        let shape =
            |fields: Vec<(&str, Value)>| ShapeModule::from_value(&obj("ShapeModule", fields));
        assert_eq!(
            shape(vec![("randomDirection", Value::Bool(false))]).random_direction_amount,
            0.0
        );
        let both = shape(vec![
            ("randomDirectionAmount", f(0.25)),
            ("randomDirection", Value::Bool(true)),
        ]);
        assert_eq!(both.random_direction_amount, 0.25, "the 5.5+ amount wins");
        assert_eq!(ps.emission.rate_over_time.evaluate(0.0, 0.0), 0.0);
        assert_eq!(ps.emission.rate_over_distance.evaluate(0.0, 0.0), 4.0);
        let b = &ps.emission.bursts;
        assert_eq!(b.len(), 2);
        assert_eq!(
            (b[0].count.evaluate(0.0, 0.0), b[0].count.evaluate(0.0, 1.0)),
            (5.0, 9.0)
        );
        assert_eq!((b[1].time, b[1].count.evaluate(0.0, 1.0)), (1.0, 3.0));
        assert_eq!(ps.uv.row_mode, SheetRowMode::Custom);
        // Unity < 2017.1: a field per sub-emitter slot; null slots are left out.
        let kinds: Vec<(i64, SubEmitterType)> = ps
            .sub_emitters
            .sub_emitters
            .iter()
            .map(|e| (e.emitter.path_id, e.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (3, SubEmitterType::Birth),
                (4, SubEmitterType::Collision),
                (5, SubEmitterType::Death)
            ]
        );
        assert!(ps
            .sub_emitters
            .sub_emitters
            .iter()
            .all(|e| e.properties == 0 && e.probability == 1.0));

        let local = obj(
            "ParticleSystem",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("moveWithTransform", Value::Bool(true)),
            ],
        );
        assert_eq!(
            ParticleSystem::from_value(&local).unwrap().simulation_space,
            SimulationSpace::Local
        );
    }

    #[test]
    fn renderer_fields() {
        let v = obj(
            "ParticleSystemRenderer",
            vec![
                ("m_GameObject", pptr(0, 5)),
                ("m_Enabled", Value::Bool(true)),
                ("m_Materials", Value::Array(vec![pptr(0, 7), pptr(0, 8)])),
                ("m_RenderMode", Value::UInt(4)),
                ("m_SortMode", Value::UInt(1)),
                ("m_MinParticleSize", f(0.01)),
                ("m_MaxParticleSize", f(0.25)),
                ("m_LengthScale", f(3.0)),
                ("m_VelocityScale", f(0.1)),
                ("m_RenderAlignment", Value::UInt(3)),
                ("m_Pivot", v3(0.0, 0.5, 0.0)),
                ("m_Flip", v3(0.5, 0.0, 0.0)),
                ("m_Mesh", pptr(0, 9)),
                ("m_Mesh1", pptr(0, 0)),
                ("m_Mesh2", pptr(0, 10)),
                ("m_ApplyActiveColorSpace", Value::Bool(true)),
            ],
        );
        let r = ParticleSystemRenderer::from_value(&v).unwrap();
        assert_eq!(r.base.materials.len(), 2);
        assert_eq!(r.render_mode, ParticleRenderMode::Mesh);
        assert_eq!(r.sort_mode, ParticleSortMode::Distance);
        assert_eq!((r.min_particle_size, r.max_particle_size), (0.01, 0.25));
        assert_eq!((r.length_scale, r.velocity_scale), (3.0, 0.1));
        assert_eq!(r.render_alignment, ParticleRenderAlignment::Facing);
        assert_eq!(r.pivot, [0.0, 0.5, 0.0]);
        assert_eq!(r.flip, [0.5, 0.0, 0.0]);
        assert_eq!(r.mesh.path_id, 9);
        assert_eq!(
            r.meshes.iter().map(|m| m.path_id).collect::<Vec<_>>(),
            vec![9, 10]
        );
        assert!(r.apply_active_color_space);

        let bare =
            ParticleSystemRenderer::from_value(&obj("R", vec![("m_GameObject", pptr(0, 1))]))
                .unwrap();
        assert_eq!(bare.render_mode, ParticleRenderMode::Billboard);
        assert_eq!(bare.max_particle_size, 0.5);
        assert_eq!(bare.length_scale, 2.0);
        assert!(!bare.apply_active_color_space);
        assert!(ParticleSystemRenderer::from_value(&obj("R", vec![])).is_err());
        let d = ParticleSystemRenderer::default();
        assert!(d.base.game_object.is_null() && d.base.enabled && d.apply_active_color_space);
        assert_eq!(
            ParticleRenderMode::from_unity(99),
            ParticleRenderMode::Billboard
        );
        // Every sort mode through Unity 2022.3.49's reversed ones.
        let modes: Vec<_> = (0..=7).map(ParticleSortMode::from_unity).collect();
        assert_eq!(
            modes,
            [
                ParticleSortMode::None,
                ParticleSortMode::Distance,
                ParticleSortMode::OldestInFront,
                ParticleSortMode::YoungestInFront,
                ParticleSortMode::Depth,
                ParticleSortMode::DistanceReverse,
                ParticleSortMode::DepthReverse,
                ParticleSortMode::None,
            ]
        );
    }

    // --- loader / bundle level ---------------------------------------------------------------

    #[derive(Default)]
    struct B(Vec<TypeTreeNode>);

    impl B {
        fn n(&mut self, level: u8, t: &str, name: &str, size: i32, meta: i32) -> &mut Self {
            let index = self.0.len() as i32;
            self.0.push(TypeTreeNode {
                version: 1,
                level,
                type_flags: 0,
                type_name: t.into(),
                name: name.into(),
                byte_size: size,
                index,
                meta_flag: meta,
                ref_type_hash: 0,
            });
            self
        }
        fn pptr(&mut self, l: u8, name: &str) -> &mut Self {
            self.n(l, "PPtr<Object>", name, 12, 0)
                .n(l + 1, "int", "m_FileID", 4, 0)
                .n(l + 1, "SInt64", "m_PathID", 8, 0)
        }
        fn string(&mut self, l: u8, name: &str) -> &mut Self {
            self.n(l, "string", name, -1, ALIGN_BYTES)
                .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
                .n(l + 2, "int", "size", 4, 0)
                .n(l + 2, "char", "data", 1, 0)
        }
        fn floats(&mut self, l: u8, t: &str, name: &str, comps: &[&str]) -> &mut Self {
            self.n(l, t, name, 4 * comps.len() as i32, 0);
            for c in comps {
                self.n(l + 1, "float", c, 4, 0);
            }
            self
        }
        fn vector(&mut self, l: u8, name: &str) -> &mut Self {
            self.n(l, "vector", name, -1, 0)
                .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
                .n(l + 2, "int", "size", 4, 0)
        }
        fn anim_curve(&mut self, l: u8, name: &str) -> &mut Self {
            self.n(l, "AnimationCurve", name, -1, 0)
                .vector(l + 1, "m_Curve")
                .n(l + 3, "Keyframe", "data", 28, 0)
                .n(l + 4, "float", "time", 4, 0)
                .n(l + 4, "float", "value", 4, 0)
                .n(l + 4, "float", "inSlope", 4, 0)
                .n(l + 4, "float", "outSlope", 4, 0)
                .n(l + 4, "int", "weightedMode", 4, 0)
                .n(l + 4, "float", "inWeight", 4, 0)
                .n(l + 4, "float", "outWeight", 4, 0)
                .n(l + 1, "int", "m_PreInfinity", 4, 0)
                .n(l + 1, "int", "m_PostInfinity", 4, 0)
                .n(l + 1, "int", "m_RotationOrder", 4, 0)
        }
        fn min_max_curve(&mut self, l: u8, name: &str) -> &mut Self {
            self.n(l, "MinMaxCurve", name, -1, 0)
                .n(l + 1, "UInt16", "minMaxState", 2, ALIGN_BYTES)
                .n(l + 1, "float", "scalar", 4, 0)
                .n(l + 1, "float", "minScalar", 4, 0)
                .anim_curve(l + 1, "maxCurve")
                .anim_curve(l + 1, "minCurve")
        }
        fn tree(&self) -> TypeTree {
            TypeTree::from_nodes(self.0.clone()).unwrap()
        }
    }

    fn bundle_trees() -> Vec<(i32, TypeTree)> {
        let mut go = B::default();
        go.n(0, "GameObject", "Base", -1, 0)
            .vector(1, "m_Component")
            .n(3, "ComponentPair", "data", 12, 0)
            .pptr(4, "component")
            .n(1, "unsigned int", "m_Layer", 4, 0)
            .string(1, "m_Name")
            .n(1, "UInt16", "m_Tag", 2, 0)
            .n(1, "bool", "m_IsActive", 1, ALIGN_BYTES);
        let mut tr = B::default();
        tr.n(0, "Transform", "Base", -1, 0)
            .pptr(1, "m_GameObject")
            .floats(1, "Quaternionf", "m_LocalRotation", &["x", "y", "z", "w"])
            .floats(1, "Vector3f", "m_LocalPosition", &["x", "y", "z"])
            .floats(1, "Vector3f", "m_LocalScale", &["x", "y", "z"])
            .vector(1, "m_Children")
            .pptr(3, "data")
            .pptr(1, "m_Father");
        // A 2022-shaped subset: the reader follows whatever the type tree declares.
        let mut ps = B::default();
        ps.n(0, "ParticleSystem", "Base", -1, 0)
            .pptr(1, "m_GameObject")
            .n(1, "float", "lengthInSec", 4, 0)
            .n(1, "bool", "looping", 1, 0)
            .n(1, "bool", "prewarm", 1, 0)
            .n(1, "bool", "playOnAwake", 1, ALIGN_BYTES)
            .min_max_curve(1, "startDelay")
            .n(1, "int", "moveWithTransform", 4, 0)
            .n(1, "InitialModule", "InitialModule", -1, 0)
            .n(2, "bool", "enabled", 1, ALIGN_BYTES)
            .min_max_curve(2, "startLifetime")
            .n(2, "int", "maxNumParticles", 4, 0)
            .n(1, "EmissionModule", "EmissionModule", -1, 0)
            .n(2, "bool", "enabled", 1, ALIGN_BYTES)
            .min_max_curve(2, "rateOverTime")
            .n(2, "int", "m_BurstCount", 4, 0)
            .vector(2, "m_Bursts")
            .n(4, "ParticleSystemEmissionBurst", "data", -1, 0)
            .n(5, "float", "time", 4, 0)
            .min_max_curve(5, "countCurve")
            .n(5, "int", "cycleCount", 4, 0)
            .n(5, "float", "repeatInterval", 4, 0)
            .n(5, "float", "probability", 4, 0);
        let mut psr = B::default();
        psr.n(0, "ParticleSystemRenderer", "Base", -1, 0)
            .pptr(1, "m_GameObject")
            .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES)
            .vector(1, "m_Materials")
            .pptr(3, "data")
            .n(1, "UInt16", "m_RenderMode", 2, ALIGN_BYTES)
            .n(1, "float", "m_MaxParticleSize", 4, 0)
            .n(1, "UInt8", "m_RenderAlignment", 1, ALIGN_BYTES)
            .floats(1, "Vector3f", "m_Pivot", &["x", "y", "z"])
            .pptr(1, "m_Mesh")
            .n(1, "bool", "m_ApplyActiveColorSpace", 1, ALIGN_BYTES);
        vec![
            (1, go.tree()),
            (4, tr.tree()),
            (198, ps.tree()),
            (199, psr.tree()),
        ]
    }

    fn particle_bundle() -> Vec<u8> {
        let t = bundle_trees();
        let idx = |cid: i32| t.iter().position(|(c, _)| *c == cid).unwrap();
        let w = |cid: i32, v: &Value| write_object(&t[idx(cid)].1, v);
        let comp = |p: i64| obj("ComponentPair", vec![("component", pptr(0, p))]);
        let go = |name: &str, comps: Vec<i64>, active: bool| {
            obj(
                "GameObject",
                vec![
                    (
                        "m_Component",
                        Value::Array(comps.into_iter().map(comp).collect()),
                    ),
                    ("m_Layer", Value::UInt(0)),
                    ("m_Name", s(name)),
                    ("m_Tag", Value::UInt(0)),
                    ("m_IsActive", Value::Bool(active)),
                ],
            )
        };
        let quat = obj(
            "Quaternionf",
            vec![("x", f(0.0)), ("y", f(0.0)), ("z", f(0.0)), ("w", f(1.0))],
        );
        let tr = |go_id: i64, pos: Value, children: Vec<i64>, father: i64| {
            obj(
                "Transform",
                vec![
                    ("m_GameObject", pptr(0, go_id)),
                    ("m_LocalRotation", quat.clone()),
                    ("m_LocalPosition", pos),
                    ("m_LocalScale", v3(1.0, 1.0, 1.0)),
                    (
                        "m_Children",
                        Value::Array(children.into_iter().map(|c| pptr(0, c)).collect()),
                    ),
                    ("m_Father", pptr(0, father)),
                ],
            )
        };
        let system = |go_id: i64, lifetime: f32| {
            obj(
                "ParticleSystem",
                vec![
                    ("m_GameObject", pptr(0, go_id)),
                    ("lengthInSec", f(3.0)),
                    ("looping", Value::Bool(true)),
                    ("prewarm", Value::Bool(false)),
                    ("playOnAwake", Value::Bool(true)),
                    ("startDelay", constant(0.0)),
                    ("moveWithTransform", int(1)),
                    (
                        "InitialModule",
                        obj(
                            "InitialModule",
                            vec![
                                ("enabled", Value::Bool(true)),
                                ("startLifetime", constant(lifetime)),
                                ("maxNumParticles", int(250)),
                            ],
                        ),
                    ),
                    (
                        "EmissionModule",
                        obj(
                            "EmissionModule",
                            vec![
                                ("enabled", Value::Bool(true)),
                                ("rateOverTime", constant(7.0)),
                                ("m_BurstCount", int(1)),
                                (
                                    "m_Bursts",
                                    Value::Array(vec![obj(
                                        "ParticleSystemEmissionBurst",
                                        vec![
                                            ("time", f(0.0)),
                                            ("countCurve", constant(25.0)),
                                            ("cycleCount", int(1)),
                                            ("repeatInterval", f(0.01)),
                                            ("probability", f(1.0)),
                                        ],
                                    )]),
                                ),
                            ],
                        ),
                    ),
                ],
            )
        };
        let renderer = obj(
            "ParticleSystemRenderer",
            vec![
                ("m_GameObject", pptr(0, 10)),
                ("m_Enabled", Value::Bool(true)),
                ("m_Materials", Value::Array(vec![pptr(0, 0)])),
                ("m_RenderMode", Value::UInt(1)),
                ("m_MaxParticleSize", f(0.75)),
                ("m_RenderAlignment", Value::UInt(1)),
                ("m_Pivot", v3(0.0, 0.25, 0.0)),
                ("m_Mesh", pptr(0, 0)),
                ("m_ApplyActiveColorSpace", Value::Bool(true)),
            ],
        );
        let specs: Vec<TypeSpec<'_>> = t
            .iter()
            .map(|(c, tr)| TypeSpec {
                class_id: *c,
                tree: tr,
            })
            .collect();
        // "Fire" (root, active, system + renderer) and its inactive child "Sparks" (system only).
        let objects = vec![
            (10, idx(1), w(1, &go("Fire", vec![11, 12, 13], true))),
            (11, idx(4), w(4, &tr(10, v3(1.0, 2.0, 3.0), vec![21], 0))),
            (12, idx(198), w(198, &system(10, 4.0))),
            (13, idx(199), w(199, &renderer)),
            (20, idx(1), w(1, &go("Sparks", vec![21, 22], false))),
            (21, idx(4), w(4, &tr(20, v3(0.0, 1.0, 0.0), vec![], 11))),
            (22, idx(198), w(198, &system(20, 0.5))),
        ];
        let cab = build_file(&specs, &objects, &[]);
        build_bundle(&[("CAB-particles", 4, &cab)], Comp::Lz4, 1024, false, false)
    }

    #[test]
    fn loader_reads_systems_and_pairs_renderers() {
        let bundle = LoadedBundle::from_bytes(particle_bundle(), &LoadOptions::default()).unwrap();
        let scene = Scene::build(&bundle).unwrap();
        let ps_ref = ObjectRef {
            file: 0,
            path_id: 12,
        };
        let ps = bundle.particle_system(ps_ref).unwrap();
        assert_eq!(ps.duration, 3.0);
        assert_eq!(ps.simulation_space, SimulationSpace::World);
        assert_eq!(ps.initial.start_lifetime.evaluate(0.0, 0.0), 4.0);
        assert_eq!(ps.initial.max_num_particles, 250);
        assert_eq!(ps.emission.rate_over_time.evaluate(0.0, 0.0), 7.0);
        assert_eq!(ps.emission.bursts.len(), 1);
        assert_eq!(ps.emission.bursts[0].count.evaluate(0.0, 0.0), 25.0);
        let r = bundle
            .particle_system_renderer(ObjectRef {
                file: 0,
                path_id: 13,
            })
            .unwrap();
        assert_eq!(r.render_mode, ParticleRenderMode::Stretch);
        assert_eq!(r.render_alignment, ParticleRenderAlignment::World);
        assert_eq!(r.max_particle_size, 0.75);
        assert_eq!(r.pivot, [0.0, 0.25, 0.0]);
        assert!(r.apply_active_color_space);
        // Class checks.
        assert!(matches!(
            bundle.particle_system(ObjectRef {
                file: 0,
                path_id: 13
            }),
            Err(Error::WrongClass { .. })
        ));
        assert!(bundle.particle_system_renderer(ps_ref).is_err());

        let found = read_particle_systems(&bundle, &scene);
        assert_eq!(found.len(), 2);
        let fire = &found[0];
        assert_eq!(fire.object, ps_ref);
        assert_eq!(scene.nodes[fire.node].name, "Fire");
        assert!(fire.active_in_hierarchy);
        assert_eq!(fire.renderer.as_ref().map(|(r, _)| r.path_id), Some(13));
        let sparks = &found[1];
        assert_eq!(scene.nodes[sparks.node].name, "Sparks");
        assert!(!sparks.active_in_hierarchy);
        assert!(sparks.renderer.is_none());
        assert_eq!(sparks.system.initial.start_lifetime.evaluate(0.0, 0.0), 0.5);
        // The system's world matrix comes from its node.
        let world = scene.world_matrices();
        assert_eq!(&world[sparks.node][12..15], &[1.0, 3.0, 3.0]);
    }
}
