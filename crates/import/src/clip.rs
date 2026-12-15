//! AnimationClip (74) curves from YAML, and their evaluation.
//!
//! YAML clips carry the authoring curves (`m_FloatCurves`, `m_PositionCurves`, …); the runtime
//! `m_MuscleClip` is not read. Curves are Hermite splines like Unity's `AnimationCurve`.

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
        let dt = b.time - a.time;
        if dt <= 0.0 {
            return b.value;
        }
        let s = (t - a.time) / dt;
        let (s2, s3) = (s * s, s * s * s);
        std::array::from_fn(|c| {
            let (m0, m1) = (a.out_slope[c], b.in_slope[c]);
            if !m0.is_finite() || !m1.is_finite() {
                return a.value[c];
            }
            let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
            let h10 = s3 - 2.0 * s2 + s;
            let h01 = -2.0 * s3 + 3.0 * s2;
            let h11 = s3 - s2;
            h00 * a.value[c] + h10 * dt * m0 + h01 * b.value[c] + h11 * dt * m1
        })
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
    /// `m_AnimationClipSettings`: start and stop time.
    pub range: (f32, f32),
    /// `m_LoopTime`.
    pub looping: bool,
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
        for e in list("m_FloatCurves") {
            let b = Binding {
                path: path(e),
                attribute: e
                    .get("attribute")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                class_id: e.get("classID").and_then(Value::as_i64).unwrap_or(0) as i32,
            };
            c.floats.push((b, curve::<1>(e)?));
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
            .fold(0.0, f32::max);
        c.range = (
            f("m_StartTime").unwrap_or(0.0),
            f("m_StopTime").unwrap_or(end),
        );
        c.looping = s
            .and_then(|s| s.get("m_LoopTime"))
            .and_then(Value::as_i64)
            .is_some_and(|x| x != 0);
        Ok(c)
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
        assert_eq!(c.eval(1.0), [1.0]);
    }
}
