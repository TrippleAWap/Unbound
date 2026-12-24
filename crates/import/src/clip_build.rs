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

use crate::clip::{Clip, Compiled, Curve, Key, Keyframes};
use crate::clip_pose::{Pose, Xform, average_speed};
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
    /// A discrete (object-reference) curve: its values index `pptrCurveMapping`.
    discrete: bool,
    /// The muscle-clip slot (`m_IndexArray` entry) of a humanoid curve.
    muscle: Option<usize>,
    /// Index in `m_FloatCurves` of a float curve.
    float_curve: Option<usize>,
}

/// `GenericBinding`.
#[derive(Debug, Clone, Copy)]
struct Binding {
    path: u32,
    attribute: u32,
    type_id: i32,
    custom_type: u32,
    is_pptr: bool,
}

/// `customType` of a humanoid curve (`kBindMuscle`).
const BIND_MUSCLE: u32 = 8;
/// `customType` of an Euler rotation curve.
const BIND_EULER: u32 = 4;
/// `customType` of a SkinnedMeshRenderer blend shape weight.
const BIND_BLEND_SHAPE: u32 = 20;
/// `customType` of a renderer's material slot (object-reference curve).
const BIND_MATERIAL_SLOT: u32 = 21;
/// `customType` of a renderer material property.
const BIND_MATERIAL_PROPERTY: u32 = 22;
/// The part of a property binding that is of its name.
pub const PROPERTY_NAME_BITS: u32 = 0x0FFF_FFFF;
/// `customType` of a script component's `m_Enabled`.
const BIND_SCRIPT_ENABLED: u32 = 24;

/// Muscle names in Mecanim's order (`HumanTrait.MuscleName`, finger names in their clip
/// form): body, left leg, right leg, left arm, right arm, left fingers, right fingers.
fn muscle_names() -> Vec<String> {
    let mut out: Vec<String> = [
        "Spine Front-Back",
        "Spine Left-Right",
        "Spine Twist Left-Right",
        "Chest Front-Back",
        "Chest Left-Right",
        "Chest Twist Left-Right",
        "UpperChest Front-Back",
        "UpperChest Left-Right",
        "UpperChest Twist Left-Right",
        "Neck Nod Down-Up",
        "Neck Tilt Left-Right",
        "Neck Turn Left-Right",
        "Head Nod Down-Up",
        "Head Tilt Left-Right",
        "Head Turn Left-Right",
        "Left Eye Down-Up",
        "Left Eye In-Out",
        "Right Eye Down-Up",
        "Right Eye In-Out",
        "Jaw Close",
        "Jaw Left-Right",
    ]
    .map(String::from)
    .to_vec();
    let leg = [
        "Upper Leg Front-Back",
        "Upper Leg In-Out",
        "Upper Leg Twist In-Out",
        "Lower Leg Stretch",
        "Lower Leg Twist In-Out",
        "Foot Up-Down",
        "Foot Twist In-Out",
        "Toes Up-Down",
    ];
    let arm = [
        "Shoulder Down-Up",
        "Shoulder Front-Back",
        "Arm Down-Up",
        "Arm Front-Back",
        "Arm Twist In-Out",
        "Forearm Stretch",
        "Forearm Twist In-Out",
        "Hand Down-Up",
        "Hand In-Out",
    ];
    for part in [&leg[..], &arm[..]] {
        for side in ["Left", "Right"] {
            out.extend(part.iter().map(|m| format!("{side} {m}")));
        }
    }
    for side in ["LeftHand", "RightHand"] {
        for finger in ["Thumb", "Index", "Middle", "Ring", "Little"] {
            for m in ["1 Stretched", "Spread", "2 Stretched", "3 Stretched"] {
                out.push(format!("{side}.{finger}.{m}"));
            }
        }
    }
    out
}

/// A humanoid curve's slot in the muscle clip: motion (0–6) and root (7–13) transforms, the
/// four IK goals (14–41: left foot, right foot, left hand, right hand, each T.xyz then Q.xyzw)
/// and the 95 muscles (42–136). `None` for any other float curve.
/// [uncertain] the translation DoFs (137–199) are not mapped.
fn muscle_index(name: &str) -> Option<usize> {
    let xform = |prefix: &str, base: usize| {
        let rest = name.strip_prefix(prefix)?;
        let (part, axis) = rest.split_once('.')?;
        let i = ["x", "y", "z", "w"].iter().position(|a| *a == axis)?;
        match part {
            "T" if i < 3 => Some(base + i),
            "Q" => Some(base + 3 + i),
            _ => None,
        }
    };
    let goals = ["LeftFoot", "RightFoot", "LeftHand", "RightHand"];
    xform("Motion", 0)
        .or_else(|| xform("Root", 7))
        .or_else(|| {
            goals
                .iter()
                .enumerate()
                .find_map(|(g, goal)| xform(goal, 14 + 7 * g))
        })
        .or_else(|| {
            // `Left Thumb 1 Stretched` (HumanTrait form) is `LeftHand.Thumb.1 Stretched`.
            let clip_form = ["Left ", "Right "].iter().find_map(|side| {
                let (finger, what) = name.strip_prefix(side)?.split_once(' ')?;
                ["Thumb", "Index", "Middle", "Ring", "Little"]
                    .contains(&finger)
                    .then(|| format!("{}Hand.{finger}.{what}", side.trim_end()))
            });
            let key = clip_form.as_deref().unwrap_or(name);
            muscle_names().iter().position(|m| m == key).map(|i| 42 + i)
        })
}

