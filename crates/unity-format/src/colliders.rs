//! World colliders (`BoxCollider`, `SphereCollider`, `CapsuleCollider`, `MeshCollider`), read
//! through the type tree by field name so the local player can walk on the world
//! (`reference/notes/locomotion.md` §6).
//!
//! Only what a character controller needs is extracted: the shape in the collider's local
//! space, the flags that decide whether it blocks (`m_Enabled`, `m_IsTrigger`, the GameObject's
//! active state up the hierarchy, its layer, and the Unity 2022 per-collider
//! `m_ExcludeLayers`/`m_IncludeLayers` masks). World placement comes from
//! [`Scene::world_matrices`] at the collider's node.
//!
//! ClassIDs are from Unity's public ClassID reference: `MeshCollider` 64, `BoxCollider` 65,
//! `SphereCollider` 135, `CapsuleCollider` 136 (high confidence; these numbers have been
//! stable since Unity 3/4 and are the ones AssetStudio and UnityPy use).
// SPEC-GAP(locomotion.md §6): `TerrainCollider` (154) heightmaps, `Rigidbody` (54) motion and
// animated colliders are not read; colliders are a static snapshot of the serialized pose.

use crate::classes::PPtr;
use crate::loader::{LoadedBundle, ObjectRef};
use crate::scene::Scene;
use crate::serialized::class_id;
use crate::value::Value;

/// Where a `MeshCollider`'s mesh lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColliderMesh {
    /// A `Mesh` object in this bundle.
    Bundle(ObjectRef),
    /// A mesh in the engine's `unity default resources` file, by path ID (10202 Cube,
    /// 10206 Cylinder, 10207 Sphere, 10208 Capsule, 10209 Plane, 10210 Quad).
    Builtin(i64),
    /// Null, or a file this bundle does not contain.
    Missing,
}

/// A collider shape in the collider's local space (the GameObject's Transform), Unity units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColliderShape {
    /// `BoxCollider`: `m_Center`, full `m_Size`.
    Box {
        /// Centre.
        center: [f32; 3],
        /// Full extents.
        size: [f32; 3],
    },
    /// `SphereCollider`.
    Sphere {
        /// Centre.
        center: [f32; 3],
        /// Radius.
        radius: f32,
    },
    /// `CapsuleCollider`.
    Capsule {
        /// Centre.
        center: [f32; 3],
        /// Radius.
        radius: f32,
        /// Total height including both caps.
        height: f32,
        /// Axis: 0 = X, 1 = Y, 2 = Z.
        direction: u8,
    },
    /// `MeshCollider`.
    Mesh {
        /// The mesh.
        mesh: ColliderMesh,
        /// `m_Convex`.
        convex: bool,
    },
}

/// One collider component, resolved to its scene node.
#[derive(Debug, Clone, PartialEq)]
pub struct ColliderInfo {
    /// The collider component.
    pub object: ObjectRef,
    /// Scene node of its GameObject (index into [`Scene::nodes`]).
    pub node: usize,
    /// Shape in local space.
    pub shape: ColliderShape,
    /// `m_Enabled`.
    pub enabled: bool,
    /// `m_IsTrigger`: triggers never block movement.
    pub is_trigger: bool,
    /// The GameObject's layer.
    pub layer: u32,
    /// The GameObject and all its ancestors are active.
    pub active_in_hierarchy: bool,
    /// `m_ExcludeLayers.m_Bits` (Unity 2022+; 0 when absent).
    pub exclude_layers: u32,
    /// `m_IncludeLayers.m_Bits` (Unity 2022+; 0 when absent).
    pub include_layers: u32,
}

impl ColliderInfo {
    /// Enabled, active in the hierarchy and not a trigger: the collider can block a
    /// character (layer filtering is up to the caller).
    pub fn is_solid(&self) -> bool {
        self.enabled && self.active_in_hierarchy && !self.is_trigger
    }
}

/// The collider ClassIDs read by [`read_colliders`].
pub const COLLIDER_CLASSES: [i32; 4] = [
    class_id::BOX_COLLIDER,
    class_id::SPHERE_COLLIDER,
    class_id::CAPSULE_COLLIDER,
    class_id::MESH_COLLIDER,
];

fn v3(v: Option<&Value>) -> Option<[f32; 3]> {
    let v = v?;
    let c = |k: &str| v.get(k).and_then(Value::as_f32).filter(|x| x.is_finite());
    Some([c("x")?, c("y")?, c("z")?])
}

fn f32_of(v: &Value, k: &str) -> Option<f32> {
    v.get(k).and_then(Value::as_f32).filter(|x| x.is_finite())
}

