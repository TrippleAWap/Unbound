//! Applies AnimationClip curves to an avatar: GameObject toggles, renderer enables, blend
//! shapes, material properties, transforms, and humanoid muscles (through the Avatar asset's
//! axes; see [`apply_humanoid`]).

use std::collections::HashMap;

use import::avatar::Avatar;
use import::clip::Clip;
use import::humanoid::{Axes, Humanoid, muscle_target};

use crate::math::{qconj, qmul, qnorm, qrotate};
use crate::pose::Pose;
use crate::uniforms::euler_deg;

/// Everything animation can change.
#[derive(Debug, Clone)]
pub struct AnimState {
    /// Transforms and GameObject active flags.
    pub pose: Pose,
    /// Blend-shape weights per avatar renderer.
    pub blend_weights: Vec<Vec<f32>>,
    /// `Renderer.enabled` per avatar renderer.
    pub renderer_enabled: Vec<bool>,
    /// Animated material properties per avatar renderer: name → components (authored values,
    /// colors still in gamma space), unset components keep the material's value.
    pub material_props: Vec<HashMap<String, [Option<f32>; 4]>>,
    /// Material GUID per avatar renderer and slot (`m_Materials`, swapped by PPtr curves).
    pub materials: Vec<Vec<Option<String>>>,
}

impl AnimState {
    /// The prefab as saved.
    pub fn rest(av: &Avatar) -> Self {
        AnimState {
            pose: Pose::rest(av),
            blend_weights: av
                .renderers
                .iter()
                .map(|r| r.blend_shape_weights.clone())
                .collect(),
            renderer_enabled: av.renderers.iter().map(|r| r.enabled).collect(),
            material_props: vec![HashMap::new(); av.renderers.len()],
            materials: av.renderers.iter().map(|r| r.materials.clone()).collect(),
        }
    }
}

/// Resolves clip binding paths to nodes and renderers.
pub struct Bindings {
    node_by_path: HashMap<String, usize>,
    /// Path of each node relative to the root.
    pub paths: Vec<String>,
    /// Node of each avatar renderer.
    pub renderer_nodes: Vec<usize>,
    renderer_by_node: HashMap<usize, usize>,
    /// Blend-shape channel names and name hashes per renderer.
    channels: Vec<Vec<(String, u32)>>,
    parents: Vec<Option<usize>>,
    rig: Option<Rig>,
}

/// A humanoid definition resolved to avatar nodes.
struct Rig {
    /// Node and axes per human bone ([`import::humanoid::BONE_NAMES`] order).
    bones: Vec<Option<(usize, Option<Axes>)>>,
    /// Nearest human ancestor per human bone.
    human_parent: Vec<Option<usize>>,
    scale: f32,
    root_q: [f32; 4],
    /// Center-of-mass weights of the 25 body bones.
    masses: Vec<f32>,
    /// Twist share kept by upper arm, forearm, upper leg and lower leg.
    twist: [f32; 4],
    /// `m_LegStretch`.
    leg_stretch: f32,
    /// Avatar skeleton-pose local position per human bone.
    local_positions: Vec<Option<[f32; 3]>>,
    /// Left and right foot bottom heights (foot IK).
    rest_feet: [f32; 2],
}

impl Bindings {
    /// Indexes an avatar (paths are relative to its root node, as on its Animator).
    pub fn new(av: &Avatar) -> Self {
        let mut node_by_path = HashMap::new();
        let mut paths: Vec<String> = Vec::with_capacity(av.nodes.len());
        for (i, n) in av.nodes.iter().enumerate() {
            let p = match n.parent {
                None => String::new(),
                Some(p) if paths[p].is_empty() => n.name.clone(),
                Some(p) => format!("{}/{}", paths[p], n.name),
            };
            // First wins, like Unity's Transform.Find.
            node_by_path.entry(p.clone()).or_insert(i);
            paths.push(p);
        }
        let renderer_by_node = av
            .renderers
            .iter()
            .enumerate()
            .map(|(i, r)| (r.node, i))
            .collect();
        let channels = av
            .renderers
            .iter()
            .map(|r| {
                r.mesh
                    .as_ref()
                    .and_then(|(g, _)| av.meshes.get(g))
                    .map(|m| {
                        m.blend_shapes
                            .channels
                            .iter()
                            .map(|c| (c.name.clone(), c.name_hash))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        Bindings {
            node_by_path,
            renderer_nodes: av.renderers.iter().map(|r| r.node).collect(),
            paths,
            renderer_by_node,
            channels,
            parents: av.nodes.iter().map(|n| n.parent).collect(),
            rig: None,
        }
    }

    /// Adds the humanoid definition so muscle curves can be applied. Returns the human bone
    /// names whose transforms were not found.
    pub fn set_humanoid(&mut self, av: &Avatar, h: &Humanoid) -> Vec<String> {
        let mut missing = Vec::new();
        let bones: Vec<Option<(usize, Option<Axes>)>> = h
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let b = b.as_ref()?;
                match self.node_by_path.get(&b.path) {
                    Some(&n) => Some((n, b.axes)),
                    None => {
                        missing.push(import::humanoid::BONE_NAMES[i].to_string());
                        None
                    }
                }
            })
            .collect();
        let human_parent = bones
            .iter()
            .map(|b| {
                let (mut n, _) = (*b)?;
                while let Some(p) = av.nodes[n].parent {
                    if let Some(j) = bones.iter().position(|x| x.is_some_and(|x| x.0 == p)) {
                        return Some(j);
                    }
                    n = p;
                }
                None
            })
            .collect();
        let mut masses = h.masses.clone();
        masses.resize(25, 0.0);
        // Mecanim's foot bottom height is the foot's axes length (`Animator.leftFeetBottomHeight`
        // reads `m_AxesArray[foot].m_Length`).
        let rest_feet = [5, 6].map(|i| {
            h.bones
                .get(i)
                .and_then(|b| b.as_ref()?.axes)
                .map_or(0.0, |a| a.length)
        });
        self.rig = Some(Rig {
            bones,
            human_parent,
            scale: h.scale,
            root_q: h.root_q,
            masses,
            twist: h.twist,
            leg_stretch: h.leg_stretch,
            local_positions: h
                .bones
                .iter()
                .map(|b| b.as_ref().and_then(|b| b.local_position))
                .collect(),
            rest_feet,
        });
        missing
    }
}

/// What applying a clip did.
#[derive(Debug, Clone, Default)]
pub struct ApplyReport {
    /// Curves applied.
    pub applied: usize,
    /// Humanoid muscle curves skipped.
    pub humanoid: usize,
    /// Curves on components that don't affect rendering (scripts, colliders, audio…).
    pub non_visual: usize,
    /// Curves whose target was not found, as `path:attribute`.
    pub unresolved: Vec<String>,
}

/// A property animation can write.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Prop {
    /// GameObject active flag, by node.
    Active(usize),
    /// `Renderer.enabled`, by avatar renderer.
    Enabled(usize),
    /// Blend-shape weight: renderer, channel.
    Blend(usize, usize),
    /// Material property component: renderer, property, component (0 for scalars).
    Material(usize, String, u8),
    /// Local position component.
    Position(usize, u8),
    /// Local scale component.
    Scale(usize, u8),
    /// Humanoid muscle: human bone, axis.
    Muscle(usize, u8),
    /// Humanoid body position component (`RootT`, in human-scale units).
    RootT(u8),
    /// Foot IK goal: foot (0 left, 1 right), component (0–2 `T` xyz, 3–6 `Q` xyzw).
    Goal(u8, u8),
    /// Foot IK weight: 1 in states with Foot IK on (blends across transitions).
    FootIk,
}

/// Animation values at one moment: what a clip, blend tree, state or layer produces.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    /// Float properties.
    pub floats: HashMap<Prop, f32>,
    /// Rotations: local rotation by node, or the humanoid body rotation (`RootQ`) for `None`.
    pub rotations: HashMap<Option<usize>, [f32; 4]>,
    /// Material slots (renderer, slot) → material GUID, with the weight it was written at.
    pub objects: HashMap<(usize, usize), (Option<String>, f32)>,
}

impl Sample {
    /// Whether the sample drives the humanoid.
    pub fn is_humanoid(&self) -> bool {
        self.rotations.contains_key(&None)
            || self
                .floats
                .keys()
                .any(|k| matches!(k, Prop::Muscle(..) | Prop::RootT(_)))
    }

