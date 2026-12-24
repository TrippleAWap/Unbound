//! Making one mesh of those that are always shown together.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use import::clip_build::RendererValue;
use import::yaml::Node;
use unity_assets::classes::Aabb;
use unity_assets::mesh::{BlendShapeData, Mesh, SubMesh, Topology, UvChannel};

use super::super::docs::integer;
use super::super::mesh_edit::{index_format, primitives};
use super::super::modular::body;
use super::super::scene::Scene;
use super::Part;
use super::animated::{Animated, Timeline};
use super::shaders::Shaders;
use super::shapes::{append_frame, full_weight};

/// What a vertex has where its mesh has no colors.
const NO_COLOR: [f32; 4] = [1.0; 4];
/// What texture coordinates are where a mesh has none or fewer dimensions.
const NO_UV: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The fields of a renderer that may differ between those that become one.
const OWN_FIELDS: [&str; 13] = [
    "m_AABB",
    "m_BlendShapeWeights",
    "m_Bones",
    "m_CorrespondingSourceObject",
    "m_DirtyAABB",
    "m_GameObject",
    "m_Materials",
    "m_Mesh",
    "m_PrefabAsset",
    "m_PrefabInstance",
    // For ray tracing, lightmaps and the editor, which avatars have no part in.
    "m_RayTracingMode",
    "m_ScaleInLightmap",
    "m_SelectedEditorRenderState",
];

/// What has to be alike for two renderers to be drawn as one.
#[derive(PartialEq)]
struct Kind<'a> {
    /// Its other fields, among them the root bone, in whose space shaders see the vertices.
    settings: Vec<(&'a str, &'a Node)>,
    layer: i64,
    /// The timelines of all objects that show or hide it, and how they start.
    switches: BTreeSet<(&'a Timeline, bool)>,
    animated_settings: Option<&'a BTreeMap<String, Timeline>>,
    has_normals: bool,
    has_tangents: bool,
}

/// Puts parts that can be one mesh together. The first of each group is the one that stays.
pub(super) fn groups(
    scene: &Scene,
    parts: Vec<Part>,
    animated: &Animated,
    shaders: &mut Shaders<'_>,
) -> Vec<Vec<Part>> {
    let mut groups: Vec<(Option<Kind<'_>>, Vec<Part>)> = Vec::new();
    for p in parts {
        let kind = is_mergeable(&p, shaders).then(|| kind(scene, &p, animated));
        let found = groups.iter_mut().find(|(k, members)| {
            let mut fit = |a: &Part, b: &Part| {
                shapes_fit(a, b, animated) && properties_fit(a, b, animated, shaders)
            };
            let mut fits = |m: &Part| fit(&p, m) && fit(m, &p);
            !p.is_named && kind.is_some() && *k == kind && members.iter().all(&mut fits)
        });
        match found {
            Some((_, members)) => members.push(p),
            None => groups.push((kind, vec![p])),
        }
    }
    groups.into_iter().map(|(_, members)| members).collect()
}

fn is_mergeable(p: &Part, shaders: &mut Shaders<'_>) -> bool {
    let m = &p.mesh;
    m.vertex_count > 0
        && m.bone_weights.len() == m.vertex_count
        && p.bones.len() == m.bind_poses.len()
        && !p.bones.contains(&0)
        && p.has_root_bone
        && p.materials.len() == m.submeshes.len()
        && p.materials.iter().all(|m| shaders.is_opaque(m))
}

fn kind<'a>(scene: &'a Scene, p: &Part, animated: &'a Animated) -> Kind<'a> {
    let settings = match body(scene, p.renderer) {
        Node::Map(m) => {
            let fields = m.iter().map(|(k, v)| (k.as_str(), v));
            fields.filter(|(k, _)| !OWN_FIELDS.contains(k)).collect()
        }
        _ => Vec::new(),
    };
    let owner = scene.docs.get(scene.objects[p.object].game_object);
    let above = scene.ancestors(p.object).map(|n| &scene.objects[n]);
    Kind {
        settings,
        layer: owner.map_or(0, |d| integer(&d.body, "m_Layer")),
        switches: above
            .filter_map(|o| Some((animated.switches(&o.path)?, o.active)))
            .collect(),
        animated_settings: (animated.renderer(&p.path))
            .map(|r| &r.settings)
            .filter(|s| !s.is_empty()),
        has_normals: !p.mesh.normals.is_empty(),
        has_tangents: !p.mesh.tangents.is_empty(),
    }
}

/// Whether shapes of one name always look the same in both, so that they can be one.
fn shapes_fit(a: &Part, b: &Part, animated: &Animated) -> bool {
    let theirs: HashMap<&str, usize> = shape_names(b).zip(0..).collect();
    let single_frame = |p: &Part, i: usize| {
        let shapes = &p.mesh.blend_shapes;
        let c = &shapes.channels[i];
        (c.frame_count == 1).then(|| full_weight(shapes, c.frame_index.max(0) as usize))
    };
    shape_names(a).enumerate().all(|(i, name)| {
        let Some(&j) = theirs.get(name) else {
            // Curves for a shape it lacks would come to life.
            return animated.shape(&b.path, name).is_none();
        };
        single_frame(a, i).is_some()
            && single_frame(a, i) == single_frame(b, j)
            && a.weights[i] == b.weights[j]
            && animated.shape(&a.path, name) == animated.shape(&b.path, name)
    })
}

/// Whether the curves for `a`'s materials can move those of `b` too: they do already, or its
/// shaders don't read what they set.
fn properties_fit(a: &Part, b: &Part, animated: &Animated, shaders: &mut Shaders<'_>) -> bool {
    let Some(of_a) = animated.renderer(&a.path) else {
        return true;
    };
    let of_b = animated.renderer(&b.path).map(|r| &r.values);
    of_a.values.iter().all(|(value, timeline)| {
        let RendererValue::Property(property) = *value else {
            return true;
        };
        match of_b.and_then(|b| b.get(value)) {
            Some(own) => own == timeline,
            None => !b.materials.iter().any(|m| shaders.may_read(m, property)),
        }
    })
}

fn shape_names(p: &Part) -> impl Iterator<Item = &str> {
    let channels = p.mesh.blend_shapes.channels.iter();
    channels.map(|c| c.name.as_str())
}

/// Everything drawn with one material.
struct Slot<'a> {
    material: &'a Node,
    topology: Topology,
    indices: Vec<u32>,
    bounds: Aabb,
}

