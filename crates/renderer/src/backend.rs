//! Graphics backends a scene can draw with. Every backend runs the same compiled DXBC and the
//! same frame (see [`crate::scene`]); they differ only in the API underneath:
//!
//! - [`BackendKind::Dx11`]: native Direct3D 11, what VRChat on PC runs. The DXBC goes in as
//!   compiled, registers and all. On a GPU short of memory the D3D11 driver keeps a working
//!   set resident far better than D3D12 does (measured on the dev PC: about 30 GB/s against
//!   1 GB/s at a 384 MB footprint), so this is the default on Windows.
//! - [`BackendKind::Dx12`]: wgpu's Direct3D 12 backend with DXBC passthrough (registers
//!   renumbered by `shader_compiler::patch`). The editor's UI runs on wgpu either way.
//! - [`BackendKind::Vulkan`]: wgpu's Vulkan backend; the DXBC is translated to SPIR-V by
//!   vkd3d-shader ([`crate::vkd3d`]), the same translator Wine/Proton run games through.

use std::sync::Arc;

use crate::gpu::Gpu;

pub use crate::scene::dx11::D3d11;

/// A graphics backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackendKind {
    /// The best one available: D3D11, then D3D12.
    #[default]
    Auto,
    /// Direct3D 11.
    Dx11,
    /// Direct3D 12 through wgpu.
    Dx12,
    /// Vulkan through wgpu.
    Vulkan,
}

impl BackendKind {
    /// Every choice, for settings.
    pub const ALL: [BackendKind; 4] = [
        BackendKind::Auto,
        BackendKind::Dx11,
        BackendKind::Dx12,
        BackendKind::Vulkan,
    ];

    /// Short name (`auto`, `dx11`, `dx12`, `vulkan`), as settings and command lines spell it.
    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Auto => "auto",
            BackendKind::Dx11 => "dx11",
            BackendKind::Dx12 => "dx12",
            BackendKind::Vulkan => "vulkan",
        }
    }

    /// Display label.
    pub fn label(self) -> &'static str {
        match self {
            BackendKind::Auto => "Automatic",
            BackendKind::Dx11 => "Direct3D 11",
            BackendKind::Dx12 => "Direct3D 12",
            BackendKind::Vulkan => "Vulkan",
        }
    }

    /// Parses [`BackendKind::name`] (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        BackendKind::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(s.trim()))
    }

    /// From the `UNBOUND_BACKEND` environment variable (a [`BackendKind::name`]); `Auto`
    /// when unset or unknown.
    pub fn from_env() -> Self {
        std::env::var("UNBOUND_BACKEND")
            .ok()
            .and_then(|s| BackendKind::parse(&s))
            .unwrap_or_default()
    }

    /// Concrete backends to try for this choice, best first.
    pub fn order(self) -> &'static [BackendKind] {
        match self {
            BackendKind::Auto => &[BackendKind::Dx11, BackendKind::Dx12],
            BackendKind::Dx11 => &[BackendKind::Dx11],
            BackendKind::Dx12 => &[BackendKind::Dx12],
            BackendKind::Vulkan => &[BackendKind::Vulkan],
        }
    }
}

/// An open device of one backend, shared by the scenes drawn on it.
#[derive(Clone)]
pub enum Device {
    /// wgpu on Direct3D 12.
    Dx12(Arc<Gpu>),
    /// Direct3D 11.
    Dx11(Arc<D3d11>),
    /// wgpu on Vulkan (a device of its own: the editor's wgpu device is D3D12).
    Vulkan(Arc<Gpu>),
}

impl Device {
    /// Opens the first backend of `kind` that works. `gpu` is a wgpu device already open (the
    /// editor's), used for [`BackendKind::Dx12`] instead of opening another.
    pub fn open(kind: BackendKind, gpu: Option<&Arc<Gpu>>) -> Result<Device, String> {
        let mut errors = Vec::new();
        for &k in kind.order() {
            let opened = match k {
                BackendKind::Dx11 => D3d11::new().map(|d| Device::Dx11(Arc::new(d))),
                BackendKind::Dx12 => match gpu {
                    Some(g) => Ok(Device::Dx12(g.clone())),
                    None => Gpu::new().map(|g| Device::Dx12(Arc::new(g))),
                },
                BackendKind::Vulkan => crate::vkd3d::get()
                    .and_then(|_| Gpu::vulkan().map(|g| Device::Vulkan(Arc::new(g)))),
                BackendKind::Auto => unreachable!("not concrete"),
            };
            match opened {
                Ok(d) => return Ok(d),
                Err(e) => errors.push(format!("{}: {e}", k.label())),
            }
        }
        Err(errors.join("; "))
    }

    /// Which backend this is.
    pub fn kind(&self) -> BackendKind {
        match self {
            Device::Dx12(_) => BackendKind::Dx12,
            Device::Dx11(_) => BackendKind::Dx11,
            Device::Vulkan(_) => BackendKind::Vulkan,
        }
    }

    /// Adapter name.
    pub fn adapter(&self) -> &str {
        match self {
            Device::Dx12(g) => &g.adapter,
            Device::Dx11(d) => &d.adapter,
            Device::Vulkan(g) => &g.adapter,
        }
    }
}