    /// Weighted sum of samples (weights should sum to 1). A property missing from some inputs
    /// takes `defaults`' value there, as Unity does inside blend trees.
    pub fn blend(inputs: &[(&Sample, f32)], defaults: &Sample) -> Sample {
        let mut out = Sample::default();
        let keys: std::collections::HashSet<&Prop> =
            inputs.iter().flat_map(|(s, _)| s.floats.keys()).collect();
        for k in keys {
            let v = inputs
                .iter()
                .map(|(s, w)| {
                    w * s
                        .floats
                        .get(k)
                        .or_else(|| defaults.floats.get(k))
                        .copied()
                        .unwrap_or(0.0)
                })
                .sum();
            out.floats.insert(k.clone(), v);
        }
        let rkeys: std::collections::HashSet<Option<usize>> = inputs
            .iter()
            .flat_map(|(s, _)| s.rotations.keys().copied())
            .collect();
        for k in rkeys {
            let mut acc = [0.0f32; 4];
            for (s, w) in inputs {
                let q = s
                    .rotations
                    .get(&k)
                    .or_else(|| defaults.rotations.get(&k))
                    .copied()
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                acc = add_aligned(acc, q, *w);
            }
            out.rotations.insert(k, qnorm(acc));
        }
        for (s, w) in inputs {
            for (k, (g, _)) in &s.objects {
                let e = out.objects.entry(*k).or_insert((None, f32::MIN));
                if *w > e.1 {
                    *e = (g.clone(), *w);
                }
            }
        }
        out
    }

    /// Layers `top` over `self` with weight `w`: override (lerp toward `top`) or, given an
    /// additive `reference` (Unity: the motion's first frame), adds `top`'s difference from it.
    /// Missing base values come from `defaults`. Only properties `top` has are touched; `keep`
    /// filters them (layer masks).
    #[allow(clippy::too_many_arguments)]
    pub fn layer(
        &mut self,
        top: &Sample,
        w: f32,
        reference: Option<&Sample>,
        defaults: &Sample,
        keep: &dyn Fn(&Prop) -> bool,
        keep_rot: &dyn Fn(Option<usize>) -> bool,
    ) {
        if w <= 0.0 {
            return;
        }
        for (k, v) in &top.floats {
            if !keep(k) {
                continue;
            }
            let base = self
                .floats
                .get(k)
                .or_else(|| defaults.floats.get(k))
                .copied()
                .unwrap_or(0.0);
            let nv = if let Some(r) = reference {
                base + w * (v - r.floats.get(k).copied().unwrap_or(*v))
            } else {
                base + w * (v - base)
            };
            self.floats.insert(k.clone(), nv);
        }
        for (k, q) in &top.rotations {
            if !keep_rot(*k) {
                continue;
            }
            let base = self
                .rotations
                .get(k)
                .or_else(|| defaults.rotations.get(k))
                .copied()
                .unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let target = if let Some(r) = reference {
                let d = r.rotations.get(k).copied().unwrap_or(*q);
                qnorm(qmul(base, qmul(qconj(d), *q)))
            } else {
                *q
            };
            let nq = qnorm(add_aligned(base.map(|x| x * (1.0 - w)), target, w));
            self.rotations.insert(*k, nq);
        }
        for (k, (g, tw)) in &top.objects {
            // Object references don't blend: the layer wins once it has any weight.
            let _ = tw;
            if reference.is_none() {
                self.objects.insert(*k, (g.clone(), 1.0));
            }
        }
    }
}

/// `acc + w·q`, with `q` flipped into `acc`'s hemisphere.
fn add_aligned(acc: [f32; 4], q: [f32; 4], w: f32) -> [f32; 4] {
    let d: f32 = (0..4).map(|i| acc[i] * q[i]).sum();
    let s = if d < 0.0 { -w } else { w };
    std::array::from_fn(|i| acc[i] + s * q[i])
}

/// Writes the clip's values at playback time `t` into `state`.
pub fn apply(b: &Bindings, clip: &Clip, t: f32, state: &mut AnimState) -> ApplyReport {
    let mut s = Sample::default();
    let rep = sample(b, clip, clip.local_time(t), &mut s);
    write(b, &s, state);
    rep
}

/// Evaluates the clip at clip-local time `t` into `out`.
pub fn sample(b: &Bindings, clip: &Clip, t: f32, out: &mut Sample) -> ApplyReport {
    let rep = sample_curves(b, clip, t, out);
    if b.rig.is_some() {
        bake_root(b, clip, out);
    }
    rep
}

/// Mecanim's root motion for a clip played without applying it (`EvaluateRootMotion` and
/// `LoopX`, read from the 2022.3.22f1 player): the motion is the body's position and yaw
/// (offset by `m_Level` and `m_OrientationOffsetY`, relative to the clip start where the
/// settings say so), with baked components pinned to the start; the pose keeps the body
/// relative to that motion. Rewrites the sample's body (`RootT`/`RootQ`) in place.
fn bake_root(b: &Bindings, clip: &Clip, out: &mut Sample) {
    let body_t = |s: &Sample| -> Option<[f32; 3]> {
        let c = |k: u8| s.floats.get(&Prop::RootT(k)).copied();
        Some([c(0)?, c(1)?, c(2)?])
    };
    let Some(t) = body_t(out) else { return };
    let q = out
        .rotations
        .get(&None)
        .copied()
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let mut start = Sample::default();
    sample_curves(b, clip, clip.range.0, &mut start);
    let t0 = body_t(&start).unwrap_or([0.0; 3]);
    let q0 = start
        .rotations
        .get(&None)
        .copied()
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let soles = [0u8, 1].map(|side| {
        std::array::from_fn(|c| {
            start
                .floats
                .get(&Prop::Goal(side, c as u8))
                .copied()
                .unwrap_or(0.0)
        })
    });
    let (pt, pq) = root_pose(&clip.root, (t, q), (t0, q0), soles);
    for (k, v) in pt.into_iter().enumerate() {
        out.floats.insert(Prop::RootT(k as u8), v);
    }
    out.rotations.insert(None, pq);
}

/// The body relative to Mecanim's root motion: `(t, q)` is the clip's body now, `(t0, q0)`
/// at the clip start, `soles` its foot goal positions at the start (body-relative).
fn root_pose(
    r: &import::clip::RootMotion,
    (t, q): ([f32; 3], [f32; 4]),
    (t0, q0): ([f32; 3], [f32; 4]),
    soles: [[f32; 3]; 2],
) -> ([f32; 3], [f32; 4]) {
    let yaw_of = |q: [f32; 4]| qnorm([0.0, q[1], 0.0, q[3]]);
    // The start reference; "based upon feet" takes the lowest sole of the clip's own foot
    // goals at the start (goals are body-relative and sit at the sole).
    let mut ref_t = t0;
    if r.height_from_feet {
        for sole in soles {
            ref_t[1] = ref_t[1].min(t0[1] + qrotate(q0, sole)[1]);
        }
    }
    let mut off = [0.0, r.level, 0.0];
    if r.original_y {
        off[1] = r.level - ref_t[1];
    }
    if r.original_xz {
        off[0] = -ref_t[0];
        off[2] = -ref_t[2];
    }
    let half = (r.orientation_offset_y * (std::f32::consts::PI / 180.0)) * 0.5;
    let mut off_q = qnorm([0.0, half.tan(), 0.0, 1.0]);
    if r.original_orientation {
        off_q = qnorm(qmul(qconj(yaw_of(q0)), off_q));
    }
    let ref_t: [f32; 3] = std::array::from_fn(|k| ref_t[k] + off[k]);
    let ref_q = qnorm(qmul(yaw_of(q0), off_q));
    let mut mt: [f32; 3] = std::array::from_fn(|k| t[k] + off[k]);
    let mut mq = qnorm(qmul(yaw_of(q), off_q));
    if r.bake_orientation {
        mq = ref_q;
    }
    if r.bake_y {
        mt[1] = ref_t[1];
    }
    if r.bake_xz {
        mt[0] = ref_t[0];
        mt[2] = ref_t[2];
    }
    let pt = qrotate(qconj(mq), std::array::from_fn(|k| t[k] - mt[k]));
    (pt, qnorm(qmul(qconj(mq), q)))
}

/// Muscles, body position and body rotation of a humanoid sample.
#[allow(clippy::type_complexity)]
fn humanoid_inputs(rig: &Rig, s: &Sample) -> (Vec<[f32; 3]>, Option<[f32; 3]>, Option<[f32; 4]>) {
    let mut muscles = vec![[0.0f32; 3]; rig.bones.len()];
    let mut root_t = [None; 3];
    for (k, &v) in &s.floats {
        match k {
            Prop::Muscle(bone, axis) => muscles[*bone][usize::from(*axis)] = v,
            Prop::RootT(c) => root_t[usize::from(*c)] = Some(v),
            _ => {}
        }
    }
    let root_t = root_t
        .iter()
        .all(Option::is_some)
        .then(|| root_t.map(|x| x.unwrap_or(0.0)));
    (muscles, root_t, s.rotations.get(&None).copied())
}

