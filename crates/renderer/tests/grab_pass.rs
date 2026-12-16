//! GrabPass: a transparent material grabs the frame drawn so far and redraws it with its
//! channels swapped. Needs a D3D12 GPU and `fixtures/large/builtin_shaders-2022.3.22f1`.
#![cfg(feature = "gpu-tests")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use import::avatar::{Avatar, MaterialAsset, Node, Renderer};
use import::project::Project;
use import::unitypackage::PackageAsset;
use renderer::animate::AnimState;
use renderer::assets::ShaderFiles;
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

fn builtin() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/large/builtin_shaders-2022.3.22f1");
    p.join("CGIncludes").is_dir().then_some(p)
}

fn shader_asset(name: &str, text: &str, guid: &str) -> PackageAsset {
    PackageAsset {
        path: format!("Assets/{name}.shader"),
        data: Some(text.as_bytes().to_vec()),
        meta: Some(format!("fileFormatVersion: 2\nguid: {guid}\n").into_bytes()),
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

#[test]
fn grab_pass_sees_earlier_draws_right_side_up() {
    let Some(builtin) = builtin() else {
        eprintln!("skipped: no builtin_shaders fixture");
        return;
    };
    let mut assets = BTreeMap::new();
    assets.insert(RED_GUID.to_string(), shader_asset("Red", RED, RED_GUID));
    assets.insert(SWAP_GUID.to_string(), shader_asset("Swap", SWAP, SWAP_GUID));
    let project = Project::from_assets(assets);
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
            materials: vec![Some("red".into()), Some("swap".into())],
            blend_shape_weights: Vec::new(),
            component_id: 3,
        }],
        meshes: BTreeMap::from([("mesh".to_string(), quads())]),
        materials: BTreeMap::from([
            ("red".to_string(), material("Red", RED_GUID)),
            ("swap".to_string(), material("Swap", SWAP_GUID)),
        ]),
        animator_avatar: None,
        warnings: Vec::new(),
    };

    let device =
        renderer::backend::Device::open(renderer::backend::BackendKind::from_env(), None).unwrap();
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("grab_pass");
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
    let (w, h) = (64u32, 64u32);
    let px = scene.render(&camera, &Lighting::default(), 0.0, (w, h));
    let at = |x: u32, y: u32| -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Top half: red grabbed → blue. Bottom half: the clear color, red → blue, blue → green.
    assert_eq!(at(32, 8), [0, 0, 255], "top");
    let bottom = at(32, 56);
    assert_eq!(bottom[0], 0, "bottom {bottom:?}");
    assert!(bottom[1] > 100 && bottom[2] > 50, "bottom {bottom:?}");
}
