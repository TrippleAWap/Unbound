//! Compiles Unity shader programs for VRChat PC (d3d11) the way Unity 2022.3 does, and
//! encodes them in Unity's shader blob format. See docs/formats/unity-shader.md and PLAN.md
//! Phase 3.
//!
//! - [`blob`]: Unity's platform blob entries (encode/decode, portable).
//! - [`dxbc`]: DXBC container, signature, STAT and RDEF reader (portable).
//! - [`entries`]: builds blob entries from compiled variants the way Unity does (portable).
//! - [`d3d`] (Windows): `d3dcompiler_47.dll` bindings.
//! - [`unity`] (Windows): Unity's per-variant compile (preamble, defines, flags, strip).

pub mod blob;
pub mod dxbc;
pub mod entries;

#[cfg(windows)]
pub mod d3d;
#[cfg(windows)]
pub mod unity;