/// Evaluates the clip's curves at clip-local time `t` into `out`.
fn sample_curves(b: &Bindings, clip: &Clip, t: f32, out: &mut Sample) -> ApplyReport {
    let mut rep = ApplyReport::default();
    for (bind, curve) in &clip.floats {
        let v = clip.eval(curve, t)[0];
        if bind.class_id == 95 {
            let a = bind.attribute.as_str();
            let comp = |s: &str| match s {
                "x" => Some(0u8),
                "y" => Some(1),
                "z" => Some(2),
                "w" => Some(3),
                _ => None,
            };
            if b.rig.is_none() {
                continue;
            }
            if let Some(c) = a.strip_prefix("RootT.").and_then(comp) {
                out.floats.insert(Prop::RootT(c.min(2)), v);
                rep.humanoid += 1;
            } else if let Some(c) = a.strip_prefix("RootQ.").and_then(comp) {
                let q = out.rotations.entry(None).or_insert([0.0, 0.0, 0.0, 1.0]);
                q[usize::from(c)] = v;
                rep.humanoid += 1;
            } else if let Some((side, rest)) = a
                .strip_prefix("LeftFoot")
                .map(|r| (0u8, r))
                .or_else(|| a.strip_prefix("RightFoot").map(|r| (1u8, r)))
                && let Some((kind, c)) = rest.split_once('.')
                && let Some(c) = comp(c)
                && (kind == "T" && c < 3 || kind == "Q")
            {
                let c = if kind == "Q" { 3 + c } else { c };
                out.floats.insert(Prop::Goal(side, c), v);
                rep.humanoid += 1;
            } else if let Some((bone, axis)) = muscle_target(a) {
                out.floats.insert(Prop::Muscle(bone, axis as u8), v);
                rep.humanoid += 1;
            }
            continue;
        }
        if !matches!(bind.class_id, 1 | 4 | 137) {
            rep.non_visual += 1;
            continue;
        }
        let Some(&node) = b.node_by_path.get(&bind.path) else {
            rep.unresolved
                .push(format!("{}:{}", bind.path, bind.attribute));
            continue;
        };
        let renderer = b.renderer_by_node.get(&node).copied();
        let a = bind.attribute.as_str();
        let prop = match (bind.class_id, renderer) {
            (1, _) if a == "m_IsActive" => Some(Prop::Active(node)),
            (137, Some(r)) if a == "m_Enabled" => Some(Prop::Enabled(r)),
            (137, Some(r)) => {
                if let Some(name) = a.strip_prefix("blendShape.") {
                    channel(&b.channels[r], name).map(|ch| Prop::Blend(r, ch))
                } else if let Some(prop) = a.strip_prefix("material.") {
                    let (name, comp) = split_component(prop);
                    Some(Prop::Material(r, name.to_string(), comp.unwrap_or(0) as u8))
                } else {
                    None
                }
            }
            (4, _) => {
                let c = |s: &str| match s {
                    "x" => Some(0u8),
                    "y" => Some(1),
                    "z" => Some(2),
                    _ => None,
                };
                if let Some(k) = a.strip_prefix("m_LocalPosition.").and_then(c) {
                    Some(Prop::Position(node, k))
                } else {
                    a.strip_prefix("m_LocalScale.")
                        .and_then(c)
                        .map(|k| Prop::Scale(node, k))
                }
            }
            _ => None,
        };
        match prop {
            Some(p) => {
                out.floats.insert(p, v);
                rep.applied += 1;
            }
            None => rep
                .unresolved
                .push(format!("{}:{} (class {})", bind.path, a, bind.class_id)),
        }
    }
    for (bind, keys) in &clip.pptrs {
        let Some(k) = Clip::pptr_key(keys, t) else {
            continue;
        };
        let slot = bind
            .attribute
            .strip_prefix("m_Materials.Array.data[")
            .and_then(|x| x.strip_suffix(']'))
            .and_then(|x| x.parse::<usize>().ok());
        let Some(slot) = slot.filter(|_| matches!(bind.class_id, 23 | 137)) else {
            rep.non_visual += 1;
            continue;
        };
        let r = b
            .node_by_path
            .get(&bind.path)
            .and_then(|n| b.renderer_by_node.get(n));
        match r {
            Some(&r) => {
                out.objects.insert((r, slot), (keys[k].guid.clone(), 1.0));
                rep.applied += 1;
            }
            None => rep
                .unresolved
                .push(format!("{}:{}", bind.path, bind.attribute)),
        }
    }
    let mut node_of = |path: &str| {
        let n = b.node_by_path.get(path).copied();
        match n {
            Some(_) => rep.applied += 1,
            None => rep.unresolved.push(format!("{path}:transform")),
        }
        n
    };
    for (path, c) in &clip.positions {
        if let Some(n) = node_of(path) {
            for (k, v) in clip.eval(c, t).into_iter().enumerate() {
                out.floats.insert(Prop::Position(n, k as u8), v);
            }
        }
    }
    for (path, c) in &clip.rotations {
        if let Some(n) = node_of(path) {
            out.rotations.insert(Some(n), qnorm(clip.eval(c, t)));
        }
    }
    for (path, c) in &clip.eulers {
        if let Some(n) = node_of(path) {
            out.rotations.insert(Some(n), euler_deg(clip.eval(c, t)));
        }
    }
    for (path, c) in &clip.scales {
        if let Some(n) = node_of(path) {
            for (k, v) in clip.eval(c, t).into_iter().enumerate() {
                out.floats.insert(Prop::Scale(n, k as u8), v);
            }
        }
    }
    if let Some(q) = out.rotations.get_mut(&None) {
        *q = qnorm(*q);
    }
    rep
}

/// The values `state` has for the properties in `like` (for defaults and write-defaults).
pub fn read(state: &AnimState, like: &Sample) -> Sample {
    let mut out = Sample::default();
    for k in like.floats.keys() {
        let v = match k {
            Prop::Active(n) => f32::from(u8::from(state.pose.active[*n])),
            Prop::Enabled(r) => f32::from(u8::from(state.renderer_enabled[*r])),
            Prop::Blend(r, ch) => state.blend_weights[*r].get(*ch).copied().unwrap_or(0.0),
            Prop::Material(r, name, c) => {
                match state.material_props[*r]
                    .get(name)
                    .and_then(|v| v[usize::from(*c)])
                {
                    Some(v) => v,
                    None => continue,
                }
            }
            Prop::Position(n, c) => state.pose.position[*n][usize::from(*c)],
            Prop::Scale(n, c) => state.pose.scale[*n][usize::from(*c)],
            Prop::Muscle(..) => 0.0,
            Prop::RootT(_) | Prop::Goal(..) | Prop::FootIk => continue,
        };
        out.floats.insert(k.clone(), v);
    }
    for k in like.rotations.keys() {
        if let Some(n) = k {
            out.rotations.insert(*k, state.pose.rotation[*n]);
        }
    }
    for k in like.objects.keys() {
        if let Some(g) = state.materials.get(k.0).and_then(|m| m.get(k.1)) {
            out.objects.insert(*k, (g.clone(), 1.0));
        }
    }
    out
}

/// Writes a sample into `state`, solving the humanoid if it drives muscles.
pub fn write(b: &Bindings, s: &Sample, state: &mut AnimState) {
    for (k, &v) in &s.floats {
        match k {
            Prop::Active(n) => state.pose.active[*n] = v > 0.5,
            Prop::Enabled(r) => state.renderer_enabled[*r] = v > 0.5,
            Prop::Blend(r, ch) => {
                let w = &mut state.blend_weights[*r];
                if w.len() <= *ch {
                    w.resize(ch + 1, 0.0);
                }
                w[*ch] = v;
            }
            Prop::Material(r, name, c) => {
                state.material_props[*r]
                    .entry(name.clone())
                    .or_insert([None; 4])[usize::from(*c)] = Some(v);
            }
            Prop::Position(n, c) => state.pose.position[*n][usize::from(*c)] = v,
            Prop::Scale(n, c) => state.pose.scale[*n][usize::from(*c)] = v,
            Prop::Muscle(..) | Prop::RootT(_) | Prop::Goal(..) | Prop::FootIk => {}
        }
    }
    for (k, q) in &s.rotations {
        if let Some(n) = k {
            state.pose.rotation[*n] = *q;
        }
    }
    for ((r, slot), (g, _)) in &s.objects {
        if let Some(m) = state.materials.get_mut(*r).and_then(|m| m.get_mut(*slot)) {
            *m = g.clone();
        }
    }
    if let Some(rig) = &b.rig
        && s.is_humanoid()
    {
        let (muscles, root_t, root_q) = humanoid_inputs(rig, s);
        apply_humanoid(&b.parents, rig, &muscles, root_t, root_q, &mut state.pose);
        let w = s.floats.get(&Prop::FootIk).copied().unwrap_or(0.0);
        if w > 0.0
            && let (Some(t), Some(q)) = (root_t, root_q)
        {
            for side in 0..2u8 {
                let g: Option<Vec<f32>> = (0..7)
                    .map(|c| s.floats.get(&Prop::Goal(side, c)).copied())
                    .collect();
                if let Some(g) = g {
                    foot_ik(
                        &b.parents,
                        rig,
                        &muscles,
                        side,
                        t,
                        q,
                        &g,
                        w.min(1.0),
                        &mut state.pose,
                    );
                }
            }
        }
    }
}

