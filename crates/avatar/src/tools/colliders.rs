//! Colliders every avatar's PhysBones and contacts meet, and the tags contacts go by.

use std::collections::{HashMap, HashSet};

use import::math::{Quat, Vec3};
use import::sdk::{self, PHYSBONE};
use import::yaml::Node;
use import::yaml_edit::{float, local_ref, text, vector};

use super::animators::Work;
use super::docs::{boolean, integer, items, number, string};
use super::fury;
use super::modular::{GLOBAL_COLLIDER, RENAME_COLLISION_TAGS, body, components, object};
use super::scene::{Pose, Scene};

/// PhysBone colliders of an avatar that may be global (VRChat SDK 3.10.4's release notes).
const MAX_GLOBAL_COLLIDERS: usize = 4;

/// The descriptor's colliders in the order of Modular Avatar's enum.
const DESCRIPTOR_COLLIDERS: [&str; 14] = [
    "collider_head",
    "collider_torso",
    "collider_handL",
    "collider_handR",
    "collider_fingerIndexL",
    "collider_fingerIndexR",
    "collider_fingerMiddleL",
    "collider_fingerMiddleR",
    "collider_fingerRingL",
    "collider_fingerRingR",
    "collider_fingerLittleL",
    "collider_fingerLittleR",
    "collider_footL",
    "collider_footR",
];

/// Fingers in the order they are given up.
const SPARE_FINGERS: [&str; 8] = [
    "collider_fingerRingL",
    "collider_fingerRingR",
    "collider_fingerMiddleL",
    "collider_fingerMiddleR",
    "collider_fingerLittleL",
    "collider_fingerLittleR",
    "collider_fingerIndexL",
    "collider_fingerIndexR",
];

/// `ColliderConfig.State.Custom`.
const CUSTOM: i32 = 1;
/// `VRCPhysBoneBase.AdvancedBool.True`.
const EVERYONE: i32 = 1;

#[derive(Clone, Copy)]
enum Place {
    Automatic,
    /// Takes the place of one of the descriptor's; one that `yields` may lose it again.
    Instead {
        of: &'static str,
        yields: bool,
    },
}

struct Collider {
    /// The object the component is on.
    owner: usize,
    /// The bone it moves with.
    root: usize,
    place: Place,
    copies_shape: bool,
    radius: f32,
    /// Along y.
    height: f32,
    position: Vec3,
    rotation: Quat,
}

fn numbers<const N: usize>(b: &Node, field: &str, axes: [&str; N], or: [f32; N]) -> [f32; N] {
    let value = b.get(field);
    value.map_or(or, |v| axes.map(|axis| number(v, axis)))
}

/// Those that name a place come first, and among them those that may lose it again.
fn read(scene: &Scene) -> Vec<Collider> {
    let mut out = modular_colliders(scene);
    out.extend(fury_colliders(scene));
    out.sort_by_key(|c| match c.place {
        Place::Instead { yields, .. } => u8::from(!yields),
        Place::Automatic => 2,
    });
    out
}

fn modular_colliders(scene: &Scene) -> Vec<Collider> {
    let mut out = Vec::new();
    for (owner, id) in components(scene, GLOBAL_COLLIDER) {
        let b = body(scene, id);
        let mut place = Place::Automatic;
        if boolean(b, "m_manualRemap") {
            let which = usize::try_from(integer(b, "m_colliderToHijack")).ok();
            let Some(of) = which.and_then(|i| DESCRIPTOR_COLLIDERS.get(i)) else {
                continue;
            };
            let yields = boolean(b, "m_lowPriority");
            place = Place::Instead { of, yields };
        }
        let upright = Pose::IDENTITY.rotation;
        out.push(Collider {
            owner,
            root: object(scene, b, "m_rootTransform").unwrap_or(owner),
            place,
            copies_shape: boolean(b, "m_copyHijackedShape"),
            radius: number(b, "m_radius"),
            height: number(b, "m_height"),
            position: numbers(b, "m_position", ["x", "y", "z"], [0.0; 3]),
            rotation: numbers(b, "m_rotation", ["x", "y", "z", "w"], upright),
        });
    }
    out
}

