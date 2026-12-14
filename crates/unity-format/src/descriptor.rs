//! VRChat world scene descriptor and spawn points
//! (`docs/protocol/vrchat-movement-avatars.md` §4).
//!
//! The descriptor is a `MonoBehaviour` (class 114) whose script is `VRCSceneDescriptor`
//! (deriving from `VRC_SceneDescriptor`). Its field set changes between SDK releases, so it is
//! **only** read through the type tree and looked up by field name (§4.2); objects without a
//! type tree are skipped rather than decoded by fixed offsets.

use crate::classes::PPtr;
use crate::loader::{LoadedBundle, ObjectRef};
use crate::scene::Scene;
use crate::serialized::class_id;
use crate::value::Value;

/// `spawnOrder` (§4.2; numbering from the SDK2 source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnOrder {
    /// 0: always the first spawn.
    First,
    /// 1: round robin.
    Sequential,
    /// 2: uniformly random.
    Random,
    /// 3: demo mode (first spawn).
    Demo,
    /// Any other value.
    Other(i64),
}

impl From<i64> for SpawnOrder {
    fn from(v: i64) -> Self {
        match v {
            0 => Self::First,
            1 => Self::Sequential,
            2 => Self::Random,
            3 => Self::Demo,
            o => Self::Other(o),
        }
    }
}

/// The decoded fields of a `VRC_SceneDescriptor` that the client uses.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneDescriptor {
    /// The MonoBehaviour object.
    pub object: ObjectRef,
    /// `spawns[]`, resolved to Transforms (`None` for null or external references).
    pub spawns: Vec<Option<ObjectRef>>,
    /// `spawnRadius` (0 = exact).
    pub spawn_radius: f32,
    /// `spawnOrder`.
    pub spawn_order: SpawnOrder,
    /// `spawnOrientation` (0 Default, 1 AlignPlayerWithSpawnPoint, 2 AlignRoomWithSpawnPoint).
    pub spawn_orientation: i64,
    /// `ReferenceCamera` GameObject, when set.
    pub reference_camera: Option<ObjectRef>,
    /// `RespawnHeightY`, when present.
    pub respawn_height_y: Option<f32>,
    /// `gravity` (the SDK's snapshot of the project's `Physics.gravity`), when present and
    /// finite.
    pub gravity: Option<[f32; 3]>,
    /// `layerCollisionArr` (32 x 32 = 1024 bools, index `a * 32 + b`), when present with that
    /// length. See [`LayerCollisionMatrix::from_descriptor`] for its polarity.
    pub layer_collision_arr: Option<Vec<bool>>,
}

/// Which Unity layers collide with which: bit `b` of `rows[a]` is set when layers `a` and `b`
/// collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerCollisionMatrix {
    /// One collision mask per layer.
    pub rows: [u32; 32],
}

/// VRChat's local-player layer (`reference/notes/locomotion.md` §5).
pub const LAYER_PLAYER_LOCAL: u32 = 10;

impl LayerCollisionMatrix {
    /// Every layer collides with every layer (Unity's default matrix).
    pub const ALL: Self = Self {
        rows: [u32::MAX; 32],
    };

    /// Whether layers `a` and `b` collide (layers above 31 never do).
    pub fn collides(&self, a: u32, b: u32) -> bool {
        a < 32 && b < 32 && self.rows[a as usize] & (1 << b) != 0
    }

    /// Sets whether `a` and `b` collide, symmetrically.
    pub fn set(&mut self, a: u32, b: u32, collide: bool) {
        if a >= 32 || b >= 32 {
            return;
        }
        for (x, y) in [(a, b), (b, a)] {
            if collide {
                self.rows[x as usize] |= 1 << y;
            } else {
                self.rows[x as usize] &= !(1 << y);
            }
        }
    }