/// Unity's humanoid foot IK for one foot (`side` 0 left, 1 right), as the 2022.3.22f1 player
/// runs it (`human::FullBodySolve` → `skeleton::Skeleton2BoneAdjustLength`,
/// `Skeleton2BoneIK`, `human::ReachGoalRotation` → `HumanFixEndDoF`, then
/// `human::TwistSolve`). The goal is the clip's `LeftFootT`/`LeftFootQ` relative to the body
/// (`RootT`/`RootQ`); it marks the sole, so the ankle sits the foot's bottom height above it
/// along the goal frame's −X, and the foot takes the goal rotation through its post-rotation.
/// Mecanim solves on the human skeleton before twist is distributed, so the leg first goes
/// back to its full-twist rotations and the twist is redistributed afterwards. `w` is the IK
/// weight (position and rotation).
#[allow(clippy::too_many_arguments)]
fn foot_ik(
    parents: &[Option<usize>],
    rig: &Rig,
    muscles: &[[f32; 3]],
    side: u8,
    root_t: [f32; 3],
    root_q: [f32; 4],
    goal: &[f32],
    w: f32,
    pose: &mut Pose,
) {
    let s = usize::from(side);
    // HumanBodyBones: LeftUpperLeg 1, RightUpperLeg 2, LeftLowerLeg 3, ..., RightFoot 6.
    let bone = |i: usize| rig.bones.get(i).copied().flatten();
    let (Some((up, Some(ax_u))), Some((low, Some(ax_l))), Some((foot, Some(ax_f)))) =
        (bone(1 + s), bone(3 + s), bone(5 + s))
    else {
        return;
    };
    if parents[low] != Some(up) || parents[foot] != Some(low) {
        return;
    }
    let (Some(&m_u), Some(&m_l), Some(&m_f)) =
        (muscles.get(1 + s), muscles.get(3 + s), muscles.get(5 + s))
    else {
        return;
    };
    let rq = qnorm(root_q);
    let gq = qnorm(qmul(rq, [goal[3], goal[4], goal[5], goal[6]]));
    let gt = qrotate(rq, [goal[0], goal[1], goal[2]]);
    let sole: [f32; 3] = std::array::from_fn(|k| (root_t[k] + gt[k]) * rig.scale);
    let lift = qrotate(gq, [-rig.rest_feet[s], 0.0, 0.0]);
    let ankle: [f32; 3] = std::array::from_fn(|k| sole[k] + lift[k]);

    // The human skeleton pose: the leg with all of its twist (see `apply_humanoid`).
    let (keep_u, keep_l) = (rig.twist[2], rig.twist[3]);
    let kept_u = muscle_rotation(&ax_u, [m_u[0] * keep_u, m_u[1], m_u[2]]);
    pose.rotation[up] = qnorm(qmul(
        qmul(pose.rotation[up], qconj(kept_u)),
        muscle_rotation(&ax_u, m_u),
    ));
    pose.rotation[low] = muscle_rotation(&ax_l, m_l);
    pose.rotation[foot] = muscle_rotation(&ax_f, m_f);

    // Skeleton2BoneAdjustLength toward the weighted target.
    let (a, b, c) = (
        world_pos(parents, pose, up),
        world_pos(parents, pose, low),
        world_pos(parents, pose, foot),
    );
    let target: [f32; 3] = std::array::from_fn(|k| c[k] + (ankle[k] - c[k]) * w);
    let stretch = adjust_length(
        len(sub(target, a)),
        len(sub(b, a)),
        len(sub(c, b)),
        rig.leg_stretch * w,
    );
    if stretch != 1.0 {
        for n in [low, foot] {
            pose.position[n] = pose.position[n].map(|x| x * stretch);
        }
    }
    two_bone_ik(parents, &ax_l, [up, low, foot], ankle, w, pose);

    // ReachGoalRotation: the foot's axis frame blends to the goal, then HumanFixEndDoF.
    let post = ax_f.post_q;
    let cur = qmul(world_rot(parents, pose, foot), post);
    let g = if dot4(cur, gq) < 0.0 {
        gq.map(|x| -x)
    } else {
        gq
    };
    let want = qmul(
        qnorm(std::array::from_fn(|i| cur[i] + (g[i] - cur[i]) * w)),
        qconj(post),
    );
    pose.rotation[foot] = qmul(qconj(world_rot(parents, pose, low)), want);
    let (l, f) = fix_end_dof(&ax_l, &ax_f, pose.rotation[low], pose.rotation[foot]);
    pose.rotation[low] = l;
    pose.rotation[foot] = f;

    // TwistSolve: HumanFixTwist(LowerLeg, Foot) then (UpperLeg, LowerLeg).
    for (n, child, axes, keep) in [(low, foot, ax_l, keep_l), (up, low, ax_u, keep_u)] {
        let q = pose.rotation[n];
        let mut dof = muscles_of(&axes, q);
        dof[0] *= keep;
        let fixed = skeleton_align(q, muscle_rotation(&axes, dof), axes.post_q);
        pose.rotation[child] = qnorm(qmul(qconj(fixed), qmul(q, pose.rotation[child])));
        pose.rotation[n] = fixed;
    }
}

/// `skeleton::Skeleton2BoneAdjustLength`: the stretch of both limb bones for a reach of
/// `reach` over bone lengths `ab` and `bc` (`k` = stretch × weight).
fn adjust_length(reach: f32, ab: f32, bc: f32, k: f32) -> f32 {
    let r = reach / (ab + bc);
    if r > 1.0 - k {
        let x = ((r - (1.0 - k)) / (2.0 * k)).clamp(0.0, 1.0);
        1.0 + k * x * x
    } else {
        1.0
    }
}

/// `skeleton::Skeleton2BoneIK` on the chain `[top, mid, end]`: the mid bone first returns to
/// its own twist and 90 % of its bend (y dropped), then bends about the limb plane to the
/// goal distance (Mecanim's acos and sin/cos polynomials), and the top bone swings the end
/// onto the goal; both blend from their input rotations by `w`.
fn two_bone_ik(
    parents: &[Option<usize>],
    ax_mid: &Axes,
    [top, mid, end]: [usize; 3],
    goal: [f32; 3],
    w: f32,
    pose: &mut Pose,
) {
    let (orig_mid, orig_top) = (pose.rotation[mid], pose.rotation[top]);
    let dof = muscles_of(ax_mid, orig_mid);
    pose.rotation[mid] = muscle_rotation(ax_mid, [dof[0], 0.0, dof[2] * 0.9]);
    let (a, b, c) = (
        world_pos(parents, pose, top),
        world_pos(parents, pose, mid),
        world_pos(parents, pose, end),
    );
    let (ab, bc) = (sub(b, a), sub(c, b));
    let (l_ab, l_bc) = (len(ab), len(bc));
    let cur = triangle_angle(len(sub(c, a)), l_ab, l_bc);
    let want = triangle_angle(len(sub(goal, a)), l_ab, l_bc);
    let (sin, cos) = sin_cos((cur - want) * 0.5);
    let n = cross(ab, bc);
    let nn = dot3(n, n);
    let axis = if nn > 0.0 {
        n.map(|x| x / nn.sqrt())
    } else {
        [0.0; 3]
    };
    let dq = [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos];
    let top_world = world_rot(parents, pose, top);
    let mid_world = qnorm(qmul(dq, world_rot(parents, pose, mid)));
    let new_mid = qmul(qconj(top_world), mid_world);
    let new_mid = if dot4(new_mid, orig_mid) < 0.0 {
        new_mid.map(|x| -x)
    } else {
        new_mid
    };
    pose.rotation[mid] = qnorm(std::array::from_fn(|i| {
        orig_mid[i] + (new_mid[i] - orig_mid[i]) * w
    }));

    let c = world_pos(parents, pose, end);
    let q = from_to(sub(c, a), sub(goal, a));
    let parent = parents[top].map_or([0.0, 0.0, 0.0, 1.0], |p| world_rot(parents, pose, p));
    let new_top = qmul(qconj(parent), qnorm(qmul(q, top_world)));
    let t = pow4(1.0 - w);
    let o = if dot4(orig_top, new_top) < 0.0 {
        orig_top.map(|x| -x)
    } else {
        orig_top
    };
    pose.rotation[top] = qnorm(std::array::from_fn(|i| {
        new_top[i] + (o[i] - new_top[i]) * t
    }));
}