/// Slots of opaque materials used more than once become one.
fn slots<'a>(group: &'a [Part], shaders: &mut Shaders<'_>) -> Vec<Slot<'a>> {
    let mut slots: Vec<Slot<'a>> = Vec::new();
    let mut offset = 0;
    for p in group {
        let submeshes = p.mesh.submeshes.iter().zip(&p.materials).enumerate();
        for (i, (s, material)) in submeshes {
            let indices = primitives(&p.mesh, i).flatten().map(|v| v + offset);
            let is_opaque = shaders.is_opaque(material);
            let same = slots
                .iter_mut()
                .find(|slot| is_opaque && slot.material == material && slot.topology == s.topology);
            match same {
                Some(slot) => {
                    slot.indices.extend(indices);
                    slot.bounds = around(&slot.bounds, &s.local_aabb);
                }
                None => slots.push(Slot {
                    material,
                    topology: s.topology,
                    indices: indices.collect(),
                    bounds: s.local_aabb,
                }),
            }
        }
        offset += p.mesh.vertex_count as u32;
    }
    slots
}

/// One part of all in `group`, which must have some, with one submesh for every material.
pub(super) fn merge(group: Vec<Part>, shaders: &mut Shaders<'_>) -> Part {
    let has_slot_each = |p: &Part| p.materials.len() == p.mesh.submeshes.len();
    let slot_count: usize = group.iter().map(|p| p.materials.len()).sum();
    let slots = match group.iter().all(has_slot_each) {
        true => slots(&group, shaders),
        false => Vec::new(),
    };
    if group.len() == 1 && (slots.is_empty() || slots.len() == slot_count) {
        return group.into_iter().next().expect("one");
    }

    let mut out = Mesh::clone(&group[0].mesh);
    out.vertex_count = group.iter().map(|p| p.mesh.vertex_count).sum();
    let format = index_format(out.vertex_count);
    out.index_format = Some(format);
    out.indices.clear();
    out.submeshes.clear();
    let mut materials = Vec::new();
    for slot in slots {
        let first = slot.indices.iter().min().copied().unwrap_or(0);
        let last = slot.indices.iter().max().copied();
        out.submeshes.push(SubMesh {
            first_byte: out.indices.len() as u32 * format.size(),
            index_count: slot.indices.len() as u32,
            topology: slot.topology,
            base_vertex: 0,
            first_vertex: first,
            vertex_count: last.map_or(0, |last| last + 1 - first),
            local_aabb: slot.bounds,
        });
        out.indices.extend(slot.indices);
        materials.push(slot.material.clone());
    }

    join_vertices(&mut out, &group);
    let bones = join_bones(&mut out, &group);
    let weights = join_shapes(&mut out, &group);
    for p in &group[1..] {
        out.local_aabb = around(&out.local_aabb, &p.mesh.local_aabb);
    }
    let bounds = group.iter().map(|p| p.bounds);
    let bounds = bounds.reduce(|a, b| around(&a, &b)).expect("some");
    Part {
        mesh: Arc::new(out),
        bones,
        materials,
        weights,
        bounds,
        is_changed: true,
        ..group.into_iter().next().expect("some")
    }
}

