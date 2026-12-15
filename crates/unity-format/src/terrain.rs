//! Unity terrains: the `Terrain` component (218), its `TerrainData` asset (156) and the
//! `TerrainLayer`s (1953259897) painted on it.
//!
//! Heights are stored as `SInt16` samples normalized by 32766 (`m_Heights[z * resolution +
//! x]`, `x` along the terrain's X axis and `z` along Z), scaled by `m_Scale.y`; `m_Scale.xz`
//! is the spacing between samples. Splat weights live in the alpha (control) textures, four
//! layers per texture in R, G, B, A, sampled over the terrain's `0..1` UV.
//!
//! Unity 2018.3+ serializes layers as `TerrainLayer` assets (`m_SplatDatabase.m_TerrainLayers`);
//! older versions embed `SplatPrototype`s (`m_SplatDatabase.m_Splats`), which load into the
//! same [`TerrainLayer`] shape.
//!
//! Detail objects (grass and small meshes) are a grid of detail cells per prototype, stored in
//! `m_DetailDatabase.m_Patches` ([`DetailLayers`]): each patch covers `m_PatchSamples` cells per
//! side and holds one block of per-cell values for each prototype painted in it.

use crate::classes::{floats, opt_bool, opt_i64, opt_pptr, opt_string, PPtr};
use crate::error::{Error, Result};
use crate::value::Value;

/// `Terrain` class ID.
pub const CLASS_TERRAIN: i32 = 218;
/// `TerrainData` class ID.
pub const CLASS_TERRAIN_DATA: i32 = 156;
/// `TerrainLayer` class ID.
pub const CLASS_TERRAIN_LAYER: i32 = 1_953_259_897;

/// The value of a full-height sample: heights are `sample / 32766` of `m_Scale.y`.
pub const HEIGHT_SAMPLE_MAX: f32 = 32766.0;

/// Largest heightmap resolution accepted (Unity's maximum is 4097).
pub const MAX_HEIGHTMAP_RESOLUTION: usize = 4097;

/// `Terrain.materialType` of Unity 2017 and older (later versions always use the template).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LegacyTerrainMaterial {
    /// `Nature/Terrain/Standard`.
    #[default]
    BuiltInStandard,
    /// `Nature/Terrain/Diffuse`.
    BuiltInLegacyDiffuse,
    /// `Nature/Terrain/Specular`.
    BuiltInLegacySpecular,
    /// `m_MaterialTemplate`.
    Custom,
}

/// The `Terrain` component.
#[derive(Debug, Clone, PartialEq)]
pub struct Terrain {
    /// `m_GameObject`.
    pub game_object: PPtr,
    /// `m_Enabled`.
    pub enabled: bool,
    /// `m_TerrainData`.
    pub terrain_data: PPtr,
    /// `m_DrawHeightmap`.
    pub draw_heightmap: bool,
    /// `m_DrawTreesAndFoliage`.
    pub draw_trees: bool,
    /// `m_MaterialTemplate` (null: the built-in `Nature/Terrain/Standard` material).
    pub material_template: PPtr,
    /// `m_MaterialType` (Unity 2017 and older).
    pub legacy_material: Option<LegacyTerrainMaterial>,
    /// `m_LightmapIndex` (`0xFFFF`: not lightmapped, `0xFFFE`: realtime GI only).
    pub lightmap_index: u16,
    /// `m_LightmapTilingOffset`: lightmap UV = terrain UV * xy + zw.
    pub lightmap_scale_offset: [f32; 4],
    /// `m_ReflectionProbeUsage`.
    pub reflection_probe_usage: i32,
    /// `m_DetailObjectDistance`: details are drawn up to this far from the camera. Default 80.
    pub detail_distance: f32,
    /// `m_DetailObjectDensity`: the fraction (`0..=1`) of detail instances drawn. Default 1.
    pub detail_density: f32,
    /// How the heightmap casts realtime shadows (`ShadowCastingMode`: 0 Off, 1 On, 2 TwoSided,
    /// 3 ShadowsOnly): `m_ShadowCastingMode` (2019.3+), else `m_CastShadows`. Default 1.
    pub cast_shadows: u8,
}

impl Terrain {
    /// Reads a `Terrain` object.
    pub fn from_value(v: &Value) -> Result<Self> {
        let pptr = |name: &str| opt_pptr(v, name).unwrap_or_default();
        let legacy_material = v
            .get("m_MaterialType")
            .and_then(Value::as_i64)
            .map(|t| match t {
                1 => LegacyTerrainMaterial::BuiltInLegacyDiffuse,
                2 => LegacyTerrainMaterial::BuiltInLegacySpecular,
                3 => LegacyTerrainMaterial::Custom,
                _ => LegacyTerrainMaterial::BuiltInStandard,
            });
        let st = v
            .get("m_LightmapTilingOffset")
            .and_then(|o| floats(o, ["x", "y", "z", "w"]));
        Ok(Self {
            game_object: opt_pptr(v, "m_GameObject")
                .ok_or_else(|| Error::missing("Terrain", "m_GameObject"))?,
            enabled: opt_i64(v, "m_Enabled", 1) != 0,
            terrain_data: opt_pptr(v, "m_TerrainData")
                .ok_or_else(|| Error::missing("Terrain", "m_TerrainData"))?,
            draw_heightmap: opt_bool(v, "m_DrawHeightmap", true),
            draw_trees: opt_bool(v, "m_DrawTreesAndFoliage", true),
            material_template: pptr("m_MaterialTemplate"),
            legacy_material,
            lightmap_index: u16::try_from(opt_i64(v, "m_LightmapIndex", 0xFFFF)).unwrap_or(0xFFFF),
            lightmap_scale_offset: st.unwrap_or([1.0, 1.0, 0.0, 0.0]),
            reflection_probe_usage: opt_i64(v, "m_ReflectionProbeUsage", 1) as i32,
            detail_distance: float(v, "m_DetailObjectDistance").unwrap_or(80.0).max(0.0),
            detail_density: float(v, "m_DetailObjectDensity")
                .unwrap_or(1.0)
                .clamp(0.0, 1.0),
            cast_shadows: match v.get("m_ShadowCastingMode").and_then(Value::as_i64) {
                Some(mode) => u8::try_from(mode).ok().filter(|m| *m <= 3).unwrap_or(1),
                None => u8::from(opt_bool(v, "m_CastShadows", true)),
            },
        })
    }