/// `human::HumanFixEndDoF` (one pass, 0.05° tolerance) for a mid bone and its end bone given
/// as local rotations: when the end bone carries twist it has no muscle for, the leg is set
/// to the end's zero-muscle rotation, the mid bone takes the whole relative rotation and is
/// re-aligned to its own direction (so it changes only by twist), and the end bone keeps its
/// rotation relative to the mid bone's parent.
fn fix_end_dof(ax_mid: &Axes, ax_end: &Axes, mid: [f32; 4], end: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    let rel = qnorm(qmul(mid, end));
    if axes_angles(ax_end, end)[0].abs().to_degrees() < 0.05 {
        return (mid, end);
    }
    let zero_mid = qnorm(qmul(ax_mid.pre_q, qconj(ax_mid.post_q)));
    let zero_end = qnorm(qmul(ax_end.pre_q, qconj(ax_end.post_q)));
    let zero = qnorm(qmul(zero_mid, zero_end));
    let m = qnorm(qmul(qmul(rel, qconj(zero)), zero_mid));
    let m = skeleton_align(mid, m, ax_mid.post_q);
    (m, qnorm(qmul(qconj(m), rel)))
}

/// `skeleton::SkeletonAlign`: `b` turned (shortest arc) so its bone axis (`post` X) matches `a`'s.
fn skeleton_align(a: [f32; 4], b: [f32; 4], post: [f32; 4]) -> [f32; 4] {
    let x = |q: [f32; 4]| qrotate(qnorm(qmul(q, post)), [1.0, 0.0, 0.0]);
    qnorm(qmul(from_to(x(b), x(a)), b))
}

