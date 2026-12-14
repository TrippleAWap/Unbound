//! A synthetic terrain world: a Unity `Terrain` whose `TerrainData` is a gentle hill painted
//! with two splat layers (green on the west half, grey on the east half, blended across the
//! middle) and grass on the green side, so terrain parsing, meshing, splat shading and detail
//! placement can be tested offline.

use super::{game_object, obj, pptr, s, transform, Tree, Writer, TEX};
use crate::terrain::{CLASS_TERRAIN, CLASS_TERRAIN_DATA, CLASS_TERRAIN_LAYER, HEIGHT_SAMPLE_MAX};
use crate::typetree::ALIGN_BYTES;
use crate::value::Value;

/// Heightmap resolution of [`terrain_bundle`].
pub const TERRAIN_RESOLUTION: usize = 33;
/// World size of [`terrain_bundle`]'s terrain: width (X), height (Y), length (Z).
pub const TERRAIN_SIZE: [f32; 3] = [32.0, 4.0, 32.0];
/// World position of the terrain (its corner at the lowest X and Z).
pub const TERRAIN_ORIGIN: [f32; 3] = [-16.0, -1.0, -2.0];
/// Alphamap (control map) resolution of [`terrain_bundle`].
pub const TERRAIN_ALPHAMAP_RESOLUTION: u32 = 16;
/// Linear-ish sRGB colors of the two layers' (solid) diffuse textures.
pub const TERRAIN_LAYER_COLORS: [[u8; 3]; 2] = [[70, 140, 50], [128, 128, 128]];
/// Detail cells per side of [`terrain_bundle`] (two patches of eight).
pub const TERRAIN_DETAIL_RESOLUTION: usize = 16;
/// Grass instances in each detail cell of the [`TERRAIN_GRASS_COLUMNS`] westmost columns.
pub const TERRAIN_GRASS_PER_CELL: u8 = 4;
/// Detail columns (from the west) painted with grass.
pub const TERRAIN_GRASS_COLUMNS: usize = 6;
/// The grass prototype's width and height ranges (meters).
pub const TERRAIN_GRASS_SIZE: ([f32; 2], [f32; 2]) = ([0.6, 1.0], [0.4, 0.8]);
/// `m_DetailObjectDistance` of [`terrain_bundle`]'s terrain: its grass fades out within this
/// many meters of the camera.
pub const TERRAIN_DETAIL_DISTANCE: f32 = 24.0;

/// Height of the hill at normalized terrain coordinates, as a fraction of [`TERRAIN_SIZE`]`[1]`.
pub fn terrain_hill(u: f32, v: f32) -> f32 {
    let (du, dv) = (u - 0.5, v - 0.7);
    (1.0 - (du * du + dv * dv) * 4.0).clamp(0.0, 1.0)
}

