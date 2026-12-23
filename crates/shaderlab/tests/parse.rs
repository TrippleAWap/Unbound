use shaderlab::{Arg, Pass, PropertyKind, TexDim, parse};

fn ref_shader(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/unity-ref/template/Assets/RefShaders")
            .join(name),
    )
    .unwrap()
}

#[test]
fn parses_reference_shaders() {
    let s = parse(&ref_shader("RefInputs.shader")).unwrap();
    assert_eq!(s.name, "Ref/Inputs");
    let names: Vec<_> = s.properties.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["_MainTex", "_Color", "_Scale", "_Count"]);
    assert_eq!(s.properties[0].kind, PropertyKind::Texture(TexDim::Tex2D));
    assert_eq!(s.properties[0].default_texture, "white");
    assert_eq!(s.properties[1].default, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(s.properties[3].kind, PropertyKind::Int);
    let sub = &s.subshaders[0];
    assert_eq!(sub.tags[0], ("RenderType".into(), "Opaque".into()));
    let Pass::Normal(p) = &sub.passes[0] else {
        panic!()
    };
    assert_eq!(
        p.tags,
        [("LightMode".to_string(), "ForwardBase".to_string())]
    );
    let cmds: Vec<_> = p.state.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cmds, ["Cull", "ZWrite"]);
    let src = s.program_source(sub, p).unwrap();
    let pr = shaderlab::pragmas::parse(&src, &[]);
    assert_eq!(pr.vertex.as_deref(), Some("vert"));
    assert_eq!(pr.target, Some(30));

    let s = parse(&ref_shader("RefStats.shader")).unwrap();
    assert_eq!(s.includes.len(), 1);
    assert_eq!(s.subshaders[0].passes.len(), 5);
    let Pass::Normal(p) = &s.subshaders[0].passes[0] else {
        panic!()
    };
    let src = s.program_source(&s.subshaders[0], p).unwrap();
    assert!(src.contains("v2f vert(") && src.contains("uint u = asuint"));

    parse(&ref_shader("RefUnlit.shader")).unwrap();
}

#[test]
fn parses_state_and_attribute_syntax() {
    let s = parse(
        r#"Shader "T/x" {
  Properties {
    [HideInInspector] [Enum(UnityEngine.Rendering.CullMode)] _Cull ("Cull", Float) = 2
    [NoScaleOffset] _Ramp ("Ramp", 2D) = "gray" {}
    _Arr ("Arr", 2DArray) = "" {}
    _R ("R", Range(0, 1.5)) = 0.5
    _V ("V", Vector) = (1, -2, 3e1, .5)
  }
  Category {
    ZTest LEqual
    SubShader {
      Tags { "Queue"="Transparent" "RenderType"="Transparent" }
      LOD 200
      Cull [_Cull] ZWrite Off
      Blend SrcAlpha OneMinusSrcAlpha, One One
      Stencil { Ref 2 Comp Always Pass Replace }
      GrabPass { "_Grab" }
      Pass { Name "MAIN" ColorMask RGB 0 Offset -1, -1
        HLSLPROGRAM
        #pragma vertex v
        ENDHLSL
      }
      UsePass "Other/SHADOW"
    }
  }
  Fallback Off
  CustomEditor "Foo.Bar"
}"#,
    )
    .unwrap();
    let p = &s.properties;
    assert_eq!(
        p[0].attributes,
        ["HideInInspector", "Enum(UnityEngine.Rendering.CullMode)"]
    );
    assert_eq!(p[1].kind, PropertyKind::Texture(TexDim::Tex2D));
    assert_eq!(p[1].default_texture, "gray");
    assert_eq!(p[2].kind, PropertyKind::Texture(TexDim::Tex2DArray));
    assert_eq!(p[3].kind, PropertyKind::Range(0.0, 1.5));
    assert_eq!(p[4].default, [1.0, -2.0, 30.0, 0.5]);
    let sub = &s.subshaders[0];
    assert_eq!(sub.lod, 200);
    let names: Vec<_> = sub.state.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["ZTest", "Cull", "ZWrite", "Blend", "Stencil"]);
    assert_eq!(sub.state[1].args, [Arg::Property("_Cull".into())]);
    assert_eq!(sub.state[3].args.len(), 4);
    assert_eq!(sub.state[4].block.len(), 3);
    assert!(matches!(&sub.passes[0], Pass::Grab { texture: Some(t), .. } if t == "_Grab"));
    let Pass::Normal(pass) = &sub.passes[1] else {
        panic!()
    };
    assert_eq!(pass.name.as_deref(), Some("MAIN"));
    assert_eq!(
        pass.state[0].args,
        [Arg::Word("RGB".into()), Arg::Number(0.0)]
    );
    assert_eq!(pass.state[1].args, [Arg::Number(-1.0), Arg::Number(-1.0)]);
    assert!(pass.program.as_ref().unwrap().hlsl);
    assert!(matches!(&sub.passes[2], Pass::Use(n) if n == "Other/SHADOW"));
    assert_eq!(s.fallback, None);
    assert!(s.fallback_off);
    assert_eq!(s.custom_editor.as_deref(), Some("Foo.Bar"));
}

/// Every .shader in Unity's built-in shader source parses.
#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn parses_builtin_shaders() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "shader") {
                out.push(p);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/large/builtin_shaders-2022.3.22f1");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(files.len() > 100, "{} shaders", files.len());
    let failures: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            parse(&text).err().map(|e| format!("{}: {e}", f.display()))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
