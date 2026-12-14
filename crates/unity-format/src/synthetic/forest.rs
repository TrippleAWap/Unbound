//! A synthetic forest, built in two files the way Unity builds a scene bundle: the scene file
//! ([`FOREST_SCENE_FILE`]) holds a flat terrain whose trees come from prototype prefabs in the
//! shared-assets file ([`FOREST_ASSETS_FILE`]), plus two objects with a `LODGroup`. It tests
//! that prefab assets are not drawn by themselves, that a LOD group shows one level, and that
//! terrain trees are placed the way Unity places them.
//!
//! Scene file:
//! - "Terrain": flat (height 0), [`FOREST_TERRAIN_SIZE`] at [`FOREST_TERRAIN_ORIGIN`], no splat
//!   layers, trees [`FOREST_TREES`].
//! - "Statue" at [`FOREST_STATUE_POSITION`]: an enabled `LODGroup` over its children
//!   "Statue_LOD0" (LOD 0) and "Statue_LOD1" (LOD 1).
//! - "Lamp": the same with a disabled group ("Lamp_LOD0", "Lamp_LOD1").
//!
//! Shared assets (prefabs, each rooted at (3, 0, 3) turned 45° so a placement that does not
//! drop the root's position and rotation shows):
//! - "Pine" (prototype 0): root scale [`FOREST_PINE_ROOT_SCALE`] and a `LODGroup` over
//!   "Pine_LOD0" (a [`FOREST_PINE_BOX`] box at [`FOREST_PINE_LOD0_OFFSET`]) and "Pine_LOD1".
//! - "Bush" (prototype 1): a `MeshRenderer` on the root (a [`FOREST_BUSH_BOX`] box) and one on
//!   its child "BushExtra", which a tree without a LOD group does not draw.
//!
//! The terrain's detail grid ([`FOREST_DETAIL_RESOLUTION`] cells per side) places the "Bush"
//! prefab as a vertex-lit mesh detail (prototype 0) and as an instanced one (prototype 1), see
//! [`FOREST_DETAILS`], drawn up to [`FOREST_DETAIL_DISTANCE`] from the camera.

use std::f32::consts::FRAC_PI_2;

use super::terrain::{detail_database, DetailSpec};
use super::{box_mesh, material, u, v3, GO, MAT, MESH, MF, MR, TR};
use super::{
    build_bundle, build_file, game_object, obj, pptr, s, transform, Comp, Tree, TypeSpec, Writer,
};
use crate::typetree::ALIGN_BYTES;
use crate::value::Value;

/// Name of the forest's scene file.
pub const FOREST_SCENE_FILE: &str = "BuildPlayer-Forest";
/// Name of the forest's shared-assets file (the tree prefabs).
pub const FOREST_ASSETS_FILE: &str = "BuildPlayer-Forest.sharedAssets";
/// World position of the terrain's corner at the lowest X and Z.
pub const FOREST_TERRAIN_ORIGIN: [f32; 3] = [-10.0, 0.0, 0.0];
/// Terrain size: width (X), height (Y), length (Z).
pub const FOREST_TERRAIN_SIZE: [f32; 3] = [20.0, 10.0, 20.0];
/// The trees: `(prototype, normalized position, width scale, height scale, rotation radians)`.
pub const FOREST_TREES: [(usize, [f32; 3], f32, f32, f32); 3] = [
    (0, [0.25, 0.0, 0.5], 1.0, 2.0, 0.0),
    (0, [0.75, 0.0, 0.5], 1.5, 1.0, FRAC_PI_2),
    (1, [0.5, 0.1, 0.25], 1.0, 1.0, 0.0),
];
/// Uniform scale of the "Pine" prefab's root (kept for trees, unlike its position and rotation).
pub const FOREST_PINE_ROOT_SCALE: f32 = 2.0;
/// Local position of "Pine_LOD0" under the prefab root.
pub const FOREST_PINE_LOD0_OFFSET: [f32; 3] = [0.0, 0.5, 0.0];
/// Mesh bounds of "Pine_LOD0" (min, max).
pub const FOREST_PINE_BOX: ([f32; 3], [f32; 3]) = ([-0.25, 0.0, -0.25], [0.25, 1.0, 0.25]);
/// Mesh bounds of "Bush" (min, max).
pub const FOREST_BUSH_BOX: ([f32; 3], [f32; 3]) = ([-0.5, 0.0, -0.5], [0.5, 0.5, 0.5]);
/// Position of the "Statue".
pub const FOREST_STATUE_POSITION: [f32; 3] = [0.0, 0.0, -5.0];
/// Detail cells per side of the forest terrain (one patch).
pub const FOREST_DETAIL_RESOLUTION: usize = 4;
/// `m_DetailObjectDistance` of the forest terrain.
pub const FOREST_DETAIL_DISTANCE: f32 = 60.0;
/// The detail cells: `(prototype, [x, z], instances)`. Prototype 0 is the "Bush" prefab as a
/// vertex-lit mesh detail with a white healthy and a black dry color, prototype 1 the same
/// prefab instanced; both are 0.5 wide and 0.25 high.
pub const FOREST_DETAILS: [(usize, [usize; 2], u8); 3] =
    [(0, [1, 2], 2), (0, [2, 1], 1), (1, [3, 3], 1)];

