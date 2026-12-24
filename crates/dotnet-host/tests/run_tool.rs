//! Runs a tool of our own in the worker, which has to be built first:
//! `dotnet publish dotnet/Worker -c Release -o target/release/tools-host`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use dotnet_host::{Assets, Changed, Host, Outcome, TextureInfo};
use import::clip_build::crc32;
use import::mesh_cache;
use unity_assets::classes::Aabb;
use unity_assets::mesh::{
    BlendShapeChannel, BlendShapeData, BlendShapeVertex, BoneWeights4, IndexFormat, Mesh,
    MeshBlendShape, SubMesh, Topology, UvChannel,
};

const PREFAB: &str = "00000000000000000000000000000001";
const MATERIAL: &str = "00000000000000000000000000000002";
const MESH: &str = "00000000000000000000000000000003";
const WAVE: &str = "00000000000000000000000000000004";
const SHADER: &str = "00000000000000000000000000000007";

struct Avatar(Vec<(&'static str, &'static str, Vec<u8>)>);

impl Assets for Avatar {
    fn list(&self) -> Vec<(&str, &str)> {
        self.0.iter().map(|&(guid, path, _)| (guid, path)).collect()
    }

    fn content(&self, guid: &str) -> Cow<'_, [u8]> {
        let found = self.0.iter().find(|(g, ..)| *g == guid);
        found.map_or(&[][..], |(_, _, data)| data).into()
    }

    fn meta(&self, _: &str) -> Cow<'_, [u8]> {
        Cow::Borrowed(&[])
    }

    fn texture_info(&self, _: &str) -> TextureInfo {
        TextureInfo::default()
    }

    fn mesh(&self, guid: &str) -> Vec<u8> {
        self.content(guid).into_owned()
    }

    fn texture_pixels(&self, _: &str) -> Vec<u8> {
        Vec::new()
    }

    fn graphics(&self, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("there is no graphics card here".into())
    }
}

/// `tool`: a folder beside this file.
fn run(tool: &str, avatar: &Avatar) -> Outcome {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let named = std::env::var_os("UNBOUND_TOOLS_HOST").map(PathBuf::from);
    let host = Host {
        worker: named
            .unwrap_or_else(|| here.join("../../target/release/tools-host/unbound-tools.dll")),
        tools: vec![here.join("tests").join(tool)],
        cache: here.join("../../target/tools-test-cache"),
    };
    host.run(PREFAB, avatar, &[]).expect("runs")
}

fn data<'a>(changed: &'a [Changed], path: &str) -> &'a [u8] {
    let found = changed.iter().find(|c| c.path == path);
    let found = found.unwrap_or_else(|| panic!("{path} is not among the changed files"));
    &found.data
}

fn text<'a>(changed: &'a [Changed], path: &str) -> &'a str {
    std::str::from_utf8(data(changed, path)).expect("text")
}

fn guid<'a>(changed: &'a [Changed], path: &str) -> &'a str {
    let found = changed.iter().find(|c| c.path == path);
    &found.unwrap_or_else(|| panic!("no {path}")).guid
}

#[test]
#[ignore = "needs .NET and the built worker"]
fn a_tool_changes_the_avatar() {
    let outcome = run(
        "tool",
        &Avatar(vec![
            (
                PREFAB,
                "Assets/Bot.prefab",
                include_bytes!("avatar.prefab").to_vec(),
            ),
            (
                MATERIAL,
                "Assets/Plain.mat",
                include_bytes!("plain.mat").to_vec(),
            ),
            (
                SHADER,
                "Assets/Old/Paint.shader",
                b"Shader \"Test/OldPaint\" { }".to_vec(),
            ),
        ]),
    );

    let prefab = text(&outcome.changed, "Assets/Bot.prefab");
    assert!(prefab.contains("m_Name: Added"), "{prefab}");
    assert!(!prefab.contains("guid: 00000000000000000000000000000002"));
    let painted = text(&outcome.changed, "Assets/Painted/Bot.mat");
    assert!(
        painted.contains("_Color: {r: 0, g: 1, b: 0, a: 1}"),
        "{painted}"
    );

    // The avatar's own copy of the tool's shader is an older one.
    let shader = text(&outcome.changed, "Assets/tool/Shaders/Paint.shader");
    assert!(shader.contains("Test/Paint"));
    text(&outcome.changed, "Assets/tool/Shaders/Paint.hlsl");
    assert!(!outcome.changed.iter().any(|c| c.path.ends_with(".cs")));

    let [failure] = &outcome.failures[..] else {
        panic!("{:?}", outcome.failures);
    };
    assert!(
        failure.contains("ToolForMoreThanTheShimHas") && failure.contains("Lightmapping"),
        "{failure}"
    );
}

