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
    root_t: [f32; 3],
    root_q: [f32; 4],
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
        self.rig = Some(Rig {
            bones,
            human_parent,
            scale: h.scale,
            root_t: h.root_t,
            root_q: h.root_q,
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

/// Writes the clip's values at playback time `t` into `state`.
pub fn apply(b: &Bindings, clip: &Clip, t: f32, state: &mut AnimState) -> ApplyReport {
    let t = clip.local_time(t);
    let mut rep = ApplyReport::default();
    for (bind, curve) in &clip.floats {
        if bind.class_id == 95 {
            continue;
        }
        if !matches!(bind.class_id, 1 | 4 | 137) {
            rep.non_visual += 1;
            continue;
        }
        let v = curve.eval(t)[0];
        let Some(&node) = b.node_by_path.get(&bind.path) else {
            rep.unresolved
                .push(format!("{}:{}", bind.path, bind.attribute));
            continue;
        };
        let renderer = b.renderer_by_node.get(&node).copied();
        let a = bind.attribute.as_str();
        let ok = match (bind.class_id, renderer) {
            (1, _) if a == "m_IsActive" => {
                state.pose.active[node] = v > 0.5;
                true
            }
            (137, Some(r)) if a == "m_Enabled" => {
                state.renderer_enabled[r] = v > 0.5;
                true
            }
            (137, Some(r)) => {
                if let Some(name) = a.strip_prefix("blendShape.") {
                    match channel(&b.channels[r], name) {
                        Some(ch) => {
                            let w = &mut state.blend_weights[r];
                            if w.len() <= ch {
                                w.resize(ch + 1, 0.0);
                            }
                            w[ch] = v;
                            true
                        }
                        None => false,
                    }
                } else if let Some(prop) = a.strip_prefix("material.") {
                    let (name, comp) = split_component(prop);
                    let e = state.material_props[r]
                        .entry(name.to_string())
                        .or_insert([None; 4]);
                    match comp {
                        Some(c) => e[c] = Some(v),
                        None => e[0] = Some(v),
                    }
                    true
                } else {
                    false
                }
            }
            (4, _) => {
                let p = &mut state.pose;
                match a {
                    "m_LocalPosition.x" => p.position[node][0] = v,
                    "m_LocalPosition.y" => p.position[node][1] = v,
                    "m_LocalPosition.z" => p.position[node][2] = v,
                    "m_LocalScale.x" => p.scale[node][0] = v,
                    "m_LocalScale.y" => p.scale[node][1] = v,
                    "m_LocalScale.z" => p.scale[node][2] = v,
                    _ => {}
                }
                a.starts_with("m_Local")
            }
            _ => false,
        };
        if ok {
            rep.applied += 1;
        } else {
            rep.unresolved
                .push(format!("{}:{} (class {})", bind.path, a, bind.class_id));
        }
    }
    for (bind, keys) in &clip.pptrs {
        let Some(k) = import::clip::Clip::pptr_key(keys, t) else {
            continue;
        };
        let slot = bind
            .attribute
            .strip_prefix("m_Materials.Array.data[")
            .and_then(|x| x.strip_suffix(']'))
            .and_then(|x| x.parse::<usize>().ok());
        if bind.class_id != 137 && bind.class_id != 23 || slot.is_none() {
            rep.non_visual += 1;
            continue;
        }
        let r = b
            .node_by_path
            .get(&bind.path)
            .and_then(|n| b.renderer_by_node.get(n));
        match (r, slot) {
            (Some(&r), Some(slot)) if slot < state.materials[r].len() => {
                state.materials[r][slot] = keys[k].guid.clone();
                rep.applied += 1;
            }
            _ => rep
                .unresolved
                .push(format!("{}:{}", bind.path, bind.attribute)),
        }
    }
    let node_of = |path: &str, rep: &mut ApplyReport| {
        let n = b.node_by_path.get(path).copied();
        match n {
            Some(_) => rep.applied += 1,
            None => rep.unresolved.push(format!("{path}:transform")),
        }
        n
    };
    for (path, c) in &clip.positions {
        if let Some(n) = node_of(path, &mut rep) {
            state.pose.position[n] = c.eval(t);
        }
    }
    for (path, c) in &clip.rotations {
        if let Some(n) = node_of(path, &mut rep) {
            let q = c.eval(t);
            let l = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            state.pose.rotation[n] = q.map(|x| x / l);
        }
    }
    for (path, c) in &clip.eulers {
        if let Some(n) = node_of(path, &mut rep) {
            state.pose.rotation[n] = euler_deg(c.eval(t));
        }
    }
    for (path, c) in &clip.scales {
        if let Some(n) = node_of(path, &mut rep) {
            state.pose.scale[n] = c.eval(t);
        }
    }
    if let Some(rig) = &b.rig {
        rep.humanoid = apply_humanoid(av_parents(b), rig, clip, t, &mut state.pose);
    }
    rep
}

fn av_parents(b: &Bindings) -> &[Option<usize>] {
    &b.parents
}

/// World rotation of a node from local rotations (scale ignored).
fn world_rot(parents: &[Option<usize>], pose: &Pose, mut n: usize) -> [f32; 4] {
    let mut q = pose.rotation[n];
    while let Some(p) = parents[n] {
        q = qmul(pose.rotation[p], q);
        n = p;
    }
    q
}

/// World position of a node (scale included, through the full matrices).
fn world_pos(parents: &[Option<usize>], pose: &Pose, n: usize) -> [f32; 3] {
    let mut chain = vec![n];
    let mut c = n;
    while let Some(p) = parents[c] {
        chain.push(p);
        c = p;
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

/// Muscle space → local rotation, as Mecanim's axes define it: each muscle in −1…1 scales
/// the axis limit, the resulting angles (x twist, y, z) become a swing-twist quaternion from
/// their half-angle tangents, framed by the bone's pre- and post-rotation.
/// [uncertain] reconstructed from the axes data's structure; not yet checked against Unity.
pub fn muscle_rotation(a: &Axes, m: [f32; 3]) -> [f32; 4] {
    let ang: [f32; 3] = std::array::from_fn(|k| {
        let lim = if m[k] >= 0.0 { a.max[k] } else { -a.min[k] };
        m[k] * lim * a.sgn[k]
    });
    let h = ang.map(|x| (0.5 * x).tan());
    let q = qnorm([h[0], h[1] + h[0] * h[2], h[2] - h[0] * h[1], 1.0]);
    qnorm(qmul(qmul(a.pre_q, q), qconj(a.post_q)))
}

/// Applies the clip's muscle and body (RootT/RootQ) curves. Returns the curves used.
fn apply_humanoid(
    parents: &[Option<usize>],
    rig: &Rig,
    clip: &Clip,
    t: f32,
    pose: &mut Pose,
) -> usize {
    let mut muscles = vec![[0.0f32; 3]; rig.bones.len()];
    let mut root_t = [None; 3];
    let mut root_q = [None; 4];
    let mut used = 0;
    for (bind, curve) in clip.floats.iter().filter(|(b, _)| b.class_id == 95) {
        let v = curve.eval(t)[0];
        let a = bind.attribute.as_str();
        let comp = |s: &str| match s {
            "x" => Some(0),
            "y" => Some(1),
            "z" => Some(2),
            "w" => Some(3),
            _ => None,
        };
        if let Some(c) = a.strip_prefix("RootT.").and_then(comp) {
            root_t[c.min(2)] = Some(v);
            used += 1;
        } else if let Some(c) = a.strip_prefix("RootQ.").and_then(comp) {
            root_q[c] = Some(v);
            used += 1;
        } else if let Some((bone, axis)) = muscle_target(a) {
            muscles[bone][axis] = v;
            used += 1;
        }
    }
    if used == 0 {
        return 0;
    }
    // Body: hips follow the body frame (RootT is in units of the avatar's human scale).
    if let Some(Some((hips, _))) = rig.bones.first() {
        let hips = *hips;
        let q = root_q.map(|x| x.unwrap_or(0.0));
        let body_q = if root_q.iter().all(Option::is_some) {
            qnorm(q)
        } else {
            rig.root_q
        };
        let body_t = if root_t.iter().all(Option::is_some) {
            root_t.map(|x| x.unwrap_or(0.0) * rig.scale)
        } else {
            rig.root_t
        };
        let delta = qmul(body_q, qconj(rig.root_q));
        let rest_rot = world_rot(parents, pose, hips);
        let rest_pos = world_pos(parents, pose, hips);
        let rel: [f32; 3] = std::array::from_fn(|k| rest_pos[k] - rig.root_t[k]);
        let off = qrotate(delta, rel);
        let want_pos: [f32; 3] = std::array::from_fn(|k| body_t[k] + off[k]);
        let want_rot = qmul(delta, rest_rot);
        // Back to hips-local through its parent.
        match parents[hips] {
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
    // Limbs, parents first (the bone order already is).
    for (i, b) in rig.bones.iter().enumerate() {
        let Some((node, Some(axes))) = b else {
            continue;
        };
        let local_human = muscle_rotation(axes, muscles[i]);
        let parent_world = match rig.human_parent[i].and_then(|j| rig.bones[j]) {
            Some((pn, _)) => world_rot(parents, pose, pn),
            None => [0.0, 0.0, 0.0, 1.0],
        };
        let want = qmul(parent_world, local_human);
        let tp = match parents[*node] {
            Some(p) => world_rot(parents, pose, p),
            None => [0.0, 0.0, 0.0, 1.0],
        };
        pose.rotation[*node] = qnorm(qmul(qconj(tp), want));
    }
    used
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
}
