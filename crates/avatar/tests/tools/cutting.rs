//! Mesh Cutter with its filters, Shape Changer's deletions and Remove Vertex Color, on a mesh
//! that is a row of separate triangles ("tiles").

use std::sync::Arc;

use unity_assets::mesh::{BoneWeights4, UvChannel};

use super::*;

const CUTTER: &str = "762726b8618cac7419e39bdc2b572b3d";
const BY_AXIS: &str = "660848d04d7443b5b6fcfb627e6be5ea";
const BY_BONE: &str = "f8e2c9a1b3d44c6d9a7e5f2c1b8d3e4f";
const BY_MASK: &str = "96a7b00b1dae4a02b61b29bf02241063";
const BY_SHAPE: &str = "da7788c69fae9ff4abae088a0dc92c5b";
const BY_TILE: &str = "8c38d6a064dbe9b91f24ee30e85c3c4f";
const SHAPE_CHANGER: &str = "2db441f589c3407bb6fb5f02ff8ab541";
const MENU_ITEM: &str = "3b29d45007c5493d926d2cd45a489529";
const NO_COLOR: &str = "dc5f8bfae24244aeaedcd6c2bb7264f9";
const MASK: &str = "99999999999999999999999999999999";

const TILES: usize = 6;
/// The tile the shape Shrink moves.
const SHRINKING: u32 = 4;

/// Tile `i` spans `i..i + 0.5` in x, UV tile `i`, and `i / TILES` on in the second channel. The
/// first half is the first submesh and hangs from the first bone, the rest from the second.
fn row() -> Mesh {
    let mut m = mesh();
    let corners: Vec<(usize, [f32; 2])> = (0..TILES)
        .flat_map(|i| [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]].map(|c| (i, c)))
        .collect();
    m.name = "Row".into();
    m.vertex_count = corners.len();
    let place = |(i, [x, y]): &(usize, [f32; 2])| [*i as f32 + x, *y, 0.0];
    m.positions = corners.iter().map(place).collect();
    m.colors = vec![[1.0, 0.0, 0.0, 1.0]; corners.len()];
    let channel = |scale: f32| UvChannel {
        dimension: 2,
        data: corners
            .iter()
            .flat_map(|(i, [x, y])| [(*i as f32 + x + 0.1) * scale, y + 0.1])
            .collect(),
    };
    m.uvs[0] = channel(1.0);
    m.uvs[1] = channel(1.0 / TILES as f32);
    m.indices = (0..corners.len() as u32).collect();
    let half = m.indices.len() as u32 / 2;
    let submesh = |first: u32| SubMesh {
        first_byte: first * 2,
        index_count: half,
        first_vertex: first,
        vertex_count: half,
        ..m.submeshes[0]
    };
    m.submeshes = vec![submesh(0), submesh(half)];
    m.bone_weights = corners
        .iter()
        .map(|(i, _)| BoneWeights4 {
            weights: [1.0, 0.0, 0.0, 0.0],
            indices: [u32::from(*i >= TILES / 2), 0, 0, 0],
        })
        .collect();
    m.blend_shapes.vertices[1].index = SHRINKING * 3;
    m
}

/// An avatar with the row as its body.
struct Cut {
    prefab: Prefab,
    body: usize,
    bones: [usize; 2],
    mask: Option<Vec<u8>>,
}

impl Cut {
    fn new() -> Cut {
        let mut prefab = Prefab::avatar();
        let left = prefab.add("Left", Some(1), [0.0; 3]);
        let right = prefab.add("Right", Some(1), [0.0; 3]);
        let body = prefab.add("Body", Some(1), [0.0; 3]);
        prefab.mesh(body, &[left, right]);
        Cut {
            prefab,
            body,
            bones: [left, right],
            mask: None,
        }
    }

    /// Adds an object with a Mesh Cutter for the body and its filters.
    fn cutter(&mut self, all: bool, filters: &[(&str, String)]) -> usize {
        let n = self.prefab.add("Cutter", Some(1), [0.0; 3]);
        let fields = format!(
            "  m_inverted: 0\n  m_object: {}\n  m_multiMode: {}\n",
            to("Body", self.body),
            u8::from(all)
        );
        self.prefab.tool(n, CUTTER, &fields);
        for (script, fields) in filters {
            self.prefab.tool(n, script, fields);
        }
        n
    }