fn triangle() -> Mesh {
    let bounds = Aabb {
        center: [0.5, 0.5, 0.0],
        extent: [0.5, 0.5, 0.0],
    };
    let mut mesh = Mesh {
        name: "Triangle".into(),
        submeshes: vec![SubMesh {
            first_byte: 0,
            index_count: 3,
            topology: Topology::Triangles,
            base_vertex: 0,
            first_vertex: 0,
            vertex_count: 3,
            local_aabb: bounds,
        }],
        index_format: Some(IndexFormat::UInt16),
        indices: vec![0, 1, 2],
        vertex_count: 3,
        positions: vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        normals: vec![[0.0, 0.0, -1.0]; 3],
        tangents: vec![[1.0, 0.0, 0.0, -1.0]; 3],
        bone_weights: vec![
            BoneWeights4 {
                weights: [0.75, 0.25, 0.0, 0.0],
                indices: [1, 0, 0, 0],
            };
            3
        ],
        bind_poses: vec![std::array::from_fn(|i| i as f32); 2],
        bone_name_hashes: vec![5, 6],
        root_bone_name_hash: 5,
        local_aabb: bounds,
        ..Mesh::default()
    };
    mesh.uvs[1] = UvChannel {
        dimension: 2,
        data: vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
    };
    mesh
}

#[test]
#[ignore = "needs .NET and the built worker"]
fn a_tool_edits_meshes_and_clips() {
    let outcome = run(
        "edits",
        &Avatar(vec![
            (
                PREFAB,
                "Assets/Bot.prefab",
                include_bytes!("edited.prefab").to_vec(),
            ),
            (
                MESH,
                "Assets/Triangle.asset",
                mesh_cache::encode(&triangle()),
            ),
            (
                WAVE,
                "Assets/Wave.anim",
                include_bytes!("wave.anim").to_vec(),
            ),
        ]),
    );
    assert_eq!(outcome.failures, Vec::<String>::new());
    let changed = &outcome.changed;

    let mut raised = triangle();
    raised.name = "Raised".into();
    for position in &mut raised.positions {
        position[1] += 1.0;
    }
    raised.local_aabb.center[1] += 1.0;
    raised.submeshes[0].local_aabb = raised.local_aabb;
    raised.blend_shapes = BlendShapeData {
        vertices: vec![BlendShapeVertex {
            vertex: [1.0, 0.0, 0.0],
            index: 1,
            ..BlendShapeVertex::default()
        }],
        shapes: vec![MeshBlendShape {
            first_vertex: 0,
            vertex_count: 1,
            ..MeshBlendShape::default()
        }],
        channels: vec![BlendShapeChannel {
            name: "Wide".into(),
            name_hash: crc32(b"Wide"),
            frame_index: 0,
            frame_count: 1,
        }],
        full_weights: vec![100.0],
    };
    let made = mesh_cache::decode(data(changed, "Assets/Made/Raised.asset"));
    assert_eq!(made, Some(raised));

    let moved = text(changed, "Assets/Made/Moved.anim");
    assert!(moved.contains("value: 0.25") && moved.contains("time: 3"));
    let controller = text(changed, "Assets/Made/Edited.controller");
    assert!(controller.contains(guid(changed, "Assets/Made/Moved.anim")));
    // A copy nobody changed gives way to its original, and what isn't used isn't kept.
    assert!(controller.contains(WAVE));
    // The importer wants a controller in one file and each clip in its own.
    assert!(controller.contains("\nBlendTree:"));
    for rate in ["24", "25"] {
        let with_rate = changed.iter().filter(|c| {
            let clip = std::str::from_utf8(&c.data).unwrap_or_default();
            clip.contains(&format!("m_SampleRate: {rate}\n")) && controller.contains(&c.guid)
        });
        assert_eq!(with_rate.count(), 1, "{rate}");
    }
    for unneeded in ["Assets/Made/Same.anim", "Assets/Made/Unused.anim"] {
        assert!(!changed.iter().any(|c| c.path == unneeded), "{unneeded}");
    }
}
