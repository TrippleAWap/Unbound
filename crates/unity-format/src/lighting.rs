//! Lighting extractors: baked lightmaps (LightmapSettings, 157), light probes (LightProbes, 258),
//! scene lighting (RenderSettings, 104), lights (Light, 108), reflection probes
//! (ReflectionProbe, 215) and camera skybox overrides (Skybox, 45).
//!
//! Field names follow the Unity 2022.3 release type trees (checked against the 6000.0 ones).
//! Fields that older versions name differently fall back to those names, as noted per field, and
//! every optional field has a default, so version drift never prevents loading.
//!
//! Everything stays in Unity space (left-handed, Y-up). Colors are returned as stored: authored
//! colors are gamma-space values and baked data is whatever Unity serialized; consumers convert.

use crate::classes::{floats, opt_bool, opt_i64, opt_pptr, req_pptr, vec2, vec3, PPtr};
use crate::error::{Error, Result};
use crate::value::Value;

fn opt_f32(v: &Value, name: &str, default: f32) -> f32 {
    v.get(name).and_then(Value::as_f32).unwrap_or(default)
}

fn opt_i32(v: &Value, name: &str, default: i32) -> i32 {
    i32::try_from(opt_i64(v, name, default.into())).unwrap_or(default)
}

fn opt_color(v: &Value, name: &str, default: [f32; 4]) -> [f32; 4] {
    v.get(name)
        .and_then(|c| floats(c, ["r", "g", "b", "a"]))
        .unwrap_or(default)
}

fn null_or(v: &Value, name: &str) -> PPtr {
    opt_pptr(v, name).unwrap_or_default()
}

/// Rejects values that are not objects, for extractors whose fields are all optional.
fn object<'a>(v: &'a Value, class: &'static str) -> Result<&'a Value> {
    match v {
        Value::Object(_) => Ok(v),
        _ => Err(Error::malformed(format!("{class} value is not an object"))),
    }
}

/// An optional array field: absent is empty, any other shape is an error.
fn array<'a>(v: Option<&'a Value>, class: &'static str, name: &str) -> Result<&'a [Value]> {
    match v {
        None => Ok(&[]),
        Some(a) => a.as_array().ok_or_else(|| Error::missing(class, name)),
    }
}

fn vec3_array(v: Option<&Value>, class: &'static str, name: &str) -> Result<Vec<[f32; 3]>> {
    array(v, class, name)?
        .iter()
        .map(|p| vec3(p).ok_or_else(|| Error::missing(class, name)))
        .collect()
}

/// `SphericalHarmonicsL2` field names in Unity 5.0+ release type trees: the index is padded to
/// two characters.
const SH_NAMES: [&str; 27] = [
    "sh[ 0]", "sh[ 1]", "sh[ 2]", "sh[ 3]", "sh[ 4]", "sh[ 5]", "sh[ 6]", "sh[ 7]", "sh[ 8]",
    "sh[ 9]", "sh[10]", "sh[11]", "sh[12]", "sh[13]", "sh[14]", "sh[15]", "sh[16]", "sh[17]",
    "sh[18]", "sh[19]", "sh[20]", "sh[21]", "sh[22]", "sh[23]", "sh[24]", "sh[25]", "sh[26]",
];

/// Unity 4 (`LightProbes.bakedCoefficients`) names the first ten without padding.
const SH_NAMES_UNPADDED: [&str; 10] = [
    "sh[0]", "sh[1]", "sh[2]", "sh[3]", "sh[4]", "sh[5]", "sh[6]", "sh[7]", "sh[8]", "sh[9]",
];

/// Unity `SphericalHarmonicsL2`: L0..L2 spherical harmonics for red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShL2 {
    /// The 27 coefficients in serialized order, channel-major: `coefficients[channel * 9 + i]`
    /// for channels red, green, blue (Unity's `shr0..shr8`, `shg0..shg8`, `shb0..shb8`), with
    /// `i` ordered L00, L1-1 (y), L10 (z), L11 (x), L2-2 (xy), L2-1 (yz), L20, L21 (xz), L22.
    /// Values are as serialized: no basis or convolution constants are applied.
    pub coefficients: [f32; 27],
}

impl ShL2 {
    /// Coefficients per color channel.
    pub const COEFFS_PER_CHANNEL: usize = 9;

    /// Reads `sh[ 0]`..`sh[26]` (Unity 5.0 - 6000.0), `sh[0]`..`sh[26]` (Unity 4) or an `sh`
    /// array of 27 floats.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "SphericalHarmonicsL2";
        // SPEC-GAP: the channel-major order (9 red, 9 green, 9 blue; L00, L1-1, L10, L11, L2-2,
        // L2-1, L20, L21, L22 within a channel) is taken from the C# `SphericalHarmonicsL2` field
        // order (shr0..shr8, shg0..shg8, shb0..shb8) and assumed to be the `sh[i]` order.
        let mut coefficients = [0f32; 27];
        if let Some(a) = v.get("sh").and_then(Value::as_array) {
            // SPEC-GAP: no type tree seen stores an `sh` array (4.x - 6000.0 all use named
            // fields); the form is accepted defensively.
            if a.len() != coefficients.len() {
                return Err(Error::malformed(format!(
                    "{C} array of {} coefficients",
                    a.len()
                )));
            }
            for (c, x) in coefficients.iter_mut().zip(a) {
                *c = x.as_f32().ok_or_else(|| Error::missing(C, "sh"))?;
            }
            return Ok(Self { coefficients });
        }
        for (i, c) in coefficients.iter_mut().enumerate() {
            *c = v
                .get(SH_NAMES[i])
                .or_else(|| SH_NAMES_UNPADDED.get(i).and_then(|n| v.get(n)))
                .and_then(Value::as_f32)
                .ok_or_else(|| Error::missing(C, SH_NAMES[i]))?;
        }
        Ok(Self { coefficients })
    }

    /// Coefficient `index` (0..9, order as in [`coefficients`](Self::coefficients)) of `channel`
    /// (0 red, 1 green, 2 blue); 0.0 when either is out of range.
    pub fn coeff(&self, channel: usize, index: usize) -> f32 {
        if channel >= 3 || index >= Self::COEFFS_PER_CHANNEL {
            return 0.0;
        }
        self.coefficients[channel * Self::COEFFS_PER_CHANNEL + index]
    }

    fn mul_add(&mut self, other: &ShL2, w: f32) {
        for (c, o) in self.coefficients.iter_mut().zip(other.coefficients) {
            *c += o * w;
        }
    }
}

/// One baked lightmap set: an element of [`LightmapSettings::lightmaps`] (`LightmapData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightmapData {
    /// `m_Lightmap`: the color lightmap (Texture2D).
    pub color: PPtr,
    /// `m_DirLightmap`: the directional lightmap; null in non-directional mode. Unity 5.0 - 5.5
    /// and 4.x call it `m_IndirectLightmap` (in Unity 4 it held the dual-lightmap near map).
    pub dir: PPtr,
    /// `m_ShadowMask` (5.6+): the shadowmask texture; null when unused.
    pub shadow_mask: PPtr,
}

impl LightmapData {
    /// Extracts from a decoded value. `m_Lightmap` is required; the other maps default to null.
    pub fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            color: req_pptr(v, "LightmapData", "m_Lightmap")?,
            dir: opt_pptr(v, "m_DirLightmap")
                .or_else(|| opt_pptr(v, "m_IndirectLightmap"))
                .unwrap_or_default(),
            shadow_mask: null_or(v, "m_ShadowMask"),
        })
    }
}

/// LightmapSettings (class 157): the scene's baked lightmaps and its light-probe set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightmapSettings {
    /// `m_Lightmaps`, indexed by `RendererBase::lightmap_index`. An element that fails to decode
    /// is kept as an all-null [`LightmapData`] so the indices stay aligned.
    pub lightmaps: Vec<LightmapData>,
    /// `m_LightmapsMode` (`LightmapsMode`): 0 NonDirectional, 1 CombinedDirectional (the
    /// default).
    pub lightmaps_mode: i32,
    /// `m_LightProbes`: the scene's baked [`LightProbes`]; null when none were baked.
    pub light_probes: PPtr,
    /// `m_BakedColorSpace` (Unity 4 only: 0 gamma, 1 linear); -1 when absent.
    pub baked_color_space: i32,
}

impl LightmapSettings {
    /// Extracts from a decoded value; every field is optional.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "LightmapSettings";
        object(v, C)?;
        let lightmaps = array(v.get("m_Lightmaps"), C, "m_Lightmaps")?
            .iter()
            .enumerate()
            .map(|(i, l)| {
                LightmapData::from_value(l).unwrap_or_else(|e| {
                    tracing::warn!(index = i, error = %e, "undecodable LightmapData; kept empty");
                    LightmapData::default()
                })
            })
            .collect();
        Ok(Self {
            lightmaps,
            lightmaps_mode: opt_i32(v, "m_LightmapsMode", 1),
            light_probes: null_or(v, "m_LightProbes"),
            baked_color_space: opt_i32(v, "m_BakedColorSpace", -1),
        })
    }
}

/// RenderSettings (class 104): fog, ambient lighting, skybox and default reflection of a scene.
///
/// Fields absent from a version's type tree take Unity's new-scene values, given per field.
// SPEC-GAP: the new-scene defaults are recalled from Unity's scene template, not read from a
// bundle; they only matter for type trees that lack the field.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderSettings {
    /// `m_Fog`. Default `false`.
    pub fog: bool,
    /// `m_FogColor`, as authored. Default (0.5, 0.5, 0.5, 1).
    pub fog_color: [f32; 4],
    /// `m_FogMode` (`FogMode`): 1 Linear, 2 Exponential, 3 ExponentialSquared (default).
    pub fog_mode: i32,
    /// `m_FogDensity` (exponential modes). Default 0.01.
    pub fog_density: f32,
    /// `m_LinearFogStart`. Default 0.
    pub linear_fog_start: f32,
    /// `m_LinearFogEnd`. Default 300.
    pub linear_fog_end: f32,
    /// `m_AmbientSkyColor` (Unity 4: the flat `m_AmbientLight`), as authored. Default
    /// (0.212, 0.227, 0.259, 1).
    pub ambient_sky_color: [f32; 4],
    /// `m_AmbientEquatorColor`, as authored. Default (0.114, 0.125, 0.133, 1).
    pub ambient_equator_color: [f32; 4],
    /// `m_AmbientGroundColor`, as authored. Default (0.047, 0.043, 0.035, 1).
    pub ambient_ground_color: [f32; 4],
    /// `m_AmbientIntensity`. Default 1.
    pub ambient_intensity: f32,
    /// `m_AmbientMode` (`AmbientMode`): 0 Skybox (default), 1 Trilight, 3 Flat, 4 Custom. When
    /// only Unity 4's `m_AmbientLight` exists this is 3.
    pub ambient_mode: i32,
    /// `m_SubtractiveShadowColor`, as authored. Default (0.42, 0.478, 0.627, 1).
    pub subtractive_shadow_color: [f32; 4],
    /// `m_SkyboxMaterial`; null for no skybox.
    pub skybox_material: PPtr,
    /// `m_HaloStrength`. Default 0.5.
    pub halo_strength: f32,
    /// `m_FlareStrength`. Default 1.
    pub flare_strength: f32,
    /// `m_DefaultReflectionMode` (`DefaultReflectionMode`): 0 Skybox (default), 1 Custom.
    pub default_reflection_mode: i32,
    /// `m_DefaultReflectionResolution`. Default 128.
    pub default_reflection_resolution: i32,
    /// `m_ReflectionBounces`. Default 1.
    pub reflection_bounces: i32,
    /// `m_ReflectionIntensity`. Default 1.
    pub reflection_intensity: f32,
    /// `m_CustomReflection`: the cubemap used when `default_reflection_mode` is 1.
    pub custom_reflection: PPtr,
    /// `m_AmbientProbe`: the ambient lighting as SH; all zero when absent or undecodable.
    pub ambient_probe: ShL2,
    /// `m_GeneratedSkyboxReflection`: the cubemap Unity baked from the skybox, used for
    /// reflections when `default_reflection_mode` is 0.
    pub generated_skybox_reflection: PPtr,
    /// `m_Sun`: the Light that drives the procedural skybox's sun; null when unset.
    pub sun: PPtr,
    /// `m_IndirectSpecularColor`, as stored. Default (0.446579, 0.496413, 0.574818, 1).
    pub indirect_specular_color: [f32; 4],
    /// `m_UseRadianceAmbientProbe`. Default `false`.
    pub use_radiance_ambient_probe: bool,
}

