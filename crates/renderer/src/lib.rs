//! Preview renderer: draws avatars with their real shaders, compiled to DXBC exactly as the
//! bundle ships them, on a selectable backend (`backend`): native D3D11, wgpu's D3D12
//! (shader passthrough; `shader_compiler::patch` adapts DXBC to wgpu's binding model) or
//! wgpu's Vulkan (DXBC translated to SPIR-V by vkd3d-shader, `vkd3d`). See PLAN.md Phase 4.

#[cfg(windows)]
pub mod shaders;

#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod gpu;

#[cfg(windows)]
pub mod assets;
pub mod math;
pub mod pose;
pub mod profile;
#[cfg(windows)]
pub mod scene;
#[cfg(windows)]
pub mod uniforms;
#[cfg(windows)]
pub mod vkd3d;

#[cfg(windows)]
pub mod animate;
#[cfg(windows)]
pub mod animator;
#[cfg(windows)]
pub mod preview;
