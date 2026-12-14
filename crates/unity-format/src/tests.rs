//! End-to-end test: a synthetic UnityFS (LZ4 blocks) holding a v22 SerializedFile with type
//! trees for the rendering classes plus a `.resS` node, loaded into a [`Scene`].

use crate::bundle::test_build::{build as build_bundle, Comp};
use crate::classes::test_values::{obj, pptr, s, v3};
use crate::serialized::test_build::{build as build_file, TypeSpec};
use crate::typetree::{TypeTree, TypeTreeNode, ALIGN_BYTES};
use crate::value::test_write::write_object;
use crate::value::Value;
use crate::*;

#[derive(Default)]
struct B(Vec<TypeTreeNode>);

impl B {
    fn n(&mut self, level: u8, t: &str, name: &str, size: i32, meta: i32) -> &mut Self {
        let index = self.0.len() as i32;
        self.0.push(TypeTreeNode {
            version: 1,
            level,
            type_flags: 0,
            type_name: t.into(),
            name: name.into(),
            byte_size: size,
            index,
            meta_flag: meta,
            ref_type_hash: 0,
        });
        self
    }
    fn pptr(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "PPtr<Object>", name, 12, 0)
            .n(l + 1, "int", "m_FileID", 4, 0)
            .n(l + 1, "SInt64", "m_PathID", 8, 0)
    }
    fn string(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "string", name, -1, ALIGN_BYTES)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
            .n(l + 2, "char", "data", 1, 0)
    }
    fn floats(&mut self, l: u8, t: &str, name: &str, comps: &[&str]) -> &mut Self {
        self.n(l, t, name, 4 * comps.len() as i32, 0);
        for c in comps {
            self.n(l + 1, "float", c, 4, 0);
        }
        self
    }
    fn vector(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "vector", name, -1, 0)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
    }
    fn map(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "map", name, -1, 0)
            .n(l + 1, "Array", "Array", -1, ALIGN_BYTES)
            .n(l + 2, "int", "size", 4, 0)
            .n(l + 2, "pair", "data", -1, 0)
            .string(l + 3, "first")
    }
    fn tree(&self) -> TypeTree {
        TypeTree::from_nodes(self.0.clone()).unwrap()
    }
}