/// Unity's new-scene `m_IndirectSpecularColor` (the default skybox's).
const INDIRECT_SPECULAR_DEFAULT: [f32; 4] = [0.446_579, 0.496_413_3, 0.574_817_8, 1.0];

impl RenderSettings {
    /// Extracts from a decoded value; every field is optional.
    pub fn from_value(v: &Value) -> Result<Self> {
        object(v, "RenderSettings")?;
        let legacy_ambient =
            v.get("m_AmbientSkyColor").is_none() && v.get("m_AmbientLight").is_some();
        let ambient_probe = match v.get("m_AmbientProbe").map(ShL2::from_value) {
            Some(Ok(sh)) => sh,
            Some(Err(e)) => {
                tracing::warn!(error = %e, "undecodable m_AmbientProbe; using zero");
                ShL2::default()
            }
            None => ShL2::default(),
        };
        let sky_default = [0.212, 0.227, 0.259, 1.0];
        Ok(Self {
            fog: opt_bool(v, "m_Fog", false),
            fog_color: opt_color(v, "m_FogColor", [0.5, 0.5, 0.5, 1.0]),
            fog_mode: opt_i32(v, "m_FogMode", 3),
            fog_density: opt_f32(v, "m_FogDensity", 0.01),
            linear_fog_start: opt_f32(v, "m_LinearFogStart", 0.0),
            linear_fog_end: opt_f32(v, "m_LinearFogEnd", 300.0),
            ambient_sky_color: if legacy_ambient {
                opt_color(v, "m_AmbientLight", sky_default)
            } else {
                opt_color(v, "m_AmbientSkyColor", sky_default)
            },
            ambient_equator_color: opt_color(
                v,
                "m_AmbientEquatorColor",
                [0.114, 0.125, 0.133, 1.0],
            ),
            ambient_ground_color: opt_color(v, "m_AmbientGroundColor", [0.047, 0.043, 0.035, 1.0]),
            ambient_intensity: opt_f32(v, "m_AmbientIntensity", 1.0),
            ambient_mode: opt_i32(v, "m_AmbientMode", if legacy_ambient { 3 } else { 0 }),
            subtractive_shadow_color: opt_color(
                v,
                "m_SubtractiveShadowColor",
                [0.42, 0.478, 0.627, 1.0],
            ),
            skybox_material: null_or(v, "m_SkyboxMaterial"),
            halo_strength: opt_f32(v, "m_HaloStrength", 0.5),
            flare_strength: opt_f32(v, "m_FlareStrength", 1.0),
            default_reflection_mode: opt_i32(v, "m_DefaultReflectionMode", 0),
            default_reflection_resolution: opt_i32(v, "m_DefaultReflectionResolution", 128),
            reflection_bounces: opt_i32(v, "m_ReflectionBounces", 1),
            reflection_intensity: opt_f32(v, "m_ReflectionIntensity", 1.0),
            custom_reflection: null_or(v, "m_CustomReflection"),
            ambient_probe,
            generated_skybox_reflection: null_or(v, "m_GeneratedSkyboxReflection"),
            sun: null_or(v, "m_Sun"),
            indirect_specular_color: opt_color(
                v,
                "m_IndirectSpecularColor",
                INDIRECT_SPECULAR_DEFAULT,
            ),
            use_radiance_ambient_probe: opt_bool(v, "m_UseRadianceAmbientProbe", false),
        })
    }
}

const INDEX_NAMES: [&str; 4] = ["indices[0]", "indices[1]", "indices[2]", "indices[3]"];
const NEIGHBOR_NAMES: [&str; 4] = [
    "neighbors[0]",
    "neighbors[1]",
    "neighbors[2]",
    "neighbors[3]",
];
const MATRIX3X4_NAMES: [&str; 12] = [
    "e00", "e01", "e02", "e03", "e10", "e11", "e12", "e13", "e20", "e21", "e22", "e23",
];

/// Reads a C array of four ints serialized as fields `name[0]`..`name[3]`, or defensively as
/// an array field named `base`.
fn int4(v: &Value, names: [&str; 4], base: &str) -> Option<[i32; 4]> {
    let conv = |x: &Value| x.as_i64().and_then(|i| i32::try_from(i).ok());
    let mut out = [0i32; 4];
    if let Some(a) = v.get(base).and_then(Value::as_array) {
        if a.len() != out.len() {
            return None;
        }
        for (o, x) in out.iter_mut().zip(a) {
            *o = conv(x)?;
        }
        return Some(out);
    }
    for (o, n) in out.iter_mut().zip(names) {
        *o = conv(v.get(n)?)?;
    }
    Some(out)
}

/// One cell of the light-probe tetrahedralization (`Tetrahedron`). The default is an empty cell
/// that [`LightProbes::interpolate`] skips: every index and neighbor -1, the matrix zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tetrahedron {
    /// `indices[0]`..`indices[3]`: probe indices into [`LightProbes::positions`].
    // SPEC-GAP: outer (hull) cells are believed to mark their missing fourth vertex with a
    // negative index; [`LightProbes::interpolate`] skips any cell with an invalid index.
    pub indices: [i32; 4],
    /// `neighbors[0]`..`neighbors[3]`: adjacent tetrahedra, -1 for none (the default when the
    /// field is absent).
    pub neighbors: [i32; 4],
    /// `matrix` (`Matrix3x4f`), stored row-major by name: `matrix[r * 4 + c]` is `e{r}{c}`, i.e.
    /// `e00, e01, e02, e03, e10, .., e23` (also the type-tree order). Zero when absent.
    pub matrix: [f32; 12],
}

impl Default for Tetrahedron {
    fn default() -> Self {
        Self {
            indices: [-1; 4],
            neighbors: [-1; 4],
            matrix: [0.0; 12],
        }
    }
}

impl Tetrahedron {
    /// Extracts from a decoded value. `indices[i]` are required.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "Tetrahedron";
        let indices =
            int4(v, INDEX_NAMES, "indices").ok_or_else(|| Error::missing(C, "indices"))?;
        let empty = Self::default();
        let neighbors = match v.get(NEIGHBOR_NAMES[0]).or_else(|| v.get("neighbors")) {
            Some(_) => int4(v, NEIGHBOR_NAMES, "neighbors")
                .ok_or_else(|| Error::missing(C, "neighbors"))?,
            None => empty.neighbors,
        };
        let matrix = match v.get("matrix") {
            Some(m) => floats(m, MATRIX3X4_NAMES).ok_or_else(|| Error::missing(C, "matrix"))?,
            None => empty.matrix,
        };
        Ok(Self {
            indices,
            neighbors,
            matrix,
        })
    }
}

/// `LightProbeOcclusion` (5.6+; one per probe in `m_BakedLightOcclusion`): how much of up to four
/// mixed lights in Shadowmask mode reaches the probe, the probes' counterpart of the shadowmask.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeOcclusion {
    /// `m_ProbeOcclusionLightIndex`: each slot's light, as its
    /// [`Light::probe_occlusion_light_index`]; -1 marks an unused slot.
    pub light_index: [i32; 4],
    /// `m_Occlusion`: how much of each slot's light reaches the probe (0 blocked, 1 visible).
    pub occlusion: [f32; 4],
    /// `m_OcclusionMaskChannel`: each slot's shadowmask channel (0..=3); -1 for none.
    pub mask_channel: [i8; 4],
}

impl Default for ProbeOcclusion {
    /// No lights.
    fn default() -> Self {
        Self {
            light_index: [-1; 4],
            occlusion: [0.0; 4],
            mask_channel: [-1; 4],
        }
    }
}