    /// The baked lightmap index, when the terrain is lightmapped.
    pub fn baked_lightmap(&self) -> Option<usize> {
        (self.lightmap_index < 0xFFFE).then_some(self.lightmap_index as usize)
    }
}

/// One splat layer (`TerrainLayer`, or a legacy `SplatPrototype`).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayer {
    /// `m_Name` (empty for legacy splats).
    pub name: String,
    /// `m_DiffuseTexture`.
    pub diffuse: PPtr,
    /// `m_NormalMapTexture`.
    pub normal_map: PPtr,
    /// `m_MaskMapTexture` (scriptable render pipelines only).
    pub mask_map: PPtr,
    /// `m_TileSize`: world size of one repeat of the textures.
    pub tile_size: [f32; 2],
    /// `m_TileOffset`.
    pub tile_offset: [f32; 2],
    /// `m_Specular` (specular-setup terrain shaders).
    pub specular: [f32; 4],
    /// `m_Metallic`.
    pub metallic: f32,
    /// `m_Smoothness`.
    pub smoothness: f32,
    /// `m_NormalScale`.
    pub normal_scale: f32,
}

impl Default for TerrainLayer {
    fn default() -> Self {
        Self {
            name: String::new(),
            diffuse: PPtr::default(),
            normal_map: PPtr::default(),
            mask_map: PPtr::default(),
            tile_size: [15.0, 15.0],
            tile_offset: [0.0, 0.0],
            specular: [0.0; 4],
            metallic: 0.0,
            smoothness: 0.0,
            normal_scale: 1.0,
        }
    }
}

fn vec2(v: &Value, name: &str) -> Option<[f32; 2]> {
    v.get(name).and_then(|o| floats(o, ["x", "y"]))
}

fn float(v: &Value, name: &str) -> Option<f32> {
    v.get(name)
        .and_then(Value::as_f32)
        .filter(|f| f.is_finite())
}

impl TerrainLayer {
    /// Reads a `TerrainLayer` asset.
    pub fn from_value(v: &Value) -> Result<Self> {
        let d = Self::default();
        let color = v
            .get("m_Specular")
            .and_then(|c| floats(c, ["r", "g", "b", "a"]));
        Ok(Self {
            name: opt_string(v, "m_Name"),
            diffuse: opt_pptr(v, "m_DiffuseTexture").unwrap_or_default(),
            normal_map: opt_pptr(v, "m_NormalMapTexture").unwrap_or_default(),
            mask_map: opt_pptr(v, "m_MaskMapTexture").unwrap_or_default(),
            tile_size: vec2(v, "m_TileSize").unwrap_or(d.tile_size),
            tile_offset: vec2(v, "m_TileOffset").unwrap_or(d.tile_offset),
            specular: color.unwrap_or(d.specular),
            metallic: float(v, "m_Metallic").unwrap_or(d.metallic),
            smoothness: float(v, "m_Smoothness").unwrap_or(d.smoothness),
            normal_scale: float(v, "m_NormalScale").unwrap_or(d.normal_scale),
        })
    }

    /// Reads a legacy `SplatPrototype` (Unity 2018.2 and older).
    pub fn from_splat_prototype(v: &Value) -> Self {
        let d = Self::default();
        let sm = v
            .get("specularMetallic")
            .and_then(|o| floats(o, ["x", "y", "z", "w"]));
        Self {
            name: String::new(),
            diffuse: opt_pptr(v, "texture").unwrap_or_default(),
            normal_map: opt_pptr(v, "normalMap").unwrap_or_default(),
            mask_map: PPtr::default(),
            tile_size: vec2(v, "tileSize").unwrap_or(d.tile_size),
            tile_offset: vec2(v, "tileOffset").unwrap_or(d.tile_offset),
            specular: sm.map_or(d.specular, |s| [s[0], s[1], s[2], 1.0]),
            metallic: sm.map_or(d.metallic, |s| s[3]),
            smoothness: float(v, "smoothness").unwrap_or(d.smoothness),
            normal_scale: 1.0,
        }
    }

    /// `_Splat<i>_ST` on a terrain of world size `size_xz`: `(size / tileSize, tileOffset /
    /// tileSize)`.
    pub fn uv_st(&self, size_xz: [f32; 2]) -> [f32; 4] {
        let t = self.tile_size.map(|s| {
            if s.is_finite() && s.abs() > 1e-6 {
                s
            } else {
                1.0
            }
        });
        let st = [
            size_xz[0] / t[0],
            size_xz[1] / t[1],
            self.tile_offset[0] / t[0],
            self.tile_offset[1] / t[1],
        ];
        st.map(|c| if c.is_finite() { c } else { 0.0 })
    }
}