/// A float curve's binding (`GenericAnimationBindingCache::CreateGenericBinding`).
fn float_binding(b: &crate::clip::Binding) -> (Binding, Option<usize>) {
    let mut out = Binding {
        path: crc32(b.path.as_bytes()),
        attribute: crc32(b.attribute.as_bytes()),
        type_id: b.class_id,
        custom_type: 0,
        is_pptr: false,
    };
    if b.class_id == 95
        && let Some(i) = muscle_index(&b.attribute)
    {
        out.attribute = i as u32;
        out.custom_type = BIND_MUSCLE;
        return (out, Some(i));
    }
    // Other Animator curves are controller parameters: CRC-32 of the name, no custom type.
    // [uncertain] the humanoid translation DoFs (`… T.x`) would land here too; none seen yet.
    if b.class_id == 114 && b.attribute == "m_Enabled" {
        out.custom_type = BIND_SCRIPT_ENABLED;
    } else if let Some(value) = RendererValue::set_by(&b.attribute) {
        (out.attribute, out.custom_type) = match value {
            RendererValue::Shape(hash) => (hash, BIND_BLEND_SHAPE),
            RendererValue::Property(hash) => (hash, BIND_MATERIAL_PROPERTY),
        };
    }
    (out, None)
}

/// What a curve sets of a renderer's mesh or materials, as Unity's players find it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RendererValue {
    /// A blend shape by the hash of its name.
    Shape(u32),
    /// The property name's hash with its top four bits replaced by the component: 4–7 for
    /// `.r/.x` … `.a/.w`, 8 for a float.
    // [uncertain] other property kinds (texture `_ST`, ints) are not known.
    Property(u32),
}

impl RendererValue {
    /// What a curve with this attribute sets, if that is a shape or a property.
    pub fn set_by(attribute: &str) -> Option<RendererValue> {
        if let Some(shape) = attribute.strip_prefix("blendShape.") {
            return Some(RendererValue::Shape(crc32(shape.as_bytes())));
        }
        let property = attribute.strip_prefix("material.")?;
        let (name, code) = match property.rsplit_once('.') {
            Some((n, "r" | "x")) => (n, 4),
            Some((n, "g" | "y")) => (n, 5),
            Some((n, "b" | "z")) => (n, 6),
            Some((n, "a" | "w")) => (n, 7),
            _ => (property, 8),
        };
        let hash = property_name_hash(name) | (code << 28);
        Some(RendererValue::Property(hash))
    }
}

/// What [`RendererValue::Property`] has of a property's name, whichever component it is.
pub fn property_name_hash(name: &str) -> u32 {
    crc32(name.as_bytes()) & PROPERTY_NAME_BITS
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
        discrete: false,
        muscle: None,
        float_curve: None,
    }
}

fn transform(path: &str, attribute: u32) -> Binding {
    Binding {
        path: crc32(path.as_bytes()),
        attribute,
        type_id: 4,
        custom_type: if attribute == 4 { BIND_EULER } else { 0 },
        is_pptr: false,
    }
}

/// `pptrCurveMapping`: `(m_FileID, m_PathID)` of each object-reference key, in the project's
/// numbering.
type PPtrMapping = Vec<(i64, i64)>;

