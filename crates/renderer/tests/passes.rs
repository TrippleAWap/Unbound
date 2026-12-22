//! Kinds of passes: a GrabPass redrawn with its channels swapped, geometry and tessellation
//! programs that move what they draw, and a UsePass. Needs a D3D12 GPU and `fixtures/large/builtin_shaders-2022.3.22f1`.
#![cfg(feature = "gpu-tests")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use import::avatar::{Avatar, MaterialAsset, Node, Renderer};
use import::project::Project;
use import::unitypackage::PackageAsset;
use renderer::animate::AnimState;
use renderer::assets::ShaderFiles;
use renderer::backend::BackendKind;
use renderer::scene::{Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{Camera, Lighting};
use shader_compiler::unity::Environment;
use unity_assets::classes::{Aabb, Material};
use unity_assets::mesh::{IndexFormat, Mesh, SubMesh, Topology};

/// Opaque: solid red.
const RED: &str = r#"Shader "Test/Red" {
SubShader {
  Tags { "Queue"="Geometry" }
  Pass {
    CGPROGRAM
    #pragma vertex vert
    #pragma fragment frag
    #include "UnityCG.cginc"
    float4 vert(float4 v : POSITION) : SV_POSITION { return UnityObjectToClipPos(v); }
    fixed4 frag() : SV_Target { return fixed4(1, 0, 0, 1); }
    ENDCG
  }
}
}"#;

/// Transparent: grabs, then draws the grab with red moved to blue and blue to green.
const SWAP: &str = r#"Shader "Test/Swap" {
SubShader {
  Tags { "Queue"="Transparent" }
  GrabPass { }
  Pass {
    ZWrite Off
    CGPROGRAM
    #pragma vertex vert
    #pragma fragment frag
    #include "UnityCG.cginc"
    sampler2D _GrabTexture;
    struct v2f { float4 pos : SV_POSITION; float4 grab : TEXCOORD0; };
    v2f vert(float4 v : POSITION) {
      v2f o;
      o.pos = UnityObjectToClipPos(v);
      o.grab = ComputeGrabScreenPos(o.pos);
      return o;
    }
    fixed4 frag(v2f i) : SV_Target {
      fixed4 c = tex2Dproj(_GrabTexture, i.grab);
      return fixed4(0, c.b, c.r, 1);
    }
    ENDCG
  }
}
}"#;

const RED_GUID: &str = "00000000000000000000000000000001";
const SWAP_GUID: &str = "00000000000000000000000000000002";
const BRIGHT_GUID: &str = "00000000000000000000000000000003";

/// A cubemap as a strip of six 4x4 faces, all (0, 3, 0).
fn bright_cube() -> PackageAsset {
    let mut file = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 24\n".to_vec();
    file.extend([0, 192, 0, 130].repeat(4 * 24));
    PackageAsset {
        path: "Assets/Bright.hdr".into(),
        data: Some(file.into()),
        meta: Some(b"TextureImporter:\n  textureShape: 2\n".to_vec().into()),
    }
}

fn builtin() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/large/builtin_shaders-2022.3.22f1");
    p.join("CGIncludes").is_dir().then_some(p)
}

fn shader_asset(name: &str, text: &str, guid: &str) -> PackageAsset {
    PackageAsset {
        path: format!("Assets/{name}.shader"),
        data: Some(text.as_bytes().to_vec().into()),
        meta: Some(
            format!("fileFormatVersion: 2\nguid: {guid}\n")
                .into_bytes()
                .into(),
        ),
    }
}

fn material(name: &str, shader: &str) -> MaterialAsset {
    MaterialAsset {
        material: Material {
            name: name.into(),
            custom_render_queue: -1,
            ..Default::default()
        },
        shader: Some(shader.into()),
        textures: BTreeMap::new(),
    }
}

/// Submesh 0: a quad over the top half of the view; submesh 1: one over the whole view.
fn quads() -> Mesh {
    let quad = |y0: f32| {
        [
            [-1.0, y0, 1.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, y0, 1.0],
        ]
    };
    let positions: Vec<[f32; 3]> = [quad(0.0), quad(-1.0)].concat();
    let indices: Vec<u32> = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
    let sub = |first: u32| SubMesh {
        first_byte: first * 4,
        index_count: 6,
        topology: Topology::Triangles,
        base_vertex: 0,
        first_vertex: 0,
        vertex_count: 8,
        local_aabb: Aabb::default(),
    };
    Mesh {
        name: "quads".into(),
        submeshes: vec![sub(0), sub(6)],
        index_format: Some(IndexFormat::UInt32),
        indices,
        vertex_count: 8,
        normals: vec![[0.0, 0.0, -1.0]; 8],
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; 8],
        positions,
        local_aabb: Aabb {
            center: [0.0, 0.0, 1.0],
            extent: [1.0, 1.0, 0.0],
        },
        ..Default::default()
    }
}

