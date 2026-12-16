//! Preview renderer: draws avatars with their real shaders, compiled to DXBC exactly as the
//! bundle ships them, on wgpu's D3D12 backend (shader passthrough). See PLAN.md Phase 4 and
//! `shader_compiler::patch` for how DXBC is adapted to wgpu's binding model.

#[cfg(windows)]
pub mod shaders;

#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod gpu;

#[cfg(windows)]
pub mod assets;
#[cfg(windows)]
mod bc;
pub mod math;
pub mod pose;
pub mod profile;
#[cfg(windows)]
pub mod scene;
#[cfg(windows)]
pub mod uniforms;

#[cfg(windows)]
pub mod animate;
#[cfg(windows)]
pub mod animator;