/// Local rotation → the ZY-roll angles (x twist, y, z; signs and limits not applied), as
/// `HumanFixEndDoF` inlines it whatever the axes type.
fn axes_angles(a: &Axes, q: [f32; 4]) -> [f32; 3] {
    let r = qmul(qmul(qconj(a.pre_q), q), a.post_q);
    let rw = if r[3].abs() < 1e-6 { 1e-6 } else { r[3] };
    let p = [r[0] / rw, r[1] / rw, r[2] / rw];
    let h0 = p[0];
    let d = 1.0 + h0 * h0;
    let h = [h0, (p[1] - h0 * p[2]) / d, (p[2] + h0 * p[1]) / d];
    h.map(|x| 2.0 * x.atan())
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn len(v: [f32; 3]) -> f32 {
    dot3(v, v).sqrt()
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dot4(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// Mecanim's shortest-arc rotation taking direction `a` to direction `b`:
/// normalize(a × b, a·b + |a||b|).
fn from_to(a: [f32; 3], b: [f32; 3]) -> [f32; 4] {
    let n = cross(a, b);
    let w = dot3(a, b) + (dot3(a, a) * dot3(b, b)).sqrt();
    qnorm([n[0], n[1], n[2], w])
}

/// The angle opposite side `o` in a triangle with sides `a` and `b`, through Mecanim's acos
/// (an atan polynomial).
fn triangle_angle(o: f32, a: f32, b: f32) -> f32 {
    let c = (((a * a + b * b - o * o) / (b * a)) / 2.0).clamp(-1.0, 1.0);
    let x = ((1.0 - c * c).sqrt() / c).abs();
    let big = x > 1.0;
    let y = if big { 1.0 / x } else { x };
    let y2 = y * y;
    let y4 = y2 * y2;
    let y6 = y4 * y2;
    let y8 = y2 * y6;
    let y10 = y2 * y8;
    let y12 = y2 * y10;
    let p = 0.999_999_46 + -0.333_264_6 * y2;
    let p = p + 0.198_815_24 * y4;
    let p = p + -0.134_872_66 * y6;
    let p = p + 0.083_871_36 * y8;
    let p = p + -0.037_013_143 * y10;
    let p = p + y12 * 0.007_862_508;
    let r = y * p;
    let r = if big {
        std::f32::consts::FRAC_PI_2 - r
    } else {
        r
    };
    if c < 0.0 { std::f32::consts::PI - r } else { r }
}

/// Mecanim's sin and cos (a polynomial in the angle's quarter-turn fraction).
fn sin_cos(h: f32) -> (f32, f32) {
    let wave = |off: f32| {
        let x = h * 0.159_154_94 + off;
        let a = 0.25 - (x - x.round_ties_even()).abs();
        let a2 = a * a;
        let a4 = a2 * a2;
        // 6.283185 is one ULP under TAU, as in the player.
        let lo = -41.341_66 * a2 + f32::from_bits(0x40c9_0fda);
        let hi = (-76.568_62 * a2 + 81.601_82) * a4;
        (hi + lo + 39.657_03 * (a4 * a4)) * a
    };
    (wave(-0.25), wave(0.0))
}

/// Mecanim's `pow(x, 4)` for x in 0…1 (log2/exp2 polynomials), used for the IK weight.
fn pow4(x: f32) -> f32 {
    let bits = x.to_bits() as i32;
    let e = (bits >> 23) as f32 - 127.0;
    let m = f32::from_bits((x.to_bits() & 0x807f_ffff) | 0x3f80_0000) - 1.0;
    let l = m * m * (0.194_381_13 * m + -0.632_288_2) + (e + 1.437_907_1 * m);
    let y = (l * 4.0).max(-127.0);
    let mut fl = y.round_ties_even();
    if y < fl {
        fl -= 1.0;
    }
    let frac = y - fl;
    let scale = f32::from_bits((((fl as i32) + 127) << 23) as u32);
    ((1.0 + 0.682_270_1 * frac) + 0.317_729_92 * (frac * frac)) * scale
}

/// Rotation of a node relative to the avatar root (scale ignored).
fn world_rot(parents: &[Option<usize>], pose: &Pose, mut n: usize) -> [f32; 4] {
    if parents[n].is_none() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let mut q = pose.rotation[n];
    while let Some(p) = parents[n] {
        if parents[p].is_none() {
            break;
        }
        q = qmul(pose.rotation[p], q);
        n = p;
    }
    q
}

/// Position of a node relative to the avatar root (scale included).
fn world_pos(parents: &[Option<usize>], pose: &Pose, n: usize) -> [f32; 3] {
    let mut chain = vec![n];
    let mut c = n;
    while let Some(p) = parents[c] {
        if parents[p].is_none() {
            break;
        }
        chain.push(p);
        c = p;
    }
    if parents[n].is_none() {
        return [0.0; 3];
    }
    let mut m = crate::math::IDENTITY;
    for &i in chain.iter().rev() {
        m = crate::math::mul(
            &m,
            &crate::math::trs(pose.position[i], pose.rotation[i], pose.scale[i]),
        );
    }
    [m[0][3], m[1][3], m[2][3]]
}

/// Mecanim's body orientation from human bone positions (`human::HumanComputeOrientation`,
/// read from the 2022.3.22f1 player): y = normalize(mid upper arms − mid upper legs),
/// x̂ = normalize((RUL − LUL) + (RUA − LUA)), z = x̂ × y and x = y × z. z and x are left
/// unnormalized (length sin∠(x̂, y)) and go through [`mat_to_quat`] as they are, which is
/// what makes Unity's frame drift from an orthonormal one under chest yaw or roll.
/// Unity's `bodyRotation` is this · conj(`m_RootX.q`).
fn body_frame(pos: &dyn Fn(usize) -> Option<[f32; 3]>) -> Option<[f32; 4]> {
    let (ll, rl, la, ra) = (pos(1)?, pos(2)?, pos(14)?, pos(15)?);
    let y: [f32; 3] = std::array::from_fn(|k| (ra[k] + la[k]) * 0.5 - (rl[k] + ll[k]) * 0.5);
    let x: [f32; 3] = std::array::from_fn(|k| (rl[k] - ll[k]) + (ra[k] - la[k]));
    let (y, x) = (normalize(y)?, normalize(x)?);
    let z = cross(x, y);
    let x = cross(y, z);
    Some(mat_to_quat(x, y, z))
}

/// Mecanim's body position: the mass-weighted mean of each present human bone's mass point
/// (`human::HumanComputeRootXform` and `HumanComputeBoneMassCenter`, read from the
/// 2022.3.22f1 player). Mass points are Unity's, including its left forearm using the upper
/// arm instead of the forearm (the right side uses the forearm).
fn mass_center(pos: &dyn Fn(usize) -> Option<[f32; 3]>, masses: &[f32]) -> Option<[f32; 3]> {
    type V = [f32; 3];
    let add = |a: V, b: V| -> V { std::array::from_fn(|k| a[k] + b[k]) };
    let scale = |a: V, s: f32| -> V { a.map(|x| x * s) };
    let mid = |a: usize, b: usize| Some(scale(add(pos(a)?, pos(b)?), 0.5));
    const THIRD: f32 = 0.333_333_34;
    let point = |i: usize| -> Option<V> {
        let has = |j: usize| pos(j).is_some();
        let top = |c: usize| {
            if has(10) && has(12) && has(13) {
                Some(scale(
                    add(add(add(pos(c)?, pos(10)?), pos(12)?), pos(13)?),
                    0.25,
                ))
            } else {
                Some(scale(add(add(pos(14)?, pos(c)?), pos(15)?), THIRD))
            }
        };
        match i {
            0 => Some(scale(add(add(pos(2)?, pos(1)?), pos(7)?), THIRD)),
            1..=4 => mid(i + 2, i),
            7 if has(8) => mid(8, 7),
            7 => Some(add(
                scale(add(pos(15)?, pos(14)?), 0.45),
                scale(pos(7)?, 0.1),
            )),
            8 if has(9) => mid(9, 8),
            8 | 9 => top(i),
            10 => mid(11, 10),
            12 | 13 => mid(i + 2, i),
            14 | 15 => mid(i + 2, i),
            16 => mid(18, 14),
            17 => mid(19, 17),
            _ => pos(i),
        }
    };
    let mut c = [0.0f32; 3];
    let mut total = 0.0;
    for (i, &m) in masses.iter().enumerate().take(25) {
        if pos(i).is_none() {
            continue;
        }
        let p = point(i)?;
        for k in 0..3 {
            c[k] += p[k] * m;
        }
        total += m;
    }
    (total > 0.0).then(|| c.map(|x| x / total))
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-9).then(|| v.map(|x| x / l))
}

/// Mecanim's matrix → quaternion (columns x, y, z), read from the 2022.3.22f1 player: the
/// branch comes from m00's sign, then m11 + m22 (m00 ≥ 0) or m11 − m22 (m00 < 0), and the
/// unscaled result is normalized. Columns need not be unit length (see [`body_frame`]).
fn mat_to_quat(x: [f32; 3], y: [f32; 3], z: [f32; 3]) -> [f32; 4] {
    let ([m00, m10, m20], [m01, m11, m21], [m02, m12, m22]) = (x, y, z);
    let q = if m00 >= 0.0 {
        if m11 + m22 >= 0.0 {
            [m21 - m12, m02 - m20, m10 - m01, (1.0 + m00) + (m11 + m22)]
        } else {
            [(1.0 + m00) - (m11 + m22), m10 + m01, m02 + m20, m21 - m12]
        }
    } else if m11 - m22 >= 0.0 {
        [m10 + m01, (1.0 - m00) + (m11 - m22), m21 + m12, m02 - m20]
    } else {
        [m02 + m20, m21 + m12, (1.0 - m00) - (m11 - m22), m10 - m01]
    };
    qnorm(q)
}

/// Muscle space → local rotation: Mecanim's `FromAxes` (checked against the player, all four
/// `m_Type`s). Types 0–2 scale each value by its limit (max for positive, −min for negative),
/// take Mecanim's polynomial half-angle tangent, sign it by `m_Sgn` and compose the three
/// tangents: type 0 as they are, type 1 (ZY-roll, every humanoid bone) as
/// (h₀, h₁ + h₀h₂, h₂ − h₀h₁, 1), type 2 as (h₀, h₁ − h₀h₂, h₂ + h₀h₁, 1). Type 3 reads the
/// values as Euler angles in radians (Z·Y·X, no limits or signs). The result is framed by the
/// bone's pre- and post-rotation.
pub fn muscle_rotation(a: &Axes, m: [f32; 3]) -> [f32; 4] {
    let q = if a.kind == 3 {
        let sc = m.map(|x| sin_cos(0.5 * x));
        let axis = |k: usize| {
            let mut q = [0.0, 0.0, 0.0, sc[k].1];
            q[k] = sc[k].0;
            q
        };
        qmul(qmul(axis(2), axis(1)), axis(0))
    } else {
        let h: [f32; 3] = std::array::from_fn(|k| {
            let ang = if m[k] < 0.0 {
                if a.min[k] < 0.0 {
                    -m[k] * a.min[k]
                } else if a.min[k] > 0.0 {
                    m[k]
                } else {
                    0.0
                }
            } else if a.max[k] > 0.0 {
                a.max[k] * m[k]
            } else if a.max[k] < 0.0 {
                m[k]
            } else {
                0.0
            };
            let t = half_tan(ang);
            if a.sgn[k].is_sign_negative() { -t } else { t }
        });
        qnorm(match a.kind {
            0 => [h[0], h[1], h[2], 1.0],
            2 => [h[0], h[1] - h[0] * h[2], h[2] + h[0] * h[1], 1.0],
            _ => [h[0], h[1] + h[0] * h[2], h[2] - h[0] * h[1], 1.0],
        })
    };
    qnorm(qmul(qmul(a.pre_q, q), qconj(a.post_q)))
}

/// Local rotation → muscle space, Mecanim's `ToAxes` (the inverse of [`muscle_rotation`],
/// checked against the player for all four types): undo the frame, recover the angles and
/// divide each by the limit on its side. Types 0–2 invert the tangent composition
/// (`r / r.w`, `w` floored at 1e-6), sign by `m_Sgn` and take 2·atan; type 3 reads Z·Y·X
/// Euler angles.
fn muscles_of(a: &Axes, q: [f32; 4]) -> [f32; 3] {
    let r = qmul(qmul(qconj(a.pre_q), q), a.post_q);
    let ang: [f32; 3] = if a.kind == 3 {
        let [x, y, z, w] = r;
        [
            (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y)),
            (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin(),
            (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z)),
        ]
    } else {
        let rw = if r[3].abs() < 1e-6 { 1e-6 } else { r[3] };
        let p = [r[0] / rw, r[1] / rw, r[2] / rw];
        let h0 = p[0];
        let d = 1.0 + h0 * h0;
        let h = match a.kind {
            0 => p,
            2 => [h0, (p[1] + h0 * p[2]) / d, (p[2] - h0 * p[1]) / d],
            _ => [h0, (p[1] - h0 * p[2]) / d, (p[2] + h0 * p[1]) / d],
        };
        std::array::from_fn(|k| {
            let h = if a.sgn[k].is_sign_negative() {
                -h[k]
            } else {
                h[k]
            };
            2.0 * h.atan()
        })
    };
    std::array::from_fn(|k| {
        if ang[k] < 0.0 {
            if a.min[k] < 0.0 {
                -ang[k] / a.min[k]
            } else if a.min[k] > 0.0 {
                ang[k]
            } else {
                0.0
            }
        } else if a.max[k] > 0.0 {
            ang[k] / a.max[k]
        } else if a.max[k] < 0.0 {
            ang[k]
        } else {
            0.0
        }
    })
}

/// Mecanim's tan(x / 2): x wrapped to ±π (sign kept), half of it clamped just inside ±π/2,
/// then the ratio of its sin and cos polynomials.
fn half_tan(x: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = x.abs() + PI;
    let a = (a - (a / TAU).trunc() * TAU) - PI;
    let a = if x.is_sign_negative() { -a } else { a };
    let (s, c) = sin_cos((0.5 * a).clamp(-1.570_795_4, 1.570_795_4));
    s / c
}

/// Poses the humanoid from muscle values and the body position/rotation, as
/// `HumanPoseHandler.SetHumanPose` does: limbs from their muscles (twist shared between a limb
/// bone and its child), then the hips moved rigidly so the body frame and center of mass land
/// on the body rotation and position.
fn apply_humanoid(
    parents: &[Option<usize>],
    rig: &Rig,
    muscles: &[[f32; 3]],
    root_t: Option<[f32; 3]>,
    root_q: Option<[f32; 4]>,
    pose: &mut Pose,
) {
    const ID: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    // Limbs, parents first (the bone order already is). `full` is each bone's rotation as if
    // it kept all of its twist: what its children are posed against.
    let mut full: Vec<Option<[f32; 4]>> = vec![None; rig.bones.len()];
    // Human bones (except the hips, placed below) go back to the Avatar's skeleton pose.
    for (i, b) in rig.bones.iter().enumerate().skip(1) {
        if let (Some((node, _)), Some(p)) = (b, rig.local_positions.get(i).copied().flatten()) {
            pose.position[*node] = p;
        }
    }
    for (i, b) in rig.bones.iter().enumerate() {
        let Some((node, Some(axes))) = b else {
            continue;
        };
        let parent_ref = match rig.human_parent[i] {
            Some(j) => full[j]
                .unwrap_or_else(|| rig.bones[j].map_or(ID, |(pn, _)| world_rot(parents, pose, pn))),
            None => ID,
        };
        let keep = match i {
            14 | 15 => rig.twist[0],
            16 | 17 => rig.twist[1],
            1 | 2 => rig.twist[2],
            3 | 4 => rig.twist[3],
            _ => 1.0,
        };
        let mut m = muscles[i];
        // Without an UpperChest bone, the Chest also takes the UpperChest muscles (Unity's
        // default UpperChest range is ±20° on each axis).
        if i == 8 && rig.bones[9].is_none() {
            for k in 0..3 {
                let uc = muscles[9][k];
                if uc != 0.0 {
                    let angle = |m: f32| {
                        let lim = if m >= 0.0 { axes.max[k] } else { -axes.min[k] };
                        m * lim
                    };
                    let total = angle(m[k]) + uc * 20f32.to_radians();
                    let lim = if total >= 0.0 {
                        axes.max[k]
                    } else {
                        -axes.min[k]
                    };
                    if lim > 1e-6 {
                        m[k] = total / lim;
                    }
                }
            }
        }
        let want_full = qmul(parent_ref, muscle_rotation(axes, m));
        let want = if keep < 1.0 {
            qmul(parent_ref, muscle_rotation(axes, [m[0] * keep, m[1], m[2]]))
        } else {
            want_full
        };
        let tp = parents[*node].map_or(ID, |p| world_rot(parents, pose, p));
        pose.rotation[*node] = qnorm(qmul(qconj(tp), want));
        full[i] = Some(want_full);
    }
    // Body.
    if root_t.is_none() && root_q.is_none() {
        return;
    }
    let Some(Some((hips, _))) = rig.bones.first() else {
        return;
    };
    let hips = *hips;
    let pos = |i: usize| {
        rig.bones
            .get(i)
            .copied()
            .flatten()
            .map(|(n, _)| world_pos(parents, pose, n))
    };
    let (Some(fc), Some(com)) = (body_frame(&pos), mass_center(&pos, &rig.masses)) else {
        return;
    };
    let rt = root_q.map_or(fc, |q| qnorm(qmul(qnorm(q), rig.root_q)));
    let com_target = root_t.map_or(com, |t| t.map(|x| x * rig.scale));
    let c = qmul(rt, qconj(fc));
    let hp = world_pos(parents, pose, hips);
    let hr = world_rot(parents, pose, hips);
    let off = qrotate(c, std::array::from_fn(|k| com[k] - hp[k]));
    let want_pos: [f32; 3] = std::array::from_fn(|k| com_target[k] - off[k]);
    let want_rot = qnorm(qmul(c, hr));
    // Back to hips-local through its parent.
    match parents[hips].filter(|&p| parents[p].is_some()) {
        Some(p) => {
            let pr = world_rot(parents, pose, p);
            let pp = world_pos(parents, pose, p);
            pose.rotation[hips] = qnorm(qmul(qconj(pr), want_rot));
            let d: [f32; 3] = std::array::from_fn(|k| want_pos[k] - pp[k]);
            let local = qrotate(qconj(pr), d);
            let s = pose.scale[p];
            pose.position[hips] = std::array::from_fn(|k| local[k] / s[k].max(1e-6));
        }
        None => {
            pose.rotation[hips] = want_rot;
            pose.position[hips] = want_pos;
        }
    }
}

/// A blend-shape channel by name, or by the CRC32 in an obfuscated name such as
/// `path_0x4F7AD7D4_puvslLJ` (some avatar-protection tools rename clip bindings that way; the
/// hex is the channel's `nameHash`).
fn channel(channels: &[(String, u32)], name: &str) -> Option<usize> {
    if let Some(i) = channels.iter().position(|c| c.0 == name) {
        return Some(i);
    }
    let hex = name.strip_prefix("path_0x")?.split('_').next()?;
    let hash = u32::from_str_radix(hex, 16).ok()?;
    channels.iter().position(|c| c.1 == hash)
}

/// `_Color.r` → (`_Color`, Some(0)); `_Glossiness` → (`_Glossiness`, None).
fn split_component(prop: &str) -> (&str, Option<usize>) {
    if let Some((name, c)) = prop.rsplit_once('.') {
        let i = match c {
            "r" | "x" => Some(0),
            "g" | "y" => Some(1),
            "b" | "z" => Some(2),
            "a" | "w" => Some(3),
            _ => None,
        };
        if i.is_some() {
            return (name, i);
        }
    }
    (prop, None)
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_obfuscated_channels() {
        let ch = vec![("Bye".to_string(), 0x4F7A_D7D4), ("Smile".to_string(), 1)];
        assert_eq!(super::channel(&ch, "Smile"), Some(1));
        assert_eq!(super::channel(&ch, "path_0x4F7AD7D4_puvslLJ"), Some(0));
        assert_eq!(super::channel(&ch, "path_0x12345678_x"), None);
    }

    #[test]
    fn splits_components() {
        assert_eq!(super::split_component("_Color.a"), ("_Color", Some(3)));
        assert_eq!(super::split_component("_Cutoff"), ("_Cutoff", None));
    }

    #[test]
    fn swaps_materials() {
        use import::avatar::{Avatar, Node, Renderer};
        use import::clip::{Binding, Clip, PPtrKey};
        let node = |name: &str, parent| Node {
            name: name.into(),
            parent,
            children: Vec::new(),
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            active: true,
            transform_id: 0,
            game_object_id: 0,
        };
        let av = Avatar {
            nodes: vec![node("root", None), node("Hair", Some(0))],
            renderers: vec![Renderer {
                node: 1,
                enabled: true,
                mesh: None,
                bones: Vec::new(),
                root_bone: None,
                materials: vec![Some("a".into()), Some("b".into())],
                blend_shape_weights: Vec::new(),
                component_id: 0,
            }],
            ..Default::default()
        };
        let key = |t: f32, g: &str| PPtrKey {
            time_bits: t.to_bits(),
            file_id: 1,
            path_id: 2_100_000,
            guid: Some(g.into()),
        };
        let clip = Clip {
            pptrs: vec![(
                Binding {
                    path: "Hair".into(),
                    attribute: "m_Materials.Array.data[1]".into(),
                    class_id: 137,
                },
                vec![key(0.0, "c"), key(1.0, "d")],
            )],
            range: (0.0, 1.0),
            ..Default::default()
        };
        let b = super::Bindings::new(&av);
        let mut s = super::AnimState::rest(&av);
        let r = super::apply(&b, &clip, 0.5, &mut s);
        assert_eq!(r.applied, 1);
        assert_eq!(s.materials[0], [Some("a".into()), Some("c".into())]);
        super::apply(&b, &clip, 1.0, &mut s);
        assert_eq!(s.materials[0][1].as_deref(), Some("d"));
    }

    #[test]
    fn matrix_to_quaternion() {
        // 90° about y: x → -z, z → x.
        let q = super::mat_to_quat([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (q[1].abs() - h).abs() < 1e-6 && (q[3].abs() - h).abs() < 1e-6,
            "{q:?}"
        );
        // 180° about y (the frame of an avatar facing +z, x = left - right).
        let q = super::mat_to_quat([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        assert!((q[1].abs() - 1.0).abs() < 1e-6, "{q:?}");
    }

    #[test]
    fn body_frame_of_upright_figure() {
        // Upper legs and arms of a figure facing +z: left is -x, so Unity's frame is identity.
        let pts = |i: usize| match i {
            0 => Some([0.0, 1.0, 0.0]),
            1 => Some([-0.1, 0.9, 0.0]),
            2 => Some([0.1, 0.9, 0.0]),
            3 => Some([-0.1, 0.5, 0.0]),
            4 => Some([0.1, 0.5, 0.0]),
            7 => Some([0.0, 1.2, 0.0]),
            14 => Some([-0.2, 1.4, 0.0]),
            15 => Some([0.2, 1.4, 0.0]),
            _ => None,
        };
        let q = super::body_frame(&pts).unwrap();
        assert!((q[3].abs() - 1.0).abs() < 1e-6, "{q:?}");
        // Hips at (LUL + RUL + Spine) / 3, upper legs at their midpoints to the lower legs.
        let masses = [0.5f32, 0.25, 0.25];
        let c = super::mass_center(&pts, &masses).unwrap();
        let want = 0.5 * (0.9 + 0.9 + 1.2) / 3.0 + 0.5 * (0.9 + 0.5) / 2.0;
        assert!((c[1] - want).abs() < 1e-6 && c[0].abs() < 1e-6, "{c:?}");
    }

    #[test]
    fn body_frame_keeps_unity_skew() {
        // Arms yawed against the legs: x̂ is not perpendicular to y once the arm line also
        // tilts, and Unity converts the unnormalized columns as they are.
        let pts = |i: usize| match i {
            1 => Some([-0.1, 0.9, 0.0]),
            2 => Some([0.1, 0.9, 0.0]),
            14 => Some([-0.15, 1.35, -0.1]),
            15 => Some([0.15, 1.45, 0.1]),
            _ => None,
        };
        let q = super::body_frame(&pts).unwrap();
        // Same columns, orthonormalized first, give a different rotation.
        let y = super::normalize([0.0, 0.5, 0.0]).unwrap();
        let x = super::normalize([0.5, 0.1, 0.2]).unwrap();
        let z = super::normalize(super::cross(x, y)).unwrap();
        let o = super::mat_to_quat(super::cross(y, z), y, z);
        let dot: f32 = (0..4).map(|k| q[k] * o[k]).sum();
        assert!(dot.abs() < 1.0 - 1e-7, "{q:?} {o:?}");
    }

    fn leg_axes() -> (import::humanoid::Axes, import::humanoid::Axes) {
        let knee = import::humanoid::Axes {
            pre_q: [0.1003771, 0.7026399, -0.0501886, 0.7026399],
            post_q: [0.0200462, 0.7116386, 0.0300692, 0.7016156],
            sgn: [1.0, -1.0, 1.0],
            min: [
                -90f32.to_radians(),
                -30f32.to_radians(),
                -80f32.to_radians(),
            ],
            max: [90f32.to_radians(), 30f32.to_radians(), 80f32.to_radians()],
            length: 0.4,
            kind: 1,
        };
        let foot = import::humanoid::Axes {
            pre_q: [
                0.3030457,
                -0.2020305,
                0.6060915,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            post_q: [-0.1031421, 0.5157107, 0.2062843, 0.825_137],
            sgn: [1.0, 1.0, -1.0],
            min: [0.0, -30f32.to_radians(), -50f32.to_radians()],
            max: [0.0, 30f32.to_radians(), 50f32.to_radians()],
            length: 0.1,
            kind: 1,
        };
        (knee, foot)
    }

    fn assert_quat(got: [f32; 4], want: [f32; 4]) {
        let d: f32 = (0..4).map(|i| got[i] * want[i]).sum();
        assert!(d.abs() > 1.0 - 1e-6, "{got:?} vs {want:?}");
    }

    #[test]
    fn two_bone_ik_matches_mecanim() {
        // Vectors from Mecanim's own Skeleton2BoneIK (2022.3.22f1 player code, run in an
        // emulator on this chain: root, hips, upper leg, lower leg, foot; weight 0.7).
        let (knee, _) = leg_axes();
        let parents = [None, Some(0), Some(1), Some(2), Some(3)];
        let mut pose = crate::pose::Pose {
            position: vec![
                [0.0; 3],
                [0.0, 1.0, 0.0],
                [-0.1, -0.05, 0.0],
                [0.0, -0.45, 0.01],
                [0.0, -0.42, -0.02],
            ],
            rotation: vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0496904, 0.0993808, 0.0, 0.993_808],
                [0.1949481, 0.0487370, 0.0974740, 0.9747404],
                [0.3387672, 0.0712317, -0.2411186, 0.9066557],
                [0.0993808, 0.0, 0.0496904, 0.993_808],
            ],
            scale: vec![[1.0; 3]; 5],
            active: vec![true; 5],
        };
        let goal = [-0.2596307, 0.525_484, -0.4243917];
        super::two_bone_ik(&parents, &knee, [2, 3, 4], goal, 0.7, &mut pose);
        assert_quat(
            pose.rotation[2],
            [0.1359981, 0.0172762, 0.1679053, 0.9762244],
        );
        assert_quat(
            pose.rotation[3],
            [0.4782532, 0.0363815, -0.359_773, 0.8003212],
        );
    }

    #[test]
    fn fix_end_dof_matches_mecanim() {
        // From Mecanim's own ReachGoalRotation → HumanFixEndDoF, emulated as above.
        let (knee, foot) = leg_axes();
        let (m, e) = super::fix_end_dof(
            &knee,
            &foot,
            [0.3387672, 0.0712317, -0.2411186, 0.9066557],
            [0.2393307, 0.1098967, 0.0097686, 0.9646492],
        );
        assert_quat(m, [0.3288962, 0.1169674, -0.3397168, 0.8733491]);
        assert_quat(e, [0.2268189, 0.1285861, 0.1214227, 0.957_745]);
    }

    #[test]
    fn axes_match_mecanim() {
        // FromAxes and ToAxes run in the player (2022.3.22f1) for each axes type; the last
        // case wraps angles past π.
        let pre = [
            0.303_045_75,
            -0.202_030_51,
            0.606_091_5,
            std::f32::consts::FRAC_1_SQRT_2,
        ];
        let post = [-0.103_142_13, 0.515_710_65, 0.206_284_25, 0.825_137];
        // (type, limit max, muscles, rotation, ToAxes of that rotation)
        type Case = (u32, [f32; 3], [f32; 3], [f32; 4], [f32; 3]);
        let cases: [Case; 5] = [
            (
                0,
                [1.5, 0.6, 1.1],
                [0.7, -0.4, 0.9],
                [0.816_628, 0.124_830_8, 0.472_6, 0.306_896_2],
                [0.7, -0.4, 0.9],
            ),
            (
                1,
                [1.5, 0.6, 1.1],
                [-0.8, 0.5, 1.0],
                [0.545_166, -0.724_521_6, 0.421_613_45, -0.010_237_515],
                [-0.8, 0.5, 1.0],
            ),
            (
                2,
                [1.5, 0.6, 1.1],
                [0.3, -0.9, -0.6],
                [0.389_791_5, -0.101_663_06, -0.147_815_32, 0.903_259_6],
                [0.3, -0.9, -0.6],
            ),
            (
                3,
                [1.5, 0.6, 1.1],
                [2.5, -1.1, 0.4],
                [0.657_590_75, 0.662_860_9, 0.327_616_48, -0.144_421_06],
                [1.666_666_6, -2.2, 0.363_636_37],
            ),
            (
                1,
                [2.9, 3.0, 2.0],
                [1.4, 1.6, -1.7],
                [0.474_219_4, -0.386_966_14, 0.119_935_624, -0.781_657_6],
                [-1.852_655, -2.966_370_6, 1.441_592_7],
            ),
        ];
        for (kind, max, dof, q, back) in cases {
            let axes = import::humanoid::Axes {
                pre_q: pre,
                post_q: post,
                sgn: [1.0, -1.0, 1.0],
                min: [-1.2, -0.5, -2.0],
                max,
                length: 0.1,
                kind,
            };
            let r = super::muscle_rotation(&axes, dof);
            let s = if super::dot4(r, q) < 0.0 { -1.0 } else { 1.0 };
            assert!(
                (0..4).all(|k| (r[k] * s - q[k]).abs() < 4e-7),
                "type {kind}: {r:?} {q:?}"
            );
            let got = super::muscles_of(&axes, q);
            // ToAxes divides by a small w in the wrapped case; the emulator's atanf is numpy's.
            for k in 0..3 {
                assert!(
                    (got[k] - back[k]).abs() < 1e-5,
                    "type {kind}: {got:?} {back:?}"
                );
            }
        }
    }

    #[test]
    fn mecanim_polynomials() {
        for i in 0..=40 {
            let c = -1.0 + i as f32 * 0.05;
            let (a, b) = (1.0f32, 0.8f32);
            let o = (a * a + b * b - 2.0 * a * b * c).sqrt();
            assert!(
                (super::triangle_angle(o, a, b) - c.acos()).abs() < 2e-5,
                "{c}"
            );
            let h = -3.0 + i as f32 * 0.15;
            let (s, co) = super::sin_cos(h);
            assert!(
                (s - h.sin()).abs() < 2e-5 && (co - h.cos()).abs() < 2e-5,
                "{h}"
            );
            let x = i as f32 / 40.0;
            // Coarse by design (the player's log2/exp2 polynomials).
            assert!((super::pow4(x) - x.powi(4)).abs() < 5e-3, "{x}");
        }
        assert_eq!(super::pow4(0.0), 0.0);
    }

    #[test]
    fn root_pose_matches_mecanim() {
        // Vectors from Mecanim's own EvaluateRootMotion (2022.3.22f1 player code, run in an
        // emulator on these inputs).
        use import::clip::RootMotion;
        let now = (
            [0.3, 1.05, 0.5],
            [0.051_110_9, 0.338_179_6, 0.140_425_9, 0.929_140_9],
        );
        let start = (
            [0.1, 0.9, 0.2],
            [0.099_453_5, 0.086_720_3, -0.008_701_1, 0.991_217_9],
        );
        let soles = [[-0.1, -0.85, 0.05], [0.12, -0.8, -0.02]];
        let all = |bake, original| RootMotion {
            bake_orientation: bake,
            bake_y: bake,
            bake_xz: bake,
            original_orientation: original,
            original_y: original,
            original_xz: original,
            ..RootMotion::default()
        };
        let cases = [
            (all(true, true), now),
            (
                RootMotion {
                    height_from_feet: true,
                    level: -0.2,
                    orientation_offset_y: 30.0,
                    ..all(true, false)
                },
                (
                    [-0.039_627_5, 1.192_990_1, 0.358_370_9],
                    [0.0, 0.0, 0.149_438_1, 0.988_771_2],
                ),
            ),
            (
                RootMotion {
                    bake_y: true,
                    original_orientation: true,
                    original_xz: true,
                    level: 0.05,
                    orientation_offset_y: -45.0,
                    ..all(false, false)
                },
                (
                    [0.148_356_4, 0.1, 0.167_303_2],
                    [0.069_002_9, 0.456_563_7, 0.132_553_2, 0.877_050_7],
                ),
            ),
        ];
        for (r, (wt, wq)) in cases {
            let (t, q) = super::root_pose(&r, now, start, soles);
            let dq: f32 = (0..4).map(|k| q[k] * wq[k]).sum();
            assert!(
                (0..3).all(|k| (t[k] - wt[k]).abs() < 1e-5) && dq.abs() > 1.0 - 1e-6,
                "{r:?}: {t:?} {q:?}"
            );
        }
    }
}
