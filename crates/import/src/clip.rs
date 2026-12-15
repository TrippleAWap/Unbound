//! AnimationClip (74) curves from YAML, and their evaluation.
//!
//! YAML clips carry the authoring curves (`m_FloatCurves`, `m_PositionCurves`, …) and the
//! editor-only `m_AnimationClipSettings` ([`Clip::load`]); the runtime `m_MuscleClip` is not
//! read. Curves are Hermite splines like Unity's `AnimationCurve`.

use unity_assets::value::Value;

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

/// An animation curve.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curve<const N: usize> {
    /// Keys in time order.
    pub keys: Vec<Key<N>>,
    /// `m_PreInfinity` (0 ping-pong, 1 repeat, 2 clamp).
    pub pre: i32,
    /// `m_PostInfinity`.
    pub post: i32,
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

    /// Whether any segment has a weighted tangent.
    pub fn is_weighted(&self) -> bool {
        self.keys
            .windows(2)
            .any(|w| w[0].weighted & 2 != 0 || w[1].weighted & 1 != 0)
    }

    /// What the editor compiles a curve with weighted tangents to (measured on 2022.3's
    /// compiled clips, `RefClipRules` clip-weighted): each weighted segment is sampled at the
    /// clip's frames strictly between the frames its keys round to (half up) and at any of
    /// `times` (every curve's key times in the clip) inside it, and the samples are joined by
    /// straight lines (both tangents the secant). Other segments stay as they are.
    pub fn bake_weighted(&mut self, rate: f32, times: &[f32]) {
        if !self.is_weighted() {
            return;
        }
        let frame = |t: f32| (t * rate + 0.5).floor();
        let secant = |a: &Key<N>, t: f32, v: [f32; N]| -> [f32; N] {
            std::array::from_fn(|c| (v[c] - a.value[c]) / (t - a.time))
        };
        let mut out: Vec<Key<N>> = Vec::with_capacity(self.keys.len());
        let mut linear_in = None;
        for (i, k) in self.keys.iter().enumerate() {
            let mut k = Key { weighted: 0, ..*k };
            if let Some(s) = linear_in.take() {
                k.in_slope = s;
            }
            out.push(k);
            let Some(next) = self.keys.get(i + 1) else {
                break;
            };
            if self.keys[i].weighted & 2 == 0 && next.weighted & 1 == 0 {
                continue;
            }
            let start = out.len() - 1;
            let mut at: Vec<f32> = times
                .iter()
                .copied()
                .filter(|&t| t > k.time && t < next.time)
                .collect();
            let (mut f, last) = (frame(k.time) + 1.0, frame(next.time));
            while f < last {
                at.push(f / rate);
                f += 1.0;
            }
            at.sort_by(f32::total_cmp);
            at.dedup();
            for t in at {
                out.push(Key {
                    time: t,
                    value: self.eval(t),
                    weighted: 0,
                    ..*next
                });
            }
            let n = out.len();
            for j in start..n {
                let (t, v) = match out.get(j + 1) {
                    Some(b) => (b.time, b.value),
                    None => (next.time, next.value),
                };
                let s = secant(&out[j], t, v);
                out[j].out_slope = s;
                match out.get_mut(j + 1) {
                    Some(b) => b.in_slope = s,
                    None => linear_in = Some(s),
                }
            }
        }
        self.keys = out;
    }

    /// Value at `t` as Unity plays a clip compiled to dense curves (`m_UseHighQualityCurve: 0`):
    /// the curve is sampled at `rate` on a grid starting at its first key, and played back by
    /// linear interpolation between samples. Measured against Unity 2022.3 (`RefClipRules`):
    /// the sample index truncates toward zero, so within one step before the first key the
    /// first two samples extrapolate, and earlier times give the first sample.
    pub fn eval_dense(&self, t: f32, rate: f32) -> [f32; N] {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return [0.0; N];
        };
        let fr = (t - first.time) * rate;
        if fr <= -1.0 || rate <= 0.0 {
            return first.value;
        }
        if t >= last.time {
            return self.eval(last.time);
        }
        let i = fr as i32 as f32;
        let w = fr - i;
        let a = self.eval(first.time + i / rate);
        let b = self.eval(first.time + (i + 1.0) / rate);
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * w)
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
    /// The referenced asset's GUID, once [`Clip::resolve`] has run.
    pub guid: Option<String>,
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
    /// `m_SampleRate` when the clip compiles to dense curves (`m_UseHighQualityCurve: 0`);
    /// `None` for Hermite (streamed) curves.
    pub dense_rate: Option<f32>,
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
                    guid: None,
                });
            }
            keys.sort_by(|a, b| a.time().total_cmp(&b.time()));
            c.pptrs.push((binding(e), keys));
        }
        let s = v.get("m_AnimationClipSettings");
        let f = |k: &str| s.and_then(|s| s.get(k)).and_then(Value::as_f32);
        let end = c
            .floats
            .iter()
            .map(|x| x.1.end())
            .chain(c.positions.iter().map(|x| x.1.end()))
            .chain(c.rotations.iter().map(|x| x.1.end()))
            .chain(c.eulers.iter().map(|x| x.1.end()))
            .chain(c.scales.iter().map(|x| x.1.end()))
            .chain(c.pptrs.iter().filter_map(|x| x.1.last().map(PPtrKey::time)))
            .fold(0.0, f32::max);
        c.range = (
            f("m_StartTime").unwrap_or(0.0),
            f("m_StopTime").unwrap_or(end),
        );
        Ok(c)
    }

    /// Loads clip `guid` from a project: curves, object references resolved, and the
    /// editor-only `m_AnimationClipSettings` (range, looping, root transform), which the
    /// runtime type tree [`Self::from_value`] decodes against does not carry.
    pub fn load(project: &mut crate::project::Project, guid: &str) -> Result<Clip, String> {
        let objs = project.objects(guid)?;
        let v = objs
            .iter()
            .find(|o| o.class_id == 74)
            .and_then(|o| o.value.as_ref())
            .ok_or_else(|| format!("{guid}: no AnimationClip"))?;
        let mut c = Clip::from_value(v)?;
        c.resolve(project);
        let docs = project.documents(guid)?.unwrap_or_default();
        if let Some(body) = docs.iter().find(|d| d.class_id == 74).map(|d| &d.body) {
            if let Some(s) = body.get("m_AnimationClipSettings") {
                c.apply_settings(s);
            }
            c.apply_quality(body);
        }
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

    /// Reads `m_UseHighQualityCurve` and `m_SampleRate` from a YAML clip body.
    pub fn apply_quality(&mut self, body: &crate::yaml::Node) {
        let hq = body
            .get("m_UseHighQualityCurve")
            .and_then(crate::yaml::Node::as_i64)
            .is_none_or(|x| x != 0);
        let rate = body
            .get("m_SampleRate")
            .and_then(|n| n.as_str()?.trim().parse::<f32>().ok())
            .unwrap_or(60.0);
        // The editor bakes weighted tangents (see [`Curve::bake_weighted`]), and a clip with
        // any keeps every curve streamed, low quality or not (RefClipRules clip-weighted).
        let times = self.key_times();
        let mut weighted = false;
        for c in self.floats.iter_mut().map(|x| &mut x.1) {
            weighted |= c.is_weighted();
            c.bake_weighted(rate, &times);
        }
        for c in self
            .positions
            .iter_mut()
            .chain(&mut self.eulers)
            .chain(&mut self.scales)
        {
            weighted |= c.1.is_weighted();
            c.1.bake_weighted(rate, &times);
        }
        for c in &mut self.rotations {
            weighted |= c.1.is_weighted();
            c.1.bake_weighted(rate, &times);
        }
        self.dense_rate = (!hq && !weighted).then_some(rate);
    }

    /// Every key time of the clip's curves, sorted and deduplicated.
    fn key_times(&self) -> Vec<f32> {
        fn of<const N: usize>(c: &Curve<N>) -> impl Iterator<Item = f32> + '_ {
            c.keys.iter().map(|k| k.time)
        }
        let mut t: Vec<f32> = (self.floats.iter().flat_map(|c| of(&c.1)))
            .chain(self.positions.iter().flat_map(|c| of(&c.1)))
            .chain(self.eulers.iter().flat_map(|c| of(&c.1)))
            .chain(self.scales.iter().flat_map(|c| of(&c.1)))
            .chain(self.rotations.iter().flat_map(|c| of(&c.1)))
            .collect();
        t.sort_by(f32::total_cmp);
        t.dedup();
        t
    }

    /// Value of one of this clip's curves at clip-local time `t`, as Unity's runtime plays it.
    pub fn eval<const N: usize>(&self, curve: &Curve<N>, t: f32) -> [f32; N] {
        match self.dense_rate {
            Some(rate) => curve.eval_dense(t, rate),
            None => curve.eval(t),
        }
    }

    /// Clip-local time for playback time `t` (looping or clamped to the clip's range).
    pub fn local_time(&self, t: f32) -> f32 {
        let (a, b) = self.range;
        let len = b - a;
        if len <= 0.0 {
            return a;
        }
        if self.looping {
            a + t.rem_euclid(len)
        } else {
            a + t.clamp(0.0, len)
        }
    }

    /// Fills in the GUIDs of object-reference keys.
    pub fn resolve(&mut self, project: &crate::project::Project) {
        for (_, keys) in &mut self.pptrs {
            for k in keys {
                k.guid = project.guid_for_file_id(k.file_id).map(str::to_owned);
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
        };
        for (t, unity) in [
            (0.0, 0.06651093),
            (0.31875, 0.06347818),
            (0.33, 0.06456997),
            (0.375, 0.06893714),
            (0.5625, 0.8792652),
            (0.75, 0.413_190_28),
        ] {
            let v = c.eval_dense(t, 30.0)[0];
            assert_eq!(v, unity, "t={t}");
        }
        let s = crate::yaml::parse_mapping("m_SampleRate: 24\nm_UseHighQualityCurve: 0\n").unwrap();
        let mut clip = Clip::default();
        clip.apply_quality(&s);
        assert_eq!(clip.dense_rate, Some(24.0));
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
        };
        assert_eq!(c.eval(0.99), [0.0]);
        assert_eq!(c.eval(1.0), [1.0]); // A −∞ slope jumps to the next key's value at once.
        let c = Curve {
            keys: vec![key(0.0, 0.0, f32::NEG_INFINITY), key(1.0, 1.0, 0.0)],
            pre: 2,
            post: 2,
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
        }
    }

    /// A curve with weighted tangents (both sides, `RefClipRules` clip-weighted, 30 fps
    /// high-quality clip): the editor's `AnimationCurve.Evaluate`, and what the compiled clip
    /// played (the weighted segments baked to frame samples). Key 2→3 has both weights 1/3
    /// (the solver's linear case), 3→4 out + in = 2/3 (its quadratic case).
    #[test]
    fn weighted_keys_match_unity() {
        let mut c = weighted_curve(&[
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
        c.bake_weighted(30.0, &[]);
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
        let mut c = weighted_curve(&[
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
        // Another curve's key at frame 18.3 is sampled too.
        c.bake_weighted(30.0, &[0.61]);
        let frames: Vec<f32> = c.keys.iter().map(|k| k.time * 30.0).collect();
        let want = [
            17.0, 18.0, 18.3, 19.0, 20.0, 21.0, 22.0, 22.5, 24.0, 25.0, 26.0, 27.0, 28.0,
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
            guid: None,
        };
        let keys = [k(0.5), k(1.0)];
        assert_eq!(Clip::pptr_key(&keys, 0.0), Some(0));
        assert_eq!(Clip::pptr_key(&keys, 0.99), Some(0));
        assert_eq!(Clip::pptr_key(&keys, 1.0), Some(1));
        assert_eq!(Clip::pptr_key(&[], 1.0), None);
    }
}