/// The clip's curves in the editor's order, and the objects its object-reference curves
/// index (`pptrCurveMapping`: one entry per key).
fn entries(clip: &Clip) -> Result<(Vec<Entry<'_>>, PPtrMapping), String> {
    let mut out = Vec::new();
    let mut mapping = Vec::new();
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
    for (i, (b, c)) in clip.floats.iter().enumerate() {
        let (binding, muscle) = float_binding(b);
        let mut e = entry(clip, c, binding);
        e.muscle = muscle;
        e.float_curve = Some(i);
        out.push(e);
    }
    for (b, keys) in &clip.pptrs {
        let slot = b
            .attribute
            .strip_prefix("m_Materials.Array.data[")
            .and_then(|r| r.strip_suffix(']'))
            .and_then(|i| i.parse::<u32>().ok())
            .ok_or_else(|| format!("object-reference curve {} is not compiled yet", b.attribute))?;
        let base = mapping.len();
        mapping.extend(keys.iter().map(|k| (k.file_id, k.path_id)));
        let values: Vec<f32> = (0..keys.len()).map(|i| (base + i) as f32).collect();
        let sample_values = values.clone();
        out.push(Entry {
            compiled: Compiled::Streamed,
            times: keys.iter().map(|k| k.time()).collect(),
            components: 1,
            segments: vec![Vec::new()],
            values: vec![values],
            sample: Box::new(move |t| {
                vec![Clip::pptr_key(keys, t).map_or(sample_values[0], |i| sample_values[i])]
            }),
            binding: Binding {
                path: crc32(b.path.as_bytes()),
                attribute: slot,
                type_id: b.class_id,
                custom_type: BIND_MATERIAL_SLOT,
                is_pptr: true,
            },
            discrete: true,
            muscle: None,
            float_curve: None,
        });
    }
    Ok((out, mapping))
}

