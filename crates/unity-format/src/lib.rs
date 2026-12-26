//! Read-only, in-memory loading of Unity AssetBundles (UnityFS) for rendering VRChat worlds and
//! avatars the local user is already viewing in-session.
//!
//! Layers, bottom-up (see `docs/protocol/unity-assetbundle.md`):
//! - [`bundle`]: UnityFS container (header, blocks info, directory, LZMA/LZ4 blocks).
//! - [`serialized`]: SerializedFile metadata, type trees, object table, externals.
//! - [`value`]: TypeTree-driven generic object reader producing a [`Value`] tree.
//! - [`classes`], [`mesh`], [`texture`]: typed extractors.
//! - [`lighting`]: lightmaps, light probes, lights, reflection probes, scene lighting settings.
//! - [`loader`]: [`LoadedBundle`], PPtr and `.resS` resolution.
//! - [`scene`]: [`Scene`] hierarchy builder.
//! - [`colliders`]: world colliders for walking (read by field name).
//! - [`descriptor`]: VRChat world scene descriptor and spawn points (read by field name).
//! - [`particles`]: Shuriken particle systems and renderers, with Unity's curve and gradient
//!   evaluation (read by field name).
//! - [`lines`]: line renderers.
//! - [`text`]: TextMeshPro font assets and text components, and rect transforms (read by field
//!   name).
//! - [`ui`]: uGUI canvases, `Image` and `RawImage` graphics and the sprites they draw (read by
//!   field name).
//! - `synthetic` (feature `synthetic`): from-scratch test bundles for offline tests.
//!
//! [`write`] serializes objects, v22 SerializedFiles and UnityFS bundles, and [`typehash`] computes
//! Unity's type and script hashes (unbound additions).

mod bc6h;
pub mod bundle;
pub mod classes;
pub mod colliders;
pub mod compression;
pub mod descriptor;
pub mod error;
pub mod lighting;
pub mod lines;
pub mod loader;
mod lzma;
pub mod mesh;
pub mod particles;
pub mod reader;
pub mod scene;
pub mod serialized;
#[cfg(any(test, feature = "synthetic"))]
pub mod synthetic;
pub mod terrain;
pub mod text;
pub mod texture;
pub mod typehash;
pub mod typetree;
pub mod ui;
pub mod value;
pub mod version;
pub mod write;

#[cfg(test)]
mod tests;

pub use bundle::{ArchiveFlagRule, BundleHeader, DirectoryNode, UnityFsBundle};
pub use classes::{
    AssetBundleManifest, GameObject, Material, MeshFilter, MeshRenderer, PPtr, SkinnedMeshRenderer,
    StreamingInfo, Transform,
};
pub use colliders::{read_colliders, ColliderInfo, ColliderMesh, ColliderShape};
pub use descriptor::{
    find_avatar_view_position, find_scene_descriptor, LayerCollisionMatrix, SceneDescriptor,
    SpawnOrder, SpawnPoint, LAYER_PLAYER_LOCAL,
};
pub use error::{Error, Result};
pub use lighting::{
    Light, LightProbes, LightmapData, LightmapSettings, ProbeOcclusion, ReflectionProbe,
    RenderSettings, ShL2, Skybox, Tetrahedron,
};
pub use loader::{LoadedBundle, ObjectRef};
pub use mesh::Mesh;
pub use particles::{
    read_particle_systems, AnimationCurve, Gradient, MinMaxCurve, MinMaxGradient, ParticleSystem,
    ParticleSystemInfo, ParticleSystemRenderer,
};
pub use scene::{NodeRenderer, Scene, SceneNode};
pub use serialized::{class_id, ObjectInfo, SerializedFile};
pub use texture::{decode_texture, RgbaImage, Texture2D, TextureFormat};
pub use texture::{decode_texture_hdr, is_hdr_format, Cubemap, HdrImage};
pub use value::{ReadLimits, Value};
pub use version::UnityVersion;

/// Safety limits and format switches for loading (spec §7 "Safety limits").
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Maximum total decompressed size of a bundle's block stream (and blocks-info blob).
    pub max_decompressed_size: u64,
    /// Maximum element count of any single array in object data.
    pub max_array_len: usize,
    /// Maximum TypeTree recursion depth.
    pub max_depth: usize,
    /// How to interpret archive flag `0x200`.
    pub archive_flag_rule: ArchiveFlagRule,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            max_decompressed_size: 2 << 30,
            max_array_len: 1 << 26,
            max_depth: 128,
            archive_flag_rule: ArchiveFlagRule::Auto,
        }
    }
}

impl LoadOptions {
    /// The value-reader limits implied by these options.
    pub fn read_limits(&self) -> ReadLimits {
        ReadLimits {
            max_array_len: self.max_array_len,
            max_depth: self.max_depth,
        }
    }
}