/// How the splat layers are referenced.
#[derive(Debug, Clone, PartialEq)]
pub enum TerrainLayers {
    /// `TerrainLayer` assets, in control-channel order.
    Assets(Vec<PPtr>),
    /// Embedded legacy splat prototypes, in control-channel order.
    Embedded(Vec<TerrainLayer>),
}

/// One tree prototype (`TreePrototype`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreePrototype {
    /// `prefab`.
    pub prefab: PPtr,
    /// `bendFactor`.
    pub bend_factor: f32,
}

/// One placed tree (`TreeInstance`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeInstance {
    /// `position`, normalized to the terrain (`0..1` on each axis).
    pub position: [f32; 3],
    /// `widthScale` (X and Z).
    pub width_scale: f32,
    /// `heightScale` (Y).
    pub height_scale: f32,
    /// `rotation` around Y, radians.
    pub rotation: f32,
    /// `color` (RGBA8).
    pub color: [u8; 4],
    /// `lightmapColor` (RGBA8).
    pub lightmap_color: [u8; 4],
    /// `index` into [`TerrainData::tree_prototypes`].
    pub prototype: usize,
}

/// How Unity renders a [`DetailPrototype`] (`DetailRenderMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailRenderMode {
    /// Camera-facing grass quads (`GrassBillboard`).
    GrassBillboard,
    /// A lit mesh (`VertexLit`).
    VertexLit,
    /// Waving grass: texture quads, or a mesh with the grass shader (`Grass`).
    #[default]
    Grass,
}

/// One detail prototype (`DetailPrototype`): grass drawn from a texture, or a prefab's mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailPrototype {
    /// `prototype`: the prefab whose mesh is placed (when [`Self::use_mesh`]).
    pub prefab: PPtr,
    /// `prototypeTexture`: the grass texture (when not [`Self::use_mesh`]).
    pub texture: PPtr,
    /// `minWidth`, `maxWidth`: width range in meters (mesh details: X and Z scale).
    pub width: [f32; 2],
    /// `minHeight`, `maxHeight`: height range in meters (mesh details: Y scale).
    pub height: [f32; 2],
    /// `noiseSeed` (2022.2+; 0 before).
    pub noise_seed: i32,
    /// `noiseSpread`: the spatial frequency of the noise that picks each instance's size and
    /// color.
    pub noise_spread: f32,
    /// `density` (2022.2+ coverage mode): instances per area, relative to the detail's size.
    /// Default 1.
    pub density: f32,
    /// `healthyColor`, as authored.
    pub healthy_color: [f32; 4],
    /// `dryColor`, as authored.
    pub dry_color: [f32; 4],
    /// `renderMode`.
    pub render_mode: DetailRenderMode,
    /// `usePrototypeMesh`. Unity draws nothing for a `VertexLit` prototype without a mesh or a
    /// `GrassBillboard` one with a mesh.
    pub use_mesh: bool,
    /// `useInstancing` (2021.2+, `VertexLit` only): the prefab is drawn instanced with its own
    /// materials.
    pub use_instancing: bool,
    /// `useDensityScaling` (2022.2+): the terrain's detail density applies to this prototype
    /// (always before 2022.2).
    pub use_density_scaling: bool,
    /// `alignToGround` (2022.2+): how far (`0..=1`) instances tilt to the terrain normal.
    pub align_to_ground: f32,
    /// `positionJitter` (2022.2+, coverage mode): from an ordered spread (0) to a random one
    /// (1); Unity stores `0..=100`. Default 0.
    pub position_jitter: f32,
    /// `targetCoverage` (2022.2+ coverage mode): the fraction of a fully painted cell the
    /// instances cover. Default 1.
    pub target_coverage: f32,
}

impl DetailPrototype {
    fn from_value(v: &Value) -> Self {
        let color = |name: &str, default: [f32; 4]| {
            {
                v.get(name)
                    .and_then(|c| floats(c, ["r", "g", "b", "a"]))
                    .filter(|c| c.iter().all(|x| x.is_finite()))
            }
            .unwrap_or(default)
        };
        let range = |lo: &str, hi: &str| {
            let a = float(v, lo).unwrap_or(1.0).max(0.0);
            [a, float(v, hi).unwrap_or(2.0).max(a)]
        };
        Self {
            prefab: opt_pptr(v, "prototype").unwrap_or_default(),
            texture: opt_pptr(v, "prototypeTexture").unwrap_or_default(),
            width: range("minWidth", "maxWidth"),
            height: range("minHeight", "maxHeight"),
            noise_seed: opt_i64(v, "noiseSeed", 0) as i32,
            noise_spread: float(v, "noiseSpread").unwrap_or(0.1),
            density: float(v, "density").unwrap_or(1.0).max(0.0),
            healthy_color: color("healthyColor", [0.263, 0.976, 0.165, 1.0]),
            dry_color: color("dryColor", [0.804, 0.737, 0.102, 1.0]),
            render_mode: match opt_i64(v, "renderMode", 2) {
                0 => DetailRenderMode::GrassBillboard,
                1 => DetailRenderMode::VertexLit,
                _ => DetailRenderMode::Grass,
            },
            use_mesh: opt_i64(v, "usePrototypeMesh", 0) != 0,
            use_instancing: opt_i64(v, "useInstancing", 0) != 0,
            use_density_scaling: opt_i64(v, "useDensityScaling", 1) != 0,
            align_to_ground: float(v, "alignToGround").unwrap_or(0.0).clamp(0.0, 1.0),
            position_jitter: (float(v, "positionJitter").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0),
            target_coverage: float(v, "targetCoverage").unwrap_or(1.0).max(0.0),
        }
    }
}