impl ProbeOcclusion {
    /// Extracts from a decoded value: each field is a C array of four, serialized as a
    /// `staticvector` (an array, or bytes for `SInt8`) or as fields `name[0]`..`name[3]`.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "LightProbeOcclusion";
        let get = |name: &'static str, signed_bytes: bool| {
            number4(v, name, signed_bytes).ok_or_else(|| Error::missing(C, name))
        };
        let light_index = get("m_ProbeOcclusionLightIndex", false)?;
        let occlusion = get("m_Occlusion", false)?;
        let mask_channel = get("m_OcclusionMaskChannel", true)?;
        Ok(Self {
            light_index: light_index
                .map(|x| x.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32),
            occlusion: occlusion.map(|x| x as f32),
            mask_channel: mask_channel.map(|x| x.clamp(-128.0, 127.0) as i8),
        })
    }

    /// The visibility on each shadowmask channel: the first slot naming a light on that channel,
    /// clamped to 0..1 (non-finite values count as visible); `None` where no slot does.
    pub fn by_channel(&self) -> [Option<f32>; 4] {
        let mut out = [None; 4];
        for k in 0..4 {
            let Ok(c) = usize::try_from(self.mask_channel[k]) else {
                continue;
            };
            if c < 4 && self.light_index[k] >= 0 && out[c].is_none() {
                out[c] = Some(self.visibility(k));
            }
        }
        out
    }

    /// The visibility of the light whose [`Light::probe_occlusion_light_index`] is `light`
    /// (the first slot naming it, clamped like [`Self::by_channel`]); `None` where no slot does.
    pub fn of_light(&self, light: i32) -> Option<f32> {
        let k = (light >= 0)
            .then(|| self.light_index.iter().position(|&l| l == light))
            .flatten()?;
        Some(self.visibility(k))
    }

    fn visibility(&self, slot: usize) -> f32 {
        let o = self.occlusion[slot];
        if o.is_finite() {
            o.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// A C array of four numbers: an array field `base` (`staticvector`; bytes are read as signed
/// when `signed_bytes`) or fields `base[0]`..`base[3]`.
fn number4(v: &Value, base: &str, signed_bytes: bool) -> Option<[f64; 4]> {
    let num = |x: &Value| {
        x.as_i64()
            .map(|i| i as f64)
            .or_else(|| x.as_f32().map(f64::from))
    };
    let mut out = [0f64; 4];
    match v.get(base) {
        Some(Value::Bytes(b)) => {
            if b.len() != 4 {
                return None;
            }
            for (o, &x) in out.iter_mut().zip(b) {
                *o = if signed_bytes {
                    f64::from(x as i8)
                } else {
                    f64::from(x)
                };
            }
        }
        Some(field) => {
            let a = field.as_array().filter(|a| a.len() == 4)?;
            for (o, x) in out.iter_mut().zip(a) {
                *o = num(x)?;
            }
        }
        None => {
            for (k, o) in out.iter_mut().enumerate() {
                *o = num(v.get(&format!("{base}[{k}]"))?)?;
            }
        }
    }
    Some(out)
}

/// LightProbes (class 258): a scene's baked light probes, referenced by
/// [`LightmapSettings::light_probes`]. Unity 4's LightProbes (class 197, which
/// [`LoadedBundle::light_probes`](crate::LoadedBundle::light_probes) also accepts) kept the same
/// data at the top level (`bakedPositions`, `bakedCoefficients`, `tetrahedra`, `hullRays`);
/// those names are read when the `m_Data` ones are absent.
// SPEC-GAP: the class 197 field names, and the unpadded `sh[0]`..`sh[9]` names of its
// coefficients, are recalled from Unity 4 type trees; no Unity 4 file was at hand to check them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightProbes {
    /// `m_Data.m_Positions`: probe positions (Unity world space).
    pub positions: Vec<[f32; 3]>,
    /// `m_BakedCoefficients`, parallel to [`positions`](Self::positions). When the two counts
    /// differ, both are cut to the shorter one.
    pub coefficients: Vec<ShL2>,
    /// `m_Data.m_Tetrahedralization.m_Tetrahedra`.
    pub tetrahedra: Vec<Tetrahedron>,
    /// `m_Data.m_Tetrahedralization.m_HullRays`.
    pub hull_rays: Vec<[f32; 3]>,
    /// Number of `m_Data.m_ProbeSets` entries (one per probe group); 0 when absent.
    pub probe_set_count: usize,
    /// `m_BakedLightOcclusion` (5.6+), parallel to [`positions`](Self::positions); empty when
    /// absent or when its count differs.
    pub occlusion: Vec<ProbeOcclusion>,
}

/// Barycentric weights below this still count as inside, so points on shared faces and on the
/// hull do not fall through to the nearest-probe fallback.
const INSIDE_EPS: f64 = 1e-5;

impl LightProbes {
    /// Extracts from a decoded value; every field is optional.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "LightProbes";
        object(v, C)?;
        let data = v.get("m_Data");
        let tet = data.and_then(|d| d.get("m_Tetrahedralization"));
        // Unity 4 (class 197) names, read at the top level when the modern field is absent
        // (see the SPEC-GAP on the struct).
        let positions = data
            .and_then(|d| d.get("m_Positions"))
            .or_else(|| v.get("bakedPositions"));
        let coefficients = v
            .get("m_BakedCoefficients")
            .or_else(|| v.get("bakedCoefficients"));
        let tetrahedra = tet
            .and_then(|t| t.get("m_Tetrahedra"))
            .or_else(|| v.get("tetrahedra"));
        let hull_rays = tet
            .and_then(|t| t.get("m_HullRays"))
            .or_else(|| v.get("hullRays"));
        let mut positions = vec3_array(positions, C, "m_Positions")?;
        let mut coefficients = array(coefficients, C, "m_BakedCoefficients")?
            .iter()
            .map(ShL2::from_value)
            .collect::<Result<Vec<_>>>()?;
        if positions.len() != coefficients.len() {
            tracing::warn!(
                positions = positions.len(),
                coefficients = coefficients.len(),
                "light probe count mismatch; keeping the shorter"
            );
            let n = positions.len().min(coefficients.len());
            positions.truncate(n);
            coefficients.truncate(n);
        }
        let tetrahedra = array(tetrahedra, C, "m_Tetrahedra")?
            .iter()
            .map(Tetrahedron::from_value)
            .collect::<Result<_>>()?;
        let hull_rays = vec3_array(hull_rays, C, "m_HullRays")?;
        let probe_set_count = data
            .and_then(|d| d.get("m_ProbeSets"))
            .and_then(Value::as_array)
            .map_or(0, <[Value]>::len);
        let mut occlusion = match v.get("m_BakedLightOcclusion").and_then(Value::as_array) {
            Some(a) => a
                .iter()
                .map(ProbeOcclusion::from_value)
                .collect::<Result<Vec<_>>>()?,
            None => Vec::new(),
        };
        if !occlusion.is_empty() && occlusion.len() != positions.len() {
            tracing::warn!(
                positions = positions.len(),
                occlusion = occlusion.len(),
                "light probe occlusion count mismatch; ignoring the occlusion"
            );
            occlusion.clear();
        }
        Ok(Self {
            positions,
            coefficients,
            tetrahedra,
            hull_rays,
            probe_set_count,
            occlusion,
        })
    }

    /// Number of usable probes: positions that have coefficients.
    fn usable(&self) -> usize {
        self.positions.len().min(self.coefficients.len())
    }

    /// Up to `K` usable probes closest to `p`, nearest first: `(squared distance, index)` and
    /// the number filled. Ties keep the lower index first.
    fn nearest_k<const K: usize>(&self, p: [f32; 3]) -> ([(f64, usize); K], usize) {
        let mut best = [(f64::INFINITY, 0usize); K];
        let mut len = 0;
        for (i, q) in self.positions[..self.usable()].iter().enumerate() {
            let d2 = dist2(p, *q);
            if !d2.is_finite() {
                continue;
            }
            if len < K {
                best[len] = (d2, i);
                len += 1;
            } else if K > 0 && d2 < best[K - 1].0 {
                best[K - 1] = (d2, i);
            } else {
                continue;
            }
            let mut j = len - 1;
            while j > 0 && best[j].0 < best[j - 1].0 {
                best.swap(j, j - 1);
                j -= 1;
            }
        }
        (best, len)
    }

    /// Index of the probe closest to `p` (Unity space); `None` without probes or when `p` is
    /// not finite.
    pub fn nearest(&self, p: [f32; 3]) -> Option<usize> {
        let (best, len) = self.nearest_k::<1>(p);
        (len > 0).then_some(best[0].1)
    }

    /// Light-probe lighting at `p` (Unity space). Inside the tetrahedralization this is the
    /// barycentric blend of the enclosing tetrahedron's four probes, with the weights computed
    /// from the probe positions (the serialized [`Tetrahedron::matrix`] is not used). Elsewhere
    /// (outside the hull, or when no cell is valid) it falls back to inverse-square-distance
    /// weighting of the four nearest probes, returning a probe unchanged when `p` sits on it.
    /// `None` without probes or when `p` is not finite.
    ///
    /// Cells are tested in order, so a query costs O(tetrahedra); cache results per renderer.
    pub fn interpolate(&self, p: [f32; 3]) -> Option<ShL2> {
        let (w, len) = self.weights(p)?;
        let mut out = ShL2::default();
        for &(i, wi) in &w[..len] {
            out.mul_add(&self.coefficients[i], wi as f32);
        }
        Some(out)
    }

    /// The baked visibility of the Shadowmask-mode mixed lights at `p` (Unity space), by
    /// shadowmask channel (Unity's `unity_ProbesOcclusion`): the probes' [`ProbeOcclusion`]
    /// blended with the weights of [`Self::interpolate`]. A probe naming no light on a channel
    /// counts as visible there. `None` without occlusion data, or as [`Self::interpolate`].
    pub fn occlusion(&self, p: [f32; 3]) -> Option<[f32; 4]> {
        if self.occlusion.len() < self.usable() {
            return None;
        }
        let (w, len) = self.weights(p)?;
        let mut out = [0f64; 4];
        for &(i, wi) in &w[..len] {
            for (o, c) in out.iter_mut().zip(self.occlusion[i].by_channel()) {
                *o += wi * f64::from(c.unwrap_or(1.0));
            }
        }
        Some(out.map(|o| o.clamp(0.0, 1.0) as f32))
    }

    /// The baked visibility at `p` (Unity space) of the light whose
    /// [`Light::probe_occlusion_light_index`] is `light`, blended like [`Self::occlusion`] (a
    /// probe naming no slot for it counts as visible). Unity dims a Subtractive-mode main light by
    /// it on renderers without lightmaps: their only shadows from static objects. `None` without
    /// occlusion data, for a negative `light`, or as [`Self::interpolate`].
    pub fn light_occlusion(&self, p: [f32; 3], light: i32) -> Option<f32> {
        if self.occlusion.len() < self.usable() || light < 0 {
            return None;
        }
        let (w, len) = self.weights(p)?;
        let visible = |i: usize| f64::from(self.occlusion[i].of_light(light).unwrap_or(1.0));
        let sum: f64 = w[..len].iter().map(|&(i, wi)| wi * visible(i)).sum();
        Some(sum.clamp(0.0, 1.0) as f32)
    }

    /// The probes lighting `p` and their weights (see [`Self::interpolate`]), with the number
    /// used; a probe `p` sits on comes alone at weight 1.
    fn weights(&self, p: [f32; 3]) -> Option<([(usize, f64); 4], usize)> {
        if !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        let n = self.usable();
        if n == 0 {
            return None;
        }
        for t in &self.tetrahedra {
            let mut idx = [0usize; 4];
            let mut valid = true;
            for (o, &i) in idx.iter_mut().zip(&t.indices) {
                match usize::try_from(i) {
                    Ok(i) if i < n => *o = i,
                    _ => valid = false,
                }
            }
            if !valid {
                continue;
            }
            let corners = idx.map(|i| self.positions[i]);
            let Some(w) = barycentric(p, corners) else {
                continue;
            };
            if w.iter().all(|&x| x >= -INSIDE_EPS) {
                return Some(([0, 1, 2, 3].map(|k| (idx[k], w[k])), 4));
            }
        }
        let (best, len) = self.nearest_k::<4>(p);
        if len == 0 {
            return None;
        }
        let mut out = [(0usize, 0f64); 4];
        if best[0].0 <= 1e-12 {
            out[0] = (best[0].1, 1.0);
            return Some((out, 1));
        }
        let total: f64 = best[..len].iter().map(|(d2, _)| 1.0 / d2).sum();
        for (o, (d2, i)) in out.iter_mut().zip(&best[..len]) {
            *o = (*i, 1.0 / d2 / total);
        }
        Some((out, len))
    }
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f64 {
    (0..3)
        .map(|k| (f64::from(a[k]) - f64::from(b[k])).powi(2))
        .sum()
}

/// Barycentric weights of `p` for the tetrahedron `t` (weight `k` belongs to corner `k`), or
/// `None` when the cell is degenerate.
fn barycentric(p: [f32; 3], t: [[f32; 3]; 4]) -> Option<[f64; 4]> {
    let d = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| f64::from(a[k]) - f64::from(b[k]));
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (e1, e2, e3, q) = (d(t[1], t[0]), d(t[2], t[0]), d(t[3], t[0]), d(p, t[0]));
    let det = dot(e1, cross(e2, e3));
    // |det| is six times the volume: compare it with the edge lengths so flat cells of any size
    // are rejected. NaN fails the comparison, so non-finite corners are rejected too.
    let scale = dot(e1, e1).sqrt() * dot(e2, e2).sqrt() * dot(e3, e3).sqrt();
    let solid = det.abs() > scale * 1e-9;
    if !solid {
        return None;
    }
    let u = dot(q, cross(e2, e3)) / det;
    let v = dot(e1, cross(q, e3)) / det;
    let w = dot(e1, cross(e2, q)) / det;
    Some([1.0 - u - v - w, u, v, w])
}