/// Draws two materials, one over the top half of the view and one (if any) over all of it.
/// Pixels are 64×64 RGBA, rows from the top. `None`: no built-in shaders here.
fn draw(name: &str, top: &str, all: Option<&str>, backend: BackendKind) -> Option<Vec<u8>> {
    let Some(builtin) = builtin() else {
        eprintln!("skipped: no builtin_shaders fixture");
        return None;
    };
    let mut assets = BTreeMap::new();
    assets.insert(RED_GUID.to_string(), shader_asset("Top", top, RED_GUID));
    assets.insert(
        SWAP_GUID.to_string(),
        shader_asset("All", all.unwrap_or(RED), SWAP_GUID),
    );
    assets.insert(BRIGHT_GUID.to_string(), bright_cube());
    let project = Project::from_assets(assets);
    let mut first = material("Red", RED_GUID);
    if top.contains("_Bright") {
        first
            .textures
            .insert("_Bright".into(), BRIGHT_GUID.to_string());
    }
    let av = Avatar {
        nodes: vec![Node {
            name: "root".into(),
            parent: None,
            children: Vec::new(),
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            active: true,
            transform_id: 1,
            game_object_id: 2,
        }],
        renderers: vec![Renderer {
            node: 0,
            enabled: true,
            mesh: Some(("mesh".into(), 0)),
            bones: Vec::new(),
            root_bone: None,
            materials: (["red", "swap"]
                .iter()
                .take(if all.is_some() { 2 } else { 1 }))
            .map(|m| Some(m.to_string()))
            .collect(),
            skinned: true,
            blend_shape_weights: Vec::new(),
            component_id: 3,
        }],
        meshes: BTreeMap::from([("mesh".to_string(), quads().into())]),
        materials: BTreeMap::from([
            ("red".to_string(), first),
            ("swap".to_string(), material("Swap", SWAP_GUID)),
        ]),
        animator_avatar: None,
        warnings: Vec::new(),
    };

    let device = renderer::backend::Device::open(backend, None).unwrap();
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut files = ShaderFiles::new(&project, &target.join("project"), &builtin).unwrap();
    let compiler = ShaderCompiler {
        env: Environment {
            cg_includes: builtin.join("CGIncludes"),
            project_root: Some(files.project_root.clone()),
            linear: true,
        },
        cache_dir: target.join("shader-cache"),
    };
    let mut scene = Scene::new(
        &device,
        &av,
        &project,
        &mut files,
        &compiler,
        &SceneOptions::default(),
    )
    .unwrap();
    assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
    scene.update(&av, &AnimState::rest(&av));
    let camera = Camera {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        fov_y: 60.0,
        near: 0.1,
        far: 10.0,
        depth_texture: false,
    };
    Some(scene.render(&camera, &Lighting::default(), 0.0, (64, 64)))
}

fn at(px: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * 64 + x) * 4;
    [px[i], px[i + 1], px[i + 2]]
}

#[test]
fn grab_pass_sees_earlier_draws_right_side_up() {
    let Some(px) = draw("grab_pass", RED, Some(SWAP), BackendKind::from_env()) else {
        return;
    };
    // Top half: red grabbed → blue. Bottom half: the clear color, red → blue, blue → green.
    assert_eq!(at(&px, 32, 8), [0, 0, 255], "top");
    let bottom = at(&px, 32, 56);
    assert_eq!(bottom[0], 0, "bottom {bottom:?}");
    assert!(bottom[1] > 100 && bottom[2] > 50, "bottom {bottom:?}");
}

#[test]
fn a_used_pass_draws() {
    let user = r#"Shader "Test/User" {
SubShader { UsePass "Test/Red/BODY" }
}"#;
    let red = RED.replace("Pass {", "Pass { Name \"Body\"");
    let Some(px) = draw("use_pass", user, Some(&red), BackendKind::from_env()) else {
        return;
    };
    assert_eq!(at(&px, 32, 8), [255, 0, 0]);
}

