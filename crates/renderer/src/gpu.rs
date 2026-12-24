//! The wgpu device (D3D12, shader passthrough) and the sampler palette.
//!
//! wgpu's D3D12 backend puts every sampler in one global heap, bound as registers `s0`–`s2047`
//! (comparison samplers: `s2048` + heap slot), and gives slots in creation order (identical
//! descriptors share a slot). [`SamplerPalette`] creates every sampler state Unity textures can
//! ask for before anything else creates a sampler, so their slots are known and shader `s#`
//! registers can be patched to them (`shader_compiler::patch`).

/// Texture filter (`TextureImporter.filterMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    /// Point.
    Point,
    /// Bilinear.
    Bilinear,
    /// Trilinear.
    Trilinear,
}

/// Address mode per axis (`wrapU`/`wrapV`). Unity's MirrorOnce has no wgpu equivalent and
/// is approximated by Mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// Repeat.
    Repeat,
    /// Clamp.
    Clamp,
    /// Mirror.
    Mirror,
}

/// A sampler state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SamplerKey {
    /// Filter.
    pub filter: Filter,
    /// U and V address modes.
    pub wrap: [Wrap; 2],
    /// Anisotropy, 1–16 (1 = off; ignored for point filtering).
    pub aniso: u16,
}

/// `QualitySettings.anisotropicTextures`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Anisotropic {
    /// Off for every texture.
    Disable,
    /// Each texture's `anisoLevel`.
    PerTexture,
    /// Every texture at least 9 (Unity's default forced minimum), the default of Unity's
    /// "Very High" and "Ultra" PC quality levels.
    #[default]
    ForceEnable,
}

impl Anisotropic {
    /// The level a texture with importer `aniso` samples with (−1 = Unity's default, 1;
    /// 0 stays off even when forced [uncertain]).
    pub fn level(self, aniso: i32) -> u16 {
        let a = if aniso < 0 { 1 } else { aniso.min(16) };
        match self {
            Anisotropic::Disable => 1,
            Anisotropic::PerTexture => a.max(1) as u16,
            Anisotropic::ForceEnable if a == 0 => 1,
            Anisotropic::ForceEnable => a.max(9) as u16,
        }
    }
}

impl SamplerKey {
    /// From importer settings: `filterMode` 0–2, `wrapU/V` (−1 = repeat), `aniso`.
    pub fn from_import(filter: u32, wrap: [i32; 2], aniso: i32) -> Self {
        let w = |m: i32| match m {
            1 => Wrap::Clamp,
            2 | 3 => Wrap::Mirror,
            _ => Wrap::Repeat,
        };
        let filter = match filter {
            0 => Filter::Point,
            2 => Filter::Trilinear,
            _ => Filter::Bilinear,
        };
        SamplerKey {
            filter,
            wrap: [w(wrap[0]), w(wrap[1])],
            aniso: aniso.clamp(1, 16) as u16,
        }
    }

    /// An inline sampler state from its HLSL name (`sampler_linear_clamp`,
    /// `my_point_repeat_sampler`, `s_trilinear_clampu_mirrorv`), as Unity parses it. `None`
    /// when the name has no filter word.
    pub fn from_inline_name(name: &str) -> Option<Self> {
        let n = name.to_ascii_lowercase();
        let filter = if n.contains("trilinear") {
            Filter::Trilinear
        } else if n.contains("linear") {
            Filter::Bilinear
        } else if n.contains("point") {
            Filter::Point
        } else {
            return None;
        };
        let mode = |suffix: &str| -> Option<Wrap> {
            for (word, w) in [
                ("mirroronce", Wrap::Mirror),
                ("mirror", Wrap::Mirror),
                ("clamp", Wrap::Clamp),
                ("repeat", Wrap::Repeat),
            ] {
                if n.contains(&format!("{word}{suffix}")) {
                    return Some(w);
                }
            }
            None
        };
        let all = mode("").unwrap_or(Wrap::Repeat);
        let u = mode("u").unwrap_or(all);
        let v = mode("v").unwrap_or(all);
        Some(SamplerKey {
            filter,
            wrap: [u, v],
            aniso: 1,
        })
    }
}

const FILTERS: [Filter; 3] = [Filter::Point, Filter::Bilinear, Filter::Trilinear];
const WRAPS: [Wrap; 3] = [Wrap::Repeat, Wrap::Clamp, Wrap::Mirror];
const ANISO: std::ops::RangeInclusive<u16> = 1..=16;

/// Every sampler state, created up front with known heap slots.
pub struct SamplerPalette {
    keys: Vec<(SamplerKey, u32)>,
    /// Kept alive so their heap slots stay theirs; the first is bound wherever a bind group
    /// needs a sampler entry.
    pub samplers: Vec<wgpu::Sampler>,
    /// Heap slot of the shadow comparison sampler (register `s2048 + slot`).
    pub comparison_slot: u32,
}

