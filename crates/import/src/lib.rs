//! Imports avatars from Unity project files: `.unitypackage`s and their YAML assets
//! (prefabs, materials, meshes, animations), into the same [`unity_assets::value::Value`]
//! trees the bundle reader produces. See PLAN.md Phase 2.

pub mod audio;
pub mod avatar;
pub mod bc;
pub mod bc7;
mod blend2d;
pub mod body;
pub mod builtin;
pub mod clip;
pub mod clip_build;
mod clip_pose;
pub mod controller;
pub mod controller_build;
mod controller_size;
pub mod flatten;
mod gzip_index;
mod gzip_write;
pub mod hdr;
pub mod humanoid;
mod keyframes;
pub mod math;
pub mod menu;
pub mod mesh_cache;
pub mod mesh_yaml;
pub mod model;
pub mod pack_source;
mod package_index;
pub mod parallel;
pub mod project;
pub mod psd;
pub mod sdk;
pub mod sdk_hooks;
pub mod sprite;
pub mod texture;
pub mod to_value;
pub mod unitypackage;
pub mod yaml;
pub mod yaml_edit;