fn join_vertices(out: &mut Mesh, group: &[Part]) {
    let meshes = || group.iter().map(|p| &*p.mesh);
    out.positions = meshes().flat_map(|m| &m.positions).copied().collect();
    out.normals = meshes().flat_map(|m| &m.normals).copied().collect();
    out.tangents = meshes().flat_map(|m| &m.tangents).copied().collect();
    out.colors.clear();
    if meshes().any(|m| !m.colors.is_empty()) {
        for m in meshes() {
            let missing = m.vertex_count - m.colors.len();
            out.colors.extend(&m.colors);
            out.colors.extend(std::iter::repeat_n(NO_COLOR, missing));
        }
    }
    for (channel, uvs) in out.uvs.iter_mut().enumerate() {
        let dimension = meshes().map(|m| m.uvs[channel].dimension).max();
        let dimension = dimension.unwrap_or(0);
        let size = usize::from(dimension);
        let mut data = Vec::with_capacity(size * out.vertex_count);
        for m in meshes() {
            let own = usize::from(m.uvs[channel].dimension);
            for v in 0..m.vertex_count {
                data.extend_from_slice(&m.uvs[channel].data[v * own..][..own]);
                data.extend_from_slice(&NO_UV[own..size]);
            }
        }
        *uvs = UvChannel { dimension, data };
    }
}

/// Joins the skinning; returns the bones of the result.
fn join_bones(out: &mut Mesh, group: &[Part]) -> Vec<i64> {
    let mut bones = Vec::new();
    let mut known: HashMap<(i64, [u32; 16]), u32> = HashMap::new();
    out.bind_poses.clear();
    out.bone_name_hashes.clear();
    out.bone_weights.clear();
    for p in group {
        let m = &p.mesh;
        let mut moved = Vec::with_capacity(p.bones.len());
        for (i, (&bone, bind_pose)) in p.bones.iter().zip(&m.bind_poses).enumerate() {
            let key = (bone, bind_pose.map(f32::to_bits));
            moved.push(*known.entry(key).or_insert_with(|| {
                bones.push(bone);
                out.bind_poses.push(*bind_pose);
                let name = m.bone_name_hashes.get(i).copied().unwrap_or(0);
                out.bone_name_hashes.push(name);
                bones.len() as u32 - 1
            }));
        }
        out.bone_weights.extend(m.bone_weights.iter().map(|w| {
            let mut w = *w;
            w.indices = w
                .indices
                .map(|i| moved.get(i as usize).copied().unwrap_or(0));
            w
        }));
    }
    bones
}

/// Joins the blend shapes, those of one name into one; returns their weights.
fn join_shapes(out: &mut Mesh, group: &[Part]) -> Vec<f32> {
    let mut first_of_name: Vec<(usize, usize)> = Vec::new();
    // Where each name's frames are: the part, the frame, and how far the part's vertices moved up.
    let mut frames: HashMap<&str, Vec<(usize, usize, u32)>> = HashMap::new();
    let mut offset = 0;
    for (g, p) in group.iter().enumerate() {
        for (i, c) in p.mesh.blend_shapes.channels.iter().enumerate() {
            let own = frames.entry(&c.name).or_default();
            if own.is_empty() {
                first_of_name.push((g, i));
            }
            let first = c.frame_index.max(0) as usize;
            let all = first..first + c.frame_count.max(0) as usize;
            own.extend(all.map(|f| (g, f, offset)));
        }
        offset += p.mesh.vertex_count as u32;
    }
    out.blend_shapes = BlendShapeData::default();
    let shapes = &mut out.blend_shapes;
    let mut weights = Vec::new();
    for (g, i) in first_of_name {
        let mut channel = group[g].mesh.blend_shapes.channels[i].clone();
        channel.frame_index = shapes.shapes.len() as i32;
        for (at, &(part, frame, offset)) in frames[&*channel.name].iter().enumerate() {
            append_frame(shapes, &group[part].mesh.blend_shapes, frame, offset);
            // Shapes that several parts have are of one frame: together they are that frame.
            if channel.frame_count == 1 && at > 0 {
                let more = shapes.shapes.pop().expect("just added");
                shapes.full_weights.pop();
                let whole = shapes.shapes.last_mut().expect("the first part's");
                whole.vertex_count += more.vertex_count;
                whole.has_normals |= more.has_normals;
                whole.has_tangents |= more.has_tangents;
            }
        }
        shapes.channels.push(channel);
        weights.push(group[g].weights[i]);
    }
    weights
}

fn around(a: &Aabb, b: &Aabb) -> Aabb {
    let mut out = Aabb::default();
    for i in 0..3 {
        let low = (a.center[i] - a.extent[i]).min(b.center[i] - b.extent[i]);
        let high = (a.center[i] + a.extent[i]).max(b.center[i] + b.extent[i]);
        out.center[i] = (low + high) / 2.0;
        out.extent[i] = (high - low) / 2.0;
    }
    out
}
