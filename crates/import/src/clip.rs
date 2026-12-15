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
            if out == f32::INFINITY || inn == f32::INFINITY {
                return a.value[c];
            }
            if out == f32::NEG_INFINITY || inn == f32::NEG_INFINITY {
                return b.value[c];
            }
            let dy = b.value[c] - a.value[c];
            let (m1, m2) = (out * dx, dx * inn);
            let c0 = ((m2 + m1 - dy - dy) * inv2) * inv;
            let c1 = (dy + dy + dy - m1 - m1 - m2) * inv2;
            ((c0 * x + c1) * x + out) * x + a.value[c]
        })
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
        self.dense_rate = (!hq).then_some(rate);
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