fn fury_colliders(scene: &Scene) -> impl Iterator<Item = Collider> {
    /// VRCFury's capsules run along z.
    const Y_TO_Z: Quat = [
        std::f32::consts::FRAC_1_SQRT_2,
        0.0,
        0.0,
        std::f32::consts::FRAC_1_SQRT_2,
    ];
    let all = components(scene, fury::GLOBAL_COLLIDER).into_iter();
    all.map(|(owner, id)| {
        let b = body(scene, id);
        Collider {
            owner,
            root: scene.target(b, "rootTransform").unwrap_or(owner),
            place: Place::Automatic,
            copies_shape: false,
            radius: number(b, "radius"),
            height: number(b, "height"),
            position: [0.0; 3],
            rotation: Y_TO_Z,
        }
    })
}

fn global_colliders(scene: &Scene) -> usize {
    let all = scene.of_class("VRCPhysBoneCollider").into_iter();
    all.filter(|&(_, id)| {
        let b = body(scene, id);
        ["globalCollision", "globalCollisionFlags"]
            .iter()
            .any(|f| integer(b, f) != 0)
    })
    .count()
}

/// Adds colliders that everyone's PhysBones and contacts meet.
pub(super) fn add_global(w: &mut Work<'_>) -> Result<(), String> {
    let colliders = read(w.scene);
    if colliders.is_empty() {
        return Ok(());
    }
    let mut left = MAX_GLOBAL_COLLIDERS.saturating_sub(global_colliders(w.scene));
    let mut taken = HashSet::new();
    let mut yielding = HashSet::new();
    for c in &colliders {
        let of = match c.place {
            Place::Instead { of, yields } => {
                let used = if yields { &mut yielding } else { &mut taken };
                used.insert(of);
                Some(of)
            }
            Place::Automatic if left > 0 => {
                left -= 1;
                add_physbone_collider(w, c)?;
                continue;
            }
            Place::Automatic => {
                let mut spare = SPARE_FINGERS.into_iter();
                let free = spare.find(|f| !taken.contains(f) && !yielding.contains(f));
                let mut lent = SPARE_FINGERS.into_iter();
                let finger = free.or_else(|| lent.find(|f| yielding.remove(f)));
                taken.extend(finger);
                finger
            }
        };
        match of {
            Some(of) => replace_descriptors(w.scene, c, of),
            None => w.notes.push(format!(
                "{}: VRChat allows no more global colliders, so it was left out",
                w.scene.objects[c.owner].name
            )),
        }
    }
    Ok(())
}

fn add_physbone_collider(w: &mut Work<'_>, c: &Collider) -> Result<(), String> {
    const CLASS: &str = "VRCPhysBoneCollider";
    const SPHERE: i32 = 0;
    const CAPSULE: i32 = 1;
    let holder = w.scene.add_object(c.root, "GlobalCollider", Pose::IDENTITY);
    let owner = w.scene.objects[holder].game_object;
    let root = w.scene.objects[c.root].transform;
    let shape = if c.height > 0.0 { CAPSULE } else { SPHERE };
    let mut b = sdk::component(w.project.trees(), CLASS, PHYSBONE, owner)?;
    b.set("rootTransform", local_ref(root));
    b.set("shapeType", text(shape));
    b.set("radius", float(c.radius));
    b.set("height", float(c.height));
    b.set("position", vector(&c.position));
    b.set("rotation", vector(&c.rotation));
    b.set("globalCollision", text(EVERYONE));
    b.set("_globalCollisionSerializationVersion", text(1));
    w.scene.add_component(holder, CLASS, b);
    Ok(())
}

/// The same collider of the other side, which the descriptor may mirror from this one.
fn other_side(collider: &str) -> Option<String> {
    let left = collider.strip_suffix('L').map(|c| format!("{c}R"));
    left.or_else(|| Some(format!("{}L", collider.strip_suffix('R')?)))
}