/// The shared type trees plus `Terrain`, `TerrainData` and `TerrainLayer` (at the returned
/// index and the two after it).
pub(super) fn trees() -> (Vec<(i32, crate::typetree::TypeTree)>, usize) {
    let mut trees = super::trees();
    let base = trees.len();
    let mut terrain = Tree::default();
    terrain
        .n(0, "Terrain", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_TerrainData")
        .n(1, "bool", "m_DrawHeightmap", 1, 0)
        .n(1, "bool", "m_DrawTreesAndFoliage", 1, ALIGN_BYTES)
        .pptr(1, "m_MaterialTemplate")
        .n(1, "UInt16", "m_LightmapIndex", 2, ALIGN_BYTES)
        .floats(
            1,
            "Vector4f",
            "m_LightmapTilingOffset",
            &["x", "y", "z", "w"],
        )
        .n(1, "float", "m_DetailObjectDistance", 4, 0);
    let mut data = Tree::default();
    data.n(0, "TerrainData", "Base", -1, 0)
        .string(1, "m_Name")
        .n(1, "SplatDatabase", "m_SplatDatabase", -1, 0)
        .vector(2, "m_TerrainLayers")
        .pptr(4, "data")
        .vector(2, "m_AlphaTextures")
        .pptr(4, "data")
        .n(2, "int", "m_AlphamapResolution", 4, 0)
        .n(2, "int", "m_BaseMapResolution", 4, 0)
        .n(1, "DetailDatabase", "m_DetailDatabase", -1, 0)
        .vector(2, "m_Patches")
        .n(4, "DetailPatch", "data", -1, 0)
        .vector(5, "layerIndices")
        .n(7, "UInt8", "data", 1, 0)
        .vector(5, "coverage")
        .n(7, "UInt8", "data", 1, 0)
        .vector(2, "m_DetailPrototypes")
        .n(4, "DetailPrototype", "data", -1, 0)
        .pptr(5, "prototype")
        .pptr(5, "prototypeTexture")
        .n(5, "float", "minWidth", 4, 0)
        .n(5, "float", "maxWidth", 4, 0)
        .n(5, "float", "minHeight", 4, 0)
        .n(5, "float", "maxHeight", 4, 0)
        .n(5, "int", "noiseSeed", 4, 0)
        .n(5, "float", "noiseSpread", 4, 0)
        .n(5, "float", "holeTestRadius", 4, 0)
        .n(5, "float", "density", 4, 0)
        .floats(5, "ColorRGBA", "healthyColor", &["r", "g", "b", "a"])
        .floats(5, "ColorRGBA", "dryColor", &["r", "g", "b", "a"])
        .n(5, "int", "renderMode", 4, 0)
        .n(5, "int", "usePrototypeMesh", 4, 0)
        .n(5, "int", "useInstancing", 4, 0)
        .n(5, "int", "useDensityScaling", 4, 0)
        .n(5, "float", "alignToGround", 4, 0)
        .n(5, "float", "positionJitter", 4, 0)
        .n(5, "float", "targetCoverage", 4, 0)
        .n(2, "int", "m_PatchCount", 4, 0)
        .n(2, "int", "m_PatchSamples", 4, 0)
        .n(2, "int", "m_DetailScatterMode", 4, 0)
        .vector(2, "m_TreeInstances")
        .n(4, "TreeInstance", "data", -1, 0)
        .floats(5, "Vector3f", "position", &["x", "y", "z"])
        .n(5, "float", "widthScale", 4, 0)
        .n(5, "float", "heightScale", 4, 0)
        .n(5, "float", "rotation", 4, 0)
        .n(5, "ColorRGBA", "color", 4, 0)
        .n(6, "unsigned int", "rgba", 4, 0)
        .n(5, "ColorRGBA", "lightmapColor", 4, 0)
        .n(6, "unsigned int", "rgba", 4, 0)
        .n(5, "int", "index", 4, 0)
        .vector(2, "m_TreePrototypes")
        .n(4, "TreePrototype", "data", -1, 0)
        .pptr(5, "prefab")
        .n(5, "float", "bendFactor", 4, 0)
        .n(1, "Heightmap", "m_Heightmap", -1, 0)
        .vector(2, "m_Heights")
        .n(4, "SInt16", "data", 2, 0)
        .vector(2, "m_Holes")
        .n(4, "UInt8", "data", 1, 0)
        .n(2, "int", "m_Resolution", 4, 0)
        .floats(2, "Vector3f", "m_Scale", &["x", "y", "z"]);
    let mut layer = Tree::default();
    layer
        .n(0, "TerrainLayer", "Base", -1, 0)
        .string(1, "m_Name")
        .pptr(1, "m_DiffuseTexture")
        .pptr(1, "m_NormalMapTexture")
        .pptr(1, "m_MaskMapTexture")
        .floats(1, "Vector2f", "m_TileSize", &["x", "y"])
        .floats(1, "Vector2f", "m_TileOffset", &["x", "y"])
        .floats(1, "ColorRGBA", "m_Specular", &["r", "g", "b", "a"])
        .n(1, "float", "m_Metallic", 4, 0)
        .n(1, "float", "m_Smoothness", 4, 0)
        .n(1, "float", "m_NormalScale", 4, 0);
    trees.push((CLASS_TERRAIN, terrain.tree()));
    trees.push((CLASS_TERRAIN_DATA, data.tree()));
    trees.push((CLASS_TERRAIN_LAYER, layer.tree()));
    (trees, base)
}

/// A detail prototype of [`detail_database`].
pub(super) struct DetailSpec {
    /// `prototype` (a prefab `PPtr`).
    pub prefab: Value,
    /// `prototypeTexture` (a texture `PPtr`).
    pub texture: Value,
    /// `renderMode`: 0 GrassBillboard, 1 VertexLit, 2 Grass.
    pub render_mode: i64,
    /// `usePrototypeMesh`.
    pub use_mesh: bool,
    /// `useInstancing`.
    pub instanced: bool,
    /// `minWidth`, `maxWidth`.
    pub width: [f32; 2],
    /// `minHeight`, `maxHeight`.
    pub height: [f32; 2],
    /// `healthyColor`, `dryColor` (alpha 1).
    pub colors: [[f32; 3]; 2],
}

/// A `DetailDatabase` (Unity 2022.3 fields, `InstanceCountMode`) whose `res` x `res` detail grid
/// (`samples` cells per patch side) holds `count(prototype, x, z)` instances per cell.
pub(super) fn detail_database(
    prototypes: Vec<DetailSpec>,
    res: usize,
    samples: usize,
    count: impl Fn(usize, usize, usize) -> u8,
    trees: (Vec<Value>, Vec<Value>),
) -> Value {
    let patch_count = res / samples;
    let mut patches = Vec::new();
    for pz in 0..patch_count {
        for px in 0..patch_count {
            let (mut layers, mut values) = (Vec::new(), Vec::new());
            for p in 0..prototypes.len() {
                let block: Vec<u8> = (0..samples * samples)
                    .map(|k| count(p, px * samples + k % samples, pz * samples + k / samples))
                    .collect();
                if block.iter().any(|&c| c != 0) {
                    layers.push(p as u8);
                    values.extend(block);
                }
            }
            patches.push(obj(
                "DetailPatch",
                vec![
                    ("layerIndices", Value::Bytes(layers)),
                    ("coverage", Value::Bytes(values)),
                ],
            ));
        }
    }
    let color = |[r, g, b]: [f32; 3]| {
        obj(
            "ColorRGBA",
            vec![("r", f(r)), ("g", f(g)), ("b", f(b)), ("a", f(1.0))],
        )
    };
    let prototypes = prototypes
        .into_iter()
        .map(|d| {
            obj(
                "DetailPrototype",
                vec![
                    ("prototype", d.prefab),
                    ("prototypeTexture", d.texture),
                    ("minWidth", f(d.width[0])),
                    ("maxWidth", f(d.width[1])),
                    ("minHeight", f(d.height[0])),
                    ("maxHeight", f(d.height[1])),
                    ("noiseSeed", Value::Int(0)),
                    ("noiseSpread", f(0.2)),
                    ("holeTestRadius", f(0.0)),
                    ("density", f(1.0)),
                    ("healthyColor", color(d.colors[0])),
                    ("dryColor", color(d.colors[1])),
                    ("renderMode", Value::Int(d.render_mode)),
                    ("usePrototypeMesh", Value::Int(d.use_mesh.into())),
                    ("useInstancing", Value::Int(d.instanced.into())),
                    ("useDensityScaling", Value::Int(1)),
                    ("alignToGround", f(0.0)),
                    ("positionJitter", f(0.0)),
                    ("targetCoverage", f(1.0)),
                ],
            )
        })
        .collect();
    obj(
        "DetailDatabase",
        vec![
            ("m_Patches", Value::Array(patches)),
            ("m_DetailPrototypes", Value::Array(prototypes)),
            ("m_PatchCount", Value::Int(patch_count as i64)),
            ("m_PatchSamples", Value::Int(samples as i64)),
            ("m_DetailScatterMode", Value::Int(1)),
            ("m_TreeInstances", Value::Array(trees.0)),
            ("m_TreePrototypes", Value::Array(trees.1)),
        ],
    )
}

fn texture(name: &str, w: u32, h: u32, rgba: Vec<u8>) -> Value {
    obj(
        "Texture2D",
        vec![
            ("m_Name", s(name)),
            ("m_Width", Value::Int(w.into())),
            ("m_Height", Value::Int(h.into())),
            // RGBA32.
            ("m_TextureFormat", Value::Int(4)),
            ("m_MipCount", Value::Int(1)),
            ("image data", Value::Bytes(rgba)),
        ],
    )
}

fn f(x: f32) -> Value {
    Value::Float(x)
}

fn vec2(x: f32, y: f32) -> Value {
    obj("Vector2f", vec![("x", f(x)), ("y", f(y))])
}

/// The splat weight of layer 1 (grey) at normalized `u`: 0 west of 0.4, 1 east of 0.6.
pub fn terrain_layer1_weight(u: f32) -> f32 {
    ((u - 0.4) / 0.2).clamp(0.0, 1.0)
}

/// A world with one terrain (see the module docs) and nothing else.
pub fn terrain_bundle() -> Vec<u8> {
    terrain_bundle_with_detail_distance(TERRAIN_DETAIL_DISTANCE)
}

/// [`terrain_bundle`] with another `m_DetailObjectDistance` (at zero Unity draws no details).
pub fn terrain_bundle_with_detail_distance(detail_distance: f32) -> Vec<u8> {
    let (trees, base) = trees();
    let (terrain_ty, data_ty, layer_ty) = (base, base + 1, base + 2);
    let mut w = Writer {
        trees,
        objects: Vec::new(),
    };

    w.put(10, super::GO, &game_object("Terrain", &[11, 12]));
    w.put(
        11,
        super::TR,
        &transform(10, TERRAIN_ORIGIN, 0.0, [1.0; 3], &[], 0),
    );
    w.put(
        12,
        terrain_ty,
        &obj(
            "Terrain",
            vec![
                ("m_GameObject", pptr(0, 10)),
                ("m_Enabled", Value::UInt(1)),
                ("m_TerrainData", pptr(0, 20)),
                ("m_DrawHeightmap", Value::Bool(true)),
                ("m_DrawTreesAndFoliage", Value::Bool(true)),
                ("m_MaterialTemplate", pptr(0, 0)),
                ("m_LightmapIndex", Value::UInt(0xFFFF)),
                (
                    "m_LightmapTilingOffset",
                    obj(
                        "Vector4f",
                        vec![("x", f(1.0)), ("y", f(1.0)), ("z", f(0.0)), ("w", f(0.0))],
                    ),
                ),
                ("m_DetailObjectDistance", f(detail_distance)),
            ],
        ),
    );

    let res = TERRAIN_RESOLUTION;
    let cells = (res - 1) as f32;
    let heights: Vec<Value> = (0..res * res)
        .map(|i| {
            let (x, z) = (i % res, i / res);
            let h = terrain_hill(x as f32 / cells, z as f32 / cells);
            Value::Int((h * HEIGHT_SAMPLE_MAX).round() as i64)
        })
        .collect();
    let [sx, sy, sz] = TERRAIN_SIZE;
    // Grass (Grass render mode, texture 60) on the westmost detail columns.
    let (width, height) = TERRAIN_GRASS_SIZE;
    let grass = DetailSpec {
        prefab: pptr(0, 0),
        texture: pptr(0, 60),
        render_mode: 2,
        use_mesh: false,
        instanced: false,
        width,
        height,
        colors: [[0.6, 0.9, 0.4], [0.9, 0.8, 0.4]],
    };
    let grass = detail_database(
        vec![grass],
        TERRAIN_DETAIL_RESOLUTION,
        8,
        |_, x, _| {
            if x < TERRAIN_GRASS_COLUMNS {
                TERRAIN_GRASS_PER_CELL
            } else {
                0
            }
        },
        (Vec::new(), Vec::new()),
    );
    let heightmap = obj(
        "Heightmap",
        vec![
            ("m_Heights", Value::Array(heights)),
            ("m_Holes", Value::Bytes(Vec::new())),
            ("m_Resolution", Value::Int(res as i64)),
            (
                "m_Scale",
                obj(
                    "Vector3f",
                    vec![("x", f(sx / cells)), ("y", f(sy)), ("z", f(sz / cells))],
                ),
            ),
        ],
    );
    w.put(
        20,
        data_ty,
        &obj(
            "TerrainData",
            vec![
                ("m_Name", s("SyntheticTerrain")),
                (
                    "m_SplatDatabase",
                    obj(
                        "SplatDatabase",
                        vec![
                            (
                                "m_TerrainLayers",
                                Value::Array(vec![pptr(0, 30), pptr(0, 31)]),
                            ),
                            ("m_AlphaTextures", Value::Array(vec![pptr(0, 40)])),
                            (
                                "m_AlphamapResolution",
                                Value::Int(TERRAIN_ALPHAMAP_RESOLUTION.into()),
                            ),
                            ("m_BaseMapResolution", Value::Int(64)),
                        ],
                    ),
                ),
                ("m_DetailDatabase", grass),
                ("m_Heightmap", heightmap),
            ],
        ),
    );

    for (k, (id, tex, name)) in [(30, 50, "Grass"), (31, 51, "Rock")]
        .into_iter()
        .enumerate()
    {
        w.put(
            id,
            layer_ty,
            &obj(
                "TerrainLayer",
                vec![
                    ("m_Name", s(name)),
                    ("m_DiffuseTexture", pptr(0, tex)),
                    ("m_NormalMapTexture", pptr(0, 0)),
                    ("m_MaskMapTexture", pptr(0, 0)),
                    ("m_TileSize", vec2(4.0, 4.0)),
                    ("m_TileOffset", vec2(0.0, 0.0)),
                    (
                        "m_Specular",
                        obj(
                            "ColorRGBA",
                            vec![("r", f(0.0)), ("g", f(0.0)), ("b", f(0.0)), ("a", f(0.0))],
                        ),
                    ),
                    ("m_Metallic", f(0.0)),
                    ("m_Smoothness", f(0.1)),
                    ("m_NormalScale", f(1.0)),
                ],
            ),
        );
        let [r, g, b] = TERRAIN_LAYER_COLORS[k];
        let px: Vec<u8> = (0..16).flat_map(|_| [r, g, b, 255]).collect();
        w.put(tex, TEX, &texture(&format!("{name}Diffuse"), 4, 4, px));
    }
    let a = TERRAIN_ALPHAMAP_RESOLUTION;
    let mut control = Vec::with_capacity((a * a * 4) as usize);
    for _y in 0..a {
        for x in 0..a {
            let u = (x as f32 + 0.5) / a as f32;
            let w1 = terrain_layer1_weight(u);
            control.extend_from_slice(&[
                ((1.0 - w1) * 255.0).round() as u8,
                (w1 * 255.0).round() as u8,
                0,
                0,
            ]);
        }
    }
    w.put(40, TEX, &texture("SplatAlpha 0", a, a, control));
    // Three tapering blades (rows bottom-up), transparent between them.
    let mut blades = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let half = 2.5 * (1.0 - y as f32 / 16.0);
            let inside = [2.5f32, 7.5, 12.5]
                .iter()
                .any(|c| (x as f32 + 0.5 - c).abs() < half);
            blades.extend_from_slice(&[90, 170, 60, if inside { 255 } else { 0 }]);
        }
    }
    w.put(60, TEX, &texture("GrassBlades", 16, 16, blades));
    w.finish("CAB-syntheticterrain")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{DetailRenderMode, Terrain, TerrainData};
    use crate::{LoadOptions, LoadedBundle};

    #[test]
    fn terrain_grass_covers_the_west_columns() {
        let bundle = LoadedBundle::from_bytes(terrain_bundle(), &LoadOptions::default()).unwrap();
        let terrain_ref = bundle.objects_of_class(CLASS_TERRAIN).next().unwrap();
        let terrain = Terrain::from_value(&bundle.read_value(terrain_ref).unwrap()).unwrap();
        assert_eq!(terrain.detail_distance, TERRAIN_DETAIL_DISTANCE);
        let data_ref = bundle.objects_of_class(CLASS_TERRAIN_DATA).next().unwrap();
        let data = TerrainData::from_value(&bundle.read_value(data_ref).unwrap()).unwrap();
        let d = &data.details;
        assert_eq!(d.resolution(), TERRAIN_DETAIL_RESOLUTION);
        for z in 0..TERRAIN_DETAIL_RESOLUTION {
            for x in 0..TERRAIN_DETAIL_RESOLUTION {
                let expected = if x < TERRAIN_GRASS_COLUMNS {
                    TERRAIN_GRASS_PER_CELL
                } else {
                    0
                };
                assert_eq!(d.value(0, x, z), expected, "cell ({x}, {z})");
            }
        }
        let grass = &d.prototypes[0];
        assert!(!grass.use_mesh && grass.render_mode == DetailRenderMode::Grass);
        let texture = bundle
            .texture2d(bundle.resolve(data_ref.file, grass.texture).unwrap())
            .unwrap();
        assert_eq!((texture.width, texture.height), (16, 16));
    }
}