#[test]
fn a_pass_without_code_draws() {
    let green = r#"Shader "Test/Green" {
SubShader { Pass { Lighting Off Color (0, 1, 0) Fog { Mode Off } } }
}"#;
    let Some(px) = draw("fixed_function", green, None, BackendKind::from_env()) else {
        return;
    };
    assert_eq!(at(&px, 32, 8), [0, 255, 0]);
}

#[test]
fn hdr_cubemaps_keep_their_brightness() {
    let shader = r#"Shader "Test/Bright" {
Properties { _Bright ("Cube", Cube) = "" {} }
SubShader { Pass {
    CGPROGRAM
    #pragma vertex vert
    #pragma fragment frag
    #include "UnityCG.cginc"
    samplerCUBE _Bright;
    float4 vert(float4 v : POSITION) : SV_POSITION { return UnityObjectToClipPos(v); }
    fixed4 frag() : SV_Target {
        float4 c = texCUBE(_Bright, float3(0, 0, 1));
        return abs(c.g - 3) < 0.1 && c.r < 0.1 ? fixed4(0, 1, 0, 1) : fixed4(1, 0, 0, 1);
    }
    ENDCG
} }
}"#;
    let Some(px) = draw("hdr_cube", shader, None, BackendKind::from_env()) else {
        return;
    };
    assert_eq!(at(&px, 32, 8), [0, 255, 0]);
}

/// Moves the quad from the top half to the bottom half, green, a tessellated or geometry
/// program at a time. Direct3D 11 only.
fn moved_down(name: &str, programs: &str) {
    let shader = r#"Shader "Test/Moved" {
Properties { _Down ("Down", Float) = 1 }
SubShader { Pass {
    CGPROGRAM
    #pragma vertex vert
    #pragma fragment frag
    #include "UnityCG.cginc"
    float _Down;
    struct Point { float4 v : INTERNALTESSPOS; };
    Point vert(float4 v : POSITION) { Point p; p.v = v; return p; }
    float4 Moved(float4 v) { v.y -= _Down; return UnityObjectToClipPos(v); }
    PROGRAMS
    fixed4 frag() : SV_Target { return fixed4(0, 1, 0, 1); }
    ENDCG
} }
}"#
    .replace("PROGRAMS", programs);
    // The red quad drawn after it must not go through its programs.
    let Some(px) = draw(name, &shader, None, BackendKind::Dx11) else {
        return;
    };
    assert_eq!(at(&px, 32, 56), [0, 255, 0], "bottom");
    assert_ne!(at(&px, 32, 8), [0, 255, 0], "top");
    let later = RED.replace("Geometry", "Geometry+1");
    let px = draw(name, &shader, Some(&later), BackendKind::Dx11).unwrap();
    assert_eq!(at(&px, 32, 8), [255, 0, 0], "a later draw");
}

#[test]
fn geometry_programs_run() {
    moved_down(
        "geometry",
        r#"#pragma geometry geo
    struct Out { float4 pos : SV_POSITION; };
    [maxvertexcount(3)] void geo(triangle Point p[3], inout TriangleStream<Out> s) {
        for (int i = 0; i < 3; i++) { Out o; o.pos = Moved(p[i].v); s.Append(o); }
    }"#,
    );
}

#[test]
fn tessellation_programs_run() {
    moved_down(
        "tessellation",
        r#"#pragma hull hul
    #pragma domain dom
    struct Factors { float edge[3] : SV_TessFactor; float inside : SV_InsideTessFactor; };
    Factors constants(InputPatch<Point, 3> p) {
        Factors f; f.edge[0] = f.edge[1] = f.edge[2] = f.inside = 3; return f;
    }
    [domain("tri")] [partitioning("integer")] [outputtopology("triangle_cw")]
    [patchconstantfunc("constants")] [outputcontrolpoints(3)]
    Point hul(InputPatch<Point, 3> p, uint i : SV_OutputControlPointID) { return p[i]; }
    [domain("tri")] float4 dom(Factors f, const OutputPatch<Point, 3> p,
        float3 b : SV_DomainLocation) : SV_POSITION {
        return Moved(p[0].v * b.x + p[1].v * b.y + p[2].v * b.z);
    }"#,
    );
}
