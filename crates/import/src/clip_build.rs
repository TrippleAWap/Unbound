//! AnimationClips (74) as a player build stores them: the authoring curves compiled into
//! Mecanim's `ClipMuscleConstant` (`m_MuscleClip`) with the bindings the runtime resolves
//! them through (`m_ClipBindingConstant`), as the editor's `AnimationClip::GenerateMuscleClip`
//! does. The authoring curve arrays are left empty, as in Unity's bundles.
//!
//! Curves go to three groups (`Curve::classify`): streamed (0), dense (1) and constant (2).
//! Within a group they keep the order the editor adds them in: positions, rotations, Euler
//! rotations, scales, then float curves. Each curve takes one value slot per component; slots
//! number the streamed group first, then dense, then constant, and the bindings follow the same
//! order. Humanoid (muscle) curves and object-reference curves are not compiled yet.

use unity_assets::value::{Object, Value};

use crate::clip::{Clip, Compiled, Curve, Key};
use crate::project::Project;

/// Muscle-clip value slots Mecanim reserves for humanoid curves (`m_IndexArray` length).
const MUSCLE_SLOTS: usize = 200;

/// The streamed clip's first frame time (`-FLT_MAX`): each curve's value before its first key.
const BEFORE_KEYS: f32 = f32::MIN;

/// Bytes of a `ClipMuscleConstant` blob besides its variable arrays (the fixed poses, root
/// transforms and the 200-entry index array), fitted on Unity's compiled clips.
/// [uncertain] fitted on clips whose arrays are 4-byte multiples; alignment of other sizes is
/// not known.
const MUSCLE_CLIP_FIXED: u64 = 2528;

/// Standard CRC-32 (reflected, polynomial 0xEDB88320), as Unity hashes binding paths and
/// attribute names.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A curve to compile, with its binding.
struct Entry<'a> {
    compiled: Compiled,
    /// Key times.
    times: Vec<f32>,
    /// Values per key.
    components: usize,
    /// Per component: the segment coefficients `[a, b, c, d]` starting at each key.
    segments: Vec<Vec<[f32; 4]>>,
    /// Per component: the value at each key.
    values: Vec<Vec<f32>>,
    /// The value at a clip time, as the runtime plays this curve.
    sample: Box<dyn Fn(f32) -> Vec<f32> + 'a>,
    binding: Binding,
}

/// `GenericBinding`.
#[derive(Debug, Clone, Copy)]
struct Binding {
    path: u32,
    attribute: u32,
    type_id: i32,
    custom_type: u32,
}

/// Unity's segment cubic (`AnimationCurve::CalculateCacheData`) for keys `a`–`b`, component
/// `c`, as Horner coefficients on the time since `a`; a stepped segment holds one value.
fn segment<const N: usize>(a: &Key<N>, b: &Key<N>, c: usize) -> [f32; 4] {
    let (out, inn) = (a.out_slope[c], b.in_slope[c]);
    if out == f32::INFINITY || inn == f32::INFINITY {
        return [0.0, 0.0, 0.0, a.value[c]];
    }
    if out == f32::NEG_INFINITY || inn == f32::NEG_INFINITY {
        return [0.0, 0.0, 0.0, b.value[c]];
    }
    let dx = (b.time - a.time).max(1e-4);
    let inv = 1.0 / dx;
    let inv2 = inv * inv;
    let dy = b.value[c] - a.value[c];
    let (m1, m2) = (out * dx, dx * inn);
    let c0 = ((m2 + m1 - dy - dy) * inv2) * inv;
    let c1 = (dy + dy + dy - m1 - m1 - m2) * inv2;
    [c0, c1, out, a.value[c]]
}

fn entry<'a, const N: usize>(clip: &'a Clip, curve: &'a Curve<N>, binding: Binding) -> Entry<'a> {
    let keys = &curve.keys;
    let segments = (0..N)
        .map(|c| keys.windows(2).map(|w| segment(&w[0], &w[1], c)).collect())
        .collect();
    let values = (0..N)
        .map(|c| keys.iter().map(|k| k.value[c]).collect())
        .collect();
    Entry {
        compiled: curve.compiled,
        times: keys.iter().map(|k| k.time).collect(),
        components: N,
        segments,
        values,
        sample: Box::new(move |t| clip.eval(curve, t).to_vec()),
        binding,
    }
}

fn transform(path: &str, attribute: u32) -> Binding {
    Binding {
        path: crc32(path.as_bytes()),
        attribute,
        type_id: 4,
        custom_type: 0,
    }
}