/// Finger colliders point from the parent of their transform to it and are at least as long as
/// the two are apart, so the shape's place goes into a parent made for it.
fn finger_transform(scene: &mut Scene, c: &Collider) -> usize {
    const NEARLY_NOTHING: f32 = 0.001;
    let [x, y, z] = c.position;
    let base = Pose {
        position: [x, y - c.height * 0.5, z],
        rotation: c.rotation,
        ..Pose::IDENTITY
    };
    let base = scene.add_object(c.root, "GlobalColliderBase", base);
    let tip = Pose {
        position: [0.0, NEARLY_NOTHING, 0.0],
        ..Pose::IDENTITY
    };
    scene.add_object(base, "GlobalColliderTip", tip)
}

fn replace_descriptors(scene: &mut Scene, c: &Collider, of: &str) {
    let Some(&(_, id)) = scene.of_class("VRCAvatarDescriptor").first() else {
        return;
    };
    let (transform, position, rotation) = if of.contains("finger") {
        let at = Pose::IDENTITY;
        (finger_transform(scene, c), at.position, at.rotation)
    } else {
        (c.root, c.position, c.rotation)
    };
    let transform = local_ref(scene.objects[transform].transform);
    let Some(descriptor) = scene.docs.body_mut(id) else {
        return;
    };
    if let Some(other) = other_side(of) {
        descriptor.entry(&other).set("isMirrored", text(0));
    }
    let config = descriptor.entry(of);
    config.set("isMirrored", text(0));
    config.set("state", text(CUSTOM));
    config.set("transform", transform);
    if !c.copies_shape {
        config.set("radius", float(c.radius));
        config.set("height", float(c.height));
        config.set("position", vector(&position));
        config.set("rotation", vector(&rotation));
    }
}

type Tags = HashMap<String, String>;

fn nearest_tags(scene: &Scene, maps: &HashMap<usize, Tags>, n: usize) -> Option<Tags> {
    let mut above = scene.ancestors(n);
    above.find_map(|a| maps.get(&a)).cloned()
}

/// What tells this avatar from others made from the same prefabs, once it was uploaded.
fn blueprint_id(scene: &Scene) -> String {
    let managers = scene.of_class("PipelineManager");
    let id = managers.first().map(|&(_, id)| body(scene, id));
    id.map_or("", |b| string(b, "blueprintId")).to_string()
}

/// Renames the tags contacts below a renaming component go by.
pub(super) fn rename_tags(scene: &mut Scene) {
    let renaming = components(scene, RENAME_COLLISION_TAGS);
    if renaming.is_empty() {
        return;
    }
    let avatar = blueprint_id(scene);
    let mut maps: HashMap<usize, Tags> = HashMap::new();
    // Listed parents first, so a component's names go through those above it.
    for (n, id) in renaming {
        let mut tags = nearest_tags(scene, &maps, n).unwrap_or_default();
        let owner = scene.objects[n].game_object;
        for c in items(body(scene, id), "configs").iter().rev() {
            let (name, to) = (string(c, "name"), string(c, "renameTo"));
            let to = if boolean(c, "autoRename") {
                format!("{name}${owner}{avatar}")
            } else if to.is_empty() {
                continue;
            } else {
                tags.get(to).map_or(to, String::as_str).to_string()
            };
            tags.insert(name.to_string(), to);
        }
        maps.insert(n, tags);
    }
    let senders = scene.of_class("VRCContactSender");
    let receivers = scene.of_class("VRCContactReceiver");
    for (n, id) in senders.into_iter().chain(receivers) {
        let Some(new) = nearest_tags(scene, &maps, n) else {
            continue;
        };
        let mut seen = HashSet::new();
        let tags = items(body(scene, id), "collisionTags").iter();
        let tags: Vec<Node> = tags
            .filter_map(Node::as_str)
            .map(|tag| new.get(tag).map_or(tag, String::as_str))
            .filter(|tag| !tag.is_empty() && seen.insert(tag.to_string()))
            .map(text)
            .collect();
        if let Some(b) = scene.docs.body_mut(id) {
            b.set("collisionTags", Node::Seq(tags));
        }
    }
}