/// What the values of a [`DetailPatch`] mean (`m_DetailScatterMode`, 2022.2+).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailScatter {
    /// The number of instances in the cell, `0..=16` (Unity before 2022.2, and
    /// `InstanceCountMode` = 1).
    #[default]
    InstanceCount,
    /// How much of the cell (`0..=255`) the prototype covers (`CoverageMode` = 0).
    Coverage,
}

/// One detail patch (`DetailPatch`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DetailPatch {
    /// `layerIndices`: the prototypes painted in the patch, in the order of their blocks.
    pub layers: Vec<u8>,
    /// `numberOfObjects` (`coverage` in 2022.2+): one block of `samples * samples` cell values
    /// per entry of [`Self::layers`], row-major (row `z`, column `x`).
    pub values: Vec<u8>,
}

/// The detail layers of a terrain (`m_DetailDatabase`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DetailLayers {
    /// `m_DetailPrototypes`.
    pub prototypes: Vec<DetailPrototype>,
    /// `m_Patches`: `patch_count^2` patches, row `z`, column `x`. Empty when the database is
    /// malformed.
    pub patches: Vec<DetailPatch>,
    /// `m_PatchCount`: patches per side.
    pub patch_count: usize,
    /// `m_PatchSamples`: detail cells per patch side.
    pub patch_samples: usize,
    /// `m_DetailScatterMode`.
    pub scatter: DetailScatter,
}

/// Largest detail resolution accepted (Unity's maximum is 4048).
pub const MAX_DETAIL_RESOLUTION: usize = 4096;

fn bytes(v: Option<&Value>) -> Vec<u8> {
    match v {
        Some(Value::Bytes(b)) => b.clone(),
        Some(a) => a
            .as_array()
            .unwrap_or_default()
            .iter()
            .map(|x| x.as_u64().unwrap_or(0).min(255) as u8)
            .collect(),
        None => Vec::new(),
    }
}

impl DetailLayers {
    fn from_value(d: &Value) -> Self {
        let prototypes: Vec<DetailPrototype> = d
            .get("m_DetailPrototypes")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .map(DetailPrototype::from_value)
            .collect();
        let patch_count = usize::try_from(opt_i64(d, "m_PatchCount", 0)).unwrap_or(0);
        let patch_samples = usize::try_from(opt_i64(d, "m_PatchSamples", 0)).unwrap_or(0);
        // Older databases have no mode: they hold instance counts.
        let scatter = if opt_i64(d, "m_DetailScatterMode", 1) == 0 {
            DetailScatter::Coverage
        } else {
            DetailScatter::InstanceCount
        };
        let raw = d
            .get("m_Patches")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let resolution = patch_count.saturating_mul(patch_samples);
        let mut patches = Vec::new();
        if resolution > 0
            && resolution <= MAX_DETAIL_RESOLUTION
            && raw.len() == patch_count * patch_count
        {
            let block = patch_samples * patch_samples;
            patches = raw
                .iter()
                .map(|p| {
                    let layers = bytes(p.get("layerIndices"));
                    let values = bytes(p.get("numberOfObjects").or_else(|| p.get("coverage")));
                    // A patch whose blocks do not match its layers is treated as empty.
                    if values.len() == layers.len() * block {
                        DetailPatch { layers, values }
                    } else {
                        DetailPatch::default()
                    }
                })
                .collect();
        }
        Self {
            prototypes,
            patches,
            patch_count,
            patch_samples,
            scatter,
        }
    }

    /// Detail cells per side.
    pub fn resolution(&self) -> usize {
        if self.patches.is_empty() {
            0
        } else {
            self.patch_count * self.patch_samples
        }
    }

    /// The value (instance count or coverage) of `prototype` in detail cell (`x`, `z`).
    pub fn value(&self, prototype: usize, x: usize, z: usize) -> u8 {
        let s = self.patch_samples;
        if s == 0 || x >= self.resolution() || z >= self.resolution() {
            return 0;
        }
        let patch = &self.patches[(z / s) * self.patch_count + x / s];
        let Some(slot) = patch
            .layers
            .iter()
            .position(|&l| usize::from(l) == prototype)
        else {
            return 0;
        };
        patch
            .values
            .get(slot * s * s + (z % s) * s + x % s)
            .copied()
            .unwrap_or(0)
    }

    /// Calls `f(prototype, x, z, value)` for every detail cell with a non-zero value.
    pub fn for_each_cell(&self, mut f: impl FnMut(usize, usize, usize, u8)) {
        let s = self.patch_samples;
        let block = s * s;
        for (i, patch) in self.patches.iter().enumerate() {
            let (px, pz) = (i % self.patch_count.max(1), i / self.patch_count.max(1));
            for (slot, &layer) in patch.layers.iter().enumerate() {
                let Some(values) = patch.values.get(slot * block..(slot + 1) * block) else {
                    continue;
                };
                for (k, &value) in values.iter().enumerate() {
                    if value != 0 {
                        f(usize::from(layer), px * s + k % s, pz * s + k / s, value);
                    }
                }
            }
        }
    }
}