    /// The matrix from a descriptor's `layerCollisionArr` (1024 entries, index `a * 32 + b`).
    ///
    /// Whether `true` means "collides" or "ignored" is not documented
    /// (`reference/notes/locomotion.md` §4: "must be checked on a real bundle"), so the
    /// polarity is taken from entry 0: Default x Default always collides in practice, so a
    /// `true` there means `true` = collides, a `false` means `true` = ignored. An entry pair
    /// collides only when both `[a][b]` and `[b][a]` say so. `None` for any other length.
    // SPEC-GAP(locomotion.md §4): polarity and index order unconfirmed on a real `.vrcw`.
    pub fn from_descriptor(arr: &[bool]) -> Option<Self> {
        if arr.len() != 32 * 32 {
            return None;
        }
        let true_collides = arr[0];
        let mut m = Self { rows: [0; 32] };
        for a in 0..32 {
            for b in 0..32 {
                let ab = arr[a * 32 + b] == true_collides;
                let ba = arr[b * 32 + a] == true_collides;
                if ab && ba {
                    m.rows[a] |= 1 << b;
                }
            }
        }
        Some(m)
    }

    /// Fallback when a world has no matrix: Unity's all-collide default, except that the
    /// local player (layer 10, PlayerLocal) only collides with Default 0, TransparentFX 1,
    /// Ignore Raycast 2, Water 4, Interactive 8, Environment 11, Pickup 13 and the user
    /// layers 24-31, and ignores Item 3, UI 5, Player 9, PlayerLocal 10, UiMenu 12,
    /// PickupNoEnvironment 14, StereoLeft/Right 15/16, Walkthrough 17, MirrorReflection 18,
    /// InternalUI 19, HardwareObjects 20 and reserved 21-23 (`reference/notes/locomotion.md` §5,
    /// a [guess] there; VRChat's layer names are [public]).
    pub fn vrchat_fallback() -> Self {
        let mut m = Self::ALL;
        const PLAYER_LOCAL_HITS: [u32; 7] = [0, 1, 2, 4, 8, 11, 13];
        for b in 0..32 {
            let hit = PLAYER_LOCAL_HITS.contains(&b) || b >= 24;
            m.set(LAYER_PLAYER_LOCAL, b, hit);
        }
        m
    }

    /// The world's matrix from `desc` when it has a usable `layerCollisionArr`, else
    /// [`Self::vrchat_fallback`].
    pub fn for_world(desc: Option<&SceneDescriptor>) -> Self {
        desc.and_then(|d| d.layer_collision_arr.as_deref())
            .and_then(Self::from_descriptor)
            .unwrap_or_else(Self::vrchat_fallback)
    }
}

/// A spawn point in world space, Unity conventions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnPoint {
    /// World position (feet).
    pub position: [f32; 3],
    /// World rotation, quaternion `x, y, z, w`.
    pub rotation: [f32; 4],
    /// Heading of the transform's +Z in degrees, clockwise seen from above (0 = +Z).
    pub yaw_degrees: f32,
}

impl SpawnPoint {
    /// Whether the position, rotation and heading are all finite.
    pub fn is_finite(&self) -> bool {
        self.position
            .iter()
            .chain(&self.rotation)
            .all(|c| c.is_finite())
            && self.yaw_degrees.is_finite()
    }
}

/// Field names that together identify a scene descriptor's type tree (§4.2). Matching on
/// several fields keeps unrelated scripts that happen to have a `spawns` list out.
const REQUIRED_FIELDS: [&str; 3] = ["spawns", "spawnOrder", "spawnRadius"];

fn has_descriptor_fields(tree: &crate::typetree::TypeTree) -> bool {
    let nodes = tree.nodes();
    REQUIRED_FIELDS
        .iter()
        .all(|f| nodes.iter().any(|n| n.level == 1 && n.name == *f))
}