/// The clip's curves in the editor's order.
fn entries(clip: &Clip) -> Result<Vec<Entry<'_>>, String> {
    if clip.is_humanoid() {
        return Err("humanoid clips are not compiled yet".into());
    }
    if !clip.pptrs.is_empty() {
        return Err("object-reference curves are not compiled yet".into());
    }
    let mut out = Vec::new();
    for (path, c) in &clip.positions {
        out.push(entry(clip, c, transform(path, 1)));
    }
    for (path, c) in &clip.rotations {
        out.push(entry(clip, c, transform(path, 2)));
    }
    for (path, c) in &clip.eulers {
        out.push(entry(clip, c, transform(path, 4)));
    }
    for (path, c) in &clip.scales {
        out.push(entry(clip, c, transform(path, 3)));
    }
    for (b, c) in &clip.floats {
        // [uncertain] generic float bindings: attribute = CRC-32 of the property name, no
        // custom type. Blend shapes, materials and scripts use custom bindings (TODO).
        out.push(entry(
            clip,
            c,
            Binding {
                path: crc32(b.path.as_bytes()),
                attribute: crc32(b.attribute.as_bytes()),
                type_id: b.class_id,
                custom_type: 0,
            },
        ));
    }
    Ok(out)
}

/// The streamed clip's words: frames of (time, key count, keys of (slot, a, b, c, d)), from
/// `-FLT_MAX` (each curve's first value) through each key time (the segment starting there,
/// the last key's value held) to `+inf` with no keys.
fn streamed(curves: &[(usize, &Entry)]) -> Vec<u32> {
    // (time, slot, coefficients)
    let mut keys: Vec<(f32, usize, [f32; 4])> = Vec::new();
    for &(slot, e) in curves {
        for c in 0..e.components {
            let first = e.values[c].first().copied().unwrap_or(0.0);
            keys.push((BEFORE_KEYS, slot + c, [0.0, 0.0, 0.0, first]));
            for (i, &t) in e.times.iter().enumerate() {
                let coeffs = match e.segments[c].get(i) {
                    Some(s) => *s,
                    None => [0.0, 0.0, 0.0, e.values[c][i]],
                };
                keys.push((t, slot + c, coeffs));
            }
        }
    }
    keys.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut words = Vec::new();
    let mut i = 0;
    while i < keys.len() {
        let t = keys[i].0;
        let n = keys[i..].iter().take_while(|k| k.0 == t).count();
        words.push(t.to_bits());
        words.push(n as u32);
        for (_, slot, coeffs) in &keys[i..i + n] {
            words.push(*slot as u32);
            words.extend(coeffs.iter().map(|x| x.to_bits()));
        }
        i += n;
    }
    words.push(f32::INFINITY.to_bits());
    words.push(0);
    words
}

fn f(x: f32) -> Value {
    Value::Float(x)
}

fn set(v: &mut Value, path: &str, x: Value) -> Result<(), String> {
    v.set(path, x).map_err(|e| e.to_string())
}

fn yaml_f32(s: Option<&crate::yaml::Node>, k: &str) -> Option<f32> {
    s?.get(k)?.as_str()?.trim().parse().ok()
}

fn yaml_flag(s: Option<&crate::yaml::Node>, k: &str, default: bool) -> bool {
    s.and_then(|s| s.get(k))
        .and_then(crate::yaml::Node::as_i64)
        .map_or(default, |x| x != 0)
}

/// Clip `guid` of `project` as a player build stores it.
pub fn build(project: &mut Project, guid: &str) -> Result<Value, String> {
    let clip = Clip::load(project, guid)?;
    let mut v = project
        .objects(guid)?
        .iter()
        .find(|o| o.class_id == 74)
        .and_then(|o| o.value.clone())
        .ok_or_else(|| format!("{guid}: no AnimationClip"))?;
    let docs = project.documents(guid)?.unwrap_or_default();
    let settings = docs
        .iter()
        .find(|d| d.class_id == 74)
        .and_then(|d| d.body.get("m_AnimationClipSettings"));
    compile(&mut v, &clip, settings)?;
    Ok(v)
}