/// The `TerrainData` asset.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainData {
    /// `m_Name`.
    pub name: String,
    /// Height samples per side.
    pub resolution: usize,
    /// `m_Heights`, `resolution * resolution` raw samples, row `z`, column `x`.
    pub heights: Vec<i16>,
    /// `m_Holes`, `(resolution - 1)^2` quads (0 = hole), empty without holes.
    pub holes: Vec<u8>,
    /// `m_Scale`: sample spacing in X and Z, full height in Y.
    pub scale: [f32; 3],
    /// The splat layers.
    pub layers: TerrainLayers,
    /// `m_AlphaTextures`: the control maps, four layers each.
    pub alpha_textures: Vec<PPtr>,
    /// `m_AlphamapResolution`.
    pub alphamap_resolution: u32,
    /// `m_TreePrototypes`.
    pub tree_prototypes: Vec<TreePrototype>,
    /// `m_TreeInstances`.
    pub tree_instances: Vec<TreeInstance>,
    /// The detail (grass and small mesh) layers.
    pub details: DetailLayers,
}

fn pptrs(v: Option<&Value>) -> Vec<PPtr> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| PPtr::from_value(p).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default()
}

fn rgba(v: Option<&Value>) -> [u8; 4] {
    match v {
        // Serialized as a packed `rgba` uint: R in the low byte.
        Some(c) => match c.get("rgba").and_then(Value::as_u64) {
            Some(p) => (p as u32).to_le_bytes(),
            None => floats(c, ["r", "g", "b", "a"]).map_or([255; 4], |f| {
                f.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
            }),
        },
        None => [255; 4],
    }
}