    fn change_shape(&mut self, n: usize, shape: &str, sets: bool) {
        let fields = format!(
            "  m_inverted: 0\n  m_shapes:\n  - Object: {}\n    ShapeName: {shape}\n    ChangeType: {}\n    Value: 30\n",
            to("Body", self.body),
            u8::from(sets)
        );
        self.prefab.tool(n, SHAPE_CHANGER, &fields);
    }

    /// Makes what is on an object apply while a parameter is 1.
    fn on_menu(&mut self, n: usize, parameter: &str) {
        let control = format!(
            "  Control:\n    type: 102\n    parameter: {{name: {parameter}}}\n    value: 1\n  isSynced: 1\n"
        );
        self.prefab.tool(n, MENU_ITEM, &control);
    }

    fn build(self) -> Built {
        let mut all = assets(PREFAB, &self.prefab);
        all.insert(
            MESH.into(),
            asset("Assets/Row.asset", mesh_yaml::file(&row())),
        );
        if let Some(mask) = self.mask {
            let meta = "TextureImporter:\n  sRGBTexture: 1\n  nPOTScale: 0\n  maxTextureSize: 2048\n  textureSettings:\n    wrapU: 1\n    wrapV: 1\n";
            let mut mask = asset("Assets/Mask.bmp", mask);
            mask.meta = Some(meta.as_bytes().to_vec().into());
            all.insert(MASK.into(), mask);
        }
        let b = build(all);
        assert!(b.notes.is_empty(), "{:?}", b.notes);
        b
    }
}

fn body_mesh(b: &Built) -> Arc<Mesh> {
    let av = b.session.avatar();
    let r = av.renderers.iter().find(|r| r.skinned).unwrap();
    av.meshes[&r.mesh.as_ref().unwrap().0].clone()
}

/// The tiles drawn: those none of whose corners hangs from a bone without a place.
fn drawn(b: &Built, state: &AnimState) -> Vec<usize> {
    let av = b.session.avatar();
    let r = av.renderers.iter().find(|r| r.skinned).unwrap();
    let worlds = state.pose.world_matrices(av);
    let m = body_mesh(b);
    let is_placed = |v: u32| {
        let w = &m.bone_weights[v as usize];
        let used = w.weights.iter().zip(&w.indices).filter(|(w, _)| **w > 0.0);
        let mut bones = used.map(|(_, i)| r.bones[*i as usize].unwrap());
        bones.all(|bone| worlds[bone].iter().flatten().all(|v| v.is_finite()))
    };
    let tiles = (0..m.submeshes.len())
        .flat_map(|s| m.submesh_triangles(s, true).unwrap())
        .filter(|t| t[0] != t[1] && t.iter().all(|v| is_placed(*v)));
    let mut tiles: Vec<usize> = tiles
        .map(|t| m.positions[t[0] as usize][0].floor() as usize)
        .collect();
    tiles.sort_unstable();
    tiles
}

fn left_by(all: bool, filters: &[(&str, String)]) -> Vec<usize> {
    let mut c = Cut::new();
    c.mask = Some(half_white());
    c.cutter(all, filters);
    let mut b = c.build();
    let m = body_mesh(&b);
    let s = b.play(&[]);
    let drawn = drawn(&b, &s);
    assert_eq!(m.vertex_count, drawn.len() * 3, "unused vertices are gone");
    drawn
}

/// A 4x4 bitmap: the left half black, the right half white.
fn half_white() -> Vec<u8> {
    let mut out = b"BM".to_vec();
    let header = [54 + 48, 0, 54, 40, 4, 4u32];
    out.extend(header.iter().flat_map(|v| v.to_le_bytes()));
    out.extend([1, 0, 24, 0]);
    out.extend([0; 24]);
    for _ in 0..4 {
        out.extend([[0; 6], [255; 6]].concat());
    }
    out
}

fn axis(from: f32, x: f32, mode: u8) -> (&'static str, String) {
    let fields = format!(
        "  m_center: {{x: {from}, y: 0, z: 0}}\n  m_axis: {{x: {x}, y: 0, z: 0}}\n  m_selectionMode: {mode}\n"
    );
    (BY_AXIS, fields)
}

