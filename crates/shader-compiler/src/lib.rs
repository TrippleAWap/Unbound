//! Compiles Unity shader programs for VRChat PC (d3d11) the way Unity 2022.3 does, and
//! encodes them in Unity's shader blob format. See docs/formats/unity-shader.md and PLAN.md
//! Phase 3.
//!
//! - [`blob`]: Unity's platform blob entries (encode/decode, portable).
//! - [`constants`]: compiles unchanging material values into programs (portable).
//! - [`dxbc`]: DXBC container, signature, STAT and RDEF reader (portable).
//! - [`entries`]: builds blob entries from compiled variants the way Unity does (portable).
//! - [`patch`]: adapts compiled DXBC to wgpu's D3D12 binding model (portable).
//! - [`d3d`] (Windows): `d3dcompiler_47.dll` bindings.
//! - [`files`] (Windows): included files, each read once.
//! - [`unity`] (Windows): Unity's per-variant compile (preamble, defines, flags, strip).

pub mod blob;
pub mod constants;
pub mod dxbc;
pub mod entries;
pub mod patch;
mod reach;

#[cfg(windows)]
pub mod d3d;
#[cfg(windows)]
pub mod files;
#[cfg(windows)]
pub mod unity;