/// Position and yaw of both prefab roots, which tree placement ignores.
const PREFAB_ROOT: ([f32; 3], f32) = ([3.0, 0.0, 3.0], 45.0);
/// Heightmap resolution (flat).
const RESOLUTION: usize = 5;

fn lod_group_tree() -> Tree {
    let mut lod = Tree::default();
    lod.n(0, "LODGroup", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .floats(1, "Vector3f", "m_LocalReferencePoint", &["x", "y", "z"])
        .n(1, "float", "m_Size", 4, 0)
        .n(1, "int", "m_FadeMode", 4, 0)
        .n(1, "bool", "m_AnimateCrossFading", 1, 0)
        .n(1, "bool", "m_LastLODIsBillboard", 1, ALIGN_BYTES)
        .vector(1, "m_LODs")
        .n(3, "LOD", "data", -1, 0)
        .n(4, "float", "screenRelativeHeight", 4, 0)
        .n(4, "float", "fadeTransitionWidth", 4, 0)
        .vector(4, "renderers")
        .n(6, "LODRenderer", "data", -1, 0)
        .pptr(7, "renderer")
        .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES);
    lod
}

/// A `LODGroup` on `go` with one renderer per level.
fn lod_group(go: i64, renderers: &[i64], enabled: bool) -> Value {
    let levels = renderers
        .iter()
        .enumerate()
        .map(|(k, r)| {
            obj(
                "LOD",
                vec![
                    ("screenRelativeHeight", Value::Float(0.5 / (k + 1) as f32)),
                    ("fadeTransitionWidth", Value::Float(0.0)),
                    (
                        "renderers",
                        Value::Array(vec![obj("LODRenderer", vec![("renderer", pptr(0, *r))])]),
                    ),
                ],
            )
        })
        .collect();
    obj(
        "LODGroup",
        vec![
            ("m_GameObject", pptr(0, go)),
            ("m_LocalReferencePoint", v3([0.0, 0.5, 0.0])),
            ("m_Size", Value::Float(1.0)),
            ("m_FadeMode", Value::Int(0)),
            ("m_AnimateCrossFading", Value::Bool(false)),
            ("m_LastLODIsBillboard", Value::Bool(false)),
            ("m_LODs", Value::Array(levels)),
            ("m_Enabled", Value::Bool(enabled)),
        ],
    )
}

/// A child object `id` (Transform `id + 1`, MeshFilter `id + 2`, MeshRenderer `id + 3`) under
/// the Transform `father`, drawing `mesh` with `mat`.
fn mesh_child(
    w: &mut Writer,
    id: i64,
    name: &str,
    pos: [f32; 3],
    father: i64,
    mesh: i64,
    mat: i64,
) {
    w.put(id, GO, &game_object(name, &[id + 1, id + 2, id + 3]));
    w.put(id + 1, TR, &transform(id, pos, 0.0, [1.0; 3], &[], father));
    mesh_components(w, id, mesh, mat);
}