impl SceneDescriptor {
    /// Reads a descriptor from a decoded MonoBehaviour value. `None` if the fields do not
    /// match.
    pub fn from_value(bundle: &LoadedBundle, object: ObjectRef, v: &Value) -> Option<Self> {
        let spawns_v = v.get("spawns")?.as_array()?;
        let order = v.get("spawnOrder")?.as_i64()?;
        let radius = v.get("spawnRadius")?.as_f32()?;
        let resolve = |p: &Value| {
            PPtr::from_value(p)
                .ok()
                .filter(|p| !p.is_null())
                .and_then(|p| bundle.resolve(object.file, p))
        };
        Some(Self {
            object,
            spawns: spawns_v.iter().map(resolve).collect(),
            spawn_radius: if radius.is_finite() {
                radius.max(0.0)
            } else {
                0.0
            },
            spawn_order: SpawnOrder::from(order),
            spawn_orientation: v
                .get("spawnOrientation")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            reference_camera: v.get("ReferenceCamera").and_then(resolve),
            respawn_height_y: v
                .get("RespawnHeightY")
                .and_then(Value::as_f32)
                .filter(|y| y.is_finite()),
            gravity: v.get("gravity").and_then(|g| {
                let c = |k: &str| g.get(k).and_then(Value::as_f32).filter(|x| x.is_finite());
                Some([c("x")?, c("y")?, c("z")?])
            }),
            layer_collision_arr: v
                .get("layerCollisionArr")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 32 * 32)
                .and_then(|a| a.iter().map(Value::as_bool).collect()),
        })
    }

    /// World-space spawn points, in `spawns` order; unresolvable entries and transforms that
    /// are not finite (a camera placed there would draw nothing) are skipped.
    // SPEC-GAP(vrchat-movement-avatars.md §4.3): spawns in another file of the bundle resolve
    // like any PPtr; whether that occurs in real worlds is unknown.
    pub fn spawn_points(&self, scene: &Scene) -> Vec<SpawnPoint> {
        let world = scene.world_matrices();
        self.spawns
            .iter()
            .flatten()
            .filter_map(|t| scene.node_for_transform(*t))
            .map(|i| {
                let m = &world[i];
                let mut q = scene.nodes[i].local_rotation;
                let mut p = scene.nodes[i].parent;
                while let Some(pi) = p {
                    q = quat_mul(scene.nodes[pi].local_rotation, q);
                    p = scene.nodes[pi].parent;
                }
                let q = quat_normalize(q);
                // +Z of the world matrix (column 2), projected on the ground plane.
                let yaw = m[8].atan2(m[10]).to_degrees();
                SpawnPoint {
                    position: [m[12], m[13], m[14]],
                    rotation: q,
                    yaw_degrees: if yaw < 0.0 { yaw + 360.0 } else { yaw },
                }
            })
            .filter(SpawnPoint::is_finite)
            .collect()
    }

    /// The spawn index a joining player gets (ClientSim `GetSpawnPoint`, §4.3): `First`,
    /// `Demo` and unknown orders take spawn 0, `Sequential` takes `counter % len`, `Random`
    /// takes `random % len`. `None` without spawns.
    pub fn pick_spawn(&self, count: usize, counter: usize, random: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        Some(match self.spawn_order {
            SpawnOrder::Sequential => counter % count,
            SpawnOrder::Random => random % count,
            _ => 0,
        })
    }
}

/// Finds the world's scene descriptor: the first MonoBehaviour whose type tree has the
/// descriptor's fields (§4.1: there should be exactly one). MonoBehaviours without a type
/// tree, or whose type tree lacks those fields, are never decoded.
pub fn find_scene_descriptor(bundle: &LoadedBundle) -> Option<SceneDescriptor> {
    for r in bundle.objects_of_class(class_id::MONO_BEHAVIOUR) {
        let file = &bundle.files()[r.file].file;
        let Some(info) = file.object(r.path_id) else {
            continue;
        };
        if !file.type_tree(info).is_some_and(has_descriptor_fields) {
            continue;
        }
        match bundle.read_value(r) {
            Ok(v) => {
                if let Some(d) = SceneDescriptor::from_value(bundle, r, &v) {
                    return Some(d);
                }
            }
            Err(e) => tracing::warn!(?r, error = %e, "undecodable scene descriptor"),
        }
    }
    None
}

