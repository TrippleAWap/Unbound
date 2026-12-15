//! Applies generic AnimationClip curves to an avatar: GameObject toggles, renderer enables,
//! blend shapes, material properties and transforms. Humanoid (muscle) curves are reported,
//! not applied yet.

use std::collections::HashMap;

use import::avatar::Avatar;
use import::clip::Clip;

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
        }
    }
}

/// Resolves clip binding paths to nodes and renderers.
pub struct Bindings {
    node_by_path: HashMap<String, usize>,
    renderer_by_node: HashMap<usize, usize>,
    /// Blend-shape channel names and name hashes per renderer.
    channels: Vec<Vec<(String, u32)>>,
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
        }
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
            rep.humanoid += 1;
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
    rep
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
}