/// MeshFilter `go + 2` and MeshRenderer `go + 3` of `go`.
fn mesh_components(w: &mut Writer, go: i64, mesh: i64, mat: i64) {
    w.put(
        go + 2,
        MF,
        &obj(
            "MeshFilter",
            vec![("m_GameObject", pptr(0, go)), ("m_Mesh", pptr(0, mesh))],
        ),
    );
    w.put(
        go + 3,
        MR,
        &obj(
            "MeshRenderer",
            vec![
                ("m_GameObject", pptr(0, go)),
                ("m_Enabled", Value::Bool(true)),
                ("m_Materials", Value::Array(vec![pptr(0, mat)])),
            ],
        ),
    );
}

fn serialized(w: &Writer, externals: &[&str]) -> Vec<u8> {
    let specs: Vec<TypeSpec<'_>> = w
        .trees
        .iter()
        .map(|(c, t)| TypeSpec {
            class_id: *c,
            tree: t,
        })
        .collect();
    build_file(&specs, &w.objects, externals)
}

fn scene_file(
    trees: &[(i32, crate::typetree::TypeTree)],
    terrain_ty: usize,
    data_ty: usize,
    lod_ty: usize,
) -> Vec<u8> {
    let mut w = Writer {
        trees: trees.to_vec(),
        objects: Vec::new(),
    };
    let f = Value::Float;

    w.put(10, GO, &game_object("Terrain", &[11, 12]));
    w.put(
        11,
        TR,
        &transform(10, FOREST_TERRAIN_ORIGIN, 0.0, [1.0; 3], &[], 0),
    );
    w.put(
        12,
        terrain_ty,
        &obj(
            "Terrain",
            vec![
                ("m_GameObject", pptr(0, 10)),
                ("m_Enabled", u(1)),
                ("m_TerrainData", pptr(0, 20)),
                ("m_DrawHeightmap", Value::Bool(true)),
                ("m_DrawTreesAndFoliage", Value::Bool(true)),
                ("m_MaterialTemplate", pptr(0, 0)),
                ("m_LightmapIndex", u(0xFFFF)),
                (
                    "m_LightmapTilingOffset",
                    obj(
                        "Vector4f",
                        vec![("x", f(1.0)), ("y", f(1.0)), ("z", f(0.0)), ("w", f(0.0))],
                    ),
                ),
                ("m_DetailObjectDistance", f(FOREST_DETAIL_DISTANCE)),
            ],
        ),
    );
    let cells = (RESOLUTION - 1) as f32;
    let [sx, sy, sz] = FOREST_TERRAIN_SIZE;
    let heightmap = obj(
        "Heightmap",
        vec![
            (
                "m_Heights",
                Value::Array(vec![Value::Int(0); RESOLUTION * RESOLUTION]),
            ),
            ("m_Holes", Value::Bytes(Vec::new())),
            ("m_Resolution", Value::Int(RESOLUTION as i64)),
            (
                "m_Scale",
                obj(
                    "Vector3f",
                    vec![("x", f(sx / cells)), ("y", f(sy)), ("z", f(sz / cells))],
                ),
            ),
        ],
    );
    let white = || obj("ColorRGBA", vec![("rgba", u(0xFFFF_FFFF))]);
    let instances = FOREST_TREES
        .iter()
        .map(|&(prototype, position, width, height, rotation)| {
            obj(
                "TreeInstance",
                vec![
                    ("position", v3(position)),
                    ("widthScale", f(width)),
                    ("heightScale", f(height)),
                    ("rotation", f(rotation)),
                    ("color", white()),
                    ("lightmapColor", white()),
                    ("index", Value::Int(prototype as i64)),
                ],
            )
        })
        .collect();
    // File ID 2: the shared-assets file (second external).
    let prototypes = [200, 300]
        .iter()
        .map(|&prefab| {
            obj(
                "TreePrototype",
                vec![("prefab", pptr(2, prefab)), ("bendFactor", f(0.0))],
            )
        })
        .collect();
    let bush = |instanced| DetailSpec {
        prefab: pptr(2, 300),
        texture: pptr(0, 0),
        render_mode: 1,
        use_mesh: true,
        instanced,
        width: [0.5, 0.5],
        height: [0.25, 0.25],
        colors: [[1.0; 3], [0.0; 3]],
    };
    let count = |p: usize, x: usize, z: usize| {
        FOREST_DETAILS
            .iter()
            .find(|d| d.0 == p && d.1 == [x, z])
            .map_or(0, |d| d.2)
    };
    let details = detail_database(
        vec![bush(false), bush(true)],
        FOREST_DETAIL_RESOLUTION,
        4,
        count,
        (instances, prototypes),
    );
    w.put(
        20,
        data_ty,
        &obj(
            "TerrainData",
            vec![
                ("m_Name", s("ForestTerrain")),
                (
                    "m_SplatDatabase",
                    obj(
                        "SplatDatabase",
                        vec![
                            ("m_TerrainLayers", Value::Array(Vec::new())),
                            ("m_AlphaTextures", Value::Array(Vec::new())),
                            ("m_AlphamapResolution", Value::Int(16)),
                            ("m_BaseMapResolution", Value::Int(16)),
                        ],
                    ),
                ),
                ("m_DetailDatabase", details),
                ("m_Heightmap", heightmap),
            ],
        ),
    );

    // "Statue" (enabled group) and "Lamp" (disabled group), each over two box children.
    for (base, name, position, enabled) in [
        (30, "Statue", FOREST_STATUE_POSITION, true),
        (80, "Lamp", [4.0, 0.0, -5.0], false),
    ] {
        let (lod0, lod1) = (base + 10, base + 20);
        w.put(base, GO, &game_object(name, &[base + 1, base + 2]));
        w.put(
            base + 1,
            TR,
            &transform(base, position, 0.0, [1.0; 3], &[lod0 + 1, lod1 + 1], 0),
        );
        w.put(
            base + 2,
            lod_ty,
            &lod_group(base, &[lod0 + 3, lod1 + 3], enabled),
        );
        mesh_child(
            &mut w,
            lod0,
            &format!("{name}_LOD0"),
            [0.0; 3],
            base + 1,
            60,
            70,
        );
        mesh_child(
            &mut w,
            lod1,
            &format!("{name}_LOD1"),
            [0.0; 3],
            base + 1,
            61,
            71,
        );
    }
    w.put(
        60,
        MESH,
        &box_mesh("Detailed", [-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]),
    );
    w.put(
        61,
        MESH,
        &box_mesh("Coarse", [-0.4, 0.0, -0.4], [0.4, 1.8, 0.4]),
    );
    w.put(70, MAT, &material("Stone", None, [0.6, 0.6, 0.6], 1.0));
    w.put(71, MAT, &material("StoneLow", None, [0.9, 0.1, 0.1], 1.0));
    serialized(
        &w,
        &[
            "library/unity default resources",
            &format!("archive:/{FOREST_SCENE_FILE}/{FOREST_ASSETS_FILE}"),
        ],
    )
}