/// Fills `v` (the clip as converted from YAML) with the compiled form of `clip`.
pub fn compile(
    v: &mut Value,
    clip: &Clip,
    settings: Option<&crate::yaml::Node>,
) -> Result<(), String> {
    let all = entries(clip)?;
    // Slots: streamed, then dense, then constant.
    let mut order: Vec<(usize, &Entry)> = Vec::new();
    let mut slot = 0;
    for group in [Compiled::Streamed, Compiled::Dense, Compiled::Constant] {
        for e in all.iter().filter(|e| e.compiled == group) {
            order.push((slot, e));
            slot += e.components;
        }
    }
    let in_group = |g: Compiled| -> Vec<(usize, &Entry)> {
        order
            .iter()
            .filter(|(_, e)| e.compiled == g)
            .copied()
            .collect()
    };
    let streamed_curves = in_group(Compiled::Streamed);
    let dense_curves = in_group(Compiled::Dense);
    let constant_curves = in_group(Compiled::Constant);

    let words = streamed(&streamed_curves);
    let streamed_count: usize = streamed_curves.iter().map(|(_, e)| e.components).sum();

    let rate = v
        .get("m_SampleRate")
        .and_then(Value::as_f32)
        .unwrap_or(60.0);
    let grid = clip.dense.unwrap_or_else(|| {
        let (begin, end) = clip.compiled_range(rate);
        crate::clip::Dense::new(begin, end, rate)
    });
    let dense_count: usize = dense_curves.iter().map(|(_, e)| e.components).sum();
    let mut samples = Vec::new();
    if dense_count > 0 {
        for i in 0..grid.frames {
            let t = i as f32 / grid.rate + grid.begin;
            for (_, e) in &dense_curves {
                samples.extend((e.sample)(t));
            }
        }
    }
    let constants: Vec<f32> = constant_curves
        .iter()
        .flat_map(|(_, e)| (0..e.components).map(|c| e.values[c][0]))
        .collect();

    let (start, stop) = (
        yaml_f32(settings, "m_StartTime").unwrap_or(clip.range.0),
        yaml_f32(settings, "m_StopTime").unwrap_or(clip.range.1),
    );
    let deltas: Vec<Value> = order
        .iter()
        .flat_map(|(_, e)| {
            let (a, b) = ((e.sample)(start), (e.sample)(stop));
            (0..e.components)
                .map(|c| {
                    Value::Object(Object {
                        type_name: "ValueDelta".into(),
                        fields: vec![("m_Start".into(), f(a[c])), ("m_Stop".into(), f(b[c]))],
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();

    let mc = "m_MuscleClip";
    if let Some(m) = v.get_mut(mc) {
        muscle_defaults(m);
    }
    let data = "m_MuscleClip.m_Clip.data";
    let uints = |w: &[u32]| Value::Array(w.iter().map(|&x| Value::UInt(x.into())).collect());
    let floats = |xs: &[f32]| Value::Array(xs.iter().map(|&x| f(x)).collect());
    set(v, &format!("{data}.m_StreamedClip.data"), uints(&words))?;
    set(
        v,
        &format!("{data}.m_StreamedClip.curveCount"),
        Value::UInt(streamed_count as u64),
    )?;
    set(
        v,
        &format!("{data}.m_StreamedClip.discreteCurveCount"),
        Value::UInt(0),
    )?;
    set(
        v,
        &format!("{data}.m_DenseClip.m_FrameCount"),
        Value::Int(grid.frames.into()),
    )?;
    set(
        v,
        &format!("{data}.m_DenseClip.m_CurveCount"),
        Value::UInt(dense_count as u64),
    )?;
    set(v, &format!("{data}.m_DenseClip.m_SampleRate"), f(grid.rate))?;
    set(v, &format!("{data}.m_DenseClip.m_BeginTime"), f(grid.begin))?;
    set(
        v,
        &format!("{data}.m_DenseClip.m_SampleArray"),
        floats(&samples),
    )?;
    set(
        v,
        &format!("{data}.m_ConstantClip.data"),
        floats(&constants),
    )?;
    set(
        v,
        &format!("{mc}.m_IndexArray"),
        Value::Array(vec![Value::Int(-1); MUSCLE_SLOTS]),
    )?;
    set(
        v,
        &format!("{mc}.m_ValueArrayDelta"),
        Value::Array(deltas.clone()),
    )?;
    set(
        v,
        &format!("{mc}.m_ValueArrayReferencePose"),
        Value::Array(Vec::new()),
    )?;
    set(v, &format!("{mc}.m_StartTime"), f(start))?;
    set(v, &format!("{mc}.m_StopTime"), f(stop))?;
    for k in ["m_OrientationOffsetY", "m_Level", "m_CycleOffset"] {
        set(
            v,
            &format!("{mc}.{k}"),
            f(yaml_f32(settings, k).unwrap_or(0.0)),
        )?;
    }
    for (k, default) in [
        ("m_Mirror", false),
        ("m_LoopTime", false),
        ("m_LoopBlend", false),
        ("m_LoopBlendOrientation", false),
        ("m_LoopBlendPositionY", false),
        ("m_LoopBlendPositionXZ", false),
        ("m_KeepOriginalOrientation", false),
        ("m_KeepOriginalPositionY", true),
        ("m_KeepOriginalPositionXZ", false),
        ("m_HeightFromFeet", false),
    ] {
        set(
            v,
            &format!("{mc}.{k}"),
            Value::Bool(yaml_flag(settings, k, default)),
        )?;
    }
    // The ClipMuscleConstant constructor's value; PatchMuscleClipWithInfo leaves it.
    set(v, &format!("{mc}.m_StartAtOrigin"), Value::Bool(true))?;
    let size = MUSCLE_CLIP_FIXED
        + 4 * (words.len() + samples.len() + constants.len()) as u64
        + 8 * deltas.len() as u64;
    set(v, "m_MuscleClipSize", Value::UInt(size))?;

    let bindings: Vec<Value> = order
        .iter()
        .map(|(_, e)| {
            let b = e.binding;
            Value::Object(Object {
                type_name: "GenericBinding".into(),
                fields: vec![
                    ("path".into(), Value::UInt(b.path.into())),
                    ("attribute".into(), Value::UInt(b.attribute.into())),
                    ("script".into(), pptr_null()),
                    ("typeID".into(), Value::Int(b.type_id.into())),
                    ("customType".into(), Value::UInt(b.custom_type.into())),
                    ("isPPtrCurve".into(), Value::UInt(0)),
                    ("isIntCurve".into(), Value::UInt(0)),
                    ("isSerializeReferenceCurve".into(), Value::UInt(0)),
                ],
            })
        })
        .collect();
    set(
        v,
        "m_ClipBindingConstant.genericBindings",
        Value::Array(bindings),
    )?;
    set(
        v,
        "m_ClipBindingConstant.pptrCurveMapping",
        Value::Array(Vec::new()),
    )?;
    for k in [
        "m_RotationCurves",
        "m_CompressedRotationCurves",
        "m_EulerCurves",
        "m_PositionCurves",
        "m_ScaleCurves",
        "m_FloatCurves",
        "m_PPtrCurves",
    ] {
        set(v, k, Value::Array(Vec::new()))?;
    }
    Ok(())
}

fn vec(type_name: &str, xs: &[f32]) -> Value {
    let names = ["x", "y", "z", "w"];
    Value::Object(Object {
        type_name: type_name.into(),
        fields: xs
            .iter()
            .zip(names)
            .map(|(&x, n)| (n.to_string(), f(x)))
            .collect(),
    })
}

fn identity_xform() -> Value {
    Value::Object(Object {
        type_name: "xform".into(),
        fields: vec![
            ("t".into(), vec("float3", &[0.0; 3])),
            ("q".into(), vec("float4", &[0.0, 0.0, 0.0, 1.0])),
            ("s".into(), vec("float3", &[1.0; 3])),
        ],
    })
}

/// What the `ClipMuscleConstant` constructor leaves in `v` (the type tree's defaults): every
/// transform the identity, and the human pose's fixed-size arrays (4 goals, 20 finger DoFs
/// per hand, 55 body DoFs, 21 translation DoFs) zeroed.
fn muscle_defaults(v: &mut Value) {
    match v {
        Value::Object(o) if o.type_name == "xform" => *v = identity_xform(),
        Value::Object(o) => {
            for (k, x) in &mut o.fields {
                match (o.type_name.as_str(), k.as_str()) {
                    ("HumanPose", "m_GoalArray") => {
                        let goal = Value::Object(Object {
                            type_name: "HumanGoal".into(),
                            fields: vec![
                                ("m_X".into(), identity_xform()),
                                ("m_WeightT".into(), f(0.0)),
                                ("m_WeightR".into(), f(0.0)),
                                ("m_HintT".into(), vec("float3", &[0.0; 3])),
                                ("m_HintWeightT".into(), f(0.0)),
                            ],
                        });
                        *x = Value::Array(vec![goal; 4]);
                    }
                    ("HandPose", "m_DoFArray") => *x = Value::Array(vec![f(0.0); 20]),
                    ("HumanPose", "m_DoFArray") => *x = Value::Array(vec![f(0.0); 55]),
                    ("HumanPose", "m_TDoFArray") => {
                        *x = Value::Array(vec![vec("float3", &[0.0; 3]); 21])
                    }
                    _ => muscle_defaults(x),
                }
            }
        }
        _ => {}
    }
}

fn pptr_null() -> Value {
    Value::Object(Object {
        type_name: "PPtr<Object>".into(),
        fields: vec![
            ("m_FileID".into(), Value::Int(0)),
            ("m_PathID".into(), Value::Int(0)),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_unity_path_hashes() {
        // From the bindings of Unity-compiled clips (paths "c", "r", "d", "e").
        assert_eq!(crc32(b"c"), 112_844_655);
        assert_eq!(crc32(b"r"), 1_812_594_589);
        assert_eq!(crc32(b"d"), 2_564_639_436);
        assert_eq!(crc32(b"e"), 4_024_072_794);
    }
}