/// `VRCAvatarDescriptor.ViewPosition` (avatar-root space, Unity): the first MonoBehaviour whose
/// type tree has `ViewPosition` and `ScaleIPD` (vrchat-movement-avatars.md §3.1). Its `y` is the
/// prefab eye height that avatar scaling divides by.
pub fn find_avatar_view_position(bundle: &LoadedBundle) -> Option<[f32; 3]> {
    for r in bundle.objects_of_class(class_id::MONO_BEHAVIOUR) {
        let file = &bundle.files()[r.file].file;
        let Some(info) = file.object(r.path_id) else {
            continue;
        };
        let fields = |t: &crate::typetree::TypeTree| {
            ["ViewPosition", "ScaleIPD"]
                .iter()
                .all(|f| t.nodes().iter().any(|n| n.level == 1 && n.name == *f))
        };
        if !file.type_tree(info).is_some_and(fields) {
            continue;
        }
        let Ok(v) = bundle.read_value(r) else {
            continue;
        };
        // A look-alike script (or a non-finite value) must not hide the real descriptor.
        let Some(vp) = v.get("ViewPosition") else {
            continue;
        };
        let c = |k: &str| vp.get(k).and_then(Value::as_f32).filter(|x| x.is_finite());
        if let (Some(x), Some(y), Some(z)) = (c("x"), c("y"), c("z")) {
            return Some([x, y, z]);
        }
    }
    None
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

fn quat_normalize(q: [f32; 4]) -> [f32; 4] {
    let l = q.iter().map(|c| c * c).sum::<f32>().sqrt();
    if l > 1e-12 && l.is_finite() {
        q.map(|c| c / l)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: a spawn transform with a NaN/infinite component was returned as a spawn,
    /// putting the camera at a non-finite position.
    #[test]
    fn non_finite_spawn_points_are_recognised() {
        let ok = SpawnPoint {
            position: [1.0, 0.0, -2.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            yaw_degrees: 0.0,
        };
        assert!(ok.is_finite());
        assert!(!SpawnPoint {
            position: [f32::NAN, 0.0, 0.0],
            ..ok
        }
        .is_finite());
        assert!(!SpawnPoint {
            rotation: [0.0, f32::INFINITY, 0.0, 1.0],
            ..ok
        }
        .is_finite());
        assert!(!SpawnPoint {
            yaw_degrees: f32::NAN,
            ..ok
        }
        .is_finite());
    }

    #[test]
    fn layer_matrix_polarity_comes_from_default_x_default() {
        // `true` = collides, except Default x Walkthrough(17).
        let mut collide = vec![true; 1024];
        collide[17] = false;
        collide[17 * 32] = false;
        let m = LayerCollisionMatrix::from_descriptor(&collide).unwrap();
        assert!(m.collides(0, 0) && m.collides(10, 11));
        assert!(!m.collides(0, 17) && !m.collides(17, 0));
        // The same matrix stored as "ignored" flags.
        let ignored: Vec<bool> = collide.iter().map(|c| !c).collect();
        assert_eq!(LayerCollisionMatrix::from_descriptor(&ignored), Some(m));
        // One-sided entries do not collide; wrong lengths are rejected.
        let mut one_sided = collide.clone();
        one_sided[10 * 32 + 11] = false;
        assert!(!LayerCollisionMatrix::from_descriptor(&one_sided)
            .unwrap()
            .collides(11, 10));
        assert_eq!(LayerCollisionMatrix::from_descriptor(&[true; 32]), None);
        assert!(!m.collides(40, 0));
    }

    #[test]
    fn fallback_matrix_ignores_vrchat_pass_through_layers_for_the_local_player() {
        let m = LayerCollisionMatrix::vrchat_fallback();
        for hit in [0, 1, 2, 4, 8, 11, 13, 24, 31] {
            assert!(m.collides(LAYER_PLAYER_LOCAL, hit), "layer {hit}");
            assert!(m.collides(hit, LAYER_PLAYER_LOCAL), "symmetric {hit}");
        }
        for miss in [3, 5, 9, 10, 12, 14, 17, 18, 19, 23] {
            assert!(!m.collides(LAYER_PLAYER_LOCAL, miss), "layer {miss}");
        }
        assert!(m.collides(17, 18), "other rows keep Unity's default");
        assert_eq!(LayerCollisionMatrix::for_world(None), m);
    }
}