fn assets_file(trees: &[(i32, crate::typetree::TypeTree)], lod_ty: usize) -> Vec<u8> {
    let mut w = Writer {
        trees: trees.to_vec(),
        objects: Vec::new(),
    };
    let (root_pos, root_yaw) = PREFAB_ROOT;

    // "Pine": scaled root with a LOD group over two children.
    let scale = [FOREST_PINE_ROOT_SCALE; 3];
    w.put(200, GO, &game_object("Pine", &[201, 202]));
    w.put(
        200 + 1,
        TR,
        &transform(200, root_pos, root_yaw, scale, &[211, 221], 0),
    );
    w.put(202, lod_ty, &lod_group(200, &[213, 223], true));
    mesh_child(
        &mut w,
        210,
        "Pine_LOD0",
        FOREST_PINE_LOD0_OFFSET,
        201,
        260,
        270,
    );
    mesh_child(&mut w, 220, "Pine_LOD1", [0.0; 3], 201, 261, 271);
    let (lo, hi) = FOREST_PINE_BOX;
    w.put(260, MESH, &box_mesh("PineDetailed", lo, hi));
    w.put(
        261,
        MESH,
        &box_mesh("PineCoarse", lo, [hi[0], hi[1] * 0.9, hi[2]]),
    );
    w.put(270, MAT, &material("Needles", None, [0.1, 0.5, 0.2], 1.0));
    w.put(
        271,
        MAT,
        &material("NeedlesLow", None, [0.9, 0.1, 0.1], 1.0),
    );

    // "Bush": renderer on the root, plus a child renderer.
    w.put(300, GO, &game_object("Bush", &[301, 302, 303]));
    w.put(
        301,
        TR,
        &transform(300, root_pos, root_yaw, [1.0; 3], &[311], 0),
    );
    mesh_components(&mut w, 300, 360, 370);
    mesh_child(&mut w, 310, "BushExtra", [0.0, 1.0, 0.0], 301, 360, 370);
    let (lo, hi) = FOREST_BUSH_BOX;
    w.put(360, MESH, &box_mesh("BushMesh", lo, hi));
    w.put(370, MAT, &material("Leaves", None, [0.2, 0.6, 0.1], 1.0));
    serialized(&w, &["library/unity default resources"])
}