/// Light (class 108).
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// `m_GameObject`.
    pub game_object: PPtr,
    /// `m_Enabled`. Default `true`.
    pub enabled: bool,
    /// `m_Type` (`LightType`): 0 Spot, 1 Directional, 2 Point (default), 3 Rectangle, 4 Disc.
    pub kind: i32,
    /// `m_Color`, as authored. Default white.
    pub color: [f32; 4],
    /// `m_Intensity`. Default 1.
    pub intensity: f32,
    /// `m_Range` (point and spot lights). Default 10.
    pub range: f32,
    /// `m_SpotAngle`: full outer cone angle in degrees. Default 30.
    pub spot_angle: f32,
    /// `m_InnerSpotAngle` (2019.1+): full inner cone angle in degrees. When absent (2018.4 and
    /// older) it is derived from [`spot_angle`](Self::spot_angle) as
    /// `2 atan(tan(spot_angle / 2) * 46 / 64)`, which is 21.80208 for the default 30 degrees, and
    /// it then never exceeds `spot_angle`.
    pub inner_spot_angle: f32,
    /// `m_CookieSize` (directional-light cookie size). Default 10.
    pub cookie_size: f32,
    /// `m_Cookie`: cookie texture; null when unset.
    pub cookie: PPtr,
    /// `m_Shadows.m_Type` (`LightShadows`): 0 None (default), 1 Hard, 2 Soft.
    pub shadows_type: i32,
    /// `m_Shadows.m_Strength`. Default 1.
    pub shadow_strength: f32,
    /// `m_Shadows.m_Bias`: how far realtime shadow casters are pushed away from the light, in
    /// shadow-map texels. Default 0.05.
    pub shadow_bias: f32,
    /// `m_Shadows.m_NormalBias`: how far realtime shadow casters shrink along their normals, in
    /// shadow-map texels. Default 0.4.
    pub shadow_normal_bias: f32,
    /// `LightmapBakeType`: 1 Mixed, 2 Baked, 4 Realtime (default). Read from
    /// `m_BakingOutput.lightmapBakeMode.lightmapBakeType` (2017.3+) when present, else from
    /// `m_Lightmapping`.
    pub bake_type: i32,
    /// `m_BakingOutput.lightmapBakeMode.mixedLightingMode` (`MixedLightingMode`, 2018+). Default 0
    /// (IndirectOnly).
    pub mixed_lighting_mode: i32,
    /// `m_BakingOutput.isBaked` (Unity 5.0 - 5.5: `m_ActuallyLightmapped`): whether the last bake
    /// included this light. Default `false`.
    pub is_baked: bool,
    /// `m_BakingOutput.occlusionMaskChannel` (5.6+): the shadowmask channel (0..=3) holding the
    /// baked shadows of a mixed light in Shadowmask mode. Default -1 (none).
    pub occlusion_mask_channel: i32,
    /// `m_BakingOutput.probeOcclusionLightIndex` (5.6+): the light's index in the light probes'
    /// baked occlusion (`LightProbeOcclusion.m_ProbeOcclusionLightIndex`). Default -1 (none).
    pub probe_occlusion_light_index: i32,
    /// `m_RenderMode` (`LightRenderMode`): 0 Auto (default), 1 ForcePixel, 2 ForceVertex.
    pub render_mode: i32,
    /// `m_CullingMask.m_Bits`: the layers this light affects. Default all.
    pub culling_mask: u32,
    /// `m_BounceIntensity`. Default 1.
    pub bounce_intensity: f32,
    /// `m_ColorTemperature` in kelvin. Default 6570.
    pub color_temperature: f32,
    /// `m_UseColorTemperature`. Default `false`.
    pub use_color_temperature: bool,
    /// `m_AreaSize` (area lights). Default (1, 1).
    pub area_size: [f32; 2],
}

/// The inner cone angle (degrees) of a spot light whose type tree has no `m_InnerSpotAngle`:
/// `2 atan(tan(spot_angle / 2) * 46 / 64)`, at most `spot_angle`. A NaN angle gives NaN.
// SPEC-GAP: this is the fallback URP uses for lights without an inner angle (believed to follow
// the built-in pipeline's fixed spot falloff); what Unity itself stores when it upgrades a
// pre-2019.1 light was not confirmed.
fn default_inner_spot_angle(spot_angle: f32) -> f32 {
    // Unity keeps spot angles within 1..179 degrees; out-of-range data is clamped to a half
    // sphere. atan2(k sin, cos) equals atan(k tan) below 90 degrees and has no pole at 90, so
    // 180 maps to 180.
    let half = (f64::from(spot_angle).clamp(0.0, 180.0) * 0.5).to_radians();
    let inner = (2.0 * (half.sin() * (46.0 / 64.0)).atan2(half.cos())).to_degrees();
    (inner as f32).min(spot_angle)
}

impl Light {
    /// Extracts from a decoded value. `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        let shadows = v.get("m_Shadows");
        let spot_angle = opt_f32(v, "m_SpotAngle", 30.0);
        let baking = v.get("m_BakingOutput");
        let bake_mode = baking.and_then(|b| b.get("lightmapBakeMode"));
        let bake_type = bake_mode
            .and_then(|m| m.get("lightmapBakeType"))
            .and_then(Value::as_i64)
            .and_then(|t| i32::try_from(t).ok())
            .unwrap_or_else(|| opt_i32(v, "m_Lightmapping", 4));
        let is_baked = match baking.and_then(|b| b.get("isBaked")) {
            Some(b) => b.as_bool().unwrap_or(false),
            None => opt_bool(v, "m_ActuallyLightmapped", false),
        };
        Ok(Self {
            game_object: req_pptr(v, "Light", "m_GameObject")?,
            enabled: opt_bool(v, "m_Enabled", true),
            kind: opt_i32(v, "m_Type", 2),
            color: opt_color(v, "m_Color", [1.0; 4]),
            intensity: opt_f32(v, "m_Intensity", 1.0),
            range: opt_f32(v, "m_Range", 10.0),
            spot_angle,
            inner_spot_angle: v
                .get("m_InnerSpotAngle")
                .and_then(Value::as_f32)
                .unwrap_or_else(|| default_inner_spot_angle(spot_angle)),
            cookie_size: opt_f32(v, "m_CookieSize", 10.0),
            cookie: null_or(v, "m_Cookie"),
            shadows_type: shadows.map_or(0, |s| opt_i32(s, "m_Type", 0)),
            shadow_strength: shadows.map_or(1.0, |s| opt_f32(s, "m_Strength", 1.0)),
            shadow_bias: shadows.map_or(0.05, |s| opt_f32(s, "m_Bias", 0.05)),
            shadow_normal_bias: shadows.map_or(0.4, |s| opt_f32(s, "m_NormalBias", 0.4)),
            bake_type,
            mixed_lighting_mode: bake_mode.map_or(0, |m| opt_i32(m, "mixedLightingMode", 0)),
            is_baked,
            occlusion_mask_channel: baking.map_or(-1, |b| opt_i32(b, "occlusionMaskChannel", -1)),
            probe_occlusion_light_index: baking
                .map_or(-1, |b| opt_i32(b, "probeOcclusionLightIndex", -1)),
            render_mode: opt_i32(v, "m_RenderMode", 0),
            culling_mask: v
                .get("m_CullingMask")
                .and_then(|m| m.get("m_Bits"))
                .and_then(Value::as_u64)
                .and_then(|b| u32::try_from(b).ok())
                .unwrap_or(u32::MAX),
            bounce_intensity: opt_f32(v, "m_BounceIntensity", 1.0),
            color_temperature: opt_f32(v, "m_ColorTemperature", 6570.0),
            use_color_temperature: opt_bool(v, "m_UseColorTemperature", false),
            area_size: v.get("m_AreaSize").and_then(vec2).unwrap_or([1.0, 1.0]),
        })
    }
}

/// ReflectionProbe (class 215).
#[derive(Debug, Clone, PartialEq)]
pub struct ReflectionProbe {
    /// `m_GameObject`.
    pub game_object: PPtr,
    /// `m_Enabled`. Default `true`.
    pub enabled: bool,
    /// `m_Type` (`ReflectionProbeType`): 0 Cube (default), 1 Card.
    pub kind: i32,
    /// `m_Mode` (`ReflectionProbeMode`): 0 Baked (default), 1 Realtime, 2 Custom.
    pub mode: i32,
    /// `m_RefreshMode` (`ReflectionProbeRefreshMode`): 0 OnAwake (default), 1 EveryFrame,
    /// 2 ViaScripting.
    pub refresh_mode: i32,
    /// `m_BoxSize`: size of the influence box, centred on the transform plus
    /// [`box_offset`](Self::box_offset). Default (10, 10, 10).
    pub size: [f32; 3],
    /// `m_BoxOffset`. Default zero.
    pub box_offset: [f32; 3],
    /// `m_Importance`: higher wins where probes overlap. Default 1.
    pub importance: i32,
    /// `m_IntensityMultiplier`. Default 1.
    pub intensity: f32,
    /// `m_BlendDistance`. Default 1.
    pub blend_distance: f32,
    /// `m_BoxProjection`. Default `false`.
    pub box_projection: bool,
    /// `m_BakedTexture`: the baked cubemap (baked mode); null when not baked.
    pub baked_texture: PPtr,
    /// `m_CustomBakedTexture`: the cubemap of custom mode; null when unset.
    pub custom_baked_texture: PPtr,
}