impl SamplerPalette {
    /// Creates the palette. Must run before any other sampler is created on `device`.
    pub fn new(device: &wgpu::Device) -> Self {
        let mut keys = Vec::new();
        let mut samplers = Vec::new();
        let mut slots: Vec<wgpu::SamplerDescriptor<'static>> = Vec::new();
        let addr = |w: Wrap| match w {
            Wrap::Repeat => wgpu::AddressMode::Repeat,
            Wrap::Clamp => wgpu::AddressMode::ClampToEdge,
            Wrap::Mirror => wgpu::AddressMode::MirrorRepeat,
        };
        for &filter in &FILTERS {
            for &wu in &WRAPS {
                for &wv in &WRAPS {
                    for aniso in ANISO.clone() {
                        // Unity on D3D11 switches any non-point sampler with anisotropy to
                        // D3D11_FILTER_ANISOTROPIC, which also filters between mips.
                        let lin = filter != Filter::Point;
                        let clamp = if lin { aniso } else { 1 };
                        let f = if lin {
                            wgpu::FilterMode::Linear
                        } else {
                            wgpu::FilterMode::Nearest
                        };
                        let desc = wgpu::SamplerDescriptor {
                            label: None,
                            address_mode_u: addr(wu),
                            address_mode_v: addr(wv),
                            address_mode_w: addr(wu),
                            mag_filter: f,
                            min_filter: f,
                            mipmap_filter: if filter == Filter::Trilinear || clamp > 1 {
                                wgpu::MipmapFilterMode::Linear
                            } else {
                                wgpu::MipmapFilterMode::Nearest
                            },
                            anisotropy_clamp: clamp,
                            ..Default::default()
                        };
                        // Identical descriptors share a heap slot.
                        let slot = match slots.iter().position(|d| *d == desc) {
                            Some(s) => s,
                            None => {
                                samplers.push(device.create_sampler(&desc));
                                slots.push(desc);
                                slots.len() - 1
                            }
                        };
                        keys.push((
                            SamplerKey {
                                filter,
                                wrap: [wu, wv],
                                aniso,
                            },
                            slot as u32,
                        ));
                    }
                }
            }
        }
        // Shadow maps: linear comparison, reversed Z.
        let comparison_slot = slots.len() as u32;
        samplers.push(device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow comparison"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..Default::default()
        }));
        SamplerPalette {
            keys,
            samplers,
            comparison_slot,
        }
    }

    /// Heap slot of a sampler state.
    pub fn slot(&self, key: SamplerKey) -> u32 {
        let key = SamplerKey {
            aniso: key.aniso.clamp(1, 16),
            ..key
        };
        self.keys
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| *s)
            .expect("palette covers every key")
    }
}

/// Device, queue and sampler palette.
pub struct Gpu {
    /// Device.
    pub device: wgpu::Device,
    /// Queue.
    pub queue: wgpu::Queue,
    /// Sampler palette.
    pub samplers: SamplerPalette,
    /// Adapter name.
    pub adapter: String,
    /// The adapter itself (a window surface asks it for its formats).
    pub wgpu_adapter: wgpu::Adapter,
    /// On wgpu's Vulkan backend (else D3D12).
    pub vulkan: bool,
}

impl Gpu {
    /// Opens the default D3D12 adapter with passthrough shaders and the adapter's own limits
    /// (Unity shaders can use more textures per stage than wgpu's defaults allow).
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        Self::with_instance(&instance, None)
    }

    /// As [`Gpu::new`], on wgpu's Vulkan backend (shaders then go in as SPIR-V that
    /// vkd3d-shader translates from the DXBC, see [`crate::vkd3d`]).
    pub fn vulkan() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        Self::with_instance(&instance, None)
    }

    /// As [`Gpu::new`], on a caller's instance (D3D12 or Vulkan), picking an adapter that can present to
    /// `surface` (a window that shares this device, such as the editor's).
    pub fn with_instance(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: surface,
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("renderer"),
            // BC formats: Unity's compressed texel data (every desktop adapter has them).
            // Adapter format features: MSAA sample counts beyond WebGPU's 1 and 4 (Unity's
            // quality levels use 2 and 8). Timestamps: GPU pass timings (`crate::profile`).
            required_features: wgpu::Features::PASSTHROUGH_SHADERS
                | (adapter.features()
                    & (wgpu::Features::TEXTURE_COMPRESSION_BC
                        | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                        | wgpu::Features::FLOAT32_FILTERABLE
                        | wgpu::Features::TIMESTAMP_QUERY
                        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;
        let samplers = SamplerPalette::new(&device);
        Ok(Gpu {
            device,
            queue,
            samplers,
            adapter: adapter.get_info().name,
            vulkan: adapter.get_info().backend == wgpu::Backend::Vulkan,
            wgpu_adapter: adapter,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anisotropic_levels_follow_quality_mode() {
        use super::Anisotropic::*;
        assert_eq!(ForceEnable.level(-1), 9);
        assert_eq!(ForceEnable.level(1), 9);
        assert_eq!(ForceEnable.level(12), 12);
        assert_eq!(ForceEnable.level(0), 1);
        assert_eq!(PerTexture.level(1), 1);
        assert_eq!(PerTexture.level(5), 5);
        assert_eq!(Disable.level(16), 1);
    }

    #[test]
    fn parses_inline_sampler_names() {
        let k = SamplerKey::from_inline_name("sampler_linear_clamp").unwrap();
        assert_eq!((k.filter, k.wrap), (Filter::Bilinear, [Wrap::Clamp; 2]));
        let k = SamplerKey::from_inline_name("s_trilinear_clampU_mirrorV").unwrap();
        assert_eq!(
            (k.filter, k.wrap),
            (Filter::Trilinear, [Wrap::Clamp, Wrap::Mirror])
        );
        let k = SamplerKey::from_inline_name("sampler_point_repeat").unwrap();
        assert_eq!((k.filter, k.wrap), (Filter::Point, [Wrap::Repeat; 2]));
        assert!(SamplerKey::from_inline_name("sampler_MainTex").is_none());
    }
}