/// The forest bundle (see the module docs).
pub fn forest_bundle() -> Vec<u8> {
    let (mut trees, base) = super::terrain::trees();
    let (terrain_ty, data_ty, lod_ty) = (base, base + 1, trees.len());
    trees.push((205, lod_group_tree().tree()));
    let scene = scene_file(&trees, terrain_ty, data_ty, lod_ty);
    let assets = assets_file(&trees, lod_ty);
    build_bundle(
        &[
            (FOREST_SCENE_FILE, 4, &scene),
            (FOREST_ASSETS_FILE, 4, &assets),
        ],
        Comp::Lz4,
        4096,
        false,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{NodeRenderer, Scene};
    use crate::terrain::{TerrainData, CLASS_TERRAIN_DATA};
    use crate::{LoadOptions, LoadedBundle};

    #[test]
    fn forest_prefabs_live_in_the_shared_assets_file() {
        let bundle = LoadedBundle::from_bytes(forest_bundle(), &LoadOptions::default()).unwrap();
        let scene = Scene::build(&bundle).unwrap();
        let node = |name: &str| {
            scene
                .nodes
                .iter()
                .find(|n| n.name == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        for name in ["Pine", "Pine_LOD0", "Pine_LOD1", "Bush", "BushExtra"] {
            assert!(node(name).asset, "{name} is a prefab asset");
        }
        for name in ["Terrain", "Statue", "Statue_LOD0", "Lamp_LOD1"] {
            assert!(!node(name).asset, "{name} is in the scene");
        }
        assert!(matches!(
            node("Pine_LOD0").renderer,
            Some(NodeRenderer::Mesh { .. })
        ));

        let terrain_ref = bundle
            .objects_of_class(crate::terrain::CLASS_TERRAIN)
            .next()
            .unwrap();
        let terrain =
            crate::terrain::Terrain::from_value(&bundle.read_value(terrain_ref).unwrap()).unwrap();
        assert_eq!(terrain.detail_distance, FOREST_DETAIL_DISTANCE);
        let data_ref = bundle.objects_of_class(CLASS_TERRAIN_DATA).next().unwrap();
        let data = TerrainData::from_value(&bundle.read_value(data_ref).unwrap()).unwrap();
        assert_eq!(data.size(), FOREST_TERRAIN_SIZE);
        assert_eq!(data.tree_instances.len(), FOREST_TREES.len());
        // The prototypes resolve across files to the prefab roots.
        let pine = bundle
            .resolve(data_ref.file, data.tree_prototypes[0].prefab)
            .unwrap();
        assert_eq!(
            scene.nodes[scene.node_for_game_object(pine).unwrap()].name,
            "Pine"
        );
        let bush = bundle
            .resolve(data_ref.file, data.tree_prototypes[1].prefab)
            .unwrap();
        assert_eq!(
            scene.nodes[scene.node_for_game_object(bush).unwrap()].name,
            "Bush"
        );

        // The detail grid places the same prefab as a mesh detail and an instanced one.
        let d = &data.details;
        assert_eq!(
            (d.resolution(), d.scatter),
            (
                FOREST_DETAIL_RESOLUTION,
                crate::terrain::DetailScatter::InstanceCount
            )
        );
        assert_eq!(d.prototypes.len(), 2);
        assert!(d.prototypes[1].use_instancing && !d.prototypes[0].use_instancing);
        assert_eq!(
            bundle.resolve(data_ref.file, d.prototypes[0].prefab),
            Some(bush)
        );
        let mut cells = Vec::new();
        d.for_each_cell(|p, x, z, n| cells.push((p, [x, z], n)));
        cells.sort();
        assert_eq!(cells, FOREST_DETAILS.to_vec());
    }
}