/// The streamed clip's words: frames of (time, key count, keys of (slot, a, b, c, d)), from
/// `-FLT_MAX` (each curve's first value) through each key time (the segment starting there,
/// the last key's value held) to `+inf` with no keys.
fn streamed(curves: &[(usize, &Entry)]) -> Vec<u32> {
    // (time, slot, coefficients)
    let mut keys: Vec<(f32, usize, [f32; 4])> = Vec::new();
    for &(slot, e) in curves {
        if e.discrete {
            // The first key's value from the start, then each later key's from its time.
            for (i, (&t, &x)) in e.times.iter().zip(&e.values[0]).enumerate() {
                let t = if i == 0 { BEFORE_KEYS } else { t };
                keys.push((t, slot, [0.0, 0.0, 0.0, x]));
            }
            continue;
        }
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
    let (doc, keyframes) = Clip::read(project, guid)?;
    build_document(project, &doc, keyframes)
}

/// [`build`] for a clip document already parsed (or [`Clip::split`]).
pub fn build_document(
    project: &mut Project,
    doc: &crate::yaml::Document,
    keyframes: Option<Keyframes>,
) -> Result<Value, String> {
    let mut v = project
        .convert(doc)
        .value
        .ok_or("AnimationClip has no type tree")?;
    let clip = Clip::from_document(project, doc, &v, keyframes)?;
    compile(&mut v, &clip, doc.body.get("m_AnimationClipSettings"))?;
    Ok(v)
}

/// Fills `v` (the clip as converted from YAML) with the compiled form of `clip`.
pub fn compile(
    v: &mut Value,
    clip: &Clip,
    settings: Option<&crate::yaml::Node>,
) -> Result<(), String> {
    let (all, mapping) = entries(clip)?;
    // Slots: continuous streamed, discrete streamed, then dense, then constant.
    let mut order: Vec<(usize, &Entry)> = Vec::new();
    let mut slot = 0;
    for (group, discrete) in [
        (Compiled::Streamed, false),
        (Compiled::Streamed, true),
        (Compiled::Dense, false),
        (Compiled::Constant, false),
    ] {
        for e in all
            .iter()
            .filter(|e| e.compiled == group && e.discrete == discrete)
        {
            order.push((slot, e));
            slot += e.components;
        }
    }
    let mut index_array = vec![Value::Int(-1); MUSCLE_SLOTS];
    for &(slot, e) in &order {
        if let Some(i) = e.muscle {
            index_array[i] = Value::Int(slot as i64);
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
    let streamed_count: usize = streamed_curves
        .iter()
        .filter(|(_, e)| !e.discrete)
        .map(|(_, e)| e.components)
        .sum();
    let discrete_count = streamed_curves.iter().filter(|(_, e)| e.discrete).count();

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
    // The root and pose at start and stop (`InitClipMuscleDeltaValues`).
    let values_at = |t: f32| {
        let mut out = vec![0.0; slot];
        for &(s, e) in &order {
            out[s..s + e.components].copy_from_slice(&(e.sample)(t));
        }
        out
    };
    let (at_start, at_stop) = (values_at(start), values_at(stop));
    let muscle = |values: &[f32], i: usize| {
        let s = index_array.get(i).and_then(Value::as_i64)?;
        usize::try_from(s).ok().map(|s| values[s])
    };
    let start_x = Xform::from_values(|i| muscle(&at_start, i), 7);
    let stop_x = Xform::from_values(|i| muscle(&at_stop, i), 7);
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
        Value::UInt(discrete_count as u64),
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
    let motion = order.iter().any(|(_, e)| e.muscle.is_some_and(|m| m < 7));
    let (speed, angular) = average_speed(
        (start, stop),
        |t| {
            let values = values_at(t);
            if motion {
                Xform::from_values(|i| muscle(&values, i), 0)
            } else {
                Xform::from_values(|i| muscle(&values, i), 7)
            }
        },
        motion,
    );
    let flag = |k| yaml_flag(settings, k, false);
    let speed = [
        if flag("m_LoopBlendPositionXZ") {
            0.0
        } else {
            speed[0]
        },
        if flag("m_LoopBlendPositionY") {
            0.0
        } else {
            speed[1]
        },
        if flag("m_LoopBlendPositionXZ") {
            0.0
        } else {
            speed[2]
        },
    ];
    set(v, &format!("{mc}.m_AverageSpeed"), vec("float3", &speed))?;
    set(v, &format!("{mc}.m_AverageAngularSpeed"), f(angular))?;
    set(v, &format!("{mc}.m_StartX"), xform_value(start_x))?;
    set(v, &format!("{mc}.m_StopX"), xform_value(stop_x))?;
    // Humanoid when any curve drives a muscle-clip slot (`HasHumanCurves`); Animator parameter
    // curves alone don't count.
    if order.iter().any(|(_, e)| e.muscle.is_some()) {
        let a = Pose::from_values(|i| muscle(&at_start, i));
        let b = Pose::from_values(|i| muscle(&at_stop, i));
        set(
            v,
            &format!("{mc}.m_LeftFootStartX"),
            xform_value(a.goals[0]),
        )?;
        set(
            v,
            &format!("{mc}.m_RightFootStartX"),
            xform_value(a.goals[1]),
        )?;
        let delta = v
            .get_mut(mc)
            .and_then(|m| m.get_mut("m_DeltaPose"))
            .ok_or("no m_DeltaPose")?;
        write_pose(delta, &Pose::sub(&a, &b))?;
    }
    set(v, &format!("{mc}.m_IndexArray"), Value::Array(index_array))?;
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

    let scripts: Vec<Option<Value>> = match v.get("m_FloatCurves") {
        Some(Value::Array(curves)) => curves.iter().map(|c| c.get("script").cloned()).collect(),
        _ => Vec::new(),
    };
    if scripts.len() != clip.floats.len() && clip.floats.iter().any(|(b, _)| b.class_id == 114) {
        return Err("float curves don't line up with m_FloatCurves".into());
    }
    let bindings: Vec<Value> = order
        .iter()
        .map(|(_, e)| {
            let b = e.binding;
            // Script fields bind through the curve's script (`GenericBinding.script`).
            let script = e
                .float_curve
                .and_then(|i| scripts.get(i).cloned().flatten())
                .unwrap_or_else(pptr_null);
            Value::Object(Object {
                type_name: "GenericBinding".into(),
                fields: vec![
                    ("path".into(), Value::UInt(b.path.into())),
                    ("attribute".into(), Value::UInt(b.attribute.into())),
                    ("script".into(), script),
                    ("typeID".into(), Value::Int(b.type_id.into())),
                    ("customType".into(), Value::UInt(b.custom_type.into())),
                    ("isPPtrCurve".into(), Value::UInt(b.is_pptr.into())),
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
        Value::Array(mapping.iter().map(|&(f, p)| pptr(f, p)).collect()),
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
    xform_value(Xform::IDENTITY)
}

fn xform_value(x: Xform) -> Value {
    Value::Object(Object {
        type_name: "xform".into(),
        fields: vec![
            ("t".into(), vec("float3", &x.t.0[..3])),
            ("q".into(), vec("float4", &x.q.0)),
            ("s".into(), vec("float3", &[1.0; 3])),
        ],
    })
}

/// Writes the clip-set parts of `p` into a serialized `HumanPose`.
fn write_pose(v: &mut Value, p: &Pose) -> Result<(), String> {
    let floats = |xs: &[f32]| Value::Array(xs.iter().map(|&x| f(x)).collect());
    set(v, "m_RootX", xform_value(p.root))?;
    match v.get_mut("m_GoalArray") {
        Some(Value::Array(goals)) if goals.len() == 4 => {
            for (g, x) in goals.iter_mut().zip(p.goals) {
                set(g, "m_X", xform_value(x))?;
            }
        }
        _ => return Err("HumanPose without 4 goals".into()),
    }
    set(v, "m_DoFArray", floats(&p.dofs[..55]))?;
    set(v, "m_LeftHandPose.m_DoFArray", floats(&p.dofs[55..75]))?;
    set(v, "m_RightHandPose.m_DoFArray", floats(&p.dofs[75..]))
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
    pptr(0, 0)
}

fn pptr(file_id: i64, path_id: i64) -> Value {
    Value::Object(Object {
        type_name: "PPtr<Object>".into(),
        fields: vec![
            ("m_FileID".into(), Value::Int(file_id)),
            ("m_PathID".into(), Value::Int(path_id)),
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
