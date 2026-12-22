//! VRChat's PC avatar performance rank, for the stats counted so far.
//!
//! Limits: <https://creators.vrchat.com/avatars/avatar-performance-ranking-system/> (PC table,
//! read Dec 21, 2026). Disabled objects count too. Past a stat's Poor limit the avatar is Very
//! Poor. Not counted yet: bounds, constraint depth, particles in flight, trails,
//! cloth, physics.

use std::collections::BTreeSet;

use import::avatar::Avatar;
use import::yaml::Node;

use crate::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    Excellent,
    Good,
    Medium,
    Poor,
    VeryPoor,
}

impl Rank {
    pub fn name(self) -> &'static str {
        match self {
            Rank::Excellent => "Excellent",
            Rank::Good => "Good",
            Rank::Medium => "Medium",
            Rank::Poor => "Poor",
            Rank::VeryPoor => "Very Poor",
        }
    }
}

/// One measured stat with its limits (Excellent, Good, Medium, Poor).
#[derive(Clone, Debug)]
pub struct Stat {
    pub name: &'static str,
    pub value: usize,
    pub limits: [usize; 4],
}

impl Stat {
    pub fn rank(&self) -> Rank {
        let ranks = [Rank::Excellent, Rank::Good, Rank::Medium, Rank::Poor];
        ranks
            .into_iter()
            .zip(self.limits)
            .find(|(_, l)| self.value <= *l)
            .map_or(Rank::VeryPoor, |(r, _)| r)
    }
}

pub const TRIANGLES: &str = "Triangles";
pub const MATERIAL_SLOTS: &str = "Material slots";

fn count(n: Option<&Node>) -> usize {
    n.map_or(0, |n| n.items().len())
}

fn file_id(n: &Node) -> i64 {
    n.get("fileID").and_then(Node::as_i64).unwrap_or(0)
}

/// Transforms a PhysBone moves: everything below its root transform but the ignored branches.
fn affected(av: &Avatar, node: usize, body: &Node) -> usize {
    let node_of = |id: i64| av.nodes.iter().position(|n| n.transform_id == id);
    let root = body
        .get("rootTransform")
        .and_then(|r| node_of(file_id(r)))
        .unwrap_or(node);
    let ignored: BTreeSet<i64> = body
        .get("ignoreTransforms")
        .map(Node::items)
        .unwrap_or(&[])
        .iter()
        .map(file_id)
        .collect();
    let mut stack = vec![root];
    let mut n = 0;
    while let Some(i) = stack.pop() {
        if ignored.contains(&av.nodes[i].transform_id) {
            continue;
        }
        n += 1;
        stack.extend(&av.nodes[i].children);
    }
    n
}

/// The stats counted from an avatar.
pub fn stats(s: &Session) -> Vec<Stat> {
    let av = s.avatar();
    let mut triangles = 0;
    let mut slots = 0;
    let mut bones: BTreeSet<usize> = BTreeSet::new();
    for r in &av.renderers {
        slots += r.materials.len();
        if let Some(m) = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g)) {
            triangles += m.indices.len() / 3;
        }
        bones.extend(r.bones.iter().flatten());
    }
    let skinned = av.renderers.iter().filter(|r| r.skinned).count();
    let kinds = |f: &dyn Fn(&str) -> bool| s.components().iter().filter(|c| f(&c.kind)).count();
    let physbones = || s.components().iter().filter(|c| c.kind == "VRCPhysBone");
    let transforms = physbones().map(|c| affected(av, c.node, &c.body)).sum();
    let checks = physbones()
        .map(|c| affected(av, c.node, &c.body) * count(c.body.get("colliders")))
        .sum();
    let stat = |name, value, limits| Stat {
        name,
        value,
        limits,
    };
    vec![
        stat(TRIANGLES, triangles, [32_000, 70_000, 70_000, 70_000]),
        stat("Skinned meshes", skinned, [1, 2, 8, 16]),
        stat("Basic meshes", av.renderers.len() - skinned, [4, 8, 16, 24]),
        stat(MATERIAL_SLOTS, slots, [4, 8, 16, 32]),
        stat("Bones", bones.len(), [75, 150, 256, 400]),
        stat("PhysBone components", physbones().count(), [4, 8, 16, 32]),
        stat("PhysBone transforms", transforms, [16, 64, 128, 256]),
        stat(
            "PhysBone colliders",
            kinds(&|k| k == "VRCPhysBoneCollider"),
            [4, 8, 16, 32],
        ),
        stat("PhysBone collision checks", checks, [32, 128, 256, 512]),
        stat(
            "Contacts",
            kinds(&|k| k.starts_with("VRCContact")),
            [8, 16, 24, 32],
        ),
        stat(
            "Constraints",
            kinds(&|k| k.ends_with("Constraint")),
            [100, 250, 300, 350],
        ),
        stat("Animators", kinds(&|k| k == "Animator"), [1, 4, 16, 32]),
        stat("Lights", kinds(&|k| k == "Light"), [0, 0, 0, 1]),
        stat(
            "Particle systems",
            kinds(&|k| k == "ParticleSystem"),
            [0, 4, 8, 16],
        ),
        stat(
            "Audio sources",
            kinds(&|k| k == "AudioSource"),
            [1, 4, 8, 8],
        ),
    ]
}

/// The overall rank: the worst of the stats.
pub fn overall(stats: &[Stat]) -> Rank {
    stats
        .iter()
        .map(Stat::rank)
        .max()
        .unwrap_or(Rank::Excellent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_by_worst_stat() {
        let s = |value, limits| Stat {
            name: "",
            value,
            limits,
        };
        let triangles = [32_000, 70_000, 70_000, 70_000];
        assert_eq!(s(32_000, triangles).rank(), Rank::Excellent);
        assert_eq!(s(32_001, triangles).rank(), Rank::Good);
        assert_eq!(s(70_001, triangles).rank(), Rank::VeryPoor);
        let meshes = [1, 2, 8, 16];
        assert_eq!(s(9, meshes).rank(), Rank::Poor);
        let bones = [75, 150, 256, 400];
        assert_eq!(overall(&[s(1, meshes), s(300, bones)]), Rank::Poor);
    }
}
