//! Synthetic test bundles, built from scratch in memory (feature `synthetic`, and this crate's
//! own tests). They contain no third-party content and exist only so loaders, the renderer
//! and the `join --render` tests can run offline; nothing here converts real assets.
//!
//! - [`world_bundle`]: a small world with a `VRC_SceneDescriptor`-shaped MonoBehaviour and two
//!   spawn points under a rotated parent ([`WORLD_SPAWNS`]), plus colliders to walk on
//!   ([`WORLD_STEP`] and friends).
//! - [`avatar_bundle`]: a T-pose figure as one `SkinnedMeshRenderer` over two bones (hips,
//!   head), in a solid color.
//! - [`lit_world_bundle`]: a lit scene in Unity 2022.3 layouts: a lightmapped floor, a shiny
//!   probe-lit cube, directional/point/spot lights, light probes, a reflection probe, fog and a
//!   procedural skybox ([`LIT_FLOOR_LIGHTMAP_SCALE_OFFSET`] and friends);
//!   [`lit_world_subtractive_bundle`] is the same scene baked in Subtractive mode.
//! - [`particle_world_bundle`]: a floor, six particle systems and four line renderers in Unity
//!   2022.3 layouts: an alpha-blended fountain, an additive fire with a texture sheet, bursts of
//!   mesh particles, fireworks with sub-emitters and trails, and camera-facing and flat lines
//!   ([`PARTICLE_SYSTEM_NAMES`], [`LINE_RENDERER_NAMES`] and friends).
//! - [`text_world_bundle`]: TextMeshPro texts in Unity 2022.3 / TMP 3.0 layouts: a 3D text and
//!   a world-space canvas of UI texts over two font assets (one a fallback) sharing a
//!   procedural distance-field atlas ([`TEXT_NAMES`] and friends).

use crate::bundle::test_build::{build as build_bundle, Comp};
use crate::classes::RendererBase;
use crate::serialized::class_id;
use crate::serialized::test_build::{build as build_file, TypeSpec};
use crate::typetree::{TypeTree, TypeTreeNode, ALIGN_BYTES};
use crate::value::test_write::write_object;
use crate::value::{Object, Value};

/// The spawn points of [`world_bundle`] in world space: `(position, yaw degrees)`.
pub const WORLD_SPAWNS: [([f32; 3], f32); 2] = [([0.0, 0.0, -4.0], 0.0), ([2.0, 0.0, -4.0], 90.0)];
/// `RespawnHeightY` of [`world_bundle`].
pub const WORLD_RESPAWN_HEIGHT: f32 = -25.0;
/// `gravity` of [`world_bundle`]'s descriptor.
pub const WORLD_GRAVITY: [f32; 3] = [0.0, -9.81, 0.0];
/// A 1 m x 1 m box, [`WORLD_STEP_HEIGHT`] tall, standing on the ground of [`world_bundle`] with
/// its centre at this point (feet level): an in-bundle convex `MeshCollider` with no renderer.
pub const WORLD_STEP: [f32; 3] = [0.0, 0.0, -7.0];
/// Height of the [`WORLD_STEP`] box.
pub const WORLD_STEP_HEIGHT: f32 = 0.25;
/// User layer of [`world_bundle`]'s "Glass" wall, which the descriptor's layer matrix makes
/// pass-through for the local player (the fallback matrix would make it solid).
pub const WORLD_GLASS_LAYER: u32 = 25;
/// Centre of the "Glass" wall (0.2 x 3 x 4 m box, layer [`WORLD_GLASS_LAYER`]).
pub const WORLD_GLASS: [f32; 3] = [6.0, 1.5, -4.0];
/// Height of the [`avatar_bundle`] figure (metres, feet at 0).
pub const AVATAR_HEIGHT: f32 = 1.72;
/// `VRCAvatarDescriptor.ViewPosition` of [`avatar_bundle`] (prefab eye position).
pub const AVATAR_VIEW_POSITION: [f32; 3] = [0.0, 1.6, 0.1];
/// The spawn point of [`lit_world_bundle`]: `(position, yaw degrees)`, 4 m in front of the cube.
pub const LIT_WORLD_SPAWNS: [([f32; 3], f32); 1] = [([0.0, 0.0, -4.0], 0.0)];
/// Centre of [`lit_world_bundle`]'s "ShinyCube" (1 m, not lightmapped: the light probes light it).
pub const LIT_CUBE_POSITION: [f32; 3] = [0.0, 0.5, 0.0];
/// `m_LightmapTilingOffset` of [`lit_world_bundle`]'s "Floor", the one renderer on lightmap 0:
/// `lightmap_uv = uv1 * xy + zw`.
pub const LIT_FLOOR_LIGHTMAP_SCALE_OFFSET: [f32; 4] = [0.5, 0.5, 0.25, 0.25];
/// Every texel of [`lit_world_bundle`]'s lightmap (8x8 RGBAHalf, linear), before half-float
/// rounding.
pub const LIT_LIGHTMAP_COLOR: [f32; 4] = [0.5, 0.4, 0.3, 1.0];
/// `2 * sqrt(pi)`: the L0 spherical-harmonics coefficient of a uniform radiance of 1.
pub const LIT_SH_L0_SCALE: f32 = 3.544_907_7;
/// Positions of [`lit_world_bundle`]'s four light probes, which form one tetrahedron.
pub const LIT_PROBE_POSITIONS: [[f32; 3]; 4] = [
    [-5.0, 0.0, -5.0],
    [5.0, 0.0, -5.0],
    [0.0, 0.0, 5.0],
    [0.0, 5.0, 0.0],
];
/// The uniform radiance every light probe of [`lit_world_bundle`] holds: L0 only, the coefficient
/// of each channel being this times [`LIT_SH_L0_SCALE`].
pub const LIT_PROBE_RADIANCE: [f32; 3] = [1.0, 0.8, 0.6];
/// The uniform radiance of [`lit_world_bundle`]'s `RenderSettings.m_AmbientProbe` (L0 only, as
/// for the probes).
pub const LIT_AMBIENT_RADIANCE: [f32; 3] = [0.2, 0.25, 0.3];
/// Linear fog (`m_FogMode` 1) color of [`lit_world_bundle`].
pub const LIT_FOG_COLOR: [f32; 4] = [0.5, 0.6, 0.7, 1.0];
/// Linear fog start and end distances (metres) of [`lit_world_bundle`].
pub const LIT_FOG_RANGE: [f32; 2] = [10.0, 200.0];
/// Euler angles (degrees; Unity applies Z, then X, then Y) of [`lit_world_bundle`]'s directional
/// light, the scene's `m_Sun`: Unity's default for a new scene.
pub const LIT_SUN_EULER: [f32; 3] = [50.0, -30.0, 0.0];
/// Centre and box size of [`lit_world_bundle`]'s reflection probe (box projection on).
pub const LIT_REFLECTION_PROBE: ([f32; 3], [f32; 3]) = ([0.0, 1.0, 0.0], [12.0, 6.0, 12.0]);
/// Color of each face of [`lit_world_bundle`]'s reflection cubemap (4x4 RGBAHalf, 3 mips, the same
/// color on every mip) in `CubemapFace` order +X, -X, +Y, -Y, +Z, -Z; exact in half floats.
pub const LIT_CUBEMAP_FACE_COLORS: [[f32; 4]; 6] = [
    [1.5, 0.75, 0.5, 1.0],
    [0.25, 0.5, 1.0, 1.0],
    [0.5, 0.75, 1.25, 1.0],
    [0.25, 0.25, 0.25, 1.0],
    [1.0, 1.0, 0.75, 1.0],
    [0.75, 0.5, 0.25, 1.0],
];
/// `_EmissionColor` of [`lit_world_bundle`]'s "Shiny" material (keywords `_EMISSION _NORMALMAP`).
pub const LIT_EMISSION_COLOR: [f32; 4] = [0.5, 0.2, 0.1, 1.0];
/// Position of [`lit_world_bundle`]'s point light.
pub const LIT_POINT_LIGHT_POSITION: [f32; 3] = [2.0, 2.0, 0.0];
/// Side of [`lit_world_bundle`]'s shadowmask (RGBA32, linear, clamped), which shares lightmap 0's
/// layout: the floor covers its middle half (see [`LIT_FLOOR_LIGHTMAP_SCALE_OFFSET`]).
pub const LIT_SHADOWMASK_SIZE: usize = 64;
/// Shadowmask channels (`m_BakingOutput.occlusionMaskChannel`) of [`lit_world_bundle`]'s two
/// mixed lights: the sun's, then the point light's. Each texel holds 255 where its floor point
/// sees the light and 0 where the cube is in the way ([`lit_shadowmask_visible`]).
pub const LIT_SHADOWMASK_CHANNELS: [usize; 2] = [0, 1];
/// How much of the sun each light probe of [`lit_world_subtractive_bundle`] sees (its probe
/// occlusion, by probe; the Shadowmask bake has the probes see it fully).
pub const LIT_SUBTRACTIVE_PROBE_SUN: [f32; 4] = [1.0, 1.0, 0.5, 1.0];
/// Color and intensity of [`lit_world_bundle`]'s two mixed lights: the sun, then the point light.
const LIT_MIXED_LIGHTS: [([f32; 3], f32); 2] = [([1.0, 0.95, 0.9], 1.2), ([1.0, 0.5, 0.2], 2.0)];
/// Range of [`lit_world_bundle`]'s point light (metres).
const LIT_POINT_LIGHT_RANGE: f32 = 6.0;

/// Whether the point (Unity space) sees [`lit_world_bundle`]'s sun (`light` 0) or point light
/// (`light` 1) past the cube: the baked visibility its shadowmask holds.
pub fn lit_shadowmask_visible(p: [f32; 3], light: usize) -> bool {
    let (d, t_max) = if light == 0 {
        // The sun shines along its forward (+Z) axis; the surface looks the other way.
        (
            rotate(euler(LIT_SUN_EULER), [0.0, 0.0, -1.0]),
            f32::INFINITY,
        )
    } else {
        (
            std::array::from_fn(|a| LIT_POINT_LIGHT_POSITION[a] - p[a]),
            1.0,
        )
    };
    // Slab test of the segment p + t d (0 <= t <= t_max) against the unit cube.
    let (mut t0, mut t1) = (0.0f32, t_max);
    for a in 0..3 {
        let (lo, hi) = (LIT_CUBE_POSITION[a] - 0.5, LIT_CUBE_POSITION[a] + 0.5);
        if d[a] == 0.0 {
            if p[a] < lo || p[a] > hi {
                return true;
            }
            continue;
        }
        let (ta, tb) = ((lo - p[a]) / d[a], (hi - p[a]) / d[a]);
        t0 = t0.max(ta.min(tb));
        t1 = t1.min(ta.max(tb));
        if t0 > t1 {
            return true;
        }
    }
    false
}

/// The lightmap texel [`lit_world_subtractive_bundle`] bakes at a floor point (Unity space):
/// [`LIT_LIGHTMAP_COLOR`] plus the direct light of both mixed lights where the point sees them
/// ([`lit_shadowmask_visible`]). Light colors are `GammaToLinear(color * intensity)`, and the
/// point light falls off as the renderer's realtime lights do: `1 / (1 + 25 r^2)` faded out
/// over the last fifth of its range (`r` the distance over the range).
pub fn lit_subtractive_lightmap_texel(p: [f32; 3]) -> [f32; 4] {
    let mut texel = LIT_LIGHTMAP_COLOR;
    for (light, &(rgb, intensity)) in LIT_MIXED_LIGHTS.iter().enumerate() {
        if !lit_shadowmask_visible(p, light) {
            continue;
        }
        // The floor faces up: N.L is the y of the unit vector towards the light.
        let (n_dot_l, attenuation) = if light == 0 {
            (rotate(euler(LIT_SUN_EULER), [0.0, 0.0, -1.0])[1], 1.0)
        } else {
            let d: [f32; 3] = std::array::from_fn(|a| LIT_POINT_LIGHT_POSITION[a] - p[a]);
            let len = d.iter().map(|c| c * c).sum::<f32>().sqrt();
            let r2 = (len / LIT_POINT_LIGHT_RANGE).powi(2);
            (
                d[1] / len,
                ((1.0 - r2) * 5.0).clamp(0.0, 1.0) / (1.0 + 25.0 * r2),
            )
        };
        for (c, v) in texel.iter_mut().zip(rgb) {
            *c += gamma_to_linear(v * intensity) * n_dot_l.max(0.0) * attenuation;
        }
    }
    texel
}

/// Unity's `Mathf.GammaToLinearSpace`: the sRGB curve up to 1, `pow(c, 2.2)` above.
fn gamma_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else if c < 1.0 {
        ((c + 0.055) / 1.055).powf(2.4)
    } else {
        c.powf(2.2)
    }
}

/// The floor point (Unity space) of texel `k` of an `n` x `n` texture in [`lit_world_bundle`]'s
/// lightmap 0 layout: lightmap UV -> UV1 (through [`LIT_FLOOR_LIGHTMAP_SCALE_OFFSET`]) -> floor,
/// u along x and v along z, rows bottom up.
fn lit_floor_point(k: usize, n: usize) -> [f32; 3] {
    let [sx, sy, ox, oy] = LIT_FLOOR_LIGHTMAP_SCALE_OFFSET;
    let uv = [(k % n) as f32, (k / n) as f32].map(|t| (t + 0.5) / n as f32);
    [
        ((uv[0] - ox) / sx) * 10.0 - 5.0,
        0.0,
        ((uv[1] - oy) / sy) * 10.0 - 5.0,
    ]
}

#[derive(Default)]
struct Tree(Vec<TypeTreeNode>);

impl Tree {
    fn n(&mut self, level: u8, t: &str, name: &str, size: i32, meta: i32) -> &mut Self {
        let index = self.0.len() as i32;
        self.0.push(TypeTreeNode {
            version: 1,
            level,
            type_flags: 0,
            type_name: t.into(),
            name: name.into(),
            byte_size: size,
            index,
            meta_flag: meta,
            ref_type_hash: 0,
        });
        self
    }
    fn pptr(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "PPtr<Object>", name, 12, 0)
            .n(l + 1, "int", "m_FileID", 4, 0)
            .n(l + 1, "SInt64", "m_PathID", 8, 0)
    }
    fn string(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "string", name, -1, ALIGN_BYTES)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
            .n(l + 2, "char", "data", 1, 0)
    }
    fn floats(&mut self, l: u8, t: &str, name: &str, comps: &[&str]) -> &mut Self {
        self.n(l, t, name, 4 * comps.len() as i32, 0);
        for c in comps {
            self.n(l + 1, "float", c, 4, 0);
        }
        self
    }
    fn vector(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "vector", name, -1, 0)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
    }
    fn map(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "map", name, -1, 0)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
            .n(l + 2, "pair", "data", -1, 0)
            .string(l + 3, "first")
    }
    /// The `Collider` base fields (Unity 2022 order) under a `type_name` root.
    fn collider(&mut self, type_name: &str) -> &mut Self {
        self.n(0, type_name, "Base", -1, 0)
            .pptr(1, "m_GameObject")
            .pptr(1, "m_Material")
            .n(1, "BitField", "m_IncludeLayers", 4, 0)
            .n(2, "unsigned int", "m_Bits", 4, 0)
            .n(1, "BitField", "m_ExcludeLayers", 4, 0)
            .n(2, "unsigned int", "m_Bits", 4, 0)
            .n(1, "int", "m_LayerOverridePriority", 4, 0)
            .n(1, "bool", "m_IsTrigger", 1, 0)
            .n(1, "bool", "m_ProvidesContacts", 1, 0)
            .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES)
    }
    fn tree(&self) -> TypeTree {
        TypeTree::from_nodes(self.0.clone()).expect("synthetic type tree")
    }
}

const GO: usize = 0;
const TR: usize = 1;
const MF: usize = 2;
const MR: usize = 3;
const MAT: usize = 4;
const TEX: usize = 5;
const MESH: usize = 6;
const SMR: usize = 7;
const DESC: usize = 8;
const PIPE: usize = 9;
const AVATAR_DESC: usize = 10;
const BOX_COL: usize = 11;
const SPHERE_COL: usize = 12;
const CAPSULE_COL: usize = 13;
const MESH_COL: usize = 14;

