//! The local file IDs Unity gives the objects it imports from a model file.

const PRIME: [u64; 5] = [
    0x9e37_79b1_85eb_ca87,
    0xc2b2_ae3d_27d4_eb4f,
    0x1656_67b1_9e37_79f9,
    0x85eb_ca77_c2b2_ae63,
    0x27d4_eb2f_1656_67c5,
];

fn round(acc: u64, lane: u64) -> u64 {
    acc.wrapping_add(lane.wrapping_mul(PRIME[1]))
        .rotate_left(31)
        .wrapping_mul(PRIME[0])
}

/// XXH64 with seed 0.
pub fn xxh64(data: &[u8]) -> u64 {
    let (stripes, tail) = data.as_chunks::<32>();
    let mut h = if data.len() >= 32 {
        let mut v = [
            PRIME[0].wrapping_add(PRIME[1]),
            PRIME[1],
            0,
            0u64.wrapping_sub(PRIME[0]),
        ];
        for s in stripes {
            for (acc, lane) in v.iter_mut().zip(s.as_chunks::<8>().0) {
                *acc = round(*acc, u64::from_le_bytes(*lane));
            }
        }
        let mixed = [1, 7, 12, 18]
            .iter()
            .zip(v)
            .fold(0u64, |h, (r, v)| h.wrapping_add(v.rotate_left(*r)));
        v.iter().fold(mixed, |h, v| {
            (h ^ round(0, *v))
                .wrapping_mul(PRIME[0])
                .wrapping_add(PRIME[3])
        })
    } else {
        PRIME[4]
    };
    h = h.wrapping_add(data.len() as u64);
    let (words, mut rest) = tail.as_chunks::<8>();
    for w in words {
        h = (h ^ round(0, u64::from_le_bytes(*w)))
            .rotate_left(27)
            .wrapping_mul(PRIME[0])
            .wrapping_add(PRIME[3]);
    }
    if let Some((w, tail)) = rest.split_first_chunk::<4>() {
        h = (h ^ u64::from(u32::from_le_bytes(*w)).wrapping_mul(PRIME[0]))
            .rotate_left(23)
            .wrapping_mul(PRIME[1])
            .wrapping_add(PRIME[2]);
        rest = tail;
    }
    for &b in rest {
        h = (h ^ u64::from(b).wrapping_mul(PRIME[4]))
            .rotate_left(11)
            .wrapping_mul(PRIME[0]);
    }
    h = (h ^ (h >> 33)).wrapping_mul(PRIME[1]);
    h = (h ^ (h >> 29)).wrapping_mul(PRIME[2]);
    h ^ (h >> 32)
}

/// The ID of an imported asset (mesh, material, clip) by class and name. `copy` tells apart
/// assets of one class with the same name, in import order.
pub fn asset_id(class: &str, name: &str, copy: u32) -> i64 {
    xxh64(format!("Type:{class}->{name}{copy}").as_bytes()) as i64
}

/// The ID of a node's GameObject. `path`: names below the root joined by `/`, empty for the
/// root itself.
pub fn object_id(path: &str) -> i64 {
    asset_id("GameObject", &node_name(path), 0)
}

/// The ID of a component on a node.
pub fn component_id(path: &str, class: &str) -> i64 {
    asset_id(class, &format!("{}/{class}", node_name(path)), 0)
}

fn node_name(path: &str) -> String {
    if path.is_empty() {
        "//RootNode/root".into()
    } else {
        format!("//RootNode/root/{path}")
    }
}

/// The ID instances of a model use for the model's prefab itself.
pub const MODEL_PREFAB: i64 = 100_100_000;

#[cfg(test)]
mod tests {
    use super::*;

    /// IDs Unity 6000.0.67f1 gave to models it imported.
    #[test]
    fn ids_match_unity() {
        assert_eq!(object_id(""), 919_132_149_155_446_097);
        assert_eq!(component_id("", "Transform"), -8_679_921_383_154_817_045);
        assert_eq!(component_id("", "MeshRenderer"), -7_511_558_181_221_131_132);
        assert_eq!(object_id("Armature"), 7_036_213_049_465_896_255);
        assert_eq!(asset_id("Mesh", "Suzanne", 0), -2_222_346_464_153_789_849);
        let cubes = asset_id("AnimationClip", "Cube|CubeAction", 0);
        assert_eq!(cubes, -3_999_578_356_269_874_737);
    }
}