impl ReflectionProbe {
    /// Extracts from a decoded value. `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            game_object: req_pptr(v, "ReflectionProbe", "m_GameObject")?,
            enabled: opt_bool(v, "m_Enabled", true),
            kind: opt_i32(v, "m_Type", 0),
            mode: opt_i32(v, "m_Mode", 0),
            refresh_mode: opt_i32(v, "m_RefreshMode", 0),
            size: v.get("m_BoxSize").and_then(vec3).unwrap_or([10.0; 3]),
            box_offset: v.get("m_BoxOffset").and_then(vec3).unwrap_or_default(),
            importance: opt_i32(v, "m_Importance", 1),
            intensity: opt_f32(v, "m_IntensityMultiplier", 1.0),
            blend_distance: opt_f32(v, "m_BlendDistance", 1.0),
            box_projection: opt_bool(v, "m_BoxProjection", false),
            baked_texture: null_or(v, "m_BakedTexture"),
            custom_baked_texture: null_or(v, "m_CustomBakedTexture"),
        })
    }
}

/// Skybox component (class 45): a per-camera skybox override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skybox {
    /// `m_GameObject`.
    pub game_object: PPtr,
    /// `m_Enabled`. Default `true`.
    pub enabled: bool,
    /// `m_CustomSkybox`: the skybox material; null when unset.
    pub custom_skybox: PPtr,
}

impl Skybox {
    /// Extracts from a decoded value. `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            game_object: req_pptr(v, "Skybox", "m_GameObject")?,
            enabled: opt_bool(v, "m_Enabled", true),
            custom_skybox: null_or(v, "m_CustomSkybox"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::test_values::{obj, pptr, s, v3};
    use crate::classes::{MeshRenderer, RendererBase};

    fn f(x: f32) -> Value {
        Value::Float(x)
    }
    fn i(x: i64) -> Value {
        Value::Int(x)
    }
    fn u(x: u64) -> Value {
        Value::UInt(x)
    }
    fn color(c: [f32; 4]) -> Value {
        obj(
            "ColorRGBA",
            vec![
                ("r", f(c[0])),
                ("g", f(c[1])),
                ("b", f(c[2])),
                ("a", f(c[3])),
            ],
        )
    }
    fn p(path_id: i64) -> PPtr {
        PPtr {
            file_id: 0,
            path_id,
        }
    }
    /// A 2022.3-named SH value with coefficient `k` set to `coef(k)`.
    fn sh_value(coef: impl Fn(usize) -> f32) -> Value {
        obj(
            "SphericalHarmonicsL2",
            SH_NAMES
                .iter()
                .enumerate()
                .map(|(k, n)| (*n, f(coef(k))))
                .collect(),
        )
    }
    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-4 * b.abs().max(1.0)
    }

    #[test]
    fn sh_reads_padded_unpadded_and_array_forms() {
        let sh = ShL2::from_value(&sh_value(|k| k as f32)).unwrap();
        assert_eq!(sh.coefficients[26], 26.0);
        assert_eq!(sh.coeff(0, 0), 0.0, "red L00");
        assert_eq!(sh.coeff(0, 3), 3.0, "red L11 (x)");
        assert_eq!(sh.coeff(1, 0), 9.0, "green L00");
        assert_eq!(sh.coeff(2, 8), 26.0, "blue L22");
        assert_eq!((sh.coeff(3, 0), sh.coeff(0, 9)), (0.0, 0.0), "out of range");

        // Unity 4 names the first ten without padding.
        let names: Vec<String> = (0..27).map(|k| format!("sh[{k}]")).collect();
        let unpadded = obj(
            "LightmapData",
            names
                .iter()
                .enumerate()
                .map(|(k, n)| (n.as_str(), f(2.0 * k as f32)))
                .collect(),
        );
        let sh = ShL2::from_value(&unpadded).unwrap();
        assert_eq!((sh.coeff(0, 1), sh.coeff(1, 1)), (2.0, 20.0));

        let array = obj(
            "SphericalHarmonicsL2",
            vec![(
                "sh",
                Value::Array((0..27).map(|k| f(-(k as f32))).collect()),
            )],
        );
        assert_eq!(ShL2::from_value(&array).unwrap().coeff(2, 8), -26.0);

        // Missing or short data is an error, never a panic.
        assert!(ShL2::from_value(&obj("SphericalHarmonicsL2", vec![("sh[ 0]", f(1.0))])).is_err());
        assert!(ShL2::from_value(&obj(
            "SphericalHarmonicsL2",
            vec![("sh", Value::Array(vec![f(1.0)]))]
        ))
        .is_err());
        assert!(ShL2::from_value(&Value::Int(3)).is_err());
    }

    #[test]
    fn lightmap_settings_fields_legacy_names_and_defaults() {
        let data = |color: i64, dir_name: &str, dir: i64, mask: i64| {
            obj(
                "LightmapData",
                vec![
                    ("m_Lightmap", pptr(0, color)),
                    (dir_name, pptr(0, dir)),
                    ("m_ShadowMask", pptr(0, mask)),
                ],
            )
        };
        let v = obj(
            "LightmapSettings",
            vec![
                (
                    "m_EnlightenSceneMapping",
                    obj("EnlightenSceneMapping", vec![]),
                ),
                ("m_LightProbes", pptr(0, 77)),
                (
                    "m_Lightmaps",
                    Value::Array(vec![
                        data(10, "m_DirLightmap", 11, 12),
                        data(20, "m_IndirectLightmap", 21, 0),
                        obj("LightmapData", vec![]),
                    ]),
                ),
                ("m_LightmapsMode", i(0)),
            ],
        );
        let s = LightmapSettings::from_value(&v).unwrap();
        assert_eq!(s.lightmaps.len(), 3);
        assert_eq!(
            s.lightmaps[0],
            LightmapData {
                color: p(10),
                dir: p(11),
                shadow_mask: p(12)
            }
        );
        assert_eq!(
            s.lightmaps[1],
            LightmapData {
                color: p(20),
                dir: p(21),
                shadow_mask: p(0)
            },
            "5.0-5.5 name"
        );
        assert_eq!(
            s.lightmaps[2],
            LightmapData::default(),
            "an undecodable entry keeps its index"
        );
        assert_eq!(
            (s.lightmaps_mode, s.light_probes, s.baked_color_space),
            (0, p(77), -1)
        );

        let old = LightmapSettings::from_value(&obj(
            "LightmapSettings",
            vec![("m_BakedColorSpace", i(1))],
        ))
        .unwrap();
        assert!(old.lightmaps.is_empty() && old.light_probes.is_null());
        assert_eq!((old.lightmaps_mode, old.baked_color_space), (1, 1));
        assert!(LightmapSettings::from_value(&Value::Int(0)).is_err());
        assert!(LightmapSettings::from_value(&obj(
            "LightmapSettings",
            vec![("m_Lightmaps", i(4))]
        ))
        .is_err());
        assert!(
            LightmapData::from_value(&obj("LightmapData", vec![])).is_err(),
            "m_Lightmap is required"
        );
    }

