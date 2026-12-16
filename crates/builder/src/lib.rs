//! Builds VRChat avatar bundles (`.vrca`) without Unity. See PLAN.md.

pub mod assetbundle;
pub mod builtin_shaders;
pub mod json_value;
pub mod mesh;
pub mod pack;
#[cfg(windows)]
pub mod shader;
pub mod shader_keywords;
pub mod slice;
pub mod texture;
pub mod typetrees;