fn trees() -> Vec<(i32, TypeTree)> {
    let mut go = B::default();
    go.n(0, "GameObject", "Base", -1, 0)
        .vector(1, "m_Component")
        .n(3, "ComponentPair", "data", 12, 0)
        .pptr(4, "component")
        .n(1, "unsigned int", "m_Layer", 4, 0)
        .string(1, "m_Name")
        .n(1, "UInt16", "m_Tag", 2, 0)
        .n(1, "bool", "m_IsActive", 1, ALIGN_BYTES);

    let mut tr = B::default();
    tr.n(0, "Transform", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .floats(1, "Quaternionf", "m_LocalRotation", &["x", "y", "z", "w"])
        .floats(1, "Vector3f", "m_LocalPosition", &["x", "y", "z"])
        .floats(1, "Vector3f", "m_LocalScale", &["x", "y", "z"])
        .vector(1, "m_Children")
        .pptr(3, "data")
        .pptr(1, "m_Father");

    let mut mf = B::default();
    mf.n(0, "MeshFilter", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .pptr(1, "m_Mesh");

    let mut mr = B::default();
    mr.n(0, "MeshRenderer", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "bool", "m_Enabled", 1, ALIGN_BYTES)
        .vector(1, "m_Materials")
        .pptr(3, "data");

    let mut mesh = B::default();
    mesh.n(0, "Mesh", "Base", -1, 0)
        .string(1, "m_Name")
        .vector(1, "m_SubMeshes")
        .n(3, "SubMesh", "data", -1, 0)
        .n(4, "unsigned int", "firstByte", 4, 0)
        .n(4, "unsigned int", "indexCount", 4, 0)
        .n(4, "int", "topology", 4, 0)
        .n(4, "unsigned int", "baseVertex", 4, 0)
        .n(4, "unsigned int", "firstVertex", 4, 0)
        .n(4, "unsigned int", "vertexCount", 4, 0)
        .n(1, "UInt8", "m_MeshCompression", 1, ALIGN_BYTES)
        .n(1, "int", "m_IndexFormat", 4, 0)
        .vector(1, "m_IndexBuffer")
        .n(3, "UInt8", "data", 1, 0)
        .n(1, "VertexData", "m_VertexData", -1, 0)
        .n(2, "unsigned int", "m_VertexCount", 4, 0)
        .vector(2, "m_Channels")
        .n(4, "ChannelInfo", "data", 4, 0)
        .n(5, "UInt8", "stream", 1, 0)
        .n(5, "UInt8", "offset", 1, 0)
        .n(5, "UInt8", "format", 1, 0)
        .n(5, "UInt8", "dimension", 1, 0)
        .n(2, "TypelessData", "m_DataSize", -1, ALIGN_BYTES)
        .n(3, "int", "size", 4, 0)
        .n(3, "UInt8", "data", 1, 0)
        .n(1, "StreamingInfo", "m_StreamData", -1, 0)
        .n(2, "UInt64", "offset", 8, 0)
        .n(2, "unsigned int", "size", 4, 0)
        .string(2, "path");

    let mut mat = B::default();
    mat.n(0, "Material", "Base", -1, 0)
        .string(1, "m_Name")
        .pptr(1, "m_Shader")
        .n(1, "UnityPropertySheet", "m_SavedProperties", -1, 0)
        .map(2, "m_TexEnvs")
        .n(5, "UnityTexEnv", "second", -1, 0)
        .pptr(6, "m_Texture")
        .floats(6, "Vector2f", "m_Scale", &["x", "y"])
        .floats(6, "Vector2f", "m_Offset", &["x", "y"])
        .map(2, "m_Floats")
        .n(5, "float", "second", 4, 0)
        .map(2, "m_Colors")
        .floats(5, "ColorRGBA", "second", &["r", "g", "b", "a"]);

    let mut tex = B::default();
    tex.n(0, "Texture2D", "Base", -1, 0)
        .string(1, "m_Name")
        .n(1, "int", "m_Width", 4, 0)
        .n(1, "int", "m_Height", 4, 0)
        .n(1, "int", "m_TextureFormat", 4, 0)
        .n(1, "int", "m_MipCount", 4, 0)
        .n(1, "TypelessData", "image data", -1, ALIGN_BYTES)
        .n(2, "int", "size", 4, 0)
        .n(2, "UInt8", "data", 1, 0);

    let mut ab = B::default();
    ab.n(0, "AssetBundle", "Base", -1, 0)
        .string(1, "m_Name")
        .vector(1, "m_PreloadTable")
        .pptr(3, "data")
        .map(1, "m_Container")
        .n(4, "AssetInfo", "second", -1, 0)
        .n(5, "int", "preloadIndex", 4, 0)
        .n(5, "int", "preloadSize", 4, 0)
        .pptr(5, "asset")
        .n(1, "AssetInfo", "m_MainAsset", -1, 0)
        .n(2, "int", "preloadIndex", 4, 0)
        .n(2, "int", "preloadSize", 4, 0)
        .pptr(2, "asset")
        .n(1, "bool", "m_IsStreamedSceneAssetBundle", 1, ALIGN_BYTES);

    vec![
        (1, go.tree()),
        (4, tr.tree()),
        (33, mf.tree()),
        (23, mr.tree()),
        (43, mesh.tree()),
        (21, mat.tree()),
        (28, tex.tree()),
        (142, ab.tree()),
    ]
}

fn f(x: f32) -> Value {
    Value::Float(x)
}

fn u(x: u64) -> Value {
    Value::UInt(x)
}

fn quat_identity() -> Value {
    obj(
        "Quaternionf",
        vec![("x", f(0.0)), ("y", f(0.0)), ("z", f(0.0)), ("w", f(1.0))],
    )
}

fn chan(stream: u64, offset: u64, format: u64, dim: u64) -> Value {
    obj(
        "ChannelInfo",
        vec![
            ("stream", u(stream)),
            ("offset", u(offset)),
            ("format", u(format)),
            ("dimension", u(dim)),
        ],
    )
}

fn build_test_bundle() -> Vec<u8> {
    let t = trees();
    let tree = |cid: i32| t.iter().position(|(c, _)| *c == cid).unwrap();
    let w = |cid: i32, v: &Value| write_object(&t[tree(cid)].1, v);

    let comp = |p: i64| obj("ComponentPair", vec![("component", pptr(0, p))]);
    let go_root = obj(
        "GameObject",
        vec![
            (
                "m_Component",
                Value::Array(vec![comp(11), comp(12), comp(13)]),
            ),
            ("m_Layer", u(0)),
            ("m_Name", s("Root")),
            ("m_Tag", u(0)),
            ("m_IsActive", Value::Bool(true)),
        ],
    );
    let go_child = obj(
        "GameObject",
        vec![
            ("m_Component", Value::Array(vec![comp(21)])),
            ("m_Layer", u(3)),
            ("m_Name", s("Child")),
            ("m_Tag", u(0)),
            ("m_IsActive", Value::Bool(false)),
        ],
    );
    let tr_root = obj(
        "Transform",
        vec![
            ("m_GameObject", pptr(0, 10)),
            ("m_LocalRotation", quat_identity()),
            ("m_LocalPosition", v3(1.0, 0.0, 0.0)),
            ("m_LocalScale", v3(2.0, 2.0, 2.0)),
            ("m_Children", Value::Array(vec![pptr(0, 21)])),
            ("m_Father", pptr(0, 0)),
        ],
    );
    let tr_child = obj(
        "Transform",
        vec![
            ("m_GameObject", pptr(0, 20)),
            ("m_LocalRotation", quat_identity()),
            ("m_LocalPosition", v3(0.0, 1.0, 0.0)),
            ("m_LocalScale", v3(1.0, 1.0, 1.0)),
            ("m_Children", Value::Array(vec![])),
            ("m_Father", pptr(0, 11)),
        ],
    );
    let mf = obj(
        "MeshFilter",
        vec![("m_GameObject", pptr(0, 10)), ("m_Mesh", pptr(0, 30))],
    );
    let mr = obj(
        "MeshRenderer",
        vec![
            ("m_GameObject", pptr(0, 10)),
            ("m_Enabled", Value::Bool(true)),
            ("m_Materials", Value::Array(vec![pptr(0, 40)])),
        ],
    );
    let mut chans = vec![chan(0, 0, 0, 0); 14];
    chans[0] = chan(0, 0, 0, 3);
    let mut ib = Vec::new();
    for i in [0u16, 1, 2] {
        ib.extend_from_slice(&i.to_le_bytes());
    }
    let mesh = obj(
        "Mesh",
        vec![
            ("m_Name", s("Tri")),
            (
                "m_SubMeshes",
                Value::Array(vec![obj(
                    "SubMesh",
                    vec![
                        ("firstByte", u(0)),
                        ("indexCount", u(3)),
                        ("topology", Value::Int(0)),
                        ("baseVertex", u(0)),
                        ("firstVertex", u(0)),
                        ("vertexCount", u(3)),
                    ],
                )]),
            ),
            ("m_MeshCompression", u(0)),
            ("m_IndexFormat", Value::Int(0)),
            ("m_IndexBuffer", Value::Bytes(ib)),
            (
                "m_VertexData",
                obj(
                    "VertexData",
                    vec![
                        ("m_VertexCount", u(3)),
                        ("m_Channels", Value::Array(chans)),
                        ("m_DataSize", Value::Bytes(vec![])),
                    ],
                ),
            ),
            (
                "m_StreamData",
                obj(
                    "StreamingInfo",
                    vec![
                        ("offset", u(16)),
                        ("size", u(36)),
                        ("path", s("archive:/CAB-test/CAB-test.resS")),
                    ],
                ),
            ),
        ],
    );
    let mat = obj(
        "Material",
        vec![
            ("m_Name", s("Mat")),
            ("m_Shader", pptr(1, 46)),
            (
                "m_SavedProperties",
                obj(
                    "UnityPropertySheet",
                    vec![
                        (
                            "m_TexEnvs",
                            Value::Map(vec![(
                                s("_MainTex"),
                                obj(
                                    "UnityTexEnv",
                                    vec![
                                        ("m_Texture", pptr(0, 50)),
                                        (
                                            "m_Scale",
                                            obj("Vector2f", vec![("x", f(1.0)), ("y", f(1.0))]),
                                        ),
                                        (
                                            "m_Offset",
                                            obj("Vector2f", vec![("x", f(0.0)), ("y", f(0.0))]),
                                        ),
                                    ],
                                ),
                            )]),
                        ),
                        ("m_Floats", Value::Map(vec![(s("_Cutoff"), f(0.5))])),
                        (
                            "m_Colors",
                            Value::Map(vec![(
                                s("_Color"),
                                obj(
                                    "ColorRGBA",
                                    vec![
                                        ("r", f(1.0)),
                                        ("g", f(1.0)),
                                        ("b", f(1.0)),
                                        ("a", f(1.0)),
                                    ],
                                ),
                            )]),
                        ),
                    ],
                ),
            ),
        ],
    );
    let tex = obj(
        "Texture2D",
        vec![
            ("m_Name", s("Tex")),
            ("m_Width", Value::Int(2)),
            ("m_Height", Value::Int(2)),
            ("m_TextureFormat", Value::Int(4)),
            ("m_MipCount", Value::Int(1)),
            ("image data", Value::Bytes((0..16).collect())),
        ],
    );
    let asset_info = obj(
        "AssetInfo",
        vec![
            ("preloadIndex", Value::Int(0)),
            ("preloadSize", Value::Int(2)),
            ("asset", pptr(0, 10)),
        ],
    );
    let ab = obj(
        "AssetBundle",
        vec![
            ("m_Name", s("avatar")),
            (
                "m_PreloadTable",
                Value::Array(vec![pptr(0, 30), pptr(0, 40)]),
            ),
            (
                "m_Container",
                Value::Map(vec![(s("assets/avatar.prefab"), asset_info.clone())]),
            ),
            ("m_MainAsset", asset_info),
            ("m_IsStreamedSceneAssetBundle", Value::Bool(false)),
        ],
    );

    let specs: Vec<TypeSpec<'_>> = t
        .iter()
        .map(|(c, tr)| TypeSpec {
            class_id: *c,
            tree: tr,
        })
        .collect();
    let objects = vec![
        (1, tree(142), w(142, &ab)),
        (10, tree(1), w(1, &go_root)),
        (11, tree(4), w(4, &tr_root)),
        (12, tree(33), w(33, &mf)),
        (13, tree(23), w(23, &mr)),
        (20, tree(1), w(1, &go_child)),
        (21, tree(4), w(4, &tr_child)),
        (30, tree(43), w(43, &mesh)),
        (40, tree(21), w(21, &mat)),
        (50, tree(28), w(28, &tex)),
    ];
    let cab = build_file(&specs, &objects, &["library/unity default resources"]);

    let mut ress = vec![0xEEu8; 16];
    for v in 0..3 {
        for c in 0..3 {
            ress.extend_from_slice(&((v * 3 + c) as f32).to_le_bytes());
        }
    }
    build_bundle(
        &[("CAB-test", 4, &cab), ("CAB-test.resS", 0, &ress)],
        Comp::Lz4,
        512,
        false,
        true,
    )
}

#[test]
fn end_to_end_synthetic_bundle() {
    let bytes = build_test_bundle();
    let b = LoadedBundle::from_bytes(bytes, &LoadOptions::default()).unwrap();
    assert_eq!(b.files().len(), 1);
    assert_eq!(b.engine_version(), Some(UnityVersion::new(2022, 3, 22)));
    assert!(b.resource("archive:/CAB-test/CAB-test.resS").is_some());
    assert!(b.resource("CAB-test.resource").is_some());

    let (_, manifest) = b.manifest().unwrap().unwrap();
    assert_eq!(manifest.name, "avatar");
    let main = manifest.main_asset.unwrap();
    assert_eq!(manifest.preload_for(&main).len(), 2);

    let mesh_ref = b
        .resolve(
            0,
            PPtr {
                file_id: 0,
                path_id: 30,
            },
        )
        .unwrap();
    let mesh = b.mesh(mesh_ref).unwrap();
    assert_eq!(mesh.name, "Tri");
    assert_eq!(
        mesh.positions,
        vec![[0.0, 1.0, 2.0], [3.0, 4.0, 5.0], [6.0, 7.0, 8.0]]
    );
    assert_eq!(mesh.submesh_triangles(0, false).unwrap(), vec![[0, 1, 2]]);

    let mat_ref = b
        .resolve(
            0,
            PPtr {
                file_id: 0,
                path_id: 40,
            },
        )
        .unwrap();
    let mat = b.material(mat_ref).unwrap();
    assert_eq!(mat.float("_Cutoff"), Some(0.5));
    // Shader lives in Unity built-in resources: unresolved -> substitute a default.
    assert!(b.resolve(0, mat.shader).is_none());
    let tex_ref = b
        .resolve(0, mat.texture("_MainTex").unwrap().texture)
        .unwrap();
    let img = b.texture_rgba(tex_ref).unwrap();
    assert_eq!((img.width, img.height), (2, 2));
    assert_eq!(img.rgba, (0..16).collect::<Vec<u8>>());

    assert!(matches!(
        b.material(mesh_ref),
        Err(Error::WrongClass { .. })
    ));

    let scene = Scene::build(&b).unwrap();
    assert_eq!(scene.nodes.len(), 2);
    assert_eq!(scene.roots.len(), 1);
    let root = scene.roots[0];
    assert_eq!(scene.nodes[root].name, "Root");
    let child = scene.nodes[root].children[0];
    assert_eq!(scene.nodes[child].name, "Child");
    assert!(!scene.nodes[child].active);
    assert_eq!(scene.nodes[child].parent, Some(root));
    assert_eq!(scene.nodes[root].mesh, Some(mesh_ref));
    match &scene.nodes[root].renderer {
        Some(NodeRenderer::Mesh { materials, enabled }) => {
            assert!(enabled);
            assert_eq!(materials, &vec![Some(mat_ref)]);
        }
        other => panic!("unexpected renderer {other:?}"),
    }
    let main_go = b.resolve(0, main.asset).unwrap();
    assert_eq!(scene.node_for_game_object(main_go), Some(root));
    let world = scene.world_matrices();
    // child world position = root.T + root.S * child.T = (1, 2, 0).
    assert_eq!(&world[child][12..15], &[1.0, 2.0, 0.0]);
}

#[test]
fn corrupted_bundles_never_panic() {
    let bytes = build_test_bundle();
    // Flip bytes across the file; every outcome must be Ok or Err, never a panic.
    for i in (0..bytes.len()).step_by(7) {
        let mut b = bytes.clone();
        b[i] ^= 0x5A;
        if let Ok(l) = LoadedBundle::from_bytes(b, &LoadOptions::default()) {
            let _ = Scene::build(&l);
            for f in 0..l.files().len() {
                for o in &l.files()[f].file.objects {
                    let r = ObjectRef {
                        file: f,
                        path_id: o.path_id,
                    };
                    let _ = l.read_value(r);
                    let _ = l.mesh(r);
                    let _ = l.texture_rgba(r);
                }
            }
        }
    }
    for cut in (0..bytes.len()).step_by(13) {
        let _ = LoadedBundle::from_bytes(bytes[..cut].to_vec(), &LoadOptions::default());
    }
}

#[test]
fn resolve_rejects_out_of_range_file_ids() {
    let b = LoadedBundle::from_bytes(build_test_bundle(), &LoadOptions::default()).unwrap();
    for file_id in [i32::MIN, -1, 2, i32::MAX] {
        assert_eq!(
            b.resolve(
                0,
                PPtr {
                    file_id,
                    path_id: 30
                }
            ),
            None,
            "file id {file_id}"
        );
    }
    assert!(b
        .resolve(
            7,
            PPtr {
                file_id: 1,
                path_id: 30
            }
        )
        .is_none());
}
