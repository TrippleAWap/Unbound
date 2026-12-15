//! VRChat's PC avatar performance rank, for the stats the editor can count so far.
//!
//! Limits: <https://creators.vrchat.com/avatars/avatar-performance-ranking-system/> (PC table,
//! page dated Oct 21, 2026). Disabled objects count too. Past a stat's Poor limit the avatar
//! is Very Poor. Not counted yet (needs Phase 5 components): texture memory, bounds,
//! PhysBones, contacts, constraints, particles, lights, audio.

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

pub const TRIANGLES: [usize; 4] = [32_000, 70_000, 70_000, 70_000];
pub const SKINNED_MESHES: [usize; 4] = [1, 2, 8, 16];
pub const MATERIAL_SLOTS: [usize; 4] = [4, 8, 16, 32];
pub const BONES: [usize; 4] = [75, 150, 256, 400];

/// The stats counted from an avatar.
pub fn stats(s: &crate::project::Stats) -> Vec<Stat> {
    vec![
        Stat {
            name: "Triangles",
            value: s.triangles,
            limits: TRIANGLES,
        },
        Stat {
            name: "Skinned meshes",
            value: s.skinned_meshes,
            limits: SKINNED_MESHES,
        },
        Stat {
            name: "Material slots",
            value: s.material_slots,
            limits: MATERIAL_SLOTS,
        },
        Stat {
            name: "Bones",
            value: s.bones,
            limits: BONES,
        },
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
        assert_eq!(s(32_000, TRIANGLES).rank(), Rank::Excellent);
        assert_eq!(s(32_001, TRIANGLES).rank(), Rank::Good);
        assert_eq!(s(70_001, TRIANGLES).rank(), Rank::VeryPoor);
        assert_eq!(s(9, SKINNED_MESHES).rank(), Rank::Poor);
        assert_eq!(overall(&[s(1, SKINNED_MESHES), s(300, BONES)]), Rank::Poor);
    }
}