impl TerrainData {
    /// Reads a `TerrainData` asset.
    pub fn from_value(v: &Value) -> Result<Self> {
        let hm = v
            .get("m_Heightmap")
            .ok_or_else(|| Error::missing("TerrainData", "m_Heightmap"))?;
        let resolution = hm
            .get("m_Resolution")
            .or_else(|| hm.get("m_Width"))
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::missing("TerrainData", "m_Heightmap.m_Resolution"))?;
        let resolution = usize::try_from(resolution)
            .map_err(|_| Error::malformed("negative heightmap resolution"))?;
        if resolution > MAX_HEIGHTMAP_RESOLUTION {
            return Err(Error::malformed(format!(
                "heightmap resolution {resolution} too large"
            )));
        }
        let heights: Vec<i16> = match hm.get("m_Heights") {
            Some(Value::Bytes(b)) => b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect(),
            Some(h) => h
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|s| {
                    s.as_i64()
                        .unwrap_or(0)
                        .clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
                })
                .collect(),
            None => Vec::new(),
        };
        if heights.len() != resolution * resolution {
            return Err(Error::malformed(format!(
                "heightmap has {} samples for resolution {resolution}",
                heights.len()
            )));
        }
        let holes: Vec<u8> = match hm.get("m_Holes") {
            Some(Value::Bytes(b)) => b.clone(),
            Some(h) => h
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|s| s.as_u64().unwrap_or(1) as u8)
                .collect(),
            None => Vec::new(),
        };
        let scale = hm
            .get("m_Scale")
            .and_then(|s| floats(s, ["x", "y", "z"]))
            .unwrap_or([1.0; 3]);

        let splat = v.get("m_SplatDatabase");
        let layers = match splat.and_then(|s| s.get("m_TerrainLayers")) {
            Some(l) => TerrainLayers::Assets(pptrs(Some(l))),
            None => TerrainLayers::Embedded(
                splat
                    .and_then(|s| s.get("m_Splats"))
                    .and_then(Value::as_array)
                    .unwrap_or_default()
                    .iter()
                    .map(TerrainLayer::from_splat_prototype)
                    .collect(),
            ),
        };
        let alpha_textures = pptrs(splat.and_then(|s| s.get("m_AlphaTextures")));
        let alphamap_resolution = splat
            .map_or(0, |s| opt_i64(s, "m_AlphamapResolution", 0))
            .max(0) as u32;

        let details = v.get("m_DetailDatabase");
        let tree_prototypes = details
            .and_then(|d| d.get("m_TreePrototypes"))
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .map(|p| TreePrototype {
                prefab: opt_pptr(p, "prefab").unwrap_or_default(),
                bend_factor: float(p, "bendFactor").unwrap_or(0.0),
            })
            .collect();
        let tree_instances = details
            .and_then(|d| d.get("m_TreeInstances"))
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|t| {
                Some(TreeInstance {
                    position: t.get("position").and_then(|p| floats(p, ["x", "y", "z"]))?,
                    width_scale: float(t, "widthScale").unwrap_or(1.0),
                    height_scale: float(t, "heightScale").unwrap_or(1.0),
                    rotation: float(t, "rotation").unwrap_or(0.0),
                    color: rgba(t.get("color")),
                    lightmap_color: rgba(t.get("lightmapColor")),
                    prototype: usize::try_from(opt_i64(t, "index", -1)).ok()?,
                })
            })
            .collect();
        let details = details.map(DetailLayers::from_value).unwrap_or_default();

        Ok(Self {
            name: opt_string(v, "m_Name"),
            resolution,
            heights,
            holes,
            scale,
            layers,
            alpha_textures,
            alphamap_resolution,
            tree_prototypes,
            tree_instances,
            details,
        })
    }

    /// World size: width (X), height (Y), length (Z).
    pub fn size(&self) -> [f32; 3] {
        let cells = self.resolution.saturating_sub(1) as f32;
        [self.scale[0] * cells, self.scale[1], self.scale[2] * cells]
    }

    /// Height in world units above the terrain origin of sample (`x`, `z`), clamped to the grid.
    pub fn height(&self, x: usize, z: usize) -> f32 {
        if self.resolution == 0 {
            return 0.0;
        }
        let x = x.min(self.resolution - 1);
        let z = z.min(self.resolution - 1);
        f32::from(self.heights[z * self.resolution + x]) / HEIGHT_SAMPLE_MAX * self.scale[1]
    }

    /// Height in world units at normalized terrain coordinates (`0..1`), bilinearly
    /// interpolated between samples.
    pub fn interpolated_height(&self, u: f32, v: f32) -> f32 {
        if self.resolution < 2 {
            return self.height(0, 0);
        }
        let max = (self.resolution - 1) as f32;
        let fx = (u.clamp(0.0, 1.0) * max).min(max);
        let fz = (v.clamp(0.0, 1.0) * max).min(max);
        let (x0, z0) = (fx.floor() as usize, fz.floor() as usize);
        let (tx, tz) = (fx - x0 as f32, fz - z0 as f32);
        let h = |x: usize, z: usize| self.height(x, z);
        let a = h(x0, z0) + (h(x0 + 1, z0) - h(x0, z0)) * tx;
        let b = h(x0, z0 + 1) + (h(x0 + 1, z0 + 1) - h(x0, z0 + 1)) * tx;
        a + (b - a) * tz
    }

    /// Whether the hole map is used: it has the expected size and cuts out some, but less
    /// than half, of the terrain (an all-zero map is an unused one).
    pub fn holes_in_use(&self) -> bool {
        let cells = self.resolution.saturating_sub(1);
        if self.holes.len() != cells * cells || self.holes.is_empty() {
            return false;
        }
        let cut = self.holes.iter().filter(|&&h| h == 0).count();
        cut > 0 && cut * 2 < self.holes.len()
    }

    /// Whether the quad with lower corner (`x`, `z`) is a hole (see [`Self::holes_in_use`]).
    pub fn is_hole(&self, x: usize, z: usize) -> bool {
        let cells = self.resolution.saturating_sub(1);
        x < cells && z < cells && self.holes.get(z * cells + x) == Some(&0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::test_values::{obj, pptr, v3};

    fn heightmap(res: i64, heights: Vec<i64>, scale: [f32; 3]) -> Value {
        obj(
            "Heightmap",
            vec![
                (
                    "m_Heights",
                    Value::Array(heights.into_iter().map(Value::Int).collect()),
                ),
                ("m_Holes", Value::Bytes(Vec::new())),
                ("m_Resolution", Value::Int(res)),
                ("m_Scale", v3(scale[0], scale[1], scale[2])),
            ],
        )
    }

    #[test]
    fn terrain_data_reads_heights_layers_and_trees() {
        let tree = obj(
            "TreeInstance",
            vec![
                ("position", v3(0.5, 0.0, 0.25)),
                ("widthScale", Value::Float(2.0)),
                ("heightScale", Value::Float(3.0)),
                ("rotation", Value::Float(1.0)),
                (
                    "color",
                    obj("ColorRGBA", vec![("rgba", Value::UInt(0xFF80_4020))]),
                ),
                (
                    "lightmapColor",
                    obj("ColorRGBA", vec![("rgba", Value::UInt(0xFFFF_FFFF))]),
                ),
                ("index", Value::Int(0)),
            ],
        );
        let v = obj(
            "TerrainData",
            vec![
                ("m_Name", Value::String("Ground".into())),
                (
                    "m_SplatDatabase",
                    obj(
                        "SplatDatabase",
                        vec![
                            (
                                "m_TerrainLayers",
                                Value::Array(vec![pptr(0, 7), pptr(0, 8)]),
                            ),
                            ("m_AlphaTextures", Value::Array(vec![pptr(0, 9)])),
                            ("m_AlphamapResolution", Value::Int(64)),
                        ],
                    ),
                ),
                (
                    "m_DetailDatabase",
                    obj(
                        "DetailDatabase",
                        vec![
                            (
                                "m_TreePrototypes",
                                Value::Array(vec![obj(
                                    "TreePrototype",
                                    vec![
                                        ("prefab", pptr(0, 11)),
                                        ("bendFactor", Value::Float(0.5)),
                                    ],
                                )]),
                            ),
                            ("m_TreeInstances", Value::Array(vec![tree])),
                        ],
                    ),
                ),
                (
                    "m_Heightmap",
                    heightmap(2, vec![0, 32766, 16383, 0], [10.0, 50.0, 20.0]),
                ),
            ],
        );
        let t = TerrainData::from_value(&v).unwrap();
        assert_eq!(t.name, "Ground");
        assert_eq!(t.size(), [10.0, 50.0, 20.0]);
        assert_eq!(t.height(1, 0), 50.0);
        assert!((t.height(0, 1) - 25.0).abs() < 1e-3);
        assert!((t.interpolated_height(0.5, 0.5) - (50.0 + 25.0) / 4.0).abs() < 1e-3);
        assert_eq!(
            t.layers,
            TerrainLayers::Assets(vec![
                PPtr {
                    file_id: 0,
                    path_id: 7
                },
                PPtr {
                    file_id: 0,
                    path_id: 8
                }
            ])
        );
        assert_eq!(
            t.alpha_textures,
            vec![PPtr {
                file_id: 0,
                path_id: 9
            }]
        );
        assert_eq!(t.alphamap_resolution, 64);
        assert_eq!(t.tree_prototypes.len(), 1);
        let tree = t.tree_instances[0];
        assert_eq!(tree.position, [0.5, 0.0, 0.25]);
        assert_eq!(tree.color, [0x20, 0x40, 0x80, 0xFF]);
        assert_eq!(tree.prototype, 0);
        assert!(!t.holes_in_use());
    }

    fn color(r: f32, g: f32, b: f32) -> Value {
        obj(
            "ColorRGBA",
            vec![
                ("r", Value::Float(r)),
                ("g", Value::Float(g)),
                ("b", Value::Float(b)),
                ("a", Value::Float(1.0)),
            ],
        )
    }

    #[test]
    fn detail_patches_map_cells_per_prototype() {
        let grass = obj(
            "DetailPrototype",
            vec![
                ("prototype", pptr(0, 0)),
                ("prototypeTexture", pptr(0, 21)),
                ("minWidth", Value::Float(1.0)),
                ("maxWidth", Value::Float(2.0)),
                ("minHeight", Value::Float(0.5)),
                ("maxHeight", Value::Float(0.25)),
                ("noiseSpread", Value::Float(0.2)),
                ("healthyColor", color(0.1, 0.9, 0.1)),
                ("dryColor", color(0.8, 0.7, 0.1)),
                ("renderMode", Value::Int(0)),
                ("usePrototypeMesh", Value::Int(0)),
            ],
        );
        let rock = obj(
            "DetailPrototype",
            vec![
                ("prototype", pptr(0, 22)),
                ("renderMode", Value::Int(1)),
                ("usePrototypeMesh", Value::Int(1)),
                ("useInstancing", Value::Int(1)),
                ("useDensityScaling", Value::Int(0)),
                ("positionJitter", Value::Float(25.0)),
            ],
        );
        // Two patches per side, two cells per patch side: an 4x4 detail grid.
        let patch = |layers: Vec<u8>, values: Vec<u8>| {
            obj(
                "DetailPatch",
                vec![
                    ("layerIndices", Value::Bytes(layers)),
                    ("numberOfObjects", Value::Bytes(values)),
                ],
            )
        };
        let patches = vec![
            patch(vec![0], vec![1, 2, 3, 4]),
            patch(vec![1, 0], vec![0, 0, 0, 9, 5, 0, 0, 0]),
            patch(vec![], vec![]),
            // Malformed: two blocks for one layer.
            patch(vec![0], vec![1; 8]),
        ];
        let db = obj(
            "DetailDatabase",
            vec![
                ("m_Patches", Value::Array(patches)),
                ("m_DetailPrototypes", Value::Array(vec![grass, rock])),
                ("m_PatchCount", Value::Int(2)),
                ("m_PatchSamples", Value::Int(2)),
            ],
        );
        let d = DetailLayers::from_value(&db);
        assert_eq!(
            (d.resolution(), d.scatter),
            (4, DetailScatter::InstanceCount)
        );
        let g = d.prototypes[0];
        assert_eq!(
            (g.texture, g.use_mesh),
            (
                PPtr {
                    file_id: 0,
                    path_id: 21
                },
                false
            )
        );
        assert_eq!(g.render_mode, DetailRenderMode::GrassBillboard);
        // A max below the min is raised to it.
        assert_eq!((g.width, g.height), ([1.0, 2.0], [0.5, 0.5]));
        assert_eq!(g.healthy_color, [0.1, 0.9, 0.1, 1.0]);
        let r = d.prototypes[1];
        assert_eq!(
            (r.use_mesh, r.render_mode),
            (true, DetailRenderMode::VertexLit)
        );
        assert_eq!((r.width, r.height), ([1.0, 2.0], [1.0, 2.0]));
        // Unity's defaults where a field is missing; the jitter is stored in percent.
        assert_eq!(
            (g.use_instancing, g.use_density_scaling, g.position_jitter),
            (false, true, 0.0)
        );
        assert_eq!(
            (r.use_instancing, r.use_density_scaling, r.position_jitter),
            (true, false, 0.25)
        );
        // Patch (0, 0): prototype 0 in its own block, row-major.
        assert_eq!(
            [
                d.value(0, 0, 0),
                d.value(0, 1, 0),
                d.value(0, 0, 1),
                d.value(0, 1, 1)
            ],
            [1, 2, 3, 4]
        );
        // Patch (1, 0): prototype 1's block comes first.
        assert_eq!(
            (d.value(1, 3, 1), d.value(0, 2, 0), d.value(0, 3, 0)),
            (9, 5, 0)
        );
        // The empty and the malformed patch hold nothing.
        assert_eq!(
            (d.value(0, 0, 2), d.value(0, 2, 2), d.value(0, 9, 9)),
            (0, 0, 0)
        );
        let mut cells = Vec::new();
        d.for_each_cell(|p, x, z, v| cells.push((p, x, z, v)));
        assert_eq!(
            cells,
            vec![
                (0, 0, 0, 1),
                (0, 1, 0, 2),
                (0, 0, 1, 3),
                (0, 1, 1, 4),
                (1, 3, 1, 9),
                (0, 2, 0, 5)
            ]
        );

        // 2022.2+: coverage values and the scatter mode.
        let mut db = obj(
            "DetailDatabase",
            vec![
                (
                    "m_Patches",
                    Value::Array(vec![obj(
                        "DetailPatch",
                        vec![
                            ("layerIndices", Value::Bytes(vec![0])),
                            ("coverage", Value::Bytes(vec![255])),
                        ],
                    )]),
                ),
                ("m_PatchCount", Value::Int(1)),
                ("m_PatchSamples", Value::Int(1)),
                ("m_DetailScatterMode", Value::Int(0)),
            ],
        );
        let mut d = DetailLayers::from_value(&db);
        assert_eq!(
            (d.scatter, d.value(0, 0, 0)),
            (DetailScatter::Coverage, 255)
        );
        let Value::Object(o) = &mut db else {
            unreachable!()
        };
        o.fields
            .iter_mut()
            .find(|(k, _)| k == "m_DetailScatterMode")
            .unwrap()
            .1 = Value::Int(1);
        d = DetailLayers::from_value(&db);
        assert_eq!(d.scatter, DetailScatter::InstanceCount);
        // A patch grid that does not match the patch count is ignored.
        let bad = obj(
            "DetailDatabase",
            vec![
                ("m_Patches", Value::Array(vec![])),
                ("m_PatchCount", Value::Int(3)),
                ("m_PatchSamples", Value::Int(8)),
            ],
        );
        assert_eq!(DetailLayers::from_value(&bad).resolution(), 0);
    }

    #[test]
    fn legacy_splats_and_sizes() {
        let splat = obj(
            "SplatPrototype",
            vec![
                ("texture", pptr(0, 3)),
                ("normalMap", pptr(0, 0)),
                (
                    "tileSize",
                    obj(
                        "Vector2f",
                        vec![("x", Value::Float(5.0)), ("y", Value::Float(10.0))],
                    ),
                ),
                (
                    "tileOffset",
                    obj(
                        "Vector2f",
                        vec![("x", Value::Float(1.0)), ("y", Value::Float(2.0))],
                    ),
                ),
                (
                    "specularMetallic",
                    obj(
                        "Vector4f",
                        vec![
                            ("x", Value::Float(0.1)),
                            ("y", Value::Float(0.2)),
                            ("z", Value::Float(0.3)),
                            ("w", Value::Float(0.75)),
                        ],
                    ),
                ),
                ("smoothness", Value::Float(0.4)),
            ],
        );
        let v = obj(
            "TerrainData",
            vec![
                (
                    "m_SplatDatabase",
                    obj(
                        "SplatDatabase",
                        vec![("m_Splats", Value::Array(vec![splat]))],
                    ),
                ),
                (
                    "m_Heightmap",
                    obj(
                        "Heightmap",
                        vec![
                            ("m_Heights", Value::Array(vec![Value::Int(0); 9])),
                            ("m_Width", Value::Int(3)),
                            ("m_Height", Value::Int(3)),
                            ("m_Scale", v3(2.0, 1.0, 2.0)),
                        ],
                    ),
                ),
            ],
        );
        let t = TerrainData::from_value(&v).unwrap();
        let TerrainLayers::Embedded(layers) = &t.layers else {
            panic!("{:?}", t.layers)
        };
        assert_eq!(layers[0].metallic, 0.75);
        assert_eq!(layers[0].smoothness, 0.4);
        assert_eq!(layers[0].uv_st([4.0, 4.0]), [0.8, 0.4, 0.2, 0.2]);
        assert_eq!(t.size(), [4.0, 1.0, 4.0]);
    }

    #[test]
    fn bad_heightmaps_are_errors() {
        let v = obj(
            "TerrainData",
            vec![("m_Heightmap", heightmap(3, vec![0; 4], [1.0; 3]))],
        );
        assert!(TerrainData::from_value(&v).is_err());
    }

    #[test]
    fn holes_need_the_right_size_and_a_minority() {
        let mut t = TerrainData::from_value(&obj(
            "TerrainData",
            vec![("m_Heightmap", heightmap(3, vec![0; 9], [1.0; 3]))],
        ))
        .unwrap();
        t.holes = vec![1, 1, 1, 0];
        assert!(t.holes_in_use() && t.is_hole(1, 1) && !t.is_hole(0, 0));
        t.holes = vec![0; 4];
        assert!(!t.holes_in_use());
        t.holes = vec![0; 3];
        assert!(!t.holes_in_use());
    }

    #[test]
    fn terrain_component_fields() {
        let v = obj(
            "Terrain",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("m_Enabled", Value::UInt(1)),
                ("m_TerrainData", pptr(0, 2)),
                ("m_DrawHeightmap", Value::Bool(true)),
                ("m_MaterialTemplate", pptr(0, 0)),
                ("m_LightmapIndex", Value::UInt(3)),
                (
                    "m_LightmapTilingOffset",
                    obj(
                        "Vector4f",
                        vec![
                            ("x", Value::Float(0.5)),
                            ("y", Value::Float(0.5)),
                            ("z", Value::Float(0.0)),
                            ("w", Value::Float(0.5)),
                        ],
                    ),
                ),
            ],
        );
        let t = Terrain::from_value(&v).unwrap();
        assert_eq!(t.baked_lightmap(), Some(3));
        assert_eq!(t.lightmap_scale_offset, [0.5, 0.5, 0.0, 0.5]);
        assert!(t.material_template.is_null() && t.legacy_material.is_none());
        assert_eq!(
            (t.detail_distance, t.detail_density, t.cast_shadows),
            (80.0, 1.0, 1)
        );

        // Shadow casting: the 2019.3 mode, else the older flag.
        let with = |name: &str, value: Value| {
            let Value::Object(mut o) = v.clone() else {
                unreachable!()
            };
            o.fields.push((name.into(), value));
            Terrain::from_value(&Value::Object(o)).unwrap().cast_shadows
        };
        assert_eq!(with("m_ShadowCastingMode", Value::Int(2)), 2);
        assert_eq!(
            with("m_ShadowCastingMode", Value::Int(9)),
            1,
            "unknown modes cast"
        );
        assert_eq!(with("m_CastShadows", Value::Bool(false)), 0);
    }
}