fn bits(v: &Value, k: &str) -> u32 {
    let Some(m) = v.get(k) else { return 0 };
    m.get("m_Bits")
        .or(Some(m))
        .and_then(Value::as_u64)
        .map_or(0, |b| b as u32)
}

fn is_default_resources(bundle: &LoadedBundle, from: usize, p: PPtr) -> bool {
    let Some(idx) = p
        .file_id
        .checked_sub(1)
        .and_then(|i| usize::try_from(i).ok())
    else {
        return false;
    };
    let Some(ext) = bundle
        .files()
        .get(from)
        .and_then(|f| f.file.externals.get(idx))
    else {
        return false;
    };
    let name = ext.path.rsplit(['/', '\\']).next().unwrap_or(&ext.path);
    name.eq_ignore_ascii_case("unity default resources")
}

/// Decodes one collider's shape from its value. `None` when the class is not a collider or a
/// required field is missing.
pub fn collider_shape(
    bundle: &LoadedBundle,
    object: ObjectRef,
    class: i32,
    v: &Value,
) -> Option<ColliderShape> {
    let zero = [0.0; 3];
    Some(match class {
        class_id::BOX_COLLIDER => ColliderShape::Box {
            center: v3(v.get("m_Center")).unwrap_or(zero),
            size: v3(v.get("m_Size"))?,
        },
        class_id::SPHERE_COLLIDER => ColliderShape::Sphere {
            center: v3(v.get("m_Center")).unwrap_or(zero),
            radius: f32_of(v, "m_Radius")?,
        },
        class_id::CAPSULE_COLLIDER => ColliderShape::Capsule {
            center: v3(v.get("m_Center")).unwrap_or(zero),
            radius: f32_of(v, "m_Radius")?,
            height: f32_of(v, "m_Height")?,
            direction: v
                .get("m_Direction")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .clamp(0, 2) as u8,
        },
        class_id::MESH_COLLIDER => {
            let p = PPtr::from_value(v.get("m_Mesh")?).ok()?;
            let mesh = if p.is_null() {
                ColliderMesh::Missing
            } else if let Some(r) = bundle.resolve(object.file, p) {
                ColliderMesh::Bundle(r)
            } else if is_default_resources(bundle, object.file, p) {
                ColliderMesh::Builtin(p.path_id)
            } else {
                ColliderMesh::Missing
            };
            ColliderShape::Mesh {
                mesh,
                convex: v.get("m_Convex").and_then(Value::as_bool).unwrap_or(false),
            }
        }
        _ => return None,
    })
}

/// Per node: the node and all its ancestors are active, and it belongs to the scene (not to a
/// prefab asset, see [`crate::scene::SceneNode::asset`]).
pub fn active_in_hierarchy(scene: &Scene) -> Vec<bool> {
    let mut out = vec![true; scene.nodes.len()];
    for &r in &scene.roots {
        for i in scene.descendants(r) {
            let parent = scene.nodes[i].parent.is_none_or(|p| out[p]);
            out[i] = parent && scene.nodes[i].active && !scene.nodes[i].asset;
        }
    }
    out
}

/// Every collider component whose GameObject is in `scene`, in object-table order. Components
/// that fail to decode, or whose GameObject has no node, are logged and skipped.
pub fn read_colliders(bundle: &LoadedBundle, scene: &Scene) -> Vec<ColliderInfo> {
    let active = active_in_hierarchy(scene);
    let mut out = Vec::new();
    for class in COLLIDER_CLASSES {
        for r in bundle.objects_of_class(class) {
            let v = match bundle.read_value(r) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(?r, class, error = %e, "skipping undecodable collider");
                    continue;
                }
            };
            let Some(node) = v
                .get("m_GameObject")
                .and_then(|p| PPtr::from_value(p).ok())
                .and_then(|p| bundle.resolve(r.file, p))
                .and_then(|g| scene.node_for_game_object(g))
            else {
                tracing::debug!(?r, class, "collider without a scene GameObject");
                continue;
            };
            let Some(shape) = collider_shape(bundle, r, class, &v) else {
                tracing::warn!(?r, class, "collider is missing shape fields");
                continue;
            };
            out.push(ColliderInfo {
                object: r,
                node,
                shape,
                enabled: v.get("m_Enabled").and_then(Value::as_bool).unwrap_or(true),
                is_trigger: v
                    .get("m_IsTrigger")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                layer: scene.nodes[node].layer,
                active_in_hierarchy: active[node],
                exclude_layers: bits(&v, "m_ExcludeLayers"),
                include_layers: bits(&v, "m_IncludeLayers"),
            });
        }
    }
    out.sort_by_key(|c| c.object);
    out
}