/// `(class id, tree)` in the index order of the constants above.
fn trees() -> Vec<(i32, TypeTree)> {
    let mut go = Tree::default();
    go.n(0, "GameObject", "Base", -1, 0)
        .vector(1, "m_Component")
        .n(3, "ComponentPair", "data", 12, 0)
        .pptr(4, "component")
        .n(1, "unsigned int", "m_Layer", 4, 0)
        .string(1, "m_Name")
        .n(1, "UInt16", "m_Tag", 2, 0)
        .n(1, "bool", "m_IsActive", 1, ALIGN_BYTES);
    let mut tr = Tree::default();
    tr.n(0, "Transform", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .floats(1, "Quaternionf", "m_LocalRotation", &["x", "y", "z", "w"])
        .floats(1, "Vector3f", "m_LocalPosition", &["x", "y", "z"])
        .floats(1, "Vector3f", "m_LocalScale", &["x", "y", "z"])
        .vector(1, "m_Children")
        .pptr(3, "data")
        .pptr(1, "m_Father");
    let mut mf = Tree::default();
    mf.n(0, "MeshFilter", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .pptr(1, "m_Mesh");
    let mut mr = Tree::default();
    mr.n(0, "MeshRenderer", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES)
        .vector(1, "m_Materials")
        .pptr(3, "data");
    let mut mat = Tree::default();
    mat.n(0, "Material", "Base", -1, 0)
        .string(1, "m_Name")
        .pptr(1, "m_Shader")
        .n(1, "UnityPropertySheet", "m_SavedProperties", -1, 0)
        .map(2, "m_TexEnvs")
        .n(5, "UnityTexEnv", "second", -1, 0)
        .pptr(6, "m_Texture")
        .floats(6, "Vector2f", "m_Scale", &["x", "y"])
        .floats(6, "Vector2f", "m_Offset", &["x", "y"])
        .map(2, "m_Floats")
        .n(5, "float", "second", 4, 0)
        .map(2, "m_Colors")
        .floats(5, "ColorRGBA", "second", &["r", "g", "b", "a"]);
    let mut tex = Tree::default();
    tex.n(0, "Texture2D", "Base", -1, 0)
        .string(1, "m_Name")
        .n(1, "int", "m_Width", 4, 0)
        .n(1, "int", "m_Height", 4, 0)
        .n(1, "int", "m_TextureFormat", 4, 0)
        .n(1, "int", "m_MipCount", 4, 0)
        .n(1, "TypelessData", "image data", -1, ALIGN_BYTES)
        .n(2, "int", "size", 4, 0)
        .n(2, "UInt8", "data", 1, 0);
    let mut mesh = Tree::default();
    mesh.n(0, "Mesh", "Base", -1, 0)
        .string(1, "m_Name")
        .vector(1, "m_SubMeshes")
        .n(3, "SubMesh", "data", -1, 0)
        .n(4, "unsigned int", "firstByte", 4, 0)
        .n(4, "unsigned int", "indexCount", 4, 0)
        .n(4, "int", "topology", 4, 0)
        .n(4, "unsigned int", "baseVertex", 4, 0)
        .n(4, "unsigned int", "firstVertex", 4, 0)
        .n(4, "unsigned int", "vertexCount", 4, 0)
        .vector(1, "m_BindPose");
    let names: Vec<String> = (0..4)
        .flat_map(|c| (0..4).map(move |r| format!("e{r}{c}")))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    mesh.floats(3, "Matrix4x4f", "data", &names)
        .n(1, "UInt8", "m_MeshCompression", 1, ALIGN_BYTES)
        .n(1, "int", "m_IndexFormat", 4, 0)
        .vector(1, "m_IndexBuffer")
        .n(3, "UInt8", "data", 1, 0)
        .n(1, "VertexData", "m_VertexData", -1, 0)
        .n(2, "unsigned int", "m_VertexCount", 4, 0)
        .vector(2, "m_Channels")
        .n(4, "ChannelInfo", "data", 4, 0)
        .n(5, "UInt8", "stream", 1, 0)
        .n(5, "UInt8", "offset", 1, 0)
        .n(5, "UInt8", "format", 1, 0)
        .n(5, "UInt8", "dimension", 1, 0)
        .n(2, "TypelessData", "m_DataSize", -1, ALIGN_BYTES)
        .n(3, "int", "size", 4, 0)
        .n(3, "UInt8", "data", 1, 0);
    let mut smr = Tree::default();
    smr.n(0, "SkinnedMeshRenderer", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES)
        .vector(1, "m_Materials")
        .pptr(3, "data")
        .pptr(1, "m_Mesh")
        .vector(1, "m_Bones")
        .pptr(3, "data")
        .pptr(1, "m_RootBone");
    let mut desc = Tree::default();
    desc.n(0, "MonoBehaviour", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_Script")
        .string(1, "m_Name")
        .vector(1, "spawns")
        .pptr(3, "data")
        .n(1, "float", "spawnRadius", 4, 0)
        .n(1, "int", "spawnOrder", 4, 0)
        .n(1, "int", "spawnOrientation", 4, 0)
        .pptr(1, "ReferenceCamera")
        .n(1, "float", "RespawnHeightY", 4, 0)
        .n(1, "int", "ObjectBehaviourAtRespawnHeight", 4, 0)
        .n(1, "UInt8", "ForbidUserPortals", 1, ALIGN_BYTES)
        .floats(1, "Vector3f", "gravity", &["x", "y", "z"])
        .vector(1, "layerCollisionArr")
        .n(3, "bool", "data", 1, 0);
    // An unrelated script on the same GameObject (§4.1 `PipelineManager`), which must not be
    // mistaken for the descriptor.
    let mut pipe = Tree::default();
    pipe.n(0, "MonoBehaviour", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_Script")
        .string(1, "m_Name")
        .string(1, "blueprintId")
        .n(1, "int", "contentType", 4, 0);
    let mut avd = Tree::default();
    avd.n(0, "MonoBehaviour", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_Script")
        .string(1, "m_Name")
        .string(1, "Name")
        .floats(1, "Vector3f", "ViewPosition", &["x", "y", "z"])
        .n(1, "UInt8", "ScaleIPD", 1, ALIGN_BYTES);
    let mut boxc = Tree::default();
    boxc.collider("BoxCollider")
        .floats(1, "Vector3f", "m_Size", &["x", "y", "z"])
        .floats(1, "Vector3f", "m_Center", &["x", "y", "z"]);
    let mut sphc = Tree::default();
    sphc.collider("SphereCollider")
        .n(1, "float", "m_Radius", 4, 0)
        .floats(1, "Vector3f", "m_Center", &["x", "y", "z"]);
    let mut capc = Tree::default();
    capc.collider("CapsuleCollider")
        .n(1, "float", "m_Radius", 4, 0)
        .n(1, "float", "m_Height", 4, 0)
        .n(1, "int", "m_Direction", 4, 0)
        .floats(1, "Vector3f", "m_Center", &["x", "y", "z"]);
    let mut meshc = Tree::default();
    meshc
        .collider("MeshCollider")
        .n(1, "bool", "m_Convex", 1, ALIGN_BYTES)
        .n(1, "int", "m_CookingOptions", 4, 0)
        .pptr(1, "m_Mesh");
    vec![
        (1, go.tree()),
        (4, tr.tree()),
        (33, mf.tree()),
        (23, mr.tree()),
        (21, mat.tree()),
        (28, tex.tree()),
        (43, mesh.tree()),
        (137, smr.tree()),
        (114, desc.tree()),
        (114, pipe.tree()),
        (114, avd.tree()),
        (65, boxc.tree()),
        (135, sphc.tree()),
        (136, capc.tree()),
        (64, meshc.tree()),
    ]
}

fn obj(t: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Object(Object {
        type_name: t.into(),
        fields: fields.into_iter().map(|(n, v)| (n.into(), v)).collect(),
    })
}
fn pptr(file_id: i32, path_id: i64) -> Value {
    obj(
        "PPtr",
        vec![
            ("m_FileID", Value::Int(file_id.into())),
            ("m_PathID", Value::Int(path_id)),
        ],
    )
}
fn v3(p: [f32; 3]) -> Value {
    obj(
        "Vector3f",
        vec![("x", f(p[0])), ("y", f(p[1])), ("z", f(p[2]))],
    )
}
fn s(x: &str) -> Value {
    Value::String(x.into())
}
fn f(x: f32) -> Value {
    Value::Float(x)
}
fn u(x: u64) -> Value {
    Value::UInt(x)
}
fn yaw(deg: f32) -> Value {
    let h = deg.to_radians() * 0.5;
    obj(
        "Quaternionf",
        vec![
            ("x", f(0.0)),
            ("y", f(h.sin())),
            ("z", f(0.0)),
            ("w", f(h.cos())),
        ],
    )
}
fn comp(p: i64) -> Value {
    obj("ComponentPair", vec![("component", pptr(0, p))])
}
fn game_object(name: &str, components: &[i64]) -> Value {
    game_object_on(name, components, 0, true)
}
fn game_object_on(name: &str, components: &[i64], layer: u32, active: bool) -> Value {
    obj(
        "GameObject",
        vec![
            (
                "m_Component",
                Value::Array(components.iter().map(|c| comp(*c)).collect()),
            ),
            ("m_Layer", u(layer.into())),
            ("m_Name", s(name)),
            ("m_Tag", u(0)),
            ("m_IsActive", Value::Bool(active)),
        ],
    )
}
/// The `Collider` base fields followed by `shape`.
fn collider(
    type_name: &str,
    go: i64,
    enabled: bool,
    trigger: bool,
    shape: Vec<(&str, Value)>,
) -> Value {
    let bits = |b: u64| obj("BitField", vec![("m_Bits", u(b))]);
    let mut fields = vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Material", pptr(0, 0)),
        ("m_IncludeLayers", bits(0)),
        ("m_ExcludeLayers", bits(0)),
        ("m_LayerOverridePriority", Value::Int(0)),
        ("m_IsTrigger", Value::Bool(trigger)),
        ("m_ProvidesContacts", Value::Bool(false)),
        ("m_Enabled", Value::Bool(enabled)),
    ];
    fields.extend(shape);
    obj(type_name, fields)
}
fn box_collider(go: i64, enabled: bool, size: [f32; 3], center: [f32; 3]) -> Value {
    collider(
        "BoxCollider",
        go,
        enabled,
        false,
        vec![("m_Size", v3(size)), ("m_Center", v3(center))],
    )
}
/// A positions-only box mesh from `min` to `max` (8 vertices, 12 triangles, 16-bit indices).
fn box_mesh(name: &str, min: [f32; 3], max: [f32; 3]) -> Value {
    let mut data = Vec::new();
    for i in 0..8 {
        let p = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        for c in p {
            data.extend_from_slice(&c.to_le_bytes());
        }
    }
    let idx: [u16; 36] = [
        0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6,
        1, 3, 5, 3, 7, 5,
    ];
    let ib: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
    let chan = |dim: u64| {
        obj(
            "ChannelInfo",
            vec![
                ("stream", u(0)),
                ("offset", u(0)),
                ("format", u(0)),
                ("dimension", u(dim)),
            ],
        )
    };
    let mut chans = vec![chan(0); 14];
    chans[0] = chan(3);
    let submesh = obj(
        "SubMesh",
        vec![
            ("firstByte", u(0)),
            ("indexCount", u(36)),
            ("topology", Value::Int(0)),
            ("baseVertex", u(0)),
            ("firstVertex", u(0)),
            ("vertexCount", u(8)),
        ],
    );
    obj(
        "Mesh",
        vec![
            ("m_Name", s(name)),
            ("m_SubMeshes", Value::Array(vec![submesh])),
            ("m_BindPose", Value::Array(vec![])),
            ("m_MeshCompression", u(0)),
            ("m_IndexFormat", Value::Int(0)),
            ("m_IndexBuffer", Value::Bytes(ib)),
            (
                "m_VertexData",
                obj(
                    "VertexData",
                    vec![
                        ("m_VertexCount", u(8)),
                        ("m_Channels", Value::Array(chans)),
                        ("m_DataSize", Value::Bytes(data)),
                    ],
                ),
            ),
        ],
    )
}
/// [`world_bundle`]'s `layerCollisionArr` (`true` = collides): Unity's default with VRChat's
/// local-player row from [`crate::LayerCollisionMatrix::vrchat_fallback`], plus PlayerLocal x
/// [`WORLD_GLASS_LAYER`] ignored.
fn layer_collision_arr() -> Vec<Value> {
    let mut m = crate::LayerCollisionMatrix::vrchat_fallback();
    m.set(crate::LAYER_PLAYER_LOCAL, WORLD_GLASS_LAYER, false);
    (0..32 * 32)
        .map(|i| Value::Bool(m.collides(i / 32, i % 32)))
        .collect()
}
fn transform(
    go: i64,
    pos: [f32; 3],
    yaw_deg: f32,
    scale: [f32; 3],
    children: &[i64],
    father: i64,
) -> Value {
    obj(
        "Transform",
        vec![
            ("m_GameObject", pptr(0, go)),
            ("m_LocalRotation", yaw(yaw_deg)),
            ("m_LocalPosition", v3(pos)),
            ("m_LocalScale", v3(scale)),
            (
                "m_Children",
                Value::Array(children.iter().map(|c| pptr(0, *c)).collect()),
            ),
            ("m_Father", pptr(0, father)),
        ],
    )
}
fn material(name: &str, tex: Option<i64>, rgb: [f32; 3], tiling: f32) -> Value {
    let envs = match tex {
        Some(id) => vec![(
            s("_MainTex"),
            obj(
                "UnityTexEnv",
                vec![
                    ("m_Texture", pptr(0, id)),
                    (
                        "m_Scale",
                        obj("Vector2f", vec![("x", f(tiling)), ("y", f(tiling))]),
                    ),
                    (
                        "m_Offset",
                        obj("Vector2f", vec![("x", f(0.0)), ("y", f(0.0))]),
                    ),
                ],
            ),
        )],
        None => vec![],
    };
    let color = obj(
        "ColorRGBA",
        vec![
            ("r", f(rgb[0])),
            ("g", f(rgb[1])),
            ("b", f(rgb[2])),
            ("a", f(1.0)),
        ],
    );
    obj(
        "Material",
        vec![
            ("m_Name", s(name)),
            ("m_Shader", pptr(1, 46)),
            (
                "m_SavedProperties",
                obj(
                    "UnityPropertySheet",
                    vec![
                        ("m_TexEnvs", Value::Map(envs)),
                        ("m_Floats", Value::Map(vec![(s("_Glossiness"), f(0.2))])),
                        ("m_Colors", Value::Map(vec![(s("_Color"), color)])),
                    ],
                ),
            ),
        ],
    )
}

struct Writer {
    trees: Vec<(i32, TypeTree)>,
    objects: Vec<(i64, usize, Vec<u8>)>,
}

impl Writer {
    fn new() -> Self {
        Self {
            trees: trees(),
            objects: Vec::new(),
        }
    }
    fn put(&mut self, path_id: i64, ty: usize, v: &Value) {
        let data = write_object(&self.trees[ty].1, v);
        self.objects.push((path_id, ty, data));
    }
    fn finish(self, cab: &str) -> Vec<u8> {
        let specs: Vec<TypeSpec<'_>> = self
            .trees
            .iter()
            .map(|(c, t)| TypeSpec {
                class_id: *c,
                tree: t,
            })
            .collect();
        let file = build_file(&specs, &self.objects, &["library/unity default resources"]);
        build_bundle(&[(cab, 4, &file)], Comp::Lz4, 4096, false, true)
    }
}

/// A small world: a checkered ground (built-in plane, 30 m), a red cube and a blue pillar in
/// front of the spawns, and a `VRC_SceneDescriptor`-shaped MonoBehaviour (`spawnOrder`
/// Sequential, `RespawnHeightY` [`WORLD_RESPAWN_HEIGHT`]) whose two spawns sit under a parent
/// rotated 90° (world poses in [`WORLD_SPAWNS`]).
pub fn world_bundle() -> Vec<u8> {
    let mut w = Writer::new();
    // Each renderable also has the collider Unity gives that primitive, at `base + 4`.
    let renderable = |w: &mut Writer,
                      base: i64,
                      name: &str,
                      pos: [f32; 3],
                      yaw_deg: f32,
                      scale: [f32; 3],
                      builtin: i64,
                      mat: i64| {
        w.put(
            base,
            GO,
            &game_object(name, &[base + 1, base + 2, base + 3, base + 4]),
        );
        w.put(base + 1, TR, &transform(base, pos, yaw_deg, scale, &[], 0));
        w.put(
            base + 2,
            MF,
            &obj(
                "MeshFilter",
                vec![
                    ("m_GameObject", pptr(0, base)),
                    ("m_Mesh", pptr(1, builtin)),
                ],
            ),
        );
        w.put(
            base + 3,
            MR,
            &obj(
                "MeshRenderer",
                vec![
                    ("m_GameObject", pptr(0, base)),
                    ("m_Enabled", Value::Bool(true)),
                    ("m_Materials", Value::Array(vec![pptr(0, mat)])),
                ],
            ),
        );
    };
    renderable(
        &mut w,
        10,
        "Ground",
        [0.0, 0.0, 0.0],
        0.0,
        [3.0, 1.0, 3.0],
        10209,
        40,
    );
    renderable(
        &mut w,
        20,
        "RedCube",
        [2.5, 0.5, 6.0],
        30.0,
        [1.0, 1.0, 1.0],
        10202,
        41,
    );
    renderable(
        &mut w,
        30,
        "BluePillar",
        [-3.0, 1.5, 7.0],
        0.0,
        [0.8, 3.0, 0.8],
        10202,
        42,
    );
    // Plane: MeshCollider on the built-in plane mesh; cube: BoxCollider; the pillar: a Y
    // capsule (radius 0.5 and height 1 in local space, scaled by 0.8 x 3).
    let mesh_collider = |go: i64, convex: bool, mesh: Value| {
        collider(
            "MeshCollider",
            go,
            true,
            false,
            vec![
                ("m_Convex", Value::Bool(convex)),
                ("m_CookingOptions", Value::Int(30)),
                ("m_Mesh", mesh),
            ],
        )
    };
    w.put(14, MESH_COL, &mesh_collider(10, false, pptr(1, 10209)));
    w.put(24, BOX_COL, &box_collider(20, true, [1.0; 3], [0.0; 3]));
    let capsule = vec![
        ("m_Radius", f(0.5)),
        ("m_Height", f(1.0)),
        ("m_Direction", Value::Int(1)),
        ("m_Center", v3([0.0; 3])),
    ];
    w.put(
        34,
        CAPSULE_COL,
        &collider("CapsuleCollider", 30, true, false, capsule),
    );
    // Collision-only objects (no renderer): a step with an in-bundle convex mesh, a trigger,
    // a disabled wall, a wall under an inactive parent, a Walkthrough (17) curtain and a
    // "Glass" wall on a user layer that the descriptor's matrix lets the player through.
    w.put(100, GO, &game_object("Step", &[101, 102]));
    w.put(101, TR, &transform(100, WORLD_STEP, 0.0, [1.0; 3], &[], 0));
    w.put(102, MESH_COL, &mesh_collider(100, true, pptr(0, 103)));
    w.put(
        103,
        MESH,
        &box_mesh(
            "StepCollision",
            [-0.5, 0.0, -0.5],
            [0.5, WORLD_STEP_HEIGHT, 0.5],
        ),
    );
    w.put(110, GO, &game_object("Trigger", &[111, 112]));
    w.put(
        111,
        TR,
        &transform(110, [0.0, 1.0, -2.0], 0.0, [1.0; 3], &[], 0),
    );
    let sphere = vec![("m_Radius", f(1.0)), ("m_Center", v3([0.0; 3]))];
    w.put(
        112,
        SPHERE_COL,
        &collider("SphereCollider", 110, true, true, sphere),
    );
    w.put(120, GO, &game_object("DisabledWall", &[121, 122]));
    w.put(
        121,
        TR,
        &transform(120, [-6.0, 1.5, -4.0], 0.0, [1.0; 3], &[], 0),
    );
    w.put(
        122,
        BOX_COL,
        &box_collider(120, false, [0.2, 3.0, 4.0], [0.0; 3]),
    );
    w.put(130, GO, &game_object_on("Hidden", &[131], 0, false));
    w.put(131, TR, &transform(130, [0.0; 3], 0.0, [1.0; 3], &[141], 0));
    w.put(140, GO, &game_object("HiddenWall", &[141, 142]));
    w.put(
        141,
        TR,
        &transform(140, [-8.0, 1.5, -4.0], 0.0, [1.0; 3], &[], 131),
    );
    w.put(
        142,
        BOX_COL,
        &box_collider(140, true, [0.2, 3.0, 4.0], [0.0; 3]),
    );
    w.put(150, GO, &game_object_on("Curtain", &[151, 152], 17, true));
    w.put(
        151,
        TR,
        &transform(150, [0.0, 1.5, -9.0], 0.0, [1.0; 3], &[], 0),
    );
    w.put(
        152,
        BOX_COL,
        &box_collider(150, true, [4.0, 3.0, 0.2], [0.0; 3]),
    );
    w.put(
        160,
        GO,
        &game_object_on("Glass", &[161, 162], WORLD_GLASS_LAYER, true),
    );
    w.put(161, TR, &transform(160, WORLD_GLASS, 0.0, [1.0; 3], &[], 0));
    w.put(
        162,
        BOX_COL,
        &box_collider(160, true, [0.2, 3.0, 4.0], [0.0; 3]),
    );
    w.put(
        40,
        MAT,
        &material("Ground", Some(50), [1.0, 1.0, 1.0], 15.0),
    );
    w.put(41, MAT, &material("Red", None, [0.85, 0.16, 0.12], 1.0));
    w.put(42, MAT, &material("Blue", None, [0.15, 0.35, 0.9], 1.0));
    let mut px = Vec::new();
    for y in 0..8u32 {
        for x in 0..8u32 {
            px.extend_from_slice(if (x + y) % 2 == 0 {
                &[196, 186, 160, 255]
            } else {
                &[120, 132, 118, 255]
            });
        }
    }
    w.put(
        50,
        TEX,
        &obj(
            "Texture2D",
            vec![
                ("m_Name", s("SyntheticChecker")),
                ("m_Width", Value::Int(8)),
                ("m_Height", Value::Int(8)),
                ("m_TextureFormat", Value::Int(4)),
                ("m_MipCount", Value::Int(1)),
                ("image data", Value::Bytes(px)),
            ],
        ),
    );
    // Spawns: parent at (0, 0, -4) turned 90°; Spawn0 turned back -90° (world yaw 0), Spawn1
    // 2 m along the parent's +Z (= world +X), facing world +X.
    w.put(60, GO, &game_object("Spawns", &[61]));
    w.put(
        61,
        TR,
        &transform(60, [0.0, 0.0, -4.0], 90.0, [1.0; 3], &[71, 81], 0),
    );
    w.put(70, GO, &game_object("Spawn0", &[71]));
    w.put(
        71,
        TR,
        &transform(70, [0.0, 0.0, 0.0], -90.0, [1.0; 3], &[], 61),
    );
    w.put(80, GO, &game_object("Spawn1", &[81]));
    w.put(
        81,
        TR,
        &transform(80, [0.0, 0.0, 2.0], 0.0, [1.0; 3], &[], 61),
    );
    // Descriptor GameObject: Transform, PipelineManager, VRCSceneDescriptor.
    w.put(90, GO, &game_object("VRCWorld", &[91, 92, 93]));
    w.put(91, TR, &transform(90, [0.0; 3], 0.0, [1.0; 3], &[], 0));
    w.put(
        92,
        PIPE,
        &obj(
            "MonoBehaviour",
            vec![
                ("m_GameObject", pptr(0, 90)),
                ("m_Enabled", u(1)),
                ("m_Script", pptr(0, 0)),
                ("m_Name", s("")),
                (
                    "blueprintId",
                    s("wrld_00000000-0000-0000-0000-000000000000"),
                ),
                ("contentType", Value::Int(1)),
            ],
        ),
    );
    w.put(
        93,
        DESC,
        &obj(
            "MonoBehaviour",
            vec![
                ("m_GameObject", pptr(0, 90)),
                ("m_Enabled", u(1)),
                ("m_Script", pptr(0, 0)),
                ("m_Name", s("")),
                (
                    "spawns",
                    Value::Array(vec![pptr(0, 71), pptr(0, 81), pptr(0, 0)]),
                ),
                ("spawnRadius", f(0.0)),
                ("spawnOrder", Value::Int(1)),
                ("spawnOrientation", Value::Int(0)),
                ("ReferenceCamera", pptr(0, 0)),
                ("RespawnHeightY", f(WORLD_RESPAWN_HEIGHT)),
                ("ObjectBehaviourAtRespawnHeight", Value::Int(0)),
                ("ForbidUserPortals", u(0)),
                ("gravity", v3(WORLD_GRAVITY)),
                ("layerCollisionArr", Value::Array(layer_collision_arr())),
            ],
        ),
    );
    w.finish("CAB-synthetic-spawn-world")
}

/// An axis-aligned box as 24 vertices (flat normals) and 36 indices, all bound to `bone`,
/// in Unity (left-handed) space with clockwise front faces.
fn push_box(
    min: [f32; 3],
    max: [f32; 3],
    bone: f32,
    verts: &mut Vec<[f32; 7]>,
    idx: &mut Vec<u16>,
) {
    // (normal, four corners counter-clockwise seen from outside in a right-handed view, which
    // is clockwise in Unity's left-handed space after the Z mirror the renderer applies).
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1.0, 0.0, 0.0],
            [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [x0, y0, z0]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
        ),
        (
            [0.0, 0.0, 1.0],
            [[x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [x0, y0, z1]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
        ),
    ];
    for (n, corners) in faces {
        let base = verts.len() as u16;
        for c in corners {
            verts.push([c[0], c[1], c[2], n[0], n[1], n[2], bone]);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// A synthetic avatar: GameObject `SyntheticAvatar` at the origin with an `Armature` of two
/// bones (`Hips` at 0.95 m, `Head` at 1.45 m) and a `Body` SkinnedMeshRenderer: legs, torso
/// and T-pose arms on the hips, a head cube on the head, [`AVATAR_HEIGHT`] tall, in `rgb`.
/// Bind poses are the inverse bone world matrices, so the serialized pose is the T-pose.
pub fn avatar_bundle(rgb: [f32; 3]) -> Vec<u8> {
    let mut verts = Vec::new();
    let mut idx = Vec::new();
    push_box(
        [-0.2, 0.0, -0.1],
        [-0.04, 0.85, 0.1],
        0.0,
        &mut verts,
        &mut idx,
    );
    push_box(
        [0.04, 0.0, -0.1],
        [0.2, 0.85, 0.1],
        0.0,
        &mut verts,
        &mut idx,
    );
    push_box(
        [-0.24, 0.85, -0.13],
        [0.24, 1.42, 0.13],
        0.0,
        &mut verts,
        &mut idx,
    );
    push_box(
        [-0.8, 1.28, -0.06],
        [0.8, 1.4, 0.06],
        0.0,
        &mut verts,
        &mut idx,
    );
    push_box(
        [-0.15, 1.44, -0.15],
        [0.15, AVATAR_HEIGHT, 0.15],
        1.0,
        &mut verts,
        &mut idx,
    );
    let mut data = Vec::new();
    for v in &verts {
        for c in v {
            data.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut ib = Vec::new();
    for i in &idx {
        ib.extend_from_slice(&i.to_le_bytes());
    }
    let chan = |stream: u64, offset: u64, format: u64, dim: u64| {
        obj(
            "ChannelInfo",
            vec![
                ("stream", u(stream)),
                ("offset", u(offset)),
                ("format", u(format)),
                ("dimension", u(dim)),
            ],
        )
    };
    let mut chans = vec![chan(0, 0, 0, 0); 14];
    chans[0] = chan(0, 0, 0, 3);
    chans[1] = chan(0, 12, 0, 3);
    // Blend indices as one float32 per vertex; weights omitted (= 1.0 on that bone).
    chans[13] = chan(0, 24, 0, 1);
    let translation = |t: [f32; 3]| {
        let mut m = [0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        m[12] = t[0];
        m[13] = t[1];
        m[14] = t[2];
        let names: Vec<String> = (0..4)
            .flat_map(|c| (0..4).map(move |r| format!("e{r}{c}")))
            .collect();
        Value::Object(Object {
            type_name: "Matrix4x4f".into(),
            fields: names.into_iter().zip(m).map(|(n, x)| (n, f(x))).collect(),
        })
    };
    let (hips, head) = ([0.0, 0.95, 0.0], [0.0, 1.45, 0.0]);
    let mesh = obj(
        "Mesh",
        vec![
            ("m_Name", s("SyntheticBody")),
            (
                "m_SubMeshes",
                Value::Array(vec![obj(
                    "SubMesh",
                    vec![
                        ("firstByte", u(0)),
                        ("indexCount", u(idx.len() as u64)),
                        ("topology", Value::Int(0)),
                        ("baseVertex", u(0)),
                        ("firstVertex", u(0)),
                        ("vertexCount", u(verts.len() as u64)),
                    ],
                )]),
            ),
            (
                "m_BindPose",
                Value::Array(vec![
                    translation(hips.map(|c: f32| -c)),
                    translation(head.map(|c: f32| -c)),
                ]),
            ),
            ("m_MeshCompression", u(0)),
            ("m_IndexFormat", Value::Int(0)),
            ("m_IndexBuffer", Value::Bytes(ib)),
            (
                "m_VertexData",
                obj(
                    "VertexData",
                    vec![
                        ("m_VertexCount", u(verts.len() as u64)),
                        ("m_Channels", Value::Array(chans)),
                        ("m_DataSize", Value::Bytes(data)),
                    ],
                ),
            ),
        ],
    );
    let mut w = Writer::new();
    w.put(10, GO, &game_object("SyntheticAvatar", &[11, 12]));
    w.put(
        12,
        AVATAR_DESC,
        &obj(
            "MonoBehaviour",
            vec![
                ("m_GameObject", pptr(0, 10)),
                ("m_Enabled", u(1)),
                ("m_Script", pptr(0, 0)),
                ("m_Name", s("")),
                ("Name", s("Synthetic")),
                ("ViewPosition", v3(AVATAR_VIEW_POSITION)),
                ("ScaleIPD", u(1)),
            ],
        ),
    );
    w.put(
        11,
        TR,
        &transform(10, [0.0; 3], 0.0, [1.0; 3], &[21, 51], 0),
    );
    w.put(20, GO, &game_object("Armature", &[21]));
    w.put(21, TR, &transform(20, [0.0; 3], 0.0, [1.0; 3], &[31], 11));
    w.put(30, GO, &game_object("Hips", &[31]));
    w.put(31, TR, &transform(30, hips, 0.0, [1.0; 3], &[41], 21));
    w.put(40, GO, &game_object("Head", &[41]));
    w.put(
        41,
        TR,
        &transform(40, [0.0, head[1] - hips[1], 0.0], 0.0, [1.0; 3], &[], 31),
    );
    w.put(50, GO, &game_object("Body", &[51, 52]));
    w.put(51, TR, &transform(50, [0.0; 3], 0.0, [1.0; 3], &[], 11));
    w.put(
        52,
        SMR,
        &obj(
            "SkinnedMeshRenderer",
            vec![
                ("m_GameObject", pptr(0, 50)),
                ("m_Enabled", Value::Bool(true)),
                ("m_Materials", Value::Array(vec![pptr(0, 70)])),
                ("m_Mesh", pptr(0, 60)),
                ("m_Bones", Value::Array(vec![pptr(0, 31), pptr(0, 41)])),
                ("m_RootBone", pptr(0, 31)),
            ],
        ),
    );
    w.put(60, MESH, &mesh);
    w.put(70, MAT, &material("SyntheticAvatarColor", None, rgb, 1.0));
    w.finish("CAB-synthetic-avatar")
}

// --- Lit world -----------------------------------------------------------------------------
// Everything below serves `lit_world_bundle` only; the world and avatar bundles above keep their
// own trees and helpers.

/// Builders for the Unity 2022.3 trees of [`lit_trees`].
impl Tree {
    fn color(&mut self, l: u8, name: &str) -> &mut Self {
        self.floats(l, "ColorRGBA", name, &["r", "g", "b", "a"])
    }
    fn vec3f(&mut self, l: u8, name: &str) -> &mut Self {
        self.floats(l, "Vector3f", name, &["x", "y", "z"])
    }
    fn vec4f(&mut self, l: u8, name: &str) -> &mut Self {
        self.floats(l, "Vector4f", name, &["x", "y", "z", "w"])
    }
    /// `Hash128`: sixteen `UInt8` fields `bytes[0]`..`bytes[15]`.
    fn hash128(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "Hash128", name, 16, 0);
        for i in 0..16 {
            self.n(l + 1, "UInt8", &format!("bytes[{i}]"), 1, 0);
        }
        self
    }
    /// `SphericalHarmonicsL2`: 27 floats `sh[ 0]`..`sh[26]`.
    fn sh(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "SphericalHarmonicsL2", name, 108, 0);
        for i in 0..27 {
            self.n(l + 1, "float", &format!("sh[{i:2}]"), 4, 0);
        }
        self
    }
    /// A `Matrix3x4f` or `Matrix4x4f` with fields `e00`, `e01`, ... in row order.
    fn matrix(&mut self, l: u8, t: &str, name: &str, rows: usize) -> &mut Self {
        let names: Vec<String> = (0..rows)
            .flat_map(|r| (0..4).map(move |c| format!("e{r}{c}")))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.floats(l, t, name, &names)
    }
    /// `vector<string>`.
    fn strings(&mut self, l: u8, name: &str) -> &mut Self {
        self.vector(l, name).string(l + 2, "data")
    }
    /// A `staticvector` (its array is not aligned) of `elem` items of `size` bytes.
    fn static_vector(&mut self, l: u8, name: &str, elem: &str, size: i32) -> &mut Self {
        self.n(l, "staticvector", name, -1, 0)
            .n(l + 1, "Array", "Array", -1, 0)
            .n(l + 2, "int", "size", 4, 0)
            .n(l + 2, elem, "data", size, 0)
    }
    /// The Texture2D fields (also the start of a Cubemap) under a `type_name` root.
    fn texture_fields(&mut self, type_name: &str) -> &mut Self {
        self.n(0, type_name, "Base", -1, 0)
            .string(1, "m_Name")
            .n(1, "int", "m_ForcedFallbackFormat", 4, 0)
            .n(1, "bool", "m_DownscaleFallback", 1, 0)
            .n(1, "bool", "m_IsAlphaChannelOptional", 1, ALIGN_BYTES)
            .n(1, "int", "m_Width", 4, 0)
            .n(1, "int", "m_Height", 4, 0)
            .n(1, "unsigned int", "m_CompleteImageSize", 4, 0)
            .n(1, "int", "m_MipsStripped", 4, 0)
            .n(1, "int", "m_TextureFormat", 4, 0)
            .n(1, "int", "m_MipCount", 4, 0)
            .n(1, "bool", "m_IsReadable", 1, 0)
            .n(1, "bool", "m_IsPreProcessed", 1, 0)
            .n(1, "bool", "m_IgnoreMipmapLimit", 1, ALIGN_BYTES)
            .string(1, "m_MipmapLimitGroupName")
            .n(1, "bool", "m_StreamingMipmaps", 1, ALIGN_BYTES)
            .n(1, "int", "m_StreamingMipmapsPriority", 4, ALIGN_BYTES)
            .n(1, "int", "m_ImageCount", 4, 0)
            .n(1, "int", "m_TextureDimension", 4, 0)
            .n(1, "GLTextureSettings", "m_TextureSettings", 24, 0)
            .n(2, "int", "m_FilterMode", 4, 0)
            .n(2, "int", "m_Aniso", 4, 0)
            .n(2, "float", "m_MipBias", 4, 0)
            .n(2, "int", "m_WrapU", 4, 0)
            .n(2, "int", "m_WrapV", 4, 0)
            .n(2, "int", "m_WrapW", 4, 0)
            .n(1, "int", "m_LightmapFormat", 4, 0)
            .n(1, "int", "m_ColorSpace", 4, 0)
            .vector(1, "m_PlatformBlob")
            .n(3, "UInt8", "data", 1, 0)
            .n(1, "TypelessData", "image data", -1, ALIGN_BYTES)
            .n(2, "int", "size", 4, 0)
            .n(2, "UInt8", "data", 1, 0)
            .n(1, "StreamingInfo", "m_StreamData", -1, 0)
            .n(2, "UInt64", "offset", 8, 0)
            .n(2, "unsigned int", "size", 4, 0)
            .string(2, "path")
    }
}

const L_GO: usize = 0;
const L_TR: usize = 1;
const L_MF: usize = 2;
const L_MESH: usize = 3;
const L_DESC: usize = 4;
const L_BOX_COL: usize = 5;
const L_MR: usize = 6;
const L_MAT: usize = 7;
const L_TEX: usize = 8;
const L_CUBE: usize = 9;
const L_SHADER: usize = 10;
const L_LIGHTMAP_SETTINGS: usize = 11;
const L_RENDER_SETTINGS: usize = 12;
const L_LIGHT_PROBES: usize = 13;
const L_LIGHT: usize = 14;
const L_REFLECTION_PROBE: usize = 15;

/// `(class id, tree)` of [`lit_world_bundle`] in the index order of the `L_*` constants: the
/// GameObject, Transform, MeshFilter, Mesh, descriptor and BoxCollider trees of [`trees`], then
/// the lighting-related classes with every field of their Unity 2022.3 release trees (the Shader
/// cut down to its two names).
fn lit_trees() -> Vec<(i32, TypeTree)> {
    let base = trees();
    let mut mr = Tree::default();
    mr.n(0, "MeshRenderer", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "bool", "m_Enabled", 1, 0)
        .n(1, "UInt8", "m_CastShadows", 1, 0)
        .n(1, "UInt8", "m_ReceiveShadows", 1, 0)
        .n(1, "UInt8", "m_DynamicOccludee", 1, 0)
        .n(1, "UInt8", "m_StaticShadowCaster", 1, 0)
        .n(1, "UInt8", "m_MotionVectors", 1, 0)
        .n(1, "UInt8", "m_LightProbeUsage", 1, 0)
        .n(1, "UInt8", "m_ReflectionProbeUsage", 1, 0)
        .n(1, "UInt8", "m_RayTracingMode", 1, 0)
        .n(1, "UInt8", "m_RayTraceProcedural", 1, ALIGN_BYTES)
        .n(1, "unsigned int", "m_RenderingLayerMask", 4, 0)
        .n(1, "int", "m_RendererPriority", 4, 0)
        .n(1, "UInt16", "m_LightmapIndex", 2, 0)
        .n(1, "UInt16", "m_LightmapIndexDynamic", 2, 0)
        .vec4f(1, "m_LightmapTilingOffset")
        .vec4f(1, "m_LightmapTilingOffsetDynamic")
        .vector(1, "m_Materials")
        .pptr(3, "data")
        .n(1, "StaticBatchInfo", "m_StaticBatchInfo", 4, 0)
        .n(2, "UInt16", "firstSubMesh", 2, 0)
        .n(2, "UInt16", "subMeshCount", 2, 0)
        .pptr(1, "m_StaticBatchRoot")
        .pptr(1, "m_ProbeAnchor")
        .pptr(1, "m_LightProbeVolumeOverride")
        .n(1, "int", "m_SortingLayerID", 4, 0)
        .n(1, "SInt16", "m_SortingLayer", 2, 0)
        .n(1, "SInt16", "m_SortingOrder", 2, ALIGN_BYTES)
        .pptr(1, "m_AdditionalVertexStreams")
        .pptr(1, "m_EnlightenVertexStream");
    let mut mat = Tree::default();
    mat.n(0, "Material", "Base", -1, 0)
        .string(1, "m_Name")
        .pptr(1, "m_Shader")
        .strings(1, "m_ValidKeywords")
        .strings(1, "m_InvalidKeywords")
        .n(1, "unsigned int", "m_LightmapFlags", 4, 0)
        .n(1, "bool", "m_EnableInstancingVariants", 1, 0)
        .n(1, "bool", "m_DoubleSidedGI", 1, ALIGN_BYTES)
        .n(1, "int", "m_CustomRenderQueue", 4, 0)
        .map(1, "stringTagMap")
        .string(4, "second")
        .strings(1, "disabledShaderPasses")
        .n(1, "UnityPropertySheet", "m_SavedProperties", -1, 0)
        .map(2, "m_TexEnvs")
        .n(5, "UnityTexEnv", "second", 28, 0)
        .pptr(6, "m_Texture")
        .floats(6, "Vector2f", "m_Scale", &["x", "y"])
        .floats(6, "Vector2f", "m_Offset", &["x", "y"])
        .map(2, "m_Ints")
        .n(5, "int", "second", 4, 0)
        .map(2, "m_Floats")
        .n(5, "float", "second", 4, 0)
        .map(2, "m_Colors")
        .color(5, "second")
        .vector(1, "m_BuildTextureStacks")
        .n(3, "BuildTextureStackReference", "data", -1, 0)
        .string(4, "groupName")
        .string(4, "itemName");
    let mut tex = Tree::default();
    tex.texture_fields("Texture2D");
    let mut cube = Tree::default();
    cube.texture_fields("Cubemap")
        .vector(1, "m_SourceTextures")
        .pptr(3, "data");
    let mut shader = Tree::default();
    shader
        .n(0, "Shader", "Base", -1, 0)
        .string(1, "m_Name")
        .n(1, "SerializedShader", "m_ParsedForm", -1, 0)
        .string(2, "m_Name");
    let mut lms = Tree::default();
    lms.n(0, "LightmapSettings", "Base", -1, 0)
        .n(1, "EnlightenSceneMapping", "m_EnlightenSceneMapping", -1, 0)
        .vector(2, "m_Renderers")
        .n(4, "EnlightenRendererInformation", "data", 48, 0)
        .pptr(5, "renderer")
        .vec4f(5, "dynamicLightmapSTInSystem")
        .n(5, "int", "systemId", 4, 0)
        .hash128(5, "instanceHash")
        .vector(2, "m_Systems")
        .n(4, "EnlightenSystemInformation", "data", 52, 0)
        .n(5, "unsigned int", "rendererIndex", 4, 0)
        .n(5, "unsigned int", "rendererSize", 4, 0)
        .n(5, "int", "atlasIndex", 4, 0)
        .n(5, "int", "atlasOffsetX", 4, 0)
        .n(5, "int", "atlasOffsetY", 4, 0)
        .hash128(5, "inputSystemHash")
        .hash128(5, "radiositySystemHash")
        .vector(2, "m_Probesets")
        .hash128(4, "data")
        .vector(2, "m_SystemAtlases")
        .n(4, "EnlightenSystemAtlasInformation", "data", 24, 0)
        .n(5, "int", "atlasSize", 4, 0)
        .hash128(5, "atlasHash")
        .n(5, "int", "firstSystemId", 4, 0)
        .vector(2, "m_TerrainChunks")
        .n(4, "EnlightenTerrainChunksInformation", "data", 12, 0)
        .n(5, "int", "firstSystemId", 4, 0)
        .n(5, "int", "numChunksInX", 4, 0)
        .n(5, "int", "numChunksInY", 4, 0)
        .pptr(1, "m_LightProbes")
        .vector(1, "m_Lightmaps")
        .n(3, "LightmapData", "data", 36, 0)
        .pptr(4, "m_Lightmap")
        .pptr(4, "m_DirLightmap")
        .pptr(4, "m_ShadowMask")
        .n(1, "int", "m_LightmapsMode", 4, ALIGN_BYTES)
        .n(1, "GISettings", "m_GISettings", 18, ALIGN_BYTES)
        .n(2, "float", "m_BounceScale", 4, 0)
        .n(2, "float", "m_IndirectOutputScale", 4, 0)
        .n(2, "float", "m_AlbedoBoost", 4, 0)
        .n(2, "unsigned int", "m_EnvironmentLightingMode", 4, 0)
        .n(2, "bool", "m_EnableBakedLightmaps", 1, 0)
        .n(2, "bool", "m_EnableRealtimeLightmaps", 1, ALIGN_BYTES)
        .pptr(1, "m_LightingSettings");
    let mut rs = Tree::default();
    rs.n(0, "RenderSettings", "Base", -1, 0)
        .n(1, "bool", "m_Fog", 1, ALIGN_BYTES)
        .color(1, "m_FogColor")
        .n(1, "int", "m_FogMode", 4, 0)
        .n(1, "float", "m_FogDensity", 4, 0)
        .n(1, "float", "m_LinearFogStart", 4, 0)
        .n(1, "float", "m_LinearFogEnd", 4, 0)
        .color(1, "m_AmbientSkyColor")
        .color(1, "m_AmbientEquatorColor")
        .color(1, "m_AmbientGroundColor")
        .n(1, "float", "m_AmbientIntensity", 4, 0)
        .n(1, "int", "m_AmbientMode", 4, ALIGN_BYTES)
        .color(1, "m_SubtractiveShadowColor")
        .pptr(1, "m_SkyboxMaterial")
        .n(1, "float", "m_HaloStrength", 4, 0)
        .n(1, "float", "m_FlareStrength", 4, 0)
        .n(1, "float", "m_FlareFadeSpeed", 4, 0)
        .pptr(1, "m_HaloTexture")
        .pptr(1, "m_SpotCookie")
        .n(1, "int", "m_DefaultReflectionMode", 4, 0)
        .n(1, "int", "m_DefaultReflectionResolution", 4, 0)
        .n(1, "int", "m_ReflectionBounces", 4, 0)
        .n(1, "float", "m_ReflectionIntensity", 4, 0)
        .pptr(1, "m_CustomReflection")
        .sh(1, "m_AmbientProbe")
        .pptr(1, "m_GeneratedSkyboxReflection")
        .pptr(1, "m_Sun")
        .color(1, "m_IndirectSpecularColor")
        .n(1, "bool", "m_UseRadianceAmbientProbe", 1, 0);
    let mut lp = Tree::default();
    lp.n(0, "LightProbes", "Base", -1, 0)
        .string(1, "m_Name")
        .n(1, "LightProbeData", "m_Data", -1, 0)
        .n(
            2,
            "ProbeSetTetrahedralization",
            "m_Tetrahedralization",
            -1,
            0,
        )
        .vector(3, "m_Tetrahedra")
        .n(5, "Tetrahedron", "data", 80, 0);
    for field in ["indices", "neighbors"] {
        for k in 0..4 {
            lp.n(6, "int", &format!("{field}[{k}]"), 4, 0);
        }
    }
    lp.matrix(6, "Matrix3x4f", "matrix", 3)
        .vector(3, "m_HullRays")
        .vec3f(5, "data")
        .vector(2, "m_ProbeSets")
        .n(4, "ProbeSetIndex", "data", 24, 0)
        .hash128(5, "m_Hash")
        .n(5, "int", "m_Offset", 4, 0)
        .n(5, "int", "m_Size", 4, 0)
        .vector(2, "m_Positions")
        .vec3f(4, "data")
        .n(2, "map", "m_NonTetrahedralizedProbeSetIndexMap", -1, 0)
        .n(3, "Array", "Array", -1, 0)
        .n(4, "int", "size", 4, 0)
        .n(4, "pair", "data", 20, 0)
        .hash128(5, "first")
        .n(5, "int", "second", 4, 0)
        .vector(1, "m_BakedCoefficients")
        .sh(3, "data")
        .vector(1, "m_BakedLightOcclusion")
        .n(3, "LightProbeOcclusion", "data", -1, 0)
        .static_vector(4, "m_ProbeOcclusionLightIndex", "int", 4)
        .static_vector(4, "m_Occlusion", "float", 4)
        .static_vector(4, "m_OcclusionMaskChannel", "SInt8", 1);
    let mut light = Tree::default();
    light
        .n(0, "Light", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .n(1, "int", "m_Type", 4, 0)
        .n(1, "int", "m_Shape", 4, 0)
        .color(1, "m_Color")
        .n(1, "float", "m_Intensity", 4, 0)
        .n(1, "float", "m_Range", 4, 0)
        .n(1, "float", "m_SpotAngle", 4, 0)
        .n(1, "float", "m_InnerSpotAngle", 4, 0)
        .n(1, "float", "m_CookieSize", 4, 0)
        .n(1, "ShadowSettings", "m_Shadows", 93, 0)
        .n(2, "int", "m_Type", 4, 0)
        .n(2, "int", "m_Resolution", 4, 0)
        .n(2, "int", "m_CustomResolution", 4, 0)
        .n(2, "float", "m_Strength", 4, 0)
        .n(2, "float", "m_Bias", 4, 0)
        .n(2, "float", "m_NormalBias", 4, 0)
        .n(2, "float", "m_NearPlane", 4, 0)
        .matrix(2, "Matrix4x4f", "m_CullingMatrixOverride", 4)
        .n(2, "bool", "m_UseCullingMatrixOverride", 1, ALIGN_BYTES)
        .pptr(1, "m_Cookie")
        .n(1, "bool", "m_DrawHalo", 1, ALIGN_BYTES)
        .n(1, "LightBakingOutput", "m_BakingOutput", 17, 0)
        .n(2, "int", "probeOcclusionLightIndex", 4, 0)
        .n(2, "int", "occlusionMaskChannel", 4, 0)
        .n(2, "LightmapBakeMode", "lightmapBakeMode", 8, 0)
        .n(3, "int", "lightmapBakeType", 4, 0)
        .n(3, "int", "mixedLightingMode", 4, 0)
        .n(2, "bool", "isBaked", 1, ALIGN_BYTES)
        .pptr(1, "m_Flare")
        .n(1, "int", "m_RenderMode", 4, 0)
        .n(1, "BitField", "m_CullingMask", 4, 0)
        .n(2, "unsigned int", "m_Bits", 4, 0)
        .n(1, "unsigned int", "m_RenderingLayerMask", 4, 0)
        .n(1, "int", "m_Lightmapping", 4, 0)
        .n(1, "int", "m_LightShadowCasterMode", 4, 0)
        .floats(1, "Vector2f", "m_AreaSize", &["x", "y"])
        .n(1, "float", "m_BounceIntensity", 4, 0)
        .n(1, "float", "m_ColorTemperature", 4, 0)
        .n(1, "bool", "m_UseColorTemperature", 1, ALIGN_BYTES)
        .vec4f(1, "m_BoundingSphereOverride")
        .n(1, "bool", "m_UseBoundingSphereOverride", 1, 0)
        .n(
            1,
            "bool",
            "m_UseViewFrustumForShadowCasterCull",
            1,
            ALIGN_BYTES,
        );
    let mut rp = Tree::default();
    rp.n(0, "ReflectionProbe", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .n(1, "int", "m_Type", 4, 0)
        .n(1, "int", "m_Mode", 4, 0)
        .n(1, "int", "m_RefreshMode", 4, 0)
        .n(1, "int", "m_TimeSlicingMode", 4, 0)
        .n(1, "int", "m_Resolution", 4, 0)
        .n(1, "int", "m_UpdateFrequency", 4, 0)
        .vec3f(1, "m_BoxSize")
        .vec3f(1, "m_BoxOffset")
        .n(1, "float", "m_NearClip", 4, 0)
        .n(1, "float", "m_FarClip", 4, 0)
        .n(1, "float", "m_ShadowDistance", 4, 0)
        .n(1, "unsigned int", "m_ClearFlags", 4, 0)
        .color(1, "m_BackGroundColor")
        .n(1, "BitField", "m_CullingMask", 4, 0)
        .n(2, "unsigned int", "m_Bits", 4, 0)
        .n(1, "float", "m_IntensityMultiplier", 4, 0)
        .n(1, "float", "m_BlendDistance", 4, 0)
        .n(1, "bool", "m_HDR", 1, 0)
        .n(1, "bool", "m_BoxProjection", 1, 0)
        .n(1, "bool", "m_RenderDynamicObjects", 1, 0)
        .n(1, "bool", "m_UseOcclusionCulling", 1, 0)
        .n(1, "SInt16", "m_Importance", 2, ALIGN_BYTES)
        .pptr(1, "m_CustomBakedTexture")
        .pptr(1, "m_BakedTexture");
    let mut out: Vec<(i32, TypeTree)> = [GO, TR, MF, MESH, DESC, BOX_COL]
        .iter()
        .map(|&i| base[i].clone())
        .collect();
    out.extend([
        (class_id::MESH_RENDERER, mr.tree()),
        (class_id::MATERIAL, mat.tree()),
        (class_id::TEXTURE_2D, tex.tree()),
        (class_id::CUBEMAP, cube.tree()),
        (class_id::SHADER, shader.tree()),
        (class_id::LIGHTMAP_SETTINGS, lms.tree()),
        (class_id::RENDER_SETTINGS, rs.tree()),
        (class_id::LIGHT_PROBES, lp.tree()),
        (class_id::LIGHT, light.tree()),
        (class_id::REFLECTION_PROBE, rp.tree()),
    ]);
    out
}

/// A value for node `i` of `tree` with every number zero, every flag false and every string,
/// array and map empty.
fn zero(tree: &TypeTree, i: usize) -> Value {
    let nodes = tree.nodes();
    match nodes[i].type_name.as_str() {
        "bool" => Value::Bool(false),
        "float" | "double" => Value::Float(0.0),
        "SInt8" | "short" | "SInt16" | "int" | "SInt32" | "long long" | "SInt64" => Value::Int(0),
        "string" => Value::String(String::new()),
        "TypelessData" => Value::Bytes(Vec::new()),
        "map" => Value::Map(Vec::new()),
        _ => match tree.children(i).next() {
            None => Value::UInt(0),
            Some(c) if nodes[c].type_name == "Array" => Value::Array(Vec::new()),
            Some(_) => Value::Object(Object {
                type_name: nodes[i].type_name.clone(),
                fields: tree
                    .children(i)
                    .map(|c| (nodes[c].name.clone(), zero(tree, c)))
                    .collect(),
            }),
        },
    }
}

/// `v` with each value stored at its dot-separated field path (later entries win). Synthetic
/// data only: panics on a path `v` does not have.
fn with(mut v: Value, fields: Vec<(&str, Value)>) -> Value {
    for (path, x) in fields {
        let mut cur = &mut v;
        for name in path.split('.') {
            cur = match cur {
                Value::Object(o) => o.fields.iter_mut().find(|(n, _)| n == name).map(|(_, f)| f),
                _ => None,
            }
            .unwrap_or_else(|| panic!("synthetic value has no field {path}"));
        }
        *cur = x;
    }
    v
}

impl Writer {
    /// Puts an object of type `ty` whose fields are all [`zero`] except `fields` (see [`with`]).
    fn put_fields(&mut self, path_id: i64, ty: usize, fields: Vec<(&str, Value)>) {
        let v = with(zero(&self.trees[ty].1, 0), fields);
        self.put(path_id, ty, &v);
    }
}

fn rgba(c: [f32; 4]) -> Value {
    obj(
        "ColorRGBA",
        vec![
            ("r", f(c[0])),
            ("g", f(c[1])),
            ("b", f(c[2])),
            ("a", f(c[3])),
        ],
    )
}
fn vec4(c: [f32; 4]) -> Value {
    obj(
        "Vector4f",
        vec![
            ("x", f(c[0])),
            ("y", f(c[1])),
            ("z", f(c[2])),
            ("w", f(c[3])),
        ],
    )
}

/// `v` rotated by the unit quaternion `q` (`[x, y, z, w]`).
fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let cross = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
    };
    let u = [q[0], q[1], q[2]];
    let t = cross(u, v).map(|c| 2.0 * c);
    let ut = cross(u, t);
    std::array::from_fn(|i| v[i] + q[3] * t[i] + ut[i])
}

/// Unity's `Quaternion.Euler` (degrees; rotates about Z, then X, then Y) as `[x, y, z, w]`.
fn euler(deg: [f32; 3]) -> [f32; 4] {
    let axis = |i: usize| {
        let (s, c) = (f64::from(deg[i]).to_radians() * 0.5).sin_cos();
        let mut q = [0.0, 0.0, 0.0, c];
        q[i] = s;
        q
    };
    let mul = |a: [f64; 4], b: [f64; 4]| {
        let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    };
    mul(mul(axis(1), axis(0)), axis(2)).map(|c| c as f32)
}

/// A root Transform at `pos` with rotation `q` (`[x, y, z, w]`) and unit scale.
fn transform_q(go: i64, pos: [f32; 3], q: [f32; 4]) -> Value {
    obj(
        "Transform",
        vec![
            ("m_GameObject", pptr(0, go)),
            (
                "m_LocalRotation",
                obj(
                    "Quaternionf",
                    vec![
                        ("x", f(q[0])),
                        ("y", f(q[1])),
                        ("z", f(q[2])),
                        ("w", f(q[3])),
                    ],
                ),
            ),
            ("m_LocalPosition", v3(pos)),
            ("m_LocalScale", v3([1.0; 3])),
            ("m_Children", Value::Array(vec![])),
            ("m_Father", pptr(0, 0)),
        ],
    )
}

/// IEEE 754 binary16 bits of `x`, rounded to nearest even. Values below the normal half range
/// become (signed) zero and values above it infinity; the synthetic data has neither.
fn half_bits(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = (b >> 16) & 0x8000;
    let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return sign as u16;
    }
    if exp >= 31 {
        return (sign | 0x7C00) as u16;
    }
    let mant = b & 0x7F_FFFF;
    let mut h = sign | ((exp as u32) << 10) | (mant >> 13);
    let rest = mant & 0x1FFF;
    if rest > 0x1000 || (rest == 0x1000 && h & 1 == 1) {
        h += 1;
    }
    h as u16
}

/// `count` RGBAHalf (format 17) texels of `rgba`.
fn half_texels(rgba: [f32; 4], count: usize) -> Vec<u8> {
    let texel: Vec<u8> = rgba
        .iter()
        .flat_map(|c| half_bits(*c).to_le_bytes())
        .collect();
    texel.repeat(count)
}

/// A `SphericalHarmonicsL2` holding only L0: the projection of a uniform `radiance` per channel
/// (Unity's channel-major `sh[ 0]`..`sh[26]`, coefficient 0 of each channel first).
fn sh_uniform(radiance: [f32; 3]) -> Value {
    let coeff = |k: usize| {
        if k.is_multiple_of(9) {
            radiance[k / 9] * LIT_SH_L0_SCALE
        } else {
            0.0
        }
    };
    Value::Object(Object {
        type_name: "SphericalHarmonicsL2".into(),
        fields: (0..27)
            .map(|k| (format!("sh[{k:2}]"), f(coeff(k))))
            .collect(),
    })
}

/// A `Hash128` of zeros.
fn hash128_zero() -> Value {
    Value::Object(Object {
        type_name: "Hash128".into(),
        fields: (0..16).map(|i| (format!("bytes[{i}]"), u(0))).collect(),
    })
}

/// One vertex of a [`lit_world_bundle`] mesh.
#[derive(Clone, Copy)]
struct LitVertex {
    p: [f32; 3],
    n: [f32; 3],
    t: [f32; 4],
    uv0: [f32; 2],
    uv1: [f32; 2],
}

/// Appends a quad with flat normal `n` as triangles `0 1 2` and `0 2 3` of the corners `c` (the
/// [`push_box`] winding, clockwise from the front in Unity space). The corners get UVs (0, 0),
/// (0, 1), (1, 1), (1, 0) in both UV0 and UV1, and the tangent runs along +u with the sign that
/// makes Unity's `cross(normal, tangent) * w` run along +v.
fn push_quad(n: [f32; 3], c: [[f32; 3]; 4], verts: &mut Vec<LitVertex>, idx: &mut Vec<u16>) {
    let dir = |from: [f32; 3], to: [f32; 3]| {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        d.map(|x| x / len)
    };
    let (t, b) = (dir(c[0], c[3]), dir(c[0], c[1]));
    let nxt = [
        n[1] * t[2] - n[2] * t[1],
        n[2] * t[0] - n[0] * t[2],
        n[0] * t[1] - n[1] * t[0],
    ];
    let w = if nxt[0] * b[0] + nxt[1] * b[1] + nxt[2] * b[2] >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let base = verts.len() as u16;
    for (p, uv) in c
        .into_iter()
        .zip([[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]])
    {
        verts.push(LitVertex {
            p,
            n,
            t: [t[0], t[1], t[2], w],
            uv0: uv,
            uv1: uv,
        });
    }
    idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// A mesh of `verts` (positions, normals, tangents and UV0, plus UV1 when `uv1`) interleaved in
/// one float32 stream, with 16-bit indices in one triangle-list submesh.
fn lit_mesh(name: &str, verts: &[LitVertex], idx: &[u16], uv1: bool) -> Value {
    let mut data = Vec::new();
    for v in verts {
        let uv1 = if uv1 { &v.uv1[..] } else { &[] };
        for c in v.p.iter().chain(&v.n).chain(&v.t).chain(&v.uv0).chain(uv1) {
            data.extend_from_slice(&c.to_le_bytes());
        }
    }
    let chan = |offset: u64, dim: u64| {
        obj(
            "ChannelInfo",
            vec![
                ("stream", u(0)),
                ("offset", u(offset)),
                ("format", u(0)),
                ("dimension", u(dim)),
            ],
        )
    };
    let mut chans = vec![chan(0, 0); 14];
    chans[0] = chan(0, 3);
    chans[1] = chan(12, 3);
    chans[2] = chan(24, 4);
    chans[4] = chan(40, 2);
    if uv1 {
        chans[5] = chan(48, 2);
    }
    let submesh = obj(
        "SubMesh",
        vec![
            ("firstByte", u(0)),
            ("indexCount", u(idx.len() as u64)),
            ("topology", Value::Int(0)),
            ("baseVertex", u(0)),
            ("firstVertex", u(0)),
            ("vertexCount", u(verts.len() as u64)),
        ],
    );
    obj(
        "Mesh",
        vec![
            ("m_Name", s(name)),
            ("m_SubMeshes", Value::Array(vec![submesh])),
            ("m_BindPose", Value::Array(vec![])),
            ("m_MeshCompression", u(0)),
            ("m_IndexFormat", Value::Int(0)),
            (
                "m_IndexBuffer",
                Value::Bytes(idx.iter().flat_map(|i| i.to_le_bytes()).collect()),
            ),
            (
                "m_VertexData",
                obj(
                    "VertexData",
                    vec![
                        ("m_VertexCount", u(verts.len() as u64)),
                        ("m_Channels", Value::Array(chans)),
                        ("m_DataSize", Value::Bytes(data)),
                    ],
                ),
            ),
        ],
    )
}

/// A Texture2D or Cubemap of [`lit_world_bundle`]: square, inline pixel data.
struct LitTexture<'a> {
    name: &'a str,
    size: i64,
    format: i64,
    mips: i64,
    /// 1, or 6 cubemap faces stored back to back, each with its full mip chain.
    images: usize,
    /// `m_ColorSpace`: 1 sRGB, 0 linear.
    color_space: i64,
    /// `TextureWrapMode` on every axis: 0 repeat, 1 clamp.
    wrap: i64,
    data: Vec<u8>,
}

impl LitTexture<'_> {
    fn fields(self) -> Vec<(&'static str, Value)> {
        let i = Value::Int;
        vec![
            ("m_Name", s(self.name)),
            ("m_ForcedFallbackFormat", i(4)),
            ("m_Width", i(self.size)),
            ("m_Height", i(self.size)),
            // SPEC-GAP: the size of one image (cubemap face) with its mips, as `Cubemap` reads it.
            (
                "m_CompleteImageSize",
                u((self.data.len() / self.images) as u64),
            ),
            ("m_TextureFormat", i(self.format)),
            ("m_MipCount", i(self.mips)),
            ("m_ImageCount", i(self.images as i64)),
            (
                "m_TextureDimension",
                i(if self.images == 6 { 4 } else { 2 }),
            ),
            ("m_TextureSettings.m_FilterMode", i(1)),
            ("m_TextureSettings.m_Aniso", i(1)),
            ("m_TextureSettings.m_WrapU", i(self.wrap)),
            ("m_TextureSettings.m_WrapV", i(self.wrap)),
            ("m_TextureSettings.m_WrapW", i(self.wrap)),
            // SPEC-GAP: m_LightmapFormat (TextureUsageMode) values are unconfirmed, so it stays 0
            // even on the lightmap, whose half-float format is what marks it HDR.
            ("m_ColorSpace", i(self.color_space)),
            ("image data", Value::Bytes(self.data)),
        ]
    }
}

/// [`lit_world_bundle`]'s floor albedo: a 4x4 RGBA32 checker of 2x2-texel cells, these two colors.
const LIT_FLOOR_CHECKER: [[u8; 4]; 2] = [[200, 190, 170, 255], [90, 100, 110, 255]];

/// Unity's Standard shader texture slots.
const STANDARD_TEXTURES: [&str; 9] = [
    "_BumpMap",
    "_DetailAlbedoMap",
    "_DetailMask",
    "_DetailNormalMap",
    "_EmissionMap",
    "_MainTex",
    "_MetallicGlossMap",
    "_OcclusionMap",
    "_ParallaxMap",
];
/// Unity's Standard shader float properties and their defaults (opaque mode).
const STANDARD_FLOATS: [(&str, f32); 16] = [
    ("_BumpScale", 1.0),
    ("_Cutoff", 0.5),
    ("_DetailNormalMapScale", 1.0),
    ("_DstBlend", 0.0),
    ("_GlossMapScale", 1.0),
    ("_Glossiness", 0.5),
    ("_GlossyReflections", 1.0),
    ("_Metallic", 0.0),
    ("_Mode", 0.0),
    ("_OcclusionStrength", 1.0),
    ("_Parallax", 0.02),
    ("_SmoothnessTextureChannel", 0.0),
    ("_SpecularHighlights", 1.0),
    ("_SrcBlend", 1.0),
    ("_UVSec", 0.0),
    ("_ZWrite", 1.0),
];

/// Fields of a [`lit_trees`] Material on the shader at path id `shader`: enabled `keywords`,
/// `m_LightmapFlags` (`MaterialGlobalIlluminationFlags`: 2 baked emissive, 4 emissive is black)
/// and its saved properties, texture slots given as path ids (0 = empty slot).
fn material_fields(
    name: &str,
    shader: i64,
    keywords: &[&str],
    gi_flags: u64,
    textures: &[(&str, i64)],
    floats: &[(&str, f32)],
    colors: &[(&str, [f32; 4])],
) -> Vec<(&'static str, Value)> {
    let env = |id: i64| {
        obj(
            "UnityTexEnv",
            vec![
                ("m_Texture", pptr(0, id)),
                (
                    "m_Scale",
                    obj("Vector2f", vec![("x", f(1.0)), ("y", f(1.0))]),
                ),
                (
                    "m_Offset",
                    obj("Vector2f", vec![("x", f(0.0)), ("y", f(0.0))]),
                ),
            ],
        )
    };
    vec![
        ("m_Name", s(name)),
        ("m_Shader", pptr(0, shader)),
        (
            "m_ValidKeywords",
            Value::Array(keywords.iter().map(|k| s(k)).collect()),
        ),
        ("m_LightmapFlags", u(gi_flags)),
        ("m_CustomRenderQueue", Value::Int(-1)),
        (
            "m_SavedProperties.m_TexEnvs",
            Value::Map(textures.iter().map(|&(n, id)| (s(n), env(id))).collect()),
        ),
        (
            "m_SavedProperties.m_Floats",
            Value::Map(floats.iter().map(|&(n, x)| (s(n), f(x))).collect()),
        ),
        (
            "m_SavedProperties.m_Colors",
            Value::Map(colors.iter().map(|&(n, c)| (s(n), rgba(c))).collect()),
        ),
    ]
}

/// A Standard-shader (path id 1000) material: every Standard slot and float, at its default
/// unless listed in `textures` or `floats`, plus `_Color` and `_EmissionColor`.
fn standard_material(
    name: &str,
    keywords: &[&str],
    gi_flags: u64,
    textures: &[(&str, i64)],
    floats: &[(&str, f32)],
    color: [f32; 4],
    emission: [f32; 4],
) -> Vec<(&'static str, Value)> {
    let slot = |n: &str| {
        textures
            .iter()
            .find(|(t, _)| *t == n)
            .map_or(0, |&(_, id)| id)
    };
    let value = |n: &str, d: f32| floats.iter().find(|(o, _)| *o == n).map_or(d, |&(_, x)| x);
    let textures: Vec<(&str, i64)> = STANDARD_TEXTURES.iter().map(|&n| (n, slot(n))).collect();
    let floats: Vec<(&str, f32)> = STANDARD_FLOATS
        .iter()
        .map(|&(n, d)| (n, value(n, d)))
        .collect();
    material_fields(
        name,
        1000,
        keywords,
        gi_flags,
        &textures,
        &floats,
        &[("_Color", color), ("_EmissionColor", emission)],
    )
}

/// Fields of a [`lit_trees`] MeshRenderer on `go` with one `material`: shadows cast and received,
/// light and reflection probes blended, on lightmap `lightmap_index` (0xFFFF = none) at
/// `scale_offset`.
fn renderer_fields(
    go: i64,
    material: i64,
    lightmap_index: u16,
    scale_offset: [f32; 4],
) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", Value::Bool(true)),
        ("m_CastShadows", u(1)),
        ("m_ReceiveShadows", u(1)),
        ("m_DynamicOccludee", u(1)),
        ("m_LightProbeUsage", u(1)),
        ("m_ReflectionProbeUsage", u(1)),
        ("m_RenderingLayerMask", u(1)),
        ("m_LightmapIndex", u(lightmap_index.into())),
        (
            "m_LightmapIndexDynamic",
            u(RendererBase::LIGHTMAP_NONE.into()),
        ),
        ("m_LightmapTilingOffset", vec4(scale_offset)),
        ("m_LightmapTilingOffsetDynamic", vec4([1.0, 1.0, 0.0, 0.0])),
        ("m_Materials", Value::Array(vec![pptr(0, material)])),
    ]
}

/// Fields of a [`lit_trees`] Light on `go`: `m_Type` `kind` (0 spot, 1 directional, 2 point), no
/// shadows, `LightmapBakeType` `bake_type` (4 realtime, 2 baked; baked lights are marked baked).
fn light_fields(
    go: i64,
    kind: i64,
    rgb: [f32; 3],
    intensity: f32,
    range: f32,
    bake_type: i64,
) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", u(1)),
        ("m_Type", Value::Int(kind)),
        ("m_Color", rgba([rgb[0], rgb[1], rgb[2], 1.0])),
        ("m_Intensity", f(intensity)),
        ("m_Range", f(range)),
        ("m_SpotAngle", f(30.0)),
        ("m_InnerSpotAngle", f(21.802_08)),
        ("m_CookieSize", f(10.0)),
        ("m_Shadows.m_Resolution", Value::Int(-1)),
        ("m_Shadows.m_CustomResolution", Value::Int(-1)),
        ("m_Shadows.m_Strength", f(1.0)),
        ("m_Shadows.m_Bias", f(0.05)),
        ("m_Shadows.m_NormalBias", f(0.4)),
        ("m_Shadows.m_NearPlane", f(0.2)),
        ("m_BakingOutput.probeOcclusionLightIndex", Value::Int(-1)),
        ("m_BakingOutput.occlusionMaskChannel", Value::Int(-1)),
        (
            "m_BakingOutput.lightmapBakeMode.lightmapBakeType",
            Value::Int(bake_type),
        ),
        ("m_BakingOutput.isBaked", Value::Bool(bake_type != 4)),
        ("m_CullingMask.m_Bits", u(u32::MAX.into())),
        ("m_RenderingLayerMask", u(1)),
        ("m_Lightmapping", Value::Int(bake_type)),
        (
            "m_AreaSize",
            obj("Vector2f", vec![("x", f(1.0)), ("y", f(1.0))]),
        ),
        ("m_BounceIntensity", f(1.0)),
        ("m_ColorTemperature", f(6570.0)),
        ("m_UseViewFrustumForShadowCasterCull", Value::Bool(true)),
    ]
}

/// A lit scene in Unity 2022.3 layouts (Unity space, colors as authored):
///
/// - "Floor": a 10 m x 10 m quad on y = 0 (normals up, UV0 and UV1 spanning 0..1) on lightmap 0
///   at [`LIT_FLOOR_LIGHTMAP_SCALE_OFFSET`], material "Floor" (Standard: a 4x4 sRGB RGBA32
///   checker `_MainTex` with repeat wrap, `_Metallic` 0, `_Glossiness` 0.25).
/// - "ShinyCube": a unit cube at [`LIT_CUBE_POSITION`], not lightmapped (index 0xFFFF, light probe
///   usage 1), material "Shiny" (Standard, keywords `_EMISSION _NORMALMAP`, `_Metallic` 1,
///   `_Glossiness` 0.9, a flat linear 4x4 `_BumpMap` of (128, 128, 255, 255), `_EmissionColor`
///   [`LIT_EMISSION_COLOR`]).
/// - LightmapSettings: one 8x8 RGBAHalf linear clamped lightmap of [`LIT_LIGHTMAP_COLOR`] with
///   a [`LIT_SHADOWMASK_SIZE`] shadowmask (no directional map), non-directional mode, and the
///   LightProbes: four probes at [`LIT_PROBE_POSITIONS`] forming one tetrahedron (neighbors -1,
///   zero matrix, no hull rays), each holding the L0 of [`LIT_PROBE_RADIANCE`] and seeing both
///   mixed lights.
/// - RenderSettings: linear fog ([`LIT_FOG_COLOR`], [`LIT_FOG_RANGE`]), skybox ambient with the
///   ambient probe of [`LIT_AMBIENT_RADIANCE`], a "Sky" material (Skybox/Procedural), the
///   directional light as `m_Sun`, reflection intensity 0.8, and a generated skybox reflection
///   cubemap of [`LIT_CUBEMAP_FACE_COLORS`].
/// - Lights on their own GameObjects: directional (mixed, soft shadows, intensity 1.2, rotated
///   [`LIT_SUN_EULER`]), point (mixed, hard shadows, range 6, intensity 2, at
///   [`LIT_POINT_LIGHT_POSITION`]), both in Shadowmask mode on [`LIT_SHADOWMASK_CHANNELS`], and
///   spot (baked, pointing down from (-2, 3, 0)).
/// - A box-projected reflection probe at [`LIT_REFLECTION_PROBE`] baked to the same cubemap.
/// - A scene descriptor with one spawn ([`LIT_WORLD_SPAWNS`]), and box colliders on the floor
///   and the cube.
pub fn lit_world_bundle() -> Vec<u8> {
    lit_world(false)
}

/// [`lit_world_bundle`] baked in Subtractive mode: its two mixed lights are in Subtractive
/// mode without shadowmask channels (keeping their probe occlusion indices; the probes see the
/// sun as [`LIT_SUBTRACTIVE_PROBE_SUN`] says), and lightmap 0 has no shadowmask; it is a
/// [`LIT_SHADOWMASK_SIZE`] RGBAHalf map in the shadowmask's layout that bakes the mixed lights'
/// direct light and shadows too ([`lit_subtractive_lightmap_texel`]).
pub fn lit_world_subtractive_bundle() -> Vec<u8> {
    lit_world(true)
}

fn lit_world(subtractive: bool) -> Vec<u8> {
    let mut w = Writer {
        trees: lit_trees(),
        objects: Vec::new(),
    };
    // The renderables (base, +1 Transform, +2 MeshFilter, +3 MeshRenderer, +4 BoxCollider).
    let mut renderable = |base: i64,
                          name: &str,
                          pos: [f32; 3],
                          mesh: i64,
                          renderer: Vec<(&str, Value)>,
                          collider: Value| {
        w.put(
            base,
            L_GO,
            &game_object(name, &[base + 1, base + 2, base + 3, base + 4]),
        );
        w.put(base + 1, L_TR, &transform(base, pos, 0.0, [1.0; 3], &[], 0));
        w.put(
            base + 2,
            L_MF,
            &obj(
                "MeshFilter",
                vec![("m_GameObject", pptr(0, base)), ("m_Mesh", pptr(0, mesh))],
            ),
        );
        w.put_fields(base + 3, L_MR, renderer);
        w.put(base + 4, L_BOX_COL, &collider);
    };
    renderable(
        10,
        "Floor",
        [0.0; 3],
        1300,
        renderer_fields(10, 1200, 0, LIT_FLOOR_LIGHTMAP_SCALE_OFFSET),
        box_collider(10, true, [10.0, 0.1, 10.0], [0.0, -0.05, 0.0]),
    );
    renderable(
        20,
        "ShinyCube",
        LIT_CUBE_POSITION,
        1301,
        renderer_fields(20, 1201, RendererBase::LIGHTMAP_NONE, [1.0, 1.0, 0.0, 0.0]),
        box_collider(20, true, [1.0; 3], [0.0; 3]),
    );
    let (mut verts, mut idx) = (Vec::new(), Vec::new());
    let floor = [
        [-5.0, 0.0, -5.0],
        [-5.0, 0.0, 5.0],
        [5.0, 0.0, 5.0],
        [5.0, 0.0, -5.0],
    ];
    push_quad([0.0, 1.0, 0.0], floor, &mut verts, &mut idx);
    w.put(1300, L_MESH, &lit_mesh("Floor", &verts, &idx, true));
    let (mut verts, mut idx) = (Vec::new(), Vec::new());
    let ([x0, y0, z0], [x1, y1, z1]) = ([-0.5; 3], [0.5; 3]);
    // The faces of `push_box`.
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1.0, 0.0, 0.0],
            [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [x0, y0, z0]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
        ),
        (
            [0.0, 0.0, 1.0],
            [[x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [x0, y0, z1]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
        ),
    ];
    for (n, c) in faces {
        push_quad(n, c, &mut verts, &mut idx);
    }
    w.put(1301, L_MESH, &lit_mesh("Cube", &verts, &idx, false));

    // Shaders. The loader reads the name from m_ParsedForm, so m_Name stays empty.
    for (id, name) in [(1000, "Standard"), (1001, "Skybox/Procedural")] {
        w.put_fields(id, L_SHADER, vec![("m_ParsedForm.m_Name", s(name))]);
    }
    // Materials.
    let floor = standard_material(
        "Floor",
        &[],
        4,
        &[("_MainTex", 1100)],
        &[("_Glossiness", 0.25), ("_Metallic", 0.0)],
        [1.0; 4],
        [0.0, 0.0, 0.0, 1.0],
    );
    w.put_fields(1200, L_MAT, floor);
    let shiny = standard_material(
        "Shiny",
        &["_EMISSION", "_NORMALMAP"],
        2,
        &[("_BumpMap", 1101)],
        &[("_Glossiness", 0.9), ("_Metallic", 1.0)],
        [1.0; 4],
        LIT_EMISSION_COLOR,
    );
    w.put_fields(1201, L_MAT, shiny);
    let sky_floats = [
        ("_AtmosphereThickness", 1.0),
        ("_Exposure", 1.3),
        ("_SunDisk", 2.0),
        ("_SunSize", 0.04),
        ("_SunSizeConvergence", 5.0),
    ];
    let sky_colors = [
        ("_GroundColor", [0.369, 0.349, 0.341, 1.0]),
        ("_SkyTint", [0.5, 0.5, 0.5, 1.0]),
    ];
    w.put_fields(
        1202,
        L_MAT,
        material_fields(
            "Sky",
            1001,
            &["_SUNDISK_HIGH_QUALITY"],
            4,
            &[],
            &sky_floats,
            &sky_colors,
        ),
    );
    // Textures.
    let checker: Vec<u8> = (0..16)
        .flat_map(|i| LIT_FLOOR_CHECKER[(i % 4 / 2 + i / 4 / 2) % 2])
        .collect();
    let tex = |name, size, format, mips, images, color_space, wrap, data| LitTexture {
        name,
        size,
        format,
        mips,
        images,
        color_space,
        wrap,
        data,
    };
    w.put_fields(
        1100,
        L_TEX,
        tex("FloorAlbedo", 4, 4, 1, 1, 1, 0, checker).fields(),
    );
    w.put_fields(
        1101,
        L_TEX,
        tex(
            "ShinyNormal",
            4,
            4,
            1,
            1,
            0,
            0,
            [128u8, 128, 255, 255].repeat(16),
        )
        .fields(),
    );
    // Shadowmask mode bakes indirect light only (one color here); Subtractive mode adds the
    // mixed lights' direct light and shadows, in the shadowmask's layout.
    let n = LIT_SHADOWMASK_SIZE;
    let (side, lightmap) = if subtractive {
        let texels = (0..n * n)
            .flat_map(|k| half_texels(lit_subtractive_lightmap_texel(lit_floor_point(k, n)), 1));
        (n as i64, texels.collect())
    } else {
        (8, half_texels(LIT_LIGHTMAP_COLOR, 64))
    };
    w.put_fields(
        1102,
        L_TEX,
        tex("Lightmap-0_comp_light", side, 17, 1, 1, 0, 1, lightmap).fields(),
    );
    // The shadowmask: each texel's floor point baked against both mixed lights.
    let mask: Vec<u8> = (0..n * n)
        .flat_map(|k| {
            let p = lit_floor_point(k, n);
            let mut texel = [0, 0, 0, 255];
            for (light, &channel) in LIT_SHADOWMASK_CHANNELS.iter().enumerate() {
                texel[channel] = if lit_shadowmask_visible(p, light) {
                    255
                } else {
                    0
                };
            }
            texel
        })
        .collect();
    w.put_fields(
        1104,
        L_TEX,
        tex("Lightmap-0_comp_shadowmask", n as i64, 4, 1, 1, 0, 1, mask).fields(),
    );
    // Six faces back to back, each 4x4, 2x2 and 1x1.
    let faces = LIT_CUBEMAP_FACE_COLORS
        .iter()
        .flat_map(|&c| [16, 4, 1].into_iter().flat_map(move |n| half_texels(c, n)));
    w.put_fields(
        1103,
        L_CUBE,
        tex("ReflectionProbe-0", 4, 17, 3, 6, 0, 1, faces.collect()).fields(),
    );

    // Lights, each on its own GameObject (base, +1 Transform, +2 Light).
    type Fields = Vec<(&'static str, Value)>;
    let mut light =
        |base: i64, name: &str, pos: [f32; 3], rot: [f32; 4], mut fields: Fields, extra: Fields| {
            fields.extend(extra);
            w.put(base, L_GO, &game_object(name, &[base + 1, base + 2]));
            w.put(base + 1, L_TR, &transform_q(base, pos, rot));
            w.put_fields(base + 2, L_LIGHT, fields);
        };
    // The two mixed lights bake their shadows into the shadowmask (none in Subtractive mode),
    // and their probe occlusion under the same index.
    // `MixedLightingMode`: 1 Subtractive, 2 Shadowmask.
    let mixed = |shadows: i64, channel: usize| {
        let (mode, mask) = if subtractive {
            (1, -1)
        } else {
            (2, channel as i64)
        };
        vec![
            ("m_Shadows.m_Type", Value::Int(shadows)),
            (
                "m_BakingOutput.lightmapBakeMode.mixedLightingMode",
                Value::Int(mode),
            ),
            ("m_BakingOutput.occlusionMaskChannel", Value::Int(mask)),
            (
                "m_BakingOutput.probeOcclusionLightIndex",
                Value::Int(channel as i64),
            ),
        ]
    };
    let [sun_channel, point_channel] = LIT_SHADOWMASK_CHANNELS;
    let [(sun_rgb, sun_intensity), (point_rgb, point_intensity)] = LIT_MIXED_LIGHTS;
    let sun = light_fields(30, 1, sun_rgb, sun_intensity, 10.0, 1);
    light(
        30,
        "Directional Light",
        [0.0, 3.0, 0.0],
        euler(LIT_SUN_EULER),
        sun,
        mixed(2, sun_channel),
    );
    let point = light_fields(40, 2, point_rgb, point_intensity, LIT_POINT_LIGHT_RANGE, 1);
    light(
        40,
        "Point Light",
        LIT_POINT_LIGHT_POSITION,
        [0.0, 0.0, 0.0, 1.0],
        point,
        mixed(1, point_channel),
    );
    let spot = light_fields(50, 0, [0.8, 0.9, 1.0], 3.0, 8.0, 2);
    let cone = vec![("m_SpotAngle", f(50.0)), ("m_InnerSpotAngle", f(40.0))];
    light(
        50,
        "Spot Light",
        [-2.0, 3.0, 0.0],
        euler([90.0, 0.0, 0.0]),
        spot,
        cone,
    );

    // Reflection probe.
    let (probe_pos, probe_size) = LIT_REFLECTION_PROBE;
    w.put(60, L_GO, &game_object("Reflection Probe", &[61, 62]));
    w.put(61, L_TR, &transform(60, probe_pos, 0.0, [1.0; 3], &[], 0));
    w.put_fields(
        62,
        L_REFLECTION_PROBE,
        vec![
            ("m_GameObject", pptr(0, 60)),
            ("m_Enabled", u(1)),
            ("m_Resolution", Value::Int(128)),
            ("m_BoxSize", v3(probe_size)),
            ("m_NearClip", f(0.3)),
            ("m_FarClip", f(1000.0)),
            ("m_ShadowDistance", f(100.0)),
            ("m_ClearFlags", u(1)),
            ("m_BackGroundColor", rgba([0.192, 0.302, 0.475, 0.0])),
            ("m_CullingMask.m_Bits", u(u32::MAX.into())),
            ("m_IntensityMultiplier", f(1.0)),
            ("m_BlendDistance", f(1.0)),
            ("m_HDR", Value::Bool(true)),
            ("m_BoxProjection", Value::Bool(true)),
            ("m_UseOcclusionCulling", Value::Bool(true)),
            ("m_Importance", Value::Int(1)),
            ("m_BakedTexture", pptr(0, 1103)),
        ],
    );

    // Spawn and scene descriptor.
    let (spawn, spawn_yaw) = LIT_WORLD_SPAWNS[0];
    w.put(80, L_GO, &game_object("Spawn", &[81]));
    w.put(81, L_TR, &transform(80, spawn, spawn_yaw, [1.0; 3], &[], 0));
    w.put(90, L_GO, &game_object("VRCWorld", &[91, 92]));
    w.put(91, L_TR, &transform(90, [0.0; 3], 0.0, [1.0; 3], &[], 0));
    let m = crate::LayerCollisionMatrix::vrchat_fallback();
    w.put_fields(
        92,
        L_DESC,
        vec![
            ("m_GameObject", pptr(0, 90)),
            ("m_Enabled", u(1)),
            ("spawns", Value::Array(vec![pptr(0, 81)])),
            ("RespawnHeightY", f(-100.0)),
            ("gravity", v3([0.0, -9.81, 0.0])),
            (
                "layerCollisionArr",
                Value::Array(
                    (0..32 * 32)
                        .map(|i| Value::Bool(m.collides(i / 32, i % 32)))
                        .collect(),
                ),
            ),
        ],
    );

    // Scene lighting managers.
    let shadow_mask = if subtractive { 0 } else { 1104 };
    let lightmap = obj(
        "LightmapData",
        vec![
            ("m_Lightmap", pptr(0, 1102)),
            ("m_DirLightmap", pptr(0, 0)),
            ("m_ShadowMask", pptr(0, shadow_mask)),
        ],
    );
    w.put_fields(
        2000,
        L_LIGHTMAP_SETTINGS,
        vec![
            ("m_LightProbes", pptr(0, 2002)),
            ("m_Lightmaps", Value::Array(vec![lightmap])),
            ("m_LightmapsMode", Value::Int(0)),
            ("m_GISettings.m_BounceScale", f(1.0)),
            ("m_GISettings.m_IndirectOutputScale", f(1.0)),
            ("m_GISettings.m_AlbedoBoost", f(1.0)),
            ("m_GISettings.m_EnableBakedLightmaps", Value::Bool(true)),
        ],
    );
    w.put_fields(
        2001,
        L_RENDER_SETTINGS,
        vec![
            ("m_Fog", Value::Bool(true)),
            ("m_FogColor", rgba(LIT_FOG_COLOR)),
            ("m_FogMode", Value::Int(1)),
            ("m_FogDensity", f(0.01)),
            ("m_LinearFogStart", f(LIT_FOG_RANGE[0])),
            ("m_LinearFogEnd", f(LIT_FOG_RANGE[1])),
            ("m_AmbientSkyColor", rgba([0.4, 0.5, 0.6, 1.0])),
            ("m_AmbientEquatorColor", rgba([0.3, 0.3, 0.3, 1.0])),
            ("m_AmbientGroundColor", rgba([0.2, 0.15, 0.1, 1.0])),
            ("m_AmbientIntensity", f(1.0)),
            ("m_AmbientMode", Value::Int(0)),
            ("m_SubtractiveShadowColor", rgba([0.42, 0.478, 0.627, 1.0])),
            ("m_SkyboxMaterial", pptr(0, 1202)),
            ("m_HaloStrength", f(0.5)),
            ("m_FlareStrength", f(1.0)),
            ("m_FlareFadeSpeed", f(3.0)),
            ("m_DefaultReflectionResolution", Value::Int(128)),
            ("m_ReflectionBounces", Value::Int(1)),
            ("m_ReflectionIntensity", f(0.8)),
            ("m_AmbientProbe", sh_uniform(LIT_AMBIENT_RADIANCE)),
            ("m_GeneratedSkyboxReflection", pptr(0, 1103)),
            ("m_Sun", pptr(0, 32)),
            ("m_IndirectSpecularColor", rgba([0.15, 0.2, 0.25, 1.0])),
        ],
    );
    let matrix = Value::Object(Object {
        type_name: "Matrix3x4f".into(),
        fields: (0..3)
            .flat_map(|r| (0..4).map(move |c| (format!("e{r}{c}"), f(0.0))))
            .collect(),
    });
    let tetrahedron = Value::Object(Object {
        type_name: "Tetrahedron".into(),
        fields: (0..4)
            .map(|k| (format!("indices[{k}]"), Value::Int(k)))
            .chain((0..4).map(|k| (format!("neighbors[{k}]"), Value::Int(-1))))
            .chain([("matrix".to_owned(), matrix)])
            .collect(),
    });
    let probe_set = obj(
        "ProbeSetIndex",
        vec![
            ("m_Hash", hash128_zero()),
            ("m_Offset", Value::Int(0)),
            ("m_Size", Value::Int(4)),
        ],
    );
    // Every probe sees both mixed lights (index and shadowmask channel alike, no channels in
    // Subtractive mode, where the sun is partly hidden from some); the other two slots are
    // unused.
    let [c0, c1] = LIT_SHADOWMASK_CHANNELS.map(|c| c as i64);
    let occlusion = |sun: f32| {
        let mask = if subtractive {
            vec![0xFF; 4]
        } else {
            vec![c0 as u8, c1 as u8, 0xFF, 0xFF]
        };
        obj(
            "LightProbeOcclusion",
            vec![
                (
                    "m_ProbeOcclusionLightIndex",
                    Value::Array([c0, c1, -1, -1].map(Value::Int).to_vec()),
                ),
                (
                    "m_Occlusion",
                    Value::Array([sun, 1.0, 0.0, 0.0].map(f).to_vec()),
                ),
                ("m_OcclusionMaskChannel", Value::Bytes(mask)),
            ],
        )
    };
    let sun_seen = if subtractive {
        LIT_SUBTRACTIVE_PROBE_SUN
    } else {
        [1.0; 4]
    };
    w.put_fields(
        2002,
        L_LIGHT_PROBES,
        vec![
            ("m_Name", s("LightProbes")),
            (
                "m_Data.m_Tetrahedralization.m_Tetrahedra",
                Value::Array(vec![tetrahedron]),
            ),
            ("m_Data.m_ProbeSets", Value::Array(vec![probe_set])),
            (
                "m_Data.m_Positions",
                Value::Array(LIT_PROBE_POSITIONS.iter().map(|p| v3(*p)).collect()),
            ),
            (
                "m_BakedCoefficients",
                Value::Array(vec![sh_uniform(LIT_PROBE_RADIANCE); 4]),
            ),
            (
                "m_BakedLightOcclusion",
                Value::Array(sun_seen.map(occlusion).to_vec()),
            ),
        ],
    );
    w.finish(if subtractive {
        "CAB-synthetic-lit-world-subtractive"
    } else {
        "CAB-synthetic-lit-world"
    })
}

mod terrain;
pub use terrain::{
    terrain_bundle, terrain_bundle_with_detail_distance, terrain_hill, terrain_layer1_weight,
    TERRAIN_ALPHAMAP_RESOLUTION, TERRAIN_DETAIL_DISTANCE, TERRAIN_DETAIL_RESOLUTION,
    TERRAIN_GRASS_COLUMNS, TERRAIN_GRASS_PER_CELL, TERRAIN_GRASS_SIZE, TERRAIN_LAYER_COLORS,
    TERRAIN_ORIGIN, TERRAIN_RESOLUTION, TERRAIN_SIZE,
};
mod forest;
pub use forest::{
    forest_bundle, FOREST_ASSETS_FILE, FOREST_BUSH_BOX, FOREST_DETAILS, FOREST_DETAIL_DISTANCE,
    FOREST_DETAIL_RESOLUTION, FOREST_PINE_BOX, FOREST_PINE_LOD0_OFFSET, FOREST_PINE_ROOT_SCALE,
    FOREST_SCENE_FILE, FOREST_STATUE_POSITION, FOREST_TERRAIN_ORIGIN, FOREST_TERRAIN_SIZE,
    FOREST_TREES,
};
mod particles;
pub use particles::{
    particle_world_bundle, LINE_RENDERER_NAMES, LINE_RING_POSITION, PARTICLE_CUBES_POSITION,
    PARTICLE_FIRE_POSITION, PARTICLE_FOUNTAIN_POSITION, PARTICLE_MAX_PARTICLES,
    PARTICLE_ROCKETS_POSITION, PARTICLE_SYSTEM_NAMES, PARTICLE_WORLD_SPAWN,
};
mod text;
pub use text::{
    text_world_bundle, TEXT_ATLAS_SIZE, TEXT_BODY, TEXT_CANVAS_POSITION, TEXT_FONT_POINT_SIZE,
    TEXT_FOOTER, TEXT_NAMES, TEXT_SIGN, TEXT_SIGN_POSITION, TEXT_TITLE, TEXT_WORLD_SPAWN,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::{find_scene_descriptor, SpawnOrder};
    use crate::scene::{NodeRenderer, Scene};
    use crate::{LoadOptions, LoadedBundle};

    fn load(b: Vec<u8>) -> LoadedBundle {
        LoadedBundle::from_bytes(b, &LoadOptions::default()).unwrap()
    }

    #[test]
    fn world_descriptor_is_found_by_field_names_and_spawns_resolve() {
        let b = load(world_bundle());
        let scene = Scene::build(&b).unwrap();
        let d = find_scene_descriptor(&b).expect("descriptor");
        assert_eq!(
            d.object.path_id, 93,
            "the PipelineManager next to it is not a descriptor"
        );
        assert_eq!(d.spawn_order, SpawnOrder::Sequential);
        assert_eq!(d.spawns.len(), 3);
        assert!(d.spawns[2].is_none(), "null PPtr");
        assert_eq!(d.respawn_height_y, Some(WORLD_RESPAWN_HEIGHT));
        assert_eq!(d.reference_camera, None);
        let pts = d.spawn_points(&scene);
        assert_eq!(pts.len(), 2);
        for (p, (pos, yaw)) in pts.iter().zip(WORLD_SPAWNS) {
            for k in 0..3 {
                assert!((p.position[k] - pos[k]).abs() < 1e-5, "{p:?} vs {pos:?}");
            }
            let dy = (p.yaw_degrees - yaw).rem_euclid(360.0);
            assert!(!(1e-3..=360.0 - 1e-3).contains(&dy), "{p:?} vs yaw {yaw}");
        }
        assert_eq!(d.pick_spawn(2, 0, 7), Some(0));
        assert_eq!(d.pick_spawn(2, 3, 7), Some(1), "sequential");
        assert_eq!(d.pick_spawn(0, 0, 0), None);
    }

    #[test]
    fn world_colliders_are_read_with_their_flags_layers_and_meshes() {
        use crate::colliders::{read_colliders, ColliderMesh, ColliderShape};
        let b = load(world_bundle());
        let scene = Scene::build(&b).unwrap();
        let cols = read_colliders(&b, &scene);
        let by_name = |n: &str| {
            cols.iter()
                .find(|c| scene.nodes[c.node].name == n)
                .unwrap_or_else(|| panic!("{n}"))
        };
        assert_eq!(cols.len(), 9);

        let ground = by_name("Ground");
        assert_eq!(
            ground.shape,
            ColliderShape::Mesh {
                mesh: ColliderMesh::Builtin(10209),
                convex: false
            }
        );
        assert!(ground.is_solid() && ground.layer == 0);
        assert_eq!(
            by_name("RedCube").shape,
            ColliderShape::Box {
                center: [0.0; 3],
                size: [1.0; 3]
            }
        );
        assert_eq!(
            by_name("BluePillar").shape,
            ColliderShape::Capsule {
                center: [0.0; 3],
                radius: 0.5,
                height: 1.0,
                direction: 1
            }
        );
        let ColliderShape::Mesh {
            mesh: ColliderMesh::Bundle(step_mesh),
            convex: true,
        } = by_name("Step").shape
        else {
            panic!("step {:?}", by_name("Step").shape)
        };
        let m = b.mesh(step_mesh).unwrap();
        assert_eq!(
            (
                m.positions.len(),
                m.submesh_triangles(0, true).unwrap().len()
            ),
            (8, 12)
        );
        assert_eq!(
            m.positions.iter().map(|p| p[1]).fold(0.0, f32::max),
            WORLD_STEP_HEIGHT
        );

        let trigger = by_name("Trigger");
        assert!(trigger.is_trigger && !trigger.is_solid());
        assert_eq!(
            trigger.shape,
            ColliderShape::Sphere {
                center: [0.0; 3],
                radius: 1.0
            }
        );
        let disabled = by_name("DisabledWall");
        assert!(!disabled.enabled && !disabled.is_solid());
        let hidden = by_name("HiddenWall");
        assert!(
            hidden.enabled && !hidden.active_in_hierarchy && !hidden.is_solid(),
            "parent is inactive"
        );
        assert_eq!(by_name("Curtain").layer, 17);
        assert_eq!(by_name("Glass").layer, WORLD_GLASS_LAYER);
        assert!(cols
            .iter()
            .all(|c| c.exclude_layers == 0 && c.include_layers == 0));

        let d = find_scene_descriptor(&b).unwrap();
        assert_eq!(d.gravity, Some(WORLD_GRAVITY));
        let m = crate::LayerCollisionMatrix::for_world(Some(&d));
        assert!(
            !m.collides(crate::LAYER_PLAYER_LOCAL, WORLD_GLASS_LAYER),
            "the world's matrix is used"
        );
        assert!(
            !m.collides(crate::LAYER_PLAYER_LOCAL, 17) && m.collides(crate::LAYER_PLAYER_LOCAL, 0)
        );
        assert!(crate::LayerCollisionMatrix::vrchat_fallback()
            .collides(crate::LAYER_PLAYER_LOCAL, WORLD_GLASS_LAYER));
    }

    #[test]
    fn descriptor_lookup_never_decodes_unrelated_scripts() {
        // The avatar bundle has no descriptor.
        assert!(find_scene_descriptor(&load(avatar_bundle([1.0, 0.0, 0.0]))).is_none());
    }

    #[test]
    fn avatar_is_one_skinned_renderer_over_two_bones() {
        let b = load(avatar_bundle([0.2, 0.8, 0.3]));
        let scene = Scene::build(&b).unwrap();
        let skinned: Vec<_> = scene
            .nodes
            .iter()
            .filter_map(|n| n.renderer.as_ref())
            .collect();
        assert_eq!(skinned.len(), 1);
        let NodeRenderer::Skinned { mesh, bones, .. } = skinned[0] else {
            panic!("not skinned")
        };
        assert_eq!(bones.len(), 2);
        assert!(bones.iter().all(Option::is_some));
        let m = b.mesh(mesh.unwrap()).unwrap();
        assert_eq!(m.bind_poses.len(), 2);
        assert_eq!(m.bone_weights.len(), m.positions.len());
        assert_eq!(
            m.bone_weights.iter().filter(|w| w.indices[0] == 1).count(),
            24,
            "head cube on the head bone"
        );
        assert!(m.bone_weights.iter().all(|w| w.weights[0] == 1.0));
        let top = m.positions.iter().map(|p| p[1]).fold(0.0, f32::max);
        assert_eq!(top, AVATAR_HEIGHT);
        assert_eq!(
            crate::find_avatar_view_position(&b),
            Some(AVATAR_VIEW_POSITION)
        );
        assert_eq!(
            crate::find_avatar_view_position(&load(world_bundle())),
            None
        );
    }
}

#[cfg(test)]
mod lit_tests {
    use super::*;
    use crate::colliders::read_colliders;
    use crate::descriptor::find_scene_descriptor;
    use crate::loader::ObjectRef;
    use crate::scene::{NodeRenderer, Scene, SceneNode};
    use crate::texture::{Texture2D, TextureFormat};
    use crate::{LoadOptions, LoadedBundle};

    fn load() -> LoadedBundle {
        LoadedBundle::from_bytes(lit_world_bundle(), &LoadOptions::default()).unwrap()
    }

    fn assert_near<const N: usize>(got: [f32; N], want: [f32; N], tol: f32) {
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tol),
            "{got:?} vs {want:?}"
        );
    }

    /// A binary16 value (zero or normal).
    fn half(h: u16) -> f32 {
        let sign = if h & 0x8000 == 0 { 1.0 } else { -1.0 };
        let (exp, mant) = (i32::from((h >> 10) & 0x1F), f32::from(h & 0x3FF));
        match exp {
            0 => sign * mant * (-24f32).exp2(),
            e => sign * (1.0 + mant / 1024.0) * ((e - 15) as f32).exp2(),
        }
    }

    /// The RGBAHalf texels of `data`.
    fn half_rgba(data: &[u8]) -> Vec<[f32; 4]> {
        let (texels, _) = data.as_chunks::<8>();
        texels
            .iter()
            .map(|t| std::array::from_fn(|k| half(u16::from_le_bytes([t[2 * k], t[2 * k + 1]]))))
            .collect()
    }

    /// The component of class `class` on the GameObject `go`.
    fn component(b: &LoadedBundle, go: ObjectRef, class: i32) -> ObjectRef {
        let g = b.game_object(go).unwrap();
        g.components
            .iter()
            .filter_map(|c| b.resolve(go.file, *c))
            .find(|r| b.class_id(*r) == Some(class))
            .unwrap()
    }

    #[test]
    fn half_floats_and_euler_angles_follow_ieee_and_unity() {
        assert_eq!(
            [
                half_bits(0.0),
                half_bits(1.0),
                half_bits(-2.0),
                half_bits(1.5)
            ],
            [0, 0x3C00, 0xC000, 0x3E00]
        );
        assert_eq!(
            (half_bits(0.4), half_bits(0.3)),
            (0x3666, 0x34CD),
            "rounded to nearest"
        );
        assert!(
            LIT_CUBEMAP_FACE_COLORS
                .iter()
                .flatten()
                .all(|&c| half(half_bits(c)) == c),
            "exact in half floats"
        );
        // Quaternion.Euler(50, -30, 0): the rotation of Unity's default directional light.
        assert_near(
            euler(LIT_SUN_EULER),
            [0.408_218, -0.234_57, 0.109_382, 0.875_426],
            1e-6,
        );
        // Z first, then X, then Y: q = qy * qx * qz.
        assert_near(
            euler([30.0, 40.0, 50.0]),
            [0.360_042, 0.196_628, 0.303_372, 0.860_042],
            1e-6,
        );
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert_near(euler([90.0, 0.0, 0.0]), [h, 0.0, 0.0, h], 1e-7);
    }

    #[test]
    fn lit_world_renderers_meshes_and_materials() {
        let b = load();
        let scene = Scene::build(&b).unwrap();
        let node = |n: &str| {
            scene
                .nodes
                .iter()
                .find(|x| x.name == n)
                .unwrap_or_else(|| panic!("{n}"))
        };
        let (floor, cube) = (node("Floor"), node("ShinyCube"));
        assert_eq!(cube.local_position, LIT_CUBE_POSITION);

        // The floor: a 10 m quad facing up whose UV0 and UV1 run 0..1 along +X and +Z.
        let m = b.mesh(floor.mesh.unwrap()).unwrap();
        assert_eq!((m.positions.len(), m.indices.len()), (4, 6));
        assert!(m.normals.iter().all(|n| *n == [0.0, 1.0, 0.0]));
        assert!(m.tangents.iter().all(|t| *t == [1.0, 0.0, 0.0, -1.0]));
        for uv in &m.uvs[..2] {
            assert_eq!(uv.dimension, 2);
            for (p, st) in m.positions.iter().zip(uv.data.chunks(2)) {
                assert_eq!(st, [(p[0] + 5.0) / 10.0, (p[2] + 5.0) / 10.0]);
            }
        }
        // Clockwise from above in Unity space: (x, z) of the first triangle turns right.
        let [a, b2, c] = [0, 1, 2].map(|k| m.positions[m.indices[k] as usize]);
        let cross_y = (b2[2] - a[2]) * (c[0] - a[0]) - (b2[0] - a[0]) * (c[2] - a[2]);
        assert!(cross_y > 0.0, "front face winding {cross_y}");
        // The cube: 24 vertices with tangents and UV0 only.
        let m = b.mesh(cube.mesh.unwrap()).unwrap();
        assert_eq!(
            (m.positions.len(), m.indices.len(), m.tangents.len()),
            (24, 36, 24)
        );
        assert_eq!((m.uvs[0].data.len(), m.uvs[1].data.len()), (48, 0));
        assert!(m.positions.iter().flatten().all(|c| c.abs() == 0.5));
        assert!(m
            .tangents
            .iter()
            .zip(&m.normals)
            .all(|(t, n)| t[0] * n[0] + t[1] * n[1] + t[2] * n[2] == 0.0));

        // Lightmap and probe fields of the renderers.
        let base = |n: &SceneNode| {
            let r = component(&b, n.game_object.unwrap(), class_id::MESH_RENDERER);
            b.mesh_renderer(r).unwrap().base
        };
        let fl = base(floor);
        assert_eq!((fl.lightmap_index, fl.baked_lightmap()), (0, Some(0)));
        assert_eq!(fl.lightmap_scale_offset, LIT_FLOOR_LIGHTMAP_SCALE_OFFSET);
        assert_eq!(fl.lightmap_index_dynamic, RendererBase::LIGHTMAP_NONE);
        assert_eq!(
            (
                fl.cast_shadows,
                fl.receive_shadows,
                fl.light_probe_usage,
                fl.reflection_probe_usage
            ),
            (1, true, 1, 1)
        );
        let cu = base(cube);
        assert_eq!(
            (cu.lightmap_index, cu.baked_lightmap()),
            (RendererBase::LIGHTMAP_NONE, None)
        );
        assert_eq!((cu.light_probe_usage, cu.reflection_probe_usage), (1, 1));
        assert_eq!(cu.lightmap_scale_offset, [1.0, 1.0, 0.0, 0.0]);
        assert!(cu.probe_anchor.is_null() && cu.static_batch_root.is_null());
        assert_eq!((cu.sorting_layer_id, cu.renderer_priority), (0, 0));

        // Materials, their shaders and textures.
        let material = |n: &SceneNode| {
            let Some(NodeRenderer::Mesh {
                enabled: true,
                materials,
            }) = &n.renderer
            else {
                panic!("{}", n.name)
            };
            let r = materials[0].unwrap();
            let mat = b.material(r).unwrap();
            let shader = b
                .shader_name(b.resolve(r.file, mat.shader).unwrap())
                .unwrap();
            let tex = |slot: &str| b.resolve(r.file, mat.texture(slot).unwrap().texture);
            let (main, bump) = (tex("_MainTex"), tex("_BumpMap"));
            (mat, shader, main, bump)
        };
        let (fm, shader, albedo, bump) = material(floor);
        assert_eq!(
            (fm.name.as_str(), shader.as_deref(), bump),
            ("Floor", Some("Standard"), None)
        );
        assert_eq!(
            (
                fm.float("_Metallic"),
                fm.float("_Glossiness"),
                fm.float("_Mode")
            ),
            (Some(0.0), Some(0.25), Some(0.0))
        );
        assert_eq!(fm.color("_Color"), Some([1.0; 4]));
        assert!(fm.valid_keywords.is_empty());
        let t = b.texture2d(albedo.unwrap()).unwrap();
        assert_eq!(
            (t.format, t.width, t.color_space, t.wrap),
            (TextureFormat::RGBA32, 4, 1, [0, 0, 0])
        );
        let img = b.texture_rgba(albedo.unwrap()).unwrap();
        for (k, px) in img.rgba.chunks(4).enumerate() {
            assert_eq!(
                px,
                LIT_FLOOR_CHECKER[(k % 4 / 2 + k / 4 / 2) % 2],
                "texel {k}"
            );
        }
        let (sm, shader, main, bump) = material(cube);
        assert_eq!(
            (sm.name.as_str(), shader.as_deref(), main),
            ("Shiny", Some("Standard"), None)
        );
        assert!(sm.has_keyword("_NORMALMAP") && sm.has_keyword("_EMISSION"));
        assert_eq!(
            (sm.float("_Metallic"), sm.float("_Glossiness")),
            (Some(1.0), Some(0.9))
        );
        assert_eq!(sm.color("_EmissionColor"), Some(LIT_EMISSION_COLOR));
        let t = b.texture2d(bump.unwrap()).unwrap();
        assert_eq!(
            (t.format, t.color_space, t.wrap),
            (TextureFormat::RGBA32, 0, [0, 0, 0])
        );
        assert!(b
            .texture_rgba(bump.unwrap())
            .unwrap()
            .rgba
            .chunks(4)
            .all(|p| p == [128, 128, 255, 255]));
    }

    #[test]
    fn lit_world_lightmaps_and_light_probes() {
        let b = load();
        let r = b.first_of_class(class_id::LIGHTMAP_SETTINGS).unwrap();
        let lms = b.lightmap_settings(r).unwrap();
        assert_eq!((lms.lightmaps.len(), lms.lightmaps_mode), (1, 0));
        assert!(lms.lightmaps[0].dir.is_null());
        let lm = b
            .texture2d(b.resolve(r.file, lms.lightmaps[0].color).unwrap())
            .unwrap();
        assert_eq!(
            (lm.format, lm.width, lm.height, lm.color_space, lm.wrap),
            (TextureFormat::RGBAHALF, 8, 8, 0, [1, 1, 1])
        );
        let texels = half_rgba(b.texture_data(&lm).unwrap());
        assert_eq!(texels.len(), 64);
        assert!(texels.iter().all(|t| t
            .iter()
            .zip(LIT_LIGHTMAP_COLOR)
            .all(|(g, w)| (g - w).abs() < 1e-3)));

        // The shadowmask: linear RGBA32, the cube's baked shadows in the lights' channels.
        let mask = b
            .texture2d(b.resolve(r.file, lms.lightmaps[0].shadow_mask).unwrap())
            .unwrap();
        let n = LIT_SHADOWMASK_SIZE;
        assert_eq!(
            (mask.format, mask.width as usize, mask.height as usize),
            (TextureFormat::RGBA32, n, n)
        );
        assert_eq!((mask.color_space, mask.wrap), (0, [1, 1, 1]));
        let data = b.texture_data(&mask).unwrap();
        assert_eq!(data.len(), n * n * 4);
        // Each texel holds the visibility at its floor point (lightmap UV -> UV1 -> floor; rows
        // bottom up).
        let [sx, sy, ox, oy] = LIT_FLOOR_LIGHTMAP_SCALE_OFFSET;
        for (k, t) in data.chunks(4).enumerate() {
            let uv = [(k % n) as f32, (k / n) as f32].map(|t| (t + 0.5) / n as f32);
            let p = [
                (uv[0] - ox) / sx * 10.0 - 5.0,
                0.0,
                (uv[1] - oy) / sy * 10.0 - 5.0,
            ];
            for (light, &c) in LIT_SHADOWMASK_CHANNELS.iter().enumerate() {
                assert_eq!(
                    t[c],
                    if lit_shadowmask_visible(p, light) {
                        255
                    } else {
                        0
                    },
                    "texel {k}"
                );
            }
        }
        let [sun, point] = LIT_SHADOWMASK_CHANNELS;
        let shadowed = |c: usize| data.chunks(4).filter(|t| t[c] == 0).count();
        assert!(
            shadowed(sun) > 4 && shadowed(point) > shadowed(sun),
            "{} {}",
            shadowed(sun),
            shadowed(point)
        );
        // Under the cube both lights are blocked; far away both reach the floor. West of the cube
        // only the point light (at +x) is blocked, and the sun (high in the south-east) shadows
        // the floor just north of it.
        let visible = |p: [f32; 3]| [0, 1].map(|light| lit_shadowmask_visible(p, light));
        assert_eq!(visible([0.1, 0.0, 0.1]), [false, false]);
        assert_eq!(visible([4.0, 0.0, -4.0]), [true, true]);
        assert_eq!(visible([-2.0, 0.0, 0.0]), [true, false]);
        assert_eq!(visible([0.0, 0.0, 1.0]), [false, true]);

        // One tetrahedron of four L0-only probes: any point, inside or outside, reads the same L0.
        let probes = b.resolve(r.file, lms.light_probes).unwrap();
        assert_eq!(b.first_of_class(class_id::LIGHT_PROBES), Some(probes));
        let lp = b.light_probes(probes).unwrap();
        assert_eq!(lp.positions, LIT_PROBE_POSITIONS);
        assert_eq!(
            (
                lp.coefficients.len(),
                lp.tetrahedra.len(),
                lp.hull_rays.len(),
                lp.probe_set_count
            ),
            (4, 1, 0, 1)
        );
        assert_eq!(
            (lp.tetrahedra[0].indices, lp.tetrahedra[0].neighbors),
            ([0, 1, 2, 3], [-1; 4])
        );
        assert_eq!(lp.tetrahedra[0].matrix, [0.0; 12]);
        let l0 = LIT_PROBE_RADIANCE.map(|c| c * LIT_SH_L0_SCALE);
        for p in [LIT_CUBE_POSITION, [0.0, 1.0, -1.0], [20.0, 0.0, 20.0]] {
            let sh = lp.interpolate(p).unwrap();
            assert_near([sh.coeff(0, 0), sh.coeff(1, 0), sh.coeff(2, 0)], l0, 1e-4);
            assert!(
                (0..3).all(|ch| (1..9).all(|k| sh.coeff(ch, k) == 0.0)),
                "{p:?}"
            );
        }
        assert_eq!(lp.nearest([4.0, 0.0, -4.0]), Some(1));
        // Every probe sees both mixed lights, each on its shadowmask channel.
        let mut seen = [None; 4];
        for c in LIT_SHADOWMASK_CHANNELS {
            seen[c] = Some(1.0);
        }
        assert_eq!(lp.occlusion.len(), 4);
        assert!(lp.occlusion.iter().all(|o| o.by_channel() == seen));
        assert_eq!(lp.occlusion(LIT_CUBE_POSITION), Some([1.0; 4]));
    }

    #[test]
    fn lit_world_subtractive_bakes_the_mixed_lights_into_its_lightmap() {
        let b = LoadedBundle::from_bytes(lit_world_subtractive_bundle(), &LoadOptions::default())
            .unwrap();
        // Both mixed lights are in Subtractive mode (1) without shadowmask channels; the spot
        // light stays baked.
        let lights: Vec<_> = b
            .objects_of_class(class_id::LIGHT)
            .map(|l| b.light(l).unwrap())
            .collect();
        let baking: Vec<_> = lights
            .iter()
            .map(|l| (l.kind, l.bake_type, l.mixed_lighting_mode))
            .collect();
        assert_eq!(baking[..2], [(1, 1, 1), (2, 1, 1)]);
        assert_eq!((baking[2].0, baking[2].1), (0, 2));
        assert!(lights.iter().all(|l| l.occlusion_mask_channel == -1));
        let probe_indices = lights
            .iter()
            .map(|l| l.probe_occlusion_light_index)
            .collect::<Vec<_>>();
        let [sun_index, point_index] = LIT_SHADOWMASK_CHANNELS.map(|c| c as i32);
        assert_eq!(probe_indices, [sun_index, point_index, -1]);

        // The probes see the sun by light index only: at the cube 0.225, 0.225, 0.45 and 0.1 of
        // the four probes' visibility.
        let r = b.first_of_class(class_id::LIGHTMAP_SETTINGS).unwrap();
        let lms = b.lightmap_settings(r).unwrap();
        let lp = b
            .light_probes(b.resolve(r.file, lms.light_probes).unwrap())
            .unwrap();
        assert_eq!(
            lp.occlusion(LIT_CUBE_POSITION),
            Some([1.0; 4]),
            "no shadowmask channels"
        );
        let want: f32 = [0.225, 0.225, 0.45, 0.1]
            .iter()
            .zip(LIT_SUBTRACTIVE_PROBE_SUN)
            .map(|(w, v)| w * v)
            .sum();
        let got = lp.light_occlusion(LIT_CUBE_POSITION, sun_index).unwrap();
        assert!((got - want).abs() < 1e-5 && got < 1.0, "{got} vs {want}");

        // No shadowmask; the lightmap holds the baked light in the shadowmask's layout.
        assert!(lms.lightmaps[0].shadow_mask.is_null() && lms.lightmaps[0].dir.is_null());
        let lm = b
            .texture2d(b.resolve(r.file, lms.lightmaps[0].color).unwrap())
            .unwrap();
        let n = LIT_SHADOWMASK_SIZE;
        assert_eq!(
            (lm.format, lm.width as usize, lm.height as usize),
            (TextureFormat::RGBAHALF, n, n)
        );
        let texels = half_rgba(b.texture_data(&lm).unwrap());
        assert_eq!(texels.len(), n * n);
        for (k, t) in texels.iter().enumerate() {
            let want = lit_subtractive_lightmap_texel(lit_floor_point(k, n));
            let close = t
                .iter()
                .zip(want)
                .all(|(g, w)| (g - w).abs() <= 2e-3 * w.max(1.0));
            assert!(close, "texel {k}: {t:?} vs {want:?}");
        }
        // The bake: indirect light everywhere, the sun and point light where they reach, and the
        // cube's shadows. Under the cube only the indirect light is left.
        let texel = lit_subtractive_lightmap_texel;
        assert_eq!(texel([0.1, 0.0, 0.1]), LIT_LIGHTMAP_COLOR);
        let open = texel([1.5, 0.0, -1.0]);
        let sun_shadow = texel([0.0, 0.0, 1.0]);
        let point_shadow = texel([-2.0, 0.0, 0.0]);
        let ordered =
            (0..3).all(|c| open[c] > sun_shadow[c] && sun_shadow[c] > LIT_LIGHTMAP_COLOR[c]);
        assert!(ordered, "{open:?} {sun_shadow:?}");
        assert!(
            (0..3).all(|c| point_shadow[c] > LIT_LIGHTMAP_COLOR[c]),
            "the sun still reaches {point_shadow:?}"
        );
        // Past the point light's range only the sun adds light.
        let far = texel([-4.5, 0.0, -4.5]);
        let sun_only = texel([-4.6, 0.0, -4.4]);
        assert_near(far, sun_only, 1e-6);
        assert_eq!(far[3], 1.0);
    }

    /// Unity 4's LightProbes (class 197) keep the probe data at the top level under older
    /// names; the loader accepts that class too and still refuses unrelated ones.
    #[test]
    fn light_probes_accessor_reads_the_unity_4_class() {
        let mut t = Tree::default();
        t.n(0, "LightProbes", "Base", -1, 0)
            .string(1, "m_Name")
            .vector(1, "bakedPositions")
            .vec3f(3, "data")
            .vector(1, "bakedCoefficients")
            .n(3, "SphericalHarmonicsL2", "data", 108, 0);
        for k in 0..27 {
            t.n(4, "float", &format!("sh[{k}]"), 4, 0);
        }
        t.vector(1, "tetrahedra").n(3, "Tetrahedron", "data", 80, 0);
        for field in ["indices", "neighbors"] {
            for k in 0..4 {
                t.n(4, "int", &format!("{field}[{k}]"), 4, 0);
            }
        }
        t.matrix(4, "Matrix3x4f", "matrix", 3)
            .vector(1, "hullRays")
            .vec3f(3, "data");
        let tree = t.tree();
        let node = |ty: &str| tree.nodes().iter().position(|n| n.type_name == ty).unwrap();
        let (sh_node, cell_node) = (node("SphericalHarmonicsL2"), node("Tetrahedron"));
        // Probe k has red L0 k + 1, under the unpadded name.
        let coefficients = (0..4)
            .map(|k| with(zero(&tree, sh_node), vec![("sh[0]", f(k as f32 + 1.0))]))
            .collect();
        let cell = with(
            zero(&tree, cell_node),
            vec![
                ("indices[1]", Value::Int(1)),
                ("indices[2]", Value::Int(2)),
                ("indices[3]", Value::Int(3)),
                ("neighbors[0]", Value::Int(-1)),
                ("neighbors[1]", Value::Int(-1)),
                ("neighbors[2]", Value::Int(-1)),
                ("neighbors[3]", Value::Int(-1)),
            ],
        );
        let v = with(
            zero(&tree, 0),
            vec![
                (
                    "bakedPositions",
                    Value::Array(LIT_PROBE_POSITIONS.iter().map(|p| v3(*p)).collect()),
                ),
                ("bakedCoefficients", Value::Array(coefficients)),
                ("tetrahedra", Value::Array(vec![cell])),
                ("hullRays", Value::Array(vec![v3([0.0, 1.0, 0.0])])),
            ],
        );
        let mut w = Writer {
            trees: vec![(class_id::LIGHT_PROBES_LEGACY, tree)],
            objects: Vec::new(),
        };
        w.put(1, 0, &v);
        let b = LoadedBundle::from_bytes(
            w.finish("CAB-synthetic-legacy-probes"),
            &LoadOptions::default(),
        )
        .unwrap();
        let r = b.first_of_class(class_id::LIGHT_PROBES_LEGACY).unwrap();
        let lp = b.light_probes(r).unwrap();
        assert_eq!(
            (lp.positions.clone(), lp.hull_rays.clone()),
            (LIT_PROBE_POSITIONS.to_vec(), vec![[0.0, 1.0, 0.0]])
        );
        assert_eq!(
            (
                lp.coefficients.len(),
                lp.coefficients[3].coeff(0, 0),
                lp.probe_set_count
            ),
            (4, 4.0, 0)
        );
        assert_eq!(
            (lp.tetrahedra[0].indices, lp.tetrahedra[0].neighbors),
            ([0, 1, 2, 3], [-1; 4])
        );
        // The centroid blends the four probes equally; nearest-probe weighting would not.
        let sh = lp.interpolate([0.0, 1.25, -1.25]).unwrap();
        assert!((sh.coeff(0, 0) - 2.5).abs() < 1e-5, "{}", sh.coeff(0, 0));

        let lit = load();
        let rs = lit.first_of_class(class_id::RENDER_SETTINGS).unwrap();
        let refused = lit.light_probes(rs);
        assert!(
            matches!(
                refused,
                Err(crate::Error::WrongClass {
                    actual: class_id::RENDER_SETTINGS,
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn lit_world_render_settings_sky_sun_and_reflections() {
        let b = load();
        let r = b.first_of_class(class_id::RENDER_SETTINGS).unwrap();
        let rs = b.render_settings(r).unwrap();
        assert!(rs.fog);
        assert_eq!(
            (rs.fog_mode, rs.fog_color, rs.fog_density),
            (1, LIT_FOG_COLOR, 0.01)
        );
        assert_eq!([rs.linear_fog_start, rs.linear_fog_end], LIT_FOG_RANGE);
        assert_eq!((rs.ambient_mode, rs.ambient_intensity), (0, 1.0));
        assert_eq!(rs.ambient_sky_color, [0.4, 0.5, 0.6, 1.0]);
        assert_eq!(rs.ambient_equator_color, [0.3, 0.3, 0.3, 1.0]);
        assert_eq!(rs.ambient_ground_color, [0.2, 0.15, 0.1, 1.0]);
        assert_eq!(
            (
                rs.default_reflection_mode,
                rs.default_reflection_resolution,
                rs.reflection_bounces
            ),
            (0, 128, 1)
        );
        assert_eq!(rs.reflection_intensity, 0.8);
        assert_eq!(rs.indirect_specular_color, [0.15, 0.2, 0.25, 1.0]);
        assert!(rs.custom_reflection.is_null() && !rs.use_radiance_ambient_probe);
        let probe = &rs.ambient_probe;
        let ambient = LIT_AMBIENT_RADIANCE.map(|c| c * LIT_SH_L0_SCALE);
        assert_near(
            [probe.coeff(0, 0), probe.coeff(1, 0), probe.coeff(2, 0)],
            ambient,
            1e-6,
        );
        assert!(probe
            .coefficients
            .iter()
            .enumerate()
            .all(|(k, c)| k % 9 == 0 || *c == 0.0));

        // The procedural skybox material.
        let sky = b.resolve(r.file, rs.skybox_material).unwrap();
        let mat = b.material(sky).unwrap();
        assert_eq!(
            b.shader_name(b.resolve(sky.file, mat.shader).unwrap())
                .unwrap()
                .as_deref(),
            Some("Skybox/Procedural")
        );
        assert_eq!(
            (mat.float("_SunSize"), mat.float("_SunSizeConvergence")),
            (Some(0.04), Some(5.0))
        );
        assert_eq!(
            (mat.float("_AtmosphereThickness"), mat.float("_Exposure")),
            (Some(1.0), Some(1.3))
        );
        assert_eq!(mat.color("_SkyTint"), Some([0.5, 0.5, 0.5, 1.0]));
        assert_eq!(mat.color("_GroundColor"), Some([0.369, 0.349, 0.341, 1.0]));

        // The sun and the other lights, in file order.
        let sun_ref = b.resolve(r.file, rs.sun).unwrap();
        let sun = b.light(sun_ref).unwrap();
        assert_eq!(
            (sun.kind, sun.intensity, sun.color, sun.shadows_type),
            (1, 1.2, [1.0, 0.95, 0.9, 1.0], 2)
        );
        assert_eq!(
            (
                sun.bake_type,
                sun.mixed_lighting_mode,
                sun.is_baked,
                sun.culling_mask
            ),
            (1, 2, true, u32::MAX)
        );
        let [sun_channel, point_channel] = LIT_SHADOWMASK_CHANNELS.map(|c| c as i32);
        assert_eq!(
            (sun.occlusion_mask_channel, sun.probe_occlusion_light_index),
            (sun_channel, sun_channel)
        );
        let transform_of = |owner: ObjectRef, go| {
            b.transform(component(
                &b,
                b.resolve(owner.file, go).unwrap(),
                class_id::TRANSFORM,
            ))
            .unwrap()
        };
        assert_eq!(
            transform_of(sun_ref, sun.game_object).local_rotation,
            euler(LIT_SUN_EULER)
        );
        let lights: Vec<_> = b
            .objects_of_class(class_id::LIGHT)
            .map(|l| (l, b.light(l).unwrap()))
            .collect();
        assert_eq!(
            lights.iter().map(|(_, l)| l.kind).collect::<Vec<_>>(),
            [1, 2, 0]
        );
        let (point_ref, point) = &lights[1];
        assert_eq!(
            (point.range, point.intensity, point.color, point.bake_type),
            (6.0, 2.0, [1.0, 0.5, 0.2, 1.0], 1)
        );
        let point_baking = (
            point.mixed_lighting_mode,
            point.occlusion_mask_channel,
            point.shadows_type,
        );
        assert_eq!(point_baking, (2, point_channel, 1));
        assert_eq!(
            transform_of(*point_ref, point.game_object).local_position,
            LIT_POINT_LIGHT_POSITION
        );
        let (spot_ref, spot) = &lights[2];
        assert_eq!(
            (
                spot.bake_type,
                spot.is_baked,
                spot.spot_angle,
                spot.inner_spot_angle
            ),
            (2, true, 50.0, 40.0)
        );
        assert_eq!(spot.occlusion_mask_channel, -1);
        let spot_tr = transform_of(*spot_ref, spot.game_object);
        assert_eq!(
            (spot_tr.local_position, spot_tr.local_rotation),
            ([-2.0, 3.0, 0.0], euler([90.0, 0.0, 0.0]))
        );

        // The generated skybox reflection: six 4x4 RGBAHalf faces with three mips each, read
        // through the Texture2D fields a Cubemap shares.
        let cube = b.resolve(r.file, rs.generated_skybox_reflection).unwrap();
        assert_eq!(b.class_id(cube), Some(class_id::CUBEMAP));
        let t = Texture2D::from_value(&b.read_value(cube).unwrap()).unwrap();
        assert_eq!(
            (t.format, t.width, t.height, t.mip_count),
            (TextureFormat::RGBAHALF, 4, 4, 3)
        );
        assert_eq!(
            (
                t.dimension,
                t.image_count,
                t.complete_image_size,
                t.color_space,
                t.wrap
            ),
            (4, 6, 168, 0, [1, 1, 1])
        );
        let data = b.texture_data(&t).unwrap();
        assert_eq!(data.len(), 6 * 168);
        for (face, color) in data.chunks(168).zip(LIT_CUBEMAP_FACE_COLORS) {
            assert_eq!(half_rgba(face), vec![color; 21]);
        }

        // The reflection probe is baked to the same cubemap.
        let r = b.first_of_class(class_id::REFLECTION_PROBE).unwrap();
        let rp = b.reflection_probe(r).unwrap();
        assert_eq!(
            (rp.size, rp.box_offset, rp.box_projection),
            (LIT_REFLECTION_PROBE.1, [0.0; 3], true)
        );
        assert_eq!(
            (
                rp.kind,
                rp.mode,
                rp.importance,
                rp.intensity,
                rp.blend_distance
            ),
            (0, 0, 1, 1.0, 1.0)
        );
        assert_eq!(b.resolve(r.file, rp.baked_texture), Some(cube));
        assert!(rp.custom_baked_texture.is_null());
        assert_eq!(
            transform_of(r, rp.game_object).local_position,
            LIT_REFLECTION_PROBE.0
        );
    }

    #[test]
    fn lit_world_has_a_spawn_and_solid_floor() {
        let b = load();
        let scene = Scene::build(&b).unwrap();
        let d = find_scene_descriptor(&b).expect("descriptor");
        let pts = d.spawn_points(&scene);
        assert_eq!(pts.len(), 1);
        assert_near(pts[0].position, LIT_WORLD_SPAWNS[0].0, 1e-6);
        let cols = read_colliders(&b, &scene);
        assert_eq!(cols.len(), 2);
        assert!(cols.iter().all(|c| c.is_solid()));
    }
}