    #[test]
    fn render_settings_fields_and_defaults() {
        let v = obj(
            "RenderSettings",
            vec![
                ("m_Fog", Value::Bool(true)),
                ("m_FogColor", color([0.5, 0.6, 0.7, 1.0])),
                ("m_FogMode", i(1)),
                ("m_FogDensity", f(0.02)),
                ("m_LinearFogStart", f(10.0)),
                ("m_LinearFogEnd", f(200.0)),
                ("m_AmbientSkyColor", color([0.1, 0.2, 0.3, 1.0])),
                ("m_AmbientEquatorColor", color([0.2, 0.2, 0.2, 1.0])),
                ("m_AmbientGroundColor", color([0.3, 0.2, 0.1, 1.0])),
                ("m_AmbientIntensity", f(1.5)),
                ("m_AmbientMode", i(1)),
                ("m_SubtractiveShadowColor", color([0.4, 0.4, 0.5, 1.0])),
                ("m_SkyboxMaterial", pptr(0, 5)),
                ("m_HaloStrength", f(0.25)),
                ("m_FlareStrength", f(0.75)),
                ("m_FlareFadeSpeed", f(3.0)),
                ("m_DefaultReflectionMode", i(1)),
                ("m_DefaultReflectionResolution", i(256)),
                ("m_ReflectionBounces", i(2)),
                ("m_ReflectionIntensity", f(0.8)),
                ("m_CustomReflection", pptr(0, 6)),
                (
                    "m_AmbientProbe",
                    sh_value(|k| if k % 9 == 0 { 0.5 } else { 0.0 }),
                ),
                ("m_GeneratedSkyboxReflection", pptr(0, 7)),
                ("m_Sun", pptr(0, 8)),
                ("m_IndirectSpecularColor", color([0.4, 0.5, 0.6, 1.0])),
                ("m_UseRadianceAmbientProbe", Value::Bool(true)),
            ],
        );
        let r = RenderSettings::from_value(&v).unwrap();
        assert!(r.fog && r.use_radiance_ambient_probe);
        assert_eq!((r.fog_color, r.fog_mode), ([0.5, 0.6, 0.7, 1.0], 1));
        assert_eq!(
            (r.fog_density, r.linear_fog_start, r.linear_fog_end),
            (0.02, 10.0, 200.0)
        );
        assert_eq!(r.ambient_sky_color, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(r.ambient_equator_color, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!(r.ambient_ground_color, [0.3, 0.2, 0.1, 1.0]);
        assert_eq!((r.ambient_intensity, r.ambient_mode), (1.5, 1));
        assert_eq!(r.subtractive_shadow_color, [0.4, 0.4, 0.5, 1.0]);
        assert_eq!((r.skybox_material, r.custom_reflection), (p(5), p(6)));
        assert_eq!((r.generated_skybox_reflection, r.sun), (p(7), p(8)));
        assert_eq!((r.halo_strength, r.flare_strength), (0.25, 0.75));
        assert_eq!(
            (
                r.default_reflection_mode,
                r.default_reflection_resolution,
                r.reflection_bounces
            ),
            (1, 256, 2)
        );
        assert_eq!(r.reflection_intensity, 0.8);
        assert_eq!(
            [
                r.ambient_probe.coeff(0, 0),
                r.ambient_probe.coeff(1, 0),
                r.ambient_probe.coeff(2, 0)
            ],
            [0.5; 3]
        );
        assert_eq!(r.ambient_probe.coeff(0, 1), 0.0);
        assert_eq!(r.indirect_specular_color, [0.4, 0.5, 0.6, 1.0]);

        // Absent fields take Unity's new-scene values.
        let d = RenderSettings::from_value(&obj("RenderSettings", vec![])).unwrap();
        assert!(!d.fog && !d.use_radiance_ambient_probe);
        assert_eq!(
            (d.fog_mode, d.fog_density, d.linear_fog_end),
            (3, 0.01, 300.0)
        );
        assert_eq!((d.ambient_mode, d.ambient_intensity), (0, 1.0));
        assert_eq!(d.ambient_sky_color, [0.212, 0.227, 0.259, 1.0]);
        assert_eq!(d.ambient_probe, ShL2::default());
        assert!(
            d.skybox_material.is_null()
                && d.sun.is_null()
                && d.generated_skybox_reflection.is_null()
        );
        assert_eq!(
            (
                d.default_reflection_resolution,
                d.reflection_bounces,
                d.reflection_intensity
            ),
            (128, 1, 1.0)
        );
        assert_eq!(d.indirect_specular_color, INDIRECT_SPECULAR_DEFAULT);

        // Unity 4 had one flat ambient color.
        let old = obj(
            "RenderSettings",
            vec![("m_AmbientLight", color([0.3, 0.3, 0.3, 1.0]))],
        );
        let old = RenderSettings::from_value(&old).unwrap();
        assert_eq!(
            (old.ambient_mode, old.ambient_sky_color),
            (3, [0.3, 0.3, 0.3, 1.0])
        );
        // An undecodable probe is zero rather than failing the whole object.
        let bad = obj(
            "RenderSettings",
            vec![("m_AmbientProbe", obj("SphericalHarmonicsL2", vec![]))],
        );
        assert_eq!(
            RenderSettings::from_value(&bad).unwrap().ambient_probe,
            ShL2::default()
        );
        assert!(RenderSettings::from_value(&Value::Bool(true)).is_err());
    }

    fn tetra_value(indices: [i64; 4]) -> Value {
        let mut fields: Vec<(&str, Value)> = INDEX_NAMES
            .iter()
            .zip(indices)
            .map(|(n, x)| (*n, i(x)))
            .collect();
        fields.extend(
            NEIGHBOR_NAMES
                .iter()
                .zip([1, -1, 2, -1])
                .map(|(n, x)| (*n, i(x))),
        );
        let m = MATRIX3X4_NAMES
            .iter()
            .enumerate()
            .map(|(k, n)| (*n, f(k as f32)))
            .collect();
        fields.push(("matrix", obj("Matrix3x4f", m)));
        obj("Tetrahedron", fields)
    }

    fn probes_value(positions: &[[f32; 3]], l00: &[f32], tetrahedra: Vec<Value>) -> Value {
        let sets = vec![obj(
            "ProbeSetIndex",
            vec![("m_Offset", i(0)), ("m_Size", i(4))],
        )];
        let data = obj(
            "LightProbeData",
            vec![
                (
                    "m_Tetrahedralization",
                    obj(
                        "ProbeSetTetrahedralization",
                        vec![
                            ("m_Tetrahedra", Value::Array(tetrahedra)),
                            ("m_HullRays", Value::Array(vec![v3(0.0, 1.0, 0.0)])),
                        ],
                    ),
                ),
                ("m_ProbeSets", Value::Array(sets)),
                (
                    "m_Positions",
                    Value::Array(positions.iter().map(|q| v3(q[0], q[1], q[2])).collect()),
                ),
            ],
        );
        let coefficients = l00
            .iter()
            .map(|c| sh_value(|k| if k % 9 == 0 { *c } else { 0.0 }))
            .collect();
        obj(
            "LightProbes",
            vec![
                ("m_Name", s("")),
                ("m_Data", data),
                ("m_BakedCoefficients", Value::Array(coefficients)),
            ],
        )
    }

    #[test]
    fn light_probes_fields_count_mismatch_and_legacy_names() {
        let v = probes_value(
            &[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[1.0, 2.0],
            vec![tetra_value([0, 1, 2, -1])],
        );
        let lp = LightProbes::from_value(&v).unwrap();
        assert_eq!(
            (lp.positions.len(), lp.coefficients.len()),
            (2, 2),
            "cut to the shorter list"
        );
        assert_eq!(lp.positions[1], [1.0, 0.0, 0.0]);
        assert_eq!(lp.coefficients[1].coeff(2, 0), 2.0);
        let t = lp.tetrahedra[0];
        assert_eq!((t.indices, t.neighbors), ([0, 1, 2, -1], [1, -1, 2, -1]));
        assert_eq!(
            (t.matrix[0], t.matrix[3], t.matrix[4], t.matrix[11]),
            (0.0, 3.0, 4.0, 11.0),
            "row-major e{{r}}{{c}}"
        );
        assert_eq!(
            (lp.hull_rays.clone(), lp.probe_set_count),
            (vec![[0.0, 1.0, 0.0]], 1)
        );

        assert_eq!(
            LightProbes::from_value(&obj("LightProbes", vec![])).unwrap(),
            LightProbes::default()
        );
        assert!(
            LightProbes::from_value(&probes_value(&[], &[], vec![obj("Tetrahedron", vec![])]))
                .is_err()
        );
        assert!(LightProbes::from_value(&Value::Array(vec![])).is_err());
        let no_neighbors = obj(
            "Tetrahedron",
            INDEX_NAMES.iter().map(|n| (*n, i(0))).collect(),
        );
        assert_eq!(
            Tetrahedron::from_value(&no_neighbors).unwrap().neighbors,
            [-1; 4]
        );

        // Unity 4 (class 197): the same data at the top level, unpadded SH names.
        let names: Vec<String> = (0..27).map(|k| format!("sh[{k}]")).collect();
        let sh4 = obj(
            "LightmapData",
            names.iter().map(|n| (n.as_str(), f(0.25))).collect(),
        );
        let old = obj(
            "LightProbes",
            vec![
                ("bakedPositions", Value::Array(vec![v3(1.0, 2.0, 3.0)])),
                ("bakedCoefficients", Value::Array(vec![sh4])),
                ("tetrahedra", Value::Array(vec![])),
                ("hullRays", Value::Array(vec![v3(0.0, 0.0, 1.0)])),
            ],
        );
        let old = LightProbes::from_value(&old).unwrap();
        assert_eq!(
            (old.positions, old.hull_rays),
            (vec![[1.0, 2.0, 3.0]], vec![[0.0, 0.0, 1.0]])
        );
        assert_eq!(old.coefficients[0].coeff(1, 4), 0.25);
    }

    /// One tetrahedron; probe `k` has red L00 = 10^k and green L00 = k.
    fn tetra_probes() -> LightProbes {
        let coefficients = (0..4)
            .map(|k| {
                let mut sh = ShL2::default();
                sh.coefficients[0] = 10f32.powi(k);
                sh.coefficients[9] = k as f32;
                sh
            })
            .collect();
        LightProbes {
            positions: vec![
                [-5.0, 0.0, -5.0],
                [5.0, 0.0, -5.0],
                [0.0, 0.0, 5.0],
                [0.0, 5.0, 0.0],
            ],
            coefficients,
            tetrahedra: vec![Tetrahedron {
                indices: [0, 1, 2, 3],
                neighbors: [-1; 4],
                matrix: [0.0; 12],
            }],
            hull_rays: Vec::new(),
            probe_set_count: 1,
            occlusion: Vec::new(),
        }
    }

    #[test]
    fn probe_occlusion_reads_static_vectors_and_named_fields() {
        // 2022.3: staticvectors, the SInt8 channels as bytes.
        let v = obj(
            "LightProbeOcclusion",
            vec![
                (
                    "m_ProbeOcclusionLightIndex",
                    Value::Array(vec![i(3), i(0), i(-1), i(-1)]),
                ),
                (
                    "m_Occlusion",
                    Value::Array(vec![f(0.25), f(1.0), f(0.0), f(0.0)]),
                ),
                (
                    "m_OcclusionMaskChannel",
                    Value::Bytes(vec![1, 0, 0xFF, 0xFF]),
                ),
            ],
        );
        let o = ProbeOcclusion::from_value(&v).unwrap();
        assert_eq!(
            (o.light_index, o.mask_channel),
            ([3, 0, -1, -1], [1, 0, -1, -1])
        );
        assert_eq!(o.occlusion, [0.25, 1.0, 0.0, 0.0]);
        assert_eq!(o.by_channel(), [Some(1.0), Some(0.25), None, None]);
        // C arrays as `name[k]` fields, channels as ints.
        let mut fields = Vec::new();
        let bases = [
            "m_ProbeOcclusionLightIndex",
            "m_Occlusion",
            "m_OcclusionMaskChannel",
        ];
        let names: Vec<String> = (0..4)
            .flat_map(|k| bases.map(|n| format!("{n}[{k}]")))
            .collect();
        for (k, n) in names.iter().enumerate() {
            fields.push((
                n.as_str(),
                if k % 3 == 1 {
                    f(0.5)
                } else {
                    i(if k < 3 { 2 } else { -1 })
                },
            ));
        }
        let o = ProbeOcclusion::from_value(&obj("LightProbeOcclusion", fields)).unwrap();
        assert_eq!(
            (o.light_index, o.mask_channel),
            ([2, -1, -1, -1], [2, -1, -1, -1])
        );
        assert_eq!(o.by_channel(), [None, None, Some(0.5), None]);
        assert!(ProbeOcclusion::from_value(&obj("LightProbeOcclusion", vec![])).is_err());
        // Unused slots, channels out of range, a channel named twice and garbage values.
        let odd = ProbeOcclusion {
            light_index: [1, -1, 2, 3],
            occlusion: [f32::NAN, 0.0, 2.0, 0.5],
            mask_channel: [1, 1, 5, 1],
        };
        assert_eq!(odd.by_channel(), [None, Some(1.0), None, None]);
        assert_eq!(ProbeOcclusion::default().by_channel(), [None; 4]);

        // On LightProbes: parallel to the positions, or dropped.
        let occlusion = obj(
            "LightProbeOcclusion",
            vec![
                (
                    "m_ProbeOcclusionLightIndex",
                    Value::Array(vec![i(0), i(-1), i(-1), i(-1)]),
                ),
                (
                    "m_Occlusion",
                    Value::Array(vec![f(0.5), f(0.0), f(0.0), f(0.0)]),
                ),
                (
                    "m_OcclusionMaskChannel",
                    Value::Bytes(vec![3, 0xFF, 0xFF, 0xFF]),
                ),
            ],
        );
        let with_occlusion = |count: usize| {
            let mut v = probes_value(&[[0.0; 3], [1.0, 0.0, 0.0]], &[1.0, 2.0], vec![]);
            if let Value::Object(o) = &mut v {
                o.fields.push((
                    "m_BakedLightOcclusion".into(),
                    Value::Array(vec![occlusion.clone(); count]),
                ));
            }
            LightProbes::from_value(&v).unwrap()
        };
        assert_eq!(with_occlusion(2).occlusion.len(), 2);
        assert_eq!(
            with_occlusion(2).occlusion[1].by_channel(),
            [None, None, None, Some(0.5)]
        );
        assert!(with_occlusion(3).occlusion.is_empty(), "count mismatch");
    }

    #[test]
    fn probe_occlusion_blends_by_shadowmask_channel() {
        let mut lp = tetra_probes();
        assert_eq!(lp.occlusion([0.0, 0.5, 0.0]), None, "no occlusion data");
        // Light 7 on channel 2 at every probe, probe b in its shadow; probe d also sees half of
        // light 4 on channel 0.
        lp.occlusion = (0..4)
            .map(|k| {
                let mut o = ProbeOcclusion {
                    light_index: [7, -1, -1, -1],
                    occlusion: [if k == 1 { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0],
                    mask_channel: [2, -1, -1, -1],
                };
                if k == 3 {
                    (o.light_index[1], o.occlusion[1], o.mask_channel[1]) = (4, 0.5, 0);
                }
                o
            })
            .collect();
        // (0, 0.5, 0) = 0.225 a + 0.225 b + 0.45 c + 0.1 d; probes naming no light on a channel
        // count as visible there.
        let o = lp.occlusion([0.0, 0.5, 0.0]).unwrap();
        let want = [0.9 + 0.1 * 0.5, 1.0, 1.0 - 0.225, 1.0];
        assert!(o.iter().zip(want).all(|(g, w)| close(*g, w)), "{o:?}");
        assert_eq!(
            lp.occlusion([5.0, 0.0, -5.0]),
            Some([1.0, 1.0, 0.0, 1.0]),
            "on probe b"
        );
        // By light index (Subtractive-mode lights have no channel): the same blends.
        let by_light = |light: i32| lp.light_occlusion([0.0, 0.5, 0.0], light);
        assert!(close(by_light(7).unwrap(), 1.0 - 0.225) && close(by_light(4).unwrap(), 0.95));
        assert_eq!(
            (by_light(9), by_light(-1)),
            (Some(1.0), None),
            "an unknown light is visible"
        );
        assert_eq!(
            lp.light_occlusion([5.0, 0.0, -5.0], 7),
            Some(0.0),
            "on probe b"
        );
        // Outside the hull the nearest probes blend the same way (inverse square distance).
        let q = [5.0, -10.0, -5.0];
        let inv: Vec<f64> = lp.positions.iter().map(|p| 1.0 / dist2(q, *p)).collect();
        let shadowed = inv[1] / inv.iter().sum::<f64>();
        let far = lp.occlusion(q).unwrap();
        assert!(
            close(far[2], (1.0 - shadowed) as f32) && far[0] < 1.0,
            "{far:?}"
        );
        assert_eq!(lp.occlusion([f32::NAN; 3]), None);
        lp.occlusion.pop();
        assert_eq!(
            lp.occlusion([0.0, 0.5, 0.0]),
            None,
            "fewer entries than probes"
        );
    }

    #[test]
    fn interpolation_is_barycentric_inside_the_tetrahedron() {
        let lp = tetra_probes();
        // (0, 0.5, 0) = 0.225 a + 0.225 b + 0.45 c + 0.1 d (worked out by hand).
        let sh = lp.interpolate([0.0, 0.5, 0.0]).unwrap();
        assert!(
            close(sh.coeff(0, 0), 0.225 + 2.25 + 45.0 + 100.0),
            "{}",
            sh.coeff(0, 0)
        );
        assert!(
            close(sh.coeff(1, 0), 0.225 + 0.9 + 0.3),
            "{}",
            sh.coeff(1, 0)
        );
        assert_eq!(sh.coeff(2, 0), 0.0);
        // Corners give their own probe and the centroid the average.
        for (q, c) in lp.positions.iter().zip(&lp.coefficients) {
            let got = lp.interpolate(*q).unwrap();
            assert!(
                close(got.coeff(0, 0), c.coeff(0, 0)) && close(got.coeff(1, 0), c.coeff(1, 0)),
                "{q:?}"
            );
        }
        let centroid = lp.interpolate([0.0, 1.25, -1.25]).unwrap();
        assert!(close(centroid.coeff(0, 0), 1111.0 / 4.0) && close(centroid.coeff(1, 0), 1.5));
        // On the face a-b-d (weights 0.25, 0.25, 0, 0.5): the opposite corner gets no weight.
        let face = lp.interpolate([0.0, 2.5, -2.5]).unwrap();
        assert!(
            close(face.coeff(0, 0), 0.25 + 2.5 + 500.0),
            "{}",
            face.coeff(0, 0)
        );
    }

    #[test]
    fn interpolation_outside_or_without_valid_cells_uses_the_nearest_probes() {
        let lp = tetra_probes();
        let q = [0.0, -10.0, 0.0];
        let d2: Vec<f64> = lp.positions.iter().map(|p| dist2(q, *p)).collect();
        let total: f64 = d2.iter().map(|d| 1.0 / d).sum();
        let red: f64 = d2
            .iter()
            .zip([1.0, 10.0, 100.0, 1000.0])
            .map(|(d, c)| c / d / total)
            .sum();
        assert!(close(lp.interpolate(q).unwrap().coeff(0, 0), red as f32));
        assert_eq!(lp.nearest([4.0, 0.0, -4.0]), Some(1));
        assert_eq!(lp.nearest([0.0, 4.0, 0.0]), Some(3));
        assert_eq!(
            lp.nearest([0.0, 0.0, 0.0]),
            Some(2),
            "ties keep the first of equals; c is closest"
        );

        // Cells with an out-of-range, a negative (hull) or a repeated index are skipped, and so
        // is the default cell: no probes and no neighbors.
        let empty = Tetrahedron::default();
        assert_eq!(
            (empty.indices, empty.neighbors, empty.matrix),
            ([-1; 4], [-1; 4], [0.0; 12])
        );
        let mut bad = tetra_probes();
        bad.tetrahedra = vec![
            Tetrahedron {
                indices: [0, 1, 2, 9],
                ..Default::default()
            },
            Tetrahedron {
                indices: [0, 1, 2, -1],
                ..Default::default()
            },
            Tetrahedron {
                indices: [0, 1, 2, 2],
                ..Default::default()
            },
            empty,
        ];
        assert!(bad.tetrahedra.iter().all(|t| t.neighbors == [-1; 4]));
        let mut none = tetra_probes();
        none.tetrahedra.clear();
        let inside = [0.0, 0.5, 0.0];
        assert_eq!(bad.interpolate(inside), none.interpolate(inside));
        assert_ne!(bad.interpolate(inside), lp.interpolate(inside));
        // Standing on a probe returns it exactly.
        assert_eq!(
            none.interpolate([5.0, 0.0, -5.0]),
            Some(none.coefficients[1])
        );

        // More positions than coefficients (public fields) never index out of bounds.
        let mut odd = tetra_probes();
        odd.coefficients.truncate(2);
        assert!(odd.interpolate(inside).is_some());
        assert!(odd.nearest([0.0, 5.0, 0.0]).unwrap() < 2);

        assert_eq!(LightProbes::default().interpolate([0.0; 3]), None);
        assert_eq!(LightProbes::default().nearest([0.0; 3]), None);
        assert_eq!(lp.interpolate([f32::NAN, 0.0, 0.0]), None);
        assert_eq!(lp.nearest([f32::INFINITY, 0.0, 0.0]), None);
        assert_eq!(
            barycentric(
                [0.0; 3],
                [[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
            ),
            None
        );
    }

    #[test]
    fn light_fields_baking_output_and_legacy_names() {
        let shadows = obj(
            "ShadowSettings",
            vec![
                ("m_Type", i(2)),
                ("m_Resolution", i(-1)),
                ("m_Strength", f(0.75)),
                ("m_Bias", f(0.1)),
                ("m_NormalBias", f(0.5)),
            ],
        );
        let bake_mode = obj(
            "LightmapBakeMode",
            vec![("lightmapBakeType", i(1)), ("mixedLightingMode", i(2))],
        );
        let baking = obj(
            "LightBakingOutput",
            vec![
                ("probeOcclusionLightIndex", i(3)),
                ("occlusionMaskChannel", i(1)),
                ("lightmapBakeMode", bake_mode),
                ("isBaked", Value::Bool(true)),
            ],
        );
        let v = obj(
            "Light",
            vec![
                ("m_GameObject", pptr(0, 3)),
                ("m_Enabled", u(0)),
                ("m_Type", i(0)),
                ("m_Shape", i(0)),
                ("m_Color", color([1.0, 0.5, 0.25, 1.0])),
                ("m_Intensity", f(2.0)),
                ("m_Range", f(6.0)),
                ("m_SpotAngle", f(60.0)),
                ("m_InnerSpotAngle", f(40.0)),
                ("m_CookieSize", f(5.0)),
                ("m_Shadows", shadows),
                ("m_Cookie", pptr(0, 9)),
                ("m_DrawHalo", Value::Bool(false)),
                ("m_BakingOutput", baking),
                ("m_RenderMode", i(1)),
                ("m_CullingMask", obj("BitField", vec![("m_Bits", u(0xFF))])),
                ("m_Lightmapping", i(4)),
                (
                    "m_AreaSize",
                    obj("Vector2f", vec![("x", f(2.0)), ("y", f(3.0))]),
                ),
                ("m_BounceIntensity", f(0.5)),
                ("m_ColorTemperature", f(5000.0)),
                ("m_UseColorTemperature", Value::Bool(true)),
            ],
        );
        let l = Light::from_value(&v).unwrap();
        assert_eq!((l.game_object, l.enabled, l.kind), (p(3), false, 0));
        assert_eq!(
            (l.color, l.intensity, l.range),
            ([1.0, 0.5, 0.25, 1.0], 2.0, 6.0)
        );
        assert_eq!(
            (l.spot_angle, l.inner_spot_angle, l.cookie_size, l.cookie),
            (60.0, 40.0, 5.0, p(9))
        );
        assert_eq!((l.shadows_type, l.shadow_strength), (2, 0.75));
        assert_eq!((l.shadow_bias, l.shadow_normal_bias), (0.1, 0.5));
        assert_eq!(
            (l.bake_type, l.mixed_lighting_mode, l.is_baked),
            (1, 2, true),
            "the baking output wins"
        );
        assert_eq!(
            (l.occlusion_mask_channel, l.probe_occlusion_light_index),
            (1, 3)
        );
        assert_eq!((l.render_mode, l.culling_mask), (1, 0xFF));
        assert_eq!(
            (
                l.bounce_intensity,
                l.color_temperature,
                l.use_color_temperature
            ),
            (0.5, 5000.0, true)
        );
        assert_eq!(l.area_size, [2.0, 3.0]);

        let d = Light::from_value(&obj("Light", vec![("m_GameObject", pptr(0, 3))])).unwrap();
        assert!(d.enabled && !d.is_baked && !d.use_color_temperature && d.cookie.is_null());
        assert_eq!(
            (d.kind, d.bake_type, d.mixed_lighting_mode, d.culling_mask),
            (2, 4, 0, u32::MAX)
        );
        assert_eq!(
            (d.occlusion_mask_channel, d.probe_occlusion_light_index),
            (-1, -1)
        );
        assert_eq!((d.color, d.intensity, d.range), ([1.0; 4], 1.0, 10.0));
        assert_eq!((d.spot_angle, d.cookie_size), (30.0, 10.0));
        assert!(
            (d.inner_spot_angle - 21.802_08).abs() < 1e-5,
            "{}",
            d.inner_spot_angle
        );
        assert_eq!(
            (d.shadows_type, d.shadow_strength, d.render_mode),
            (0, 1.0, 0)
        );
        assert_eq!((d.shadow_bias, d.shadow_normal_bias), (0.05, 0.4));
        assert_eq!(
            (d.bounce_intensity, d.color_temperature, d.area_size),
            (1.0, 6570.0, [1.0, 1.0])
        );

        // 5.6: a baking output without a bake mode; 5.0 - 5.5: `m_ActuallyLightmapped`.
        let v56 = obj(
            "Light",
            vec![
                ("m_GameObject", pptr(0, 3)),
                (
                    "m_BakingOutput",
                    obj("LightBakingOutput", vec![("lightmappingMask", i(2))]),
                ),
                ("m_Lightmapping", i(2)),
            ],
        );
        let l56 = Light::from_value(&v56).unwrap();
        assert_eq!((l56.bake_type, l56.is_baked), (2, false));
        let v50 = obj(
            "Light",
            vec![
                ("m_GameObject", pptr(0, 3)),
                ("m_ActuallyLightmapped", Value::Bool(true)),
                ("m_Lightmapping", i(1)),
            ],
        );
        let l50 = Light::from_value(&v50).unwrap();
        assert_eq!((l50.bake_type, l50.is_baked), (1, true));
        assert!(
            Light::from_value(&obj("Light", vec![])).is_err(),
            "m_GameObject is required"
        );
    }

    #[test]
    fn missing_inner_spot_angle_follows_the_spot_angle() {
        let spot = |fields: Vec<(&str, Value)>| {
            let mut all = vec![("m_GameObject", pptr(0, 3)), ("m_Type", i(0))];
            all.extend(fields);
            Light::from_value(&obj("Light", all)).unwrap()
        };
        // 2 atan(tan(outer / 2) * 46 / 64), worked out separately in double precision.
        for (outer, inner) in [
            (10.0, 7.196_326),
            (30.0, 21.802_08),
            (90.0, 71.413_38),
            (179.0, 178.608_73),
        ] {
            let l = spot(vec![("m_SpotAngle", f(outer))]);
            assert!(
                (l.inner_spot_angle - inner).abs() < 1e-4,
                "{outer}: {}",
                l.inner_spot_angle
            );
        }
        // A stored angle is kept as is, even one wider than the outer cone.
        let stored = spot(vec![
            ("m_SpotAngle", f(10.0)),
            ("m_InnerSpotAngle", f(21.802_08)),
        ]);
        assert_eq!(
            (stored.spot_angle, stored.inner_spot_angle),
            (10.0, 21.802_08)
        );

        // The derived cone lies inside the outer one, also for out-of-range angles.
        let odd = [
            0.0,
            180.0,
            200.0,
            400.0,
            -5.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for outer in (1..180).map(|d| d as f32).chain(odd) {
            let inner = default_inner_spot_angle(outer);
            assert!(inner <= outer, "{outer}: {inner}");
            if (1.0..180.0).contains(&outer) {
                assert!(inner > 0.0 && inner < outer, "{outer}: {inner}");
            }
        }
        assert_eq!(
            default_inner_spot_angle(180.0),
            180.0,
            "no wrap-around at a half sphere"
        );
        assert_eq!(
            (
                default_inner_spot_angle(0.0),
                default_inner_spot_angle(400.0)
            ),
            (0.0, 180.0)
        );
        assert!(default_inner_spot_angle(f32::NAN).is_nan());
        assert!(spot(vec![("m_SpotAngle", f(f32::NAN))])
            .inner_spot_angle
            .is_nan());
    }

    #[test]
    fn reflection_probe_and_skybox_fields_and_defaults() {
        let v = obj(
            "ReflectionProbe",
            vec![
                ("m_GameObject", pptr(0, 4)),
                ("m_Enabled", u(1)),
                ("m_Type", i(0)),
                ("m_Mode", i(2)),
                ("m_RefreshMode", i(1)),
                ("m_TimeSlicingMode", i(0)),
                ("m_Resolution", i(128)),
                ("m_BoxSize", v3(12.0, 6.0, 12.0)),
                ("m_BoxOffset", v3(0.0, 1.0, 0.0)),
                ("m_IntensityMultiplier", f(0.5)),
                ("m_BlendDistance", f(2.0)),
                ("m_HDR", Value::Bool(true)),
                ("m_BoxProjection", Value::Bool(true)),
                ("m_Importance", i(3)),
                ("m_CustomBakedTexture", pptr(0, 11)),
                ("m_BakedTexture", pptr(0, 12)),
            ],
        );
        let r = ReflectionProbe::from_value(&v).unwrap();
        assert_eq!(
            (r.game_object, r.enabled, r.kind, r.mode, r.refresh_mode),
            (p(4), true, 0, 2, 1)
        );
        assert_eq!((r.size, r.box_offset), ([12.0, 6.0, 12.0], [0.0, 1.0, 0.0]));
        assert_eq!(
            (
                r.importance,
                r.intensity,
                r.blend_distance,
                r.box_projection
            ),
            (3, 0.5, 2.0, true)
        );
        assert_eq!((r.baked_texture, r.custom_baked_texture), (p(12), p(11)));

        let d = ReflectionProbe::from_value(&obj(
            "ReflectionProbe",
            vec![("m_GameObject", pptr(0, 4))],
        ))
        .unwrap();
        assert!(
            d.enabled
                && !d.box_projection
                && d.baked_texture.is_null()
                && d.custom_baked_texture.is_null()
        );
        assert_eq!((d.kind, d.mode, d.refresh_mode, d.importance), (0, 0, 0, 1));
        assert_eq!(
            (d.size, d.box_offset, d.intensity, d.blend_distance),
            ([10.0; 3], [0.0; 3], 1.0, 1.0)
        );
        assert!(ReflectionProbe::from_value(&obj("ReflectionProbe", vec![])).is_err());

        let sky = obj(
            "Skybox",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("m_Enabled", u(0)),
                ("m_CustomSkybox", pptr(0, 2)),
            ],
        );
        assert_eq!(
            Skybox::from_value(&sky).unwrap(),
            Skybox {
                game_object: p(1),
                enabled: false,
                custom_skybox: p(2)
            }
        );
        let d = Skybox::from_value(&obj("Skybox", vec![("m_GameObject", pptr(0, 1))])).unwrap();
        assert!(d.enabled && d.custom_skybox.is_null());
        assert!(Skybox::from_value(&obj("Skybox", vec![])).is_err());
    }

    #[test]
    fn renderer_base_reads_lighting_fields_with_defaults() {
        let v4 = |c: [f32; 4]| {
            obj(
                "Vector4f",
                vec![
                    ("x", f(c[0])),
                    ("y", f(c[1])),
                    ("z", f(c[2])),
                    ("w", f(c[3])),
                ],
            )
        };
        let mr = obj(
            "MeshRenderer",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("m_Enabled", Value::Bool(true)),
                ("m_CastShadows", u(2)),
                ("m_ReceiveShadows", u(0)),
                ("m_LightProbeUsage", u(4)),
                ("m_ReflectionProbeUsage", u(3)),
                ("m_RendererPriority", i(-2)),
                ("m_LightmapIndex", u(3)),
                ("m_LightmapIndexDynamic", u(0xFFFE)),
                ("m_LightmapTilingOffset", v4([0.5, 0.25, 0.125, 0.0625])),
                ("m_Materials", Value::Array(vec![])),
                ("m_ProbeAnchor", pptr(0, 7)),
                ("m_SortingLayerID", i(-5)),
                ("m_SortingOrder", i(3)),
            ],
        );
        let b = MeshRenderer::from_value(&mr).unwrap().base;
        assert_eq!(
            (
                b.lightmap_index,
                b.lightmap_index_dynamic,
                b.baked_lightmap()
            ),
            (3, 0xFFFE, Some(3))
        );
        assert_eq!(b.lightmap_scale_offset, [0.5, 0.25, 0.125, 0.0625]);
        assert_eq!(
            (
                b.light_probe_usage,
                b.reflection_probe_usage,
                b.cast_shadows
            ),
            (4, 3, 2)
        );
        assert!(!b.receive_shadows);
        assert_eq!(
            (
                b.probe_anchor,
                b.sorting_layer_id,
                b.renderer_priority,
                b.sorting_order
            ),
            (p(7), -5, -2, 3)
        );

        // A tree without any of the lighting fields.
        let d = MeshRenderer::from_value(&obj("MeshRenderer", vec![("m_GameObject", pptr(0, 1))]))
            .unwrap()
            .base;
        assert_eq!(
            (
                d.lightmap_index,
                d.lightmap_index_dynamic,
                d.baked_lightmap()
            ),
            (0xFFFF, 0xFFFF, None)
        );
        assert_eq!(d.lightmap_scale_offset, [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            (
                d.light_probe_usage,
                d.reflection_probe_usage,
                d.cast_shadows
            ),
            (1, 1, 1)
        );
        assert!(d.receive_shadows && d.probe_anchor.is_null());
        assert_eq!((d.sorting_layer_id, d.renderer_priority), (0, 0));

        // Unity 4 - 5.3 names and types; out-of-range values fall back to the defaults.
        let old = obj(
            "MeshRenderer",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("m_CastShadows", Value::Bool(false)),
                ("m_ReceiveShadows", Value::Bool(false)),
                ("m_LightmapIndex", i(-1)),
                ("m_UseLightProbes", Value::Bool(false)),
                ("m_ReflectionProbeUsage", i(300)),
                ("m_LightProbeAnchor", pptr(0, 9)),
                ("m_SortingLayerID", u(0xFFFF_FFFF)),
            ],
        );
        let o = MeshRenderer::from_value(&old).unwrap().base;
        assert_eq!(
            (o.cast_shadows, o.receive_shadows, o.light_probe_usage),
            (0, false, 0)
        );
        assert_eq!(
            (o.lightmap_index, o.reflection_probe_usage),
            (RendererBase::LIGHTMAP_NONE, 1)
        );
        assert_eq!((o.probe_anchor, o.sorting_layer_id), (p(9), -1));
        let realtime = obj(
            "MeshRenderer",
            vec![("m_GameObject", pptr(0, 1)), ("m_LightmapIndex", u(0xFFFE))],
        );
        let r = MeshRenderer::from_value(&realtime).unwrap().base;
        assert_eq!(
            (r.lightmap_index, r.baked_lightmap()),
            (RendererBase::LIGHTMAP_REALTIME_ONLY, None)
        );
    }
}
