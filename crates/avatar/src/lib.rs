//! Editing an avatar: a [`Session`] holds an opened package and applies [`Op`]s to it, with
//! undo and a recipe file that replays them. The editor and the MCP server are two front ends
//! over it.
//!
//! An edit rewrites the YAML of the package's own assets in memory, so everything downstream
//! (the preview, a bundle build, an exported package) sees it without knowing about edits. The
//! package file itself is never changed: edits are saved beside it (`<package>.unbound.json`)
//! and replayed when it opens.

pub mod assets;
pub mod bundle;
mod external;
pub mod fields;
pub mod looks;
mod menus;
pub mod op;
pub mod perf;
mod recipe;
mod session;
mod toggle;
pub mod tools;
pub mod upload;

pub use dotnet_host::Host as ToolHost;
pub use fields::{Field, FieldKind};
pub use op::{Op, PropertyValue, Toggle, ToggleShape};
pub use session::{
    ADDABLE, Changes, Component, MaterialProperty, Session, avatar_prefabs, export, param_bits,
};
pub use shaderlab::PropertyKind;

/// VRChat's limit on the synced expression parameters, in bits.
pub const MAX_PARAMETER_BITS: u32 = 256;
