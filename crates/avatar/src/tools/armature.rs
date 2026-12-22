//! Joining an outfit's bones to the avatar's.

use std::collections::{HashMap, HashSet};

use import::math::sub;
use import::yaml::Node;
use import::yaml_edit::local_ref;

use super::docs::{self, items};
use super::scene::{Pose, Scene};

/// Bones closer than this were copied from the avatar.
const SAME_PLACE: f32 = 0.001;

/// How the bones of one outfit are joined.
pub(super) struct Rule<'a> {
    /// The avatar's name for a bone of the outfit; `None` if it isn't one of the avatar's.
    pub name: &'a dyn Fn(&str) -> Option<String>,
    /// Joins matching bones below the first too.
    pub recursive: bool,
    /// Objects that are joined on their own.
    pub apart: &'a HashSet<usize>,
    /// Which parts of the avatar bone's pose the joined bone takes over.
    pub align: Align,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Align {
    pub position: bool,
    pub rotation: bool,
    /// The scale the bone gets relative to the avatar's.
    pub scale: Option<f32>,
}

/// Bones joined so far.
#[derive(Default)]
pub(super) struct Joined {
    /// The avatar's bone for each outfit bone.
    into: HashMap<usize, usize>,
    order: Vec<usize>,
}

impl Joined {
    /// The avatar's bone an outfit's bone was joined to, or the object itself.
    pub fn target(&self, mut n: usize) -> usize {
        // Each join points at an older bone, so this ends.
        while let Some(&t) = self.into.get(&n) {
            n = t;
        }
        n
    }

    /// What stands for an object now: itself, unless joining made it unnecessary.
    pub fn standing(&self, scene: &Scene, mut n: usize) -> usize {
        while scene.objects[n].removed
            && let Some(&t) = self.into.get(&n)
        {
            n = t;
        }
        n
    }

    /// Has `to` stand for an object that is removed.
    pub fn replace(&mut self, n: usize, to: usize) {
        self.into.insert(n, to);
    }

    pub fn contains(&self, n: usize) -> bool {
        self.into.contains_key(&n)
    }
}

/// PhysBones by the bone they start at.
fn physbones(scene: &Scene) -> HashMap<usize, Vec<i64>> {
    let mut out: HashMap<usize, Vec<i64>> = HashMap::new();
    for (n, id) in scene.of_class("VRCPhysBone") {
        out.entry(scene.moving_root(n, id)).or_default().push(id);
    }
    out
}

fn ignored(scene: &Scene, physbone: i64) -> HashSet<usize> {
    let body = scene.docs.get(physbone).map(|d| &d.body);
    body.map_or(&[][..], |b| items(b, "ignoreTransforms"))
        .iter()
        .filter_map(|r| scene.object_of(docs::reference(Some(r))?.0))
        .collect()
}

/// Whether an outfit's chain lies on the avatar's own, bone by bone.
fn is_copy(scene: &Scene, bone: usize, of: usize, ignored: &HashSet<usize>) -> bool {
    let offset = sub(scene.world(bone).position, scene.world(of).position);
    if offset.iter().map(|v| v * v).sum::<f32>() > SAME_PLACE * SAME_PLACE {
        return false;
    }
    let children = scene.objects[bone].children.iter();
    children.filter(|c| !ignored.contains(c)).all(|&c| {
        scene
            .find(of, &scene.objects[c].name)
            .is_none_or(|t| is_copy(scene, c, t, ignored))
    })
}

