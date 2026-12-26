//! Builds VRChat avatar bundles (`.vrca`) without Unity. See PLAN.md.

pub mod assetbundle;
pub mod audio;
pub mod builtin_shaders;
pub mod files;
pub mod json_value;
pub mod mesh;
pub mod pack;
#[cfg(windows)]
pub mod shader;
pub mod shader_keywords;
pub mod shader_library;
mod shrink;
pub mod slice;
pub mod texture;
pub mod typetrees;
mod unread;
pub mod work;