#[test]
fn filters_pick_what_is_cut() {
    // The plane at 2.2 goes through tile 2, whose middle is left of it.
    assert_eq!(left_by(false, &[axis(2.2, 1.0, 0)]), [0, 1]);
    assert_eq!(left_by(false, &[axis(2.2, 1.0, 1)]), [0, 1, 2]);
    assert_eq!(left_by(false, &[axis(2.2, 1.0, 2)]), [0, 1, 2]);
    let left_and_right = [axis(1.0, -1.0, 1), axis(4.9, 1.0, 1)];
    assert_eq!(left_by(false, &left_and_right), [1, 2, 3, 4]);
    let between = [axis(0.9, 1.0, 1), axis(2.9, -1.0, 1)];
    assert_eq!(left_by(true, &between), [0, 3, 4, 5]);

    let bone = |n: usize| format!("  m_bone: {}\n  m_threshold: 0.5\n", to("x", n));
    let [left, _] = Cut::new().bones;
    assert_eq!(left_by(false, &[(BY_BONE, bone(left))]), [3, 4, 5]);

    let shape = "  m_shapes:\n  - Shrink\n  m_threshold: 0.05\n".to_string();
    assert_eq!(left_by(false, &[(BY_SHAPE, shape)]), [0, 1, 2, 3, 5]);
    let more = "  m_shapes:\n  - Shrink\n  m_threshold: 0.2\n".to_string();
    assert_eq!(left_by(false, &[(BY_SHAPE, more)]).len(), TILES);

    let tile = |invert: u8| {
        let ends = "  m_uvChannel: 0\n  m_useUMin: 1\n  m_uMin: 1\n  m_uMinInclusive: 1\n  m_useUMax: 1\n  m_uMax: 3\n  m_uMaxInclusive: 0\n  m_useVMin: 0\n  m_useVMax: 0\n";
        (BY_TILE, format!("{ends}  m_invert: {invert}\n"))
    };
    assert_eq!(left_by(false, &[tile(0)]), [0, 3, 4, 5]);
    assert_eq!(left_by(false, &[tile(1)]), [1, 2]);

    let mask = |material: usize, white: u8| {
        let fields = format!(
            "  m_materialIndex: {material}\n  m_maskTexture: {{fileID: 2800000, guid: {MASK}, type: 3}}\n  m_deleteMode: {white}\n  m_uvChannel: 1\n"
        );
        (BY_MASK, fields)
    };
    assert_eq!(left_by(false, &[mask(0, 0)]), [3, 4, 5]);
    assert_eq!(left_by(false, &[mask(1, 1)]), [0, 1, 2]);
    assert_eq!(left_by(false, &[mask(1, 0)]).len(), TILES);
}

#[test]
fn a_part_comes_and_goes_with_the_menu() {
    let mut c = Cut::new();
    let first = c.cutter(false, &[axis(3.9, -1.0, 1)]);
    c.on_menu(first, "First");
    let second = c.cutter(false, &[axis(1.9, 1.0, 1)]);
    c.on_menu(second, "Second");
    let mut b = c.build();
    let left = [
        (0.0, 0.0, vec![0, 1, 2, 3, 4, 5]),
        (1.0, 0.0, vec![4, 5]),
        (1.0, 1.0, vec![]),
        (0.0, 1.0, vec![0, 1]),
        (0.0, 0.0, vec![0, 1, 2, 3, 4, 5]),
    ];
    for (first, second, expected) in left {
        let s = b.play(&[("First", first), ("Second", second)]);
        assert_eq!(drawn(&b, &s), expected, "{first} {second}");
    }
}

#[test]
fn a_shape_is_deleted_until_something_sets_it() {
    let mut c = Cut::new();
    c.change_shape(1, "Shrink", false);
    c.change_shape(1, "Missing", false);
    let set = c.prefab.add("Set", Some(1), [0.0; 3]);
    c.change_shape(set, "Shrink", true);
    c.on_menu(set, "Set");
    let mut b = c.build();
    let s = b.play(&[("Set", 0.0)]);
    assert_eq!(drawn(&b, &s), [0, 1, 2, 3, 5]);
    let s = b.play(&[("Set", 1.0)]);
    assert_eq!(drawn(&b, &s), [0, 1, 2, 3, 4, 5]);
    assert_eq!(b.weights(&s, "Body"), [0.0, 30.0]);
}

#[test]
fn colors_are_taken_from_meshes_below() {
    let mut c = Cut::new();
    c.prefab.tool(1, NO_COLOR, "  Mode: 0\n");
    let b = c.build();
    let m = body_mesh(&b);
    assert!(m.colors.is_empty());
    assert_eq!(m.positions, row().positions);

    let mut c = Cut::new();
    c.prefab.tool(1, NO_COLOR, "  Mode: 0\n");
    let body = c.body;
    c.prefab.tool(body, NO_COLOR, "  Mode: 1\n");
    assert_eq!(body_mesh(&c.build()).colors, row().colors);
}