pub(super) fn join(
    scene: &mut Scene,
    joined: &mut Joined,
    source: usize,
    target: usize,
    rule: &Rule<'_>,
) -> Result<(), String> {
    if scene.is_inside(target, source) {
        return Err(format!(
            "{} can't be joined to {}, which is inside it",
            scene.objects[source].name, scene.objects[target].name
        ));
    }
    let own_physbones = physbones(scene);
    let mut stack = vec![(source, target)];
    while let Some((bone, to)) = stack.pop() {
        // A PhysBone of the outfit's own keeps its chain, unless it is the avatar's copied.
        let chains = own_physbones.get(&bone).into_iter().flatten();
        let mut still: Option<HashSet<usize>> = None;
        for &id in chains {
            let free = ignored(scene, id);
            if !is_copy(scene, bone, to, &free) {
                still = Some(free);
            }
        }
        if rule.recursive {
            for &c in &scene.objects[bone].children {
                let moves_itself = still.as_ref().is_some_and(|free| !free.contains(&c));
                if rule.apart.contains(&c) || moves_itself {
                    continue;
                }
                let name = (rule.name)(&scene.objects[c].name);
                if let Some(t) = name.and_then(|name| scene.find(to, &name)) {
                    stack.push((c, t));
                }
            }
        }
        scene.attach(bone, to);
        align(scene, bone, rule.align);
        joined.into.insert(bone, to);
        joined.order.push(bone);
    }
    Ok(())
}

fn align(scene: &mut Scene, bone: usize, how: Align) {
    let local = &mut scene.objects[bone].local;
    if how.position {
        local.position = Pose::IDENTITY.position;
    }
    if how.rotation {
        local.rotation = Pose::IDENTITY.rotation;
    }
    if let Some(s) = how.scale {
        local.scale = [s; 3];
    }
}

/// Removes joined bones the avatar's own can stand for, and keeps the avatar's PhysBones off
/// what is left.
pub(super) fn clean_up(scene: &mut Scene, joined: &Joined) {
    remove_copied_physbones(scene, joined);
    let mut stand_ins = HashMap::new();
    let mut newcomers: HashSet<usize> = joined.order.iter().copied().collect();
    for &bone in &joined.order {
        let o = &scene.objects[bone];
        if !o.components.is_empty() || !o.local.matches(&Pose::IDENTITY) {
            continue;
        }
        let Some(to) = o.parent else { continue };
        let (transform, game_object) = (o.transform, o.game_object);
        for c in o.children.clone() {
            scene.attach(c, to);
            newcomers.insert(c);
        }
        let stand_in = &scene.objects[to];
        stand_ins.insert(transform, stand_in.transform);
        stand_ins.insert(game_object, stand_in.game_object);
        scene.remove(bone);
    }
    let resolve = |id: i64| {
        let mut to = *stand_ins.get(&id)?;
        while let Some(&next) = stand_ins.get(&to) {
            to = next;
        }
        Some(to)
    };
    if !stand_ins.is_empty() {
        for d in scene.docs.iter_mut() {
            // Objects and transforms are written from the tree.
            if !matches!(d.class_id, 1 | 4 | 224) {
                docs::redirect(&mut d.body, &resolve);
            }
        }
    }
    keep_physbones_off(scene, &newcomers);
}

/// Two PhysBones on one bone stop each other.
fn remove_copied_physbones(scene: &mut Scene, joined: &Joined) {
    let all = physbones(scene);
    for (&root, ids) in &all {
        let target = joined.target(root);
        if target != root && all.contains_key(&target) {
            ids.iter().for_each(|&id| scene.remove_component(id));
        }
    }
}

/// A PhysBone would take a bone added below it for another branch of its chain.
fn keep_physbones_off(scene: &mut Scene, newcomers: &HashSet<usize>) {
    let physbones = physbones(scene);
    let mut ignore: HashMap<i64, Vec<i64>> = HashMap::new();
    for &n in newcomers.iter().filter(|&&n| !scene.objects[n].removed) {
        let Some(parent) = scene.objects[n].parent else {
            continue;
        };
        for a in scene.ancestors(parent) {
            for &id in physbones.get(&a).into_iter().flatten() {
                let list = ignore.entry(id).or_default();
                list.push(scene.objects[n].transform);
            }
        }
    }
    for (id, mut transforms) in ignore {
        transforms.sort_unstable();
        if let Some(b) = scene.docs.body_mut(id) {
            let list: &mut Vec<Node> = b.entry("ignoreTransforms").items_mut();
            list.extend(transforms.into_iter().map(local_ref));
        }
    }
}
