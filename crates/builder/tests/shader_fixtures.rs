//! Our Shader assets vs Unity 2022.3.22f1 builds of tools/unity-ref/template/Assets/RefShaders
//! (fixtures/unity-ref/shaders).
#![cfg(windows)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use builder::shader::{BuiltShader, ShaderOptions, build_shader, textures_read};
use serde_json::Value as Json;
use shader_compiler::unity::Environment;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// (shader file, fixture name, keywords the reference material enabled). A file with a `/` is
/// relative to the repo root, else to the RefShaders directory.
const FIXTURES: &[(&str, &str, &[&str])] = &[
    ("RefUnlit.shader", "ref-unlit", &[]),
    ("RefInputs.shader", "ref-inputs", &[]),
    ("RefStats.shader", "ref-stats", &[]),
    ("RefState.shader", "ref-state", &[]),
    ("RefInlineSampler.shader", "ref-inlinesampler", &[]),
    ("RefKeywords.shader", "ref-keywords", &["_FEAT_ON", "LOCF"]),
    (
        "RefKeywordsMix.shader",
        "ref-keywordsmix",
        &["_FX", "P_SF", "SFB"],
    ),
    // Unity's own expansion of RefSurface.shader ("Show generated code"): checks the compile
    // path for surface shaders separately from our generator.
    (
        "fixtures/unity-ref/shaders/ref-surface.generated.shader",
        "ref-surface",
        &[],
    ),
    // The surface shader itself, through our generator.
    ("RefSurface.shader", "ref-surface", &[]),
    ("RefSurfaceEmission.shader", "ref-surfaceemission", &[]),
    ("RefSurfaceNoTarget.shader", "ref-surfacenotarget", &[]),
    ("RefSurfaceAddShadow.shader", "ref-surfaceaddshadow", &[]),
    ("RefSurfaceNormal.shader", "ref-surfacenormal", &[]),
    ("RefSurfaceLambert.shader", "ref-surfacelambert", &[]),
    ("RefSurfaceAlpha.shader", "ref-surfacealpha", &[]),
    ("RefSurfaceOcclusion.shader", "ref-surfaceocclusion", &[]),
    (
        "RefSurfaceVertexColor.shader",
        "ref-surfacevertexcolor",
        &[],
    ),
    (
        "RefSurfaceNormalShadow.shader",
        "ref-surfacenormalshadow",
        &[],
    ),
    ("RefSurfaceCutout.shader", "ref-surfacecutout", &[]),
    ("RefSurfaceVert.shader", "ref-surfacevert", &[]),
    ("RefSurfaceWorldPos.shader", "ref-surfaceworldpos", &[]),
    (
        "RefSurfaceWorldPosAlbedo.shader",
        "ref-surfaceworldposalbedo",
        &[],
    ),
    (
        "RefSurfaceViewDirAlbedo.shader",
        "ref-surfaceviewdiralbedo",
        &[],
    ),
    ("RefFallbackDiffuse.shader", "ref-fallbackdiffuse", &[]),
    ("RefFallbackOff.shader", "ref-fallbackoff", &[]),
];

fn read_shader(opts: &ShaderOptions, file: &str) -> String {
    let path = if file.contains('/') {
        root().join(file)
    } else {
        opts.source_dir.join(file)
    };
    std::fs::read_to_string(path).unwrap()
}

fn options(material_keywords: &[&str]) -> ShaderOptions {
    ShaderOptions {
        library: Default::default(),
        stop: Default::default(),
        env: Environment {
            cg_includes: root().join("fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes"),
            project_root: None,
            linear: true,
        },
        source_dir: root().join("tools/unity-ref/template/Assets/RefShaders"),
        material_keywords: vec![material_keywords.iter().map(|s| s.to_string()).collect()],
        // Always compiled: these tests check the compile path itself.
        cache_dir: None,
    }
}

/// Removes what we cannot reproduce yet (editor hash, gpuProgramID, LZ4HC bytes), so the rest
/// can be compared exactly.
fn scrub(j: &mut Json) {
    match j {
        Json::Object(m) => {
            for k in [
                "m_EditorDataHash",
                "gpuProgramID",
                "compressedBlob",
                "compressedLengths",
            ] {
                m.remove(k);
            }
            m.values_mut().for_each(scrub);
        }
        Json::Array(a) => a.iter_mut().for_each(scrub),
        _ => {}
    }
}

/// First differing path, for readable failures.
fn diff(a: &Json, b: &Json, path: &str) -> Option<String> {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => {
                        if let Some(d) = diff(v, w, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{k}: missing in Unity's")),
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}.{k}: missing in ours"))
        }
        (Json::Array(x), Json::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: {} items vs Unity's {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (v, w))| diff(v, w, &format!("{path}[{i}]")))
        }
        // Values are f32 or ints; Unity's dump prints f32s through f64.
        (Json::Number(x), Json::Number(y))
            if x.as_f64().map(|v| v as f32) == y.as_f64().map(|v| v as f32) =>
        {
            None
        }
        _ if a == b => None,
        _ => Some(format!("{path}: {a} vs Unity's {b}")),
    }
}

/// [`build_shader`] with the fallback chain linked as in Unity's bundles, which list
/// unity_builtin_extra as file ID 1.
fn build(text: &str, opts: &ShaderOptions) -> Result<BuiltShader, String> {
    let mut built = build_shader(text, opts)?;
    built.link_dependencies(1);
    Ok(built)
}

#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn shaders_match_unity() {
    let mut failures = Vec::new();
    for &(file, name, keywords) in FIXTURES {
        let opts = options(keywords);
        let text = read_shader(&opts, file);
        let built = match build(&text, &opts) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{file}: {e}"));
                continue;
            }
        };
        let fx = root().join("fixtures/unity-ref/shaders");
        if built.blob != std::fs::read(fx.join(format!("{name}.d3d11.blob"))).unwrap() {
            // Kept for diffing (e.g. with a blob decoder).
            let out = root().join("target/shader-fixtures");
            std::fs::create_dir_all(&out).unwrap();
            let path = out.join(format!("{name}.d3d11.blob"));
            std::fs::write(&path, &built.blob).unwrap();
            failures.push(format!(
                "{name}: d3d11 blob differs, ours in {}",
                path.display()
            ));
        }
        let mut ours = built.json;
        let mut unity: Json =
            serde_json::from_slice(&std::fs::read(fx.join(format!("{name}.shader.json"))).unwrap())
                .unwrap();
        scrub(&mut ours);
        scrub(&mut unity);
        if let Some(d) = diff(&ours, &unity, name) {
            failures.push(d);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Copies the fields [`scrub`] removes from `from` into `to` (same shape).
fn transplant(to: &mut Json, from: &Json) {
    match (to, from) {
        (Json::Object(t), Json::Object(f)) => {
            for (k, v) in f {
                if [
                    "m_EditorDataHash",
                    "gpuProgramID",
                    "compressedBlob",
                    "compressedLengths",
                ]
                .contains(&k.as_str())
                {
                    t.insert(k.clone(), v.clone());
                } else if let Some(tv) = t.get_mut(k) {
                    transplant(tv, v);
                }
            }
        }
        (Json::Array(t), Json::Array(f)) => {
            for (tv, fv) in t.iter_mut().zip(f) {
                transplant(tv, fv);
            }
        }
        _ => {}
    }
}

/// With Unity's editor hash, program IDs and compressed bytes put in, our Shader object
/// serializes to exactly Unity's bytes.
#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn shader_objects_match_unity_bytes() {
    use unity_assets::reader::{Endian, Reader};
    use unity_assets::value::{ReadLimits, read_object};
    let trees = builder::typetrees::TypeTrees::unity_2022_3_22f1();
    let tree = trees.class(48).unwrap();
    let fx = root().join("fixtures/unity-ref/shaders");
    let mut failures = Vec::new();
    for &(file, name, keywords) in FIXTURES {
        let opts = options(keywords);
        let text = read_shader(&opts, file);
        let mut ours = match build(&text, &opts) {
            Ok(b) => b.json,
            Err(e) => {
                failures.push(format!("{file}: {e}"));
                continue;
            }
        };
        let raw = std::fs::read(fx.join(format!("{name}.shader.raw"))).unwrap();
        let mut unity: Json =
            serde_json::from_slice(&std::fs::read(fx.join(format!("{name}.shader.json"))).unwrap())
                .unwrap();
        let unity_obj = read_object(
            tree,
            &mut Reader::new(&raw, Endian::Little),
            &ReadLimits::default(),
        )
        .unwrap();
        let blob = unity_obj.get("compressedBlob").unwrap().as_bytes().unwrap();
        unity["compressedBlob"] = blob.iter().map(|&b| Json::from(b)).collect();
        transplant(&mut ours, &unity);
        let v = builder::json_value::value_from_json(tree, &ours).unwrap();
        let bytes = unity_assets::write::write_value(tree, &v).unwrap();
        if bytes != raw {
            failures.push(format!(
                "{name}: {} bytes vs Unity's {}",
                bytes.len(),
                raw.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The structure Unity 6 gives geometry, tessellation, GrabPass and UsePass shaders.
#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn other_kinds_of_passes_are_stored_as_unity_does() {
    let program = |pragmas: &str, code: &str| {
        format!(
            r#"CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            {pragmas}
            struct P {{ float4 v : INTERNALTESSPOS; }};
            P vert(float4 v : POSITION) {{ P p; p.v = v; return p; }}
            {code}
            fixed4 frag() : SV_Target {{ return 1; }}
            ENDCG"#
        )
    };
    let geometry = program(
        "#pragma geometry geo",
        "struct O { float4 p : SV_POSITION; };
        [maxvertexcount(3)] void geo(triangle P p[3], inout TriangleStream<O> s) {
            for (int i = 0; i < 3; i++) { O o; o.p = p[i].v; s.Append(o); } }",
    );
    let tessellation = program(
        "#pragma hull hul
        #pragma domain dom",
        r#"struct F { float e[3] : SV_TessFactor; float i : SV_InsideTessFactor; };
        F con(InputPatch<P, 3> p) { F f; f.e[0] = f.e[1] = f.e[2] = f.i = 2; return f; }
        [domain("tri")] [partitioning("integer")] [outputtopology("triangle_cw")]
        [patchconstantfunc("con")] [outputcontrolpoints(3)]
        P hul(InputPatch<P, 3> p, uint i : SV_OutputControlPointID) { return p[i]; }
        [domain("tri")] float4 dom(F f, const OutputPatch<P, 3> p, float3 b : SV_DomainLocation)
            : SV_POSITION { return p[0].v * b.x + p[1].v * b.y + p[2].v * b.z; }"#,
    );
    let build = |passes: &str| {
        let text = format!("Shader \"T\" {{ SubShader {{ {passes} }} }}");
        build_shader(&text, &options(&[])).unwrap()
    };
    let passes = |b: &builder::shader::BuiltShader| {
        b.json["m_ParsedForm"]["m_SubShaders"][0]["m_Passes"]
            .as_array()
            .unwrap()
            .clone()
    };
    let sub = |p: &Json, stage: &str| p[stage]["m_PlayerSubPrograms"][3][0].clone();

    let b = build(&format!("Pass {{ {geometry} }}"));
    assert_eq!(b.json["stageCounts"], serde_json::json!([3]));
    let p = &passes(&b)[0];
    assert_eq!(p["m_ProgramMask"], 14);
    let gs = sub(p, "progGeometry");
    assert_eq!(gs["m_GpuProgramType"], 19);
    assert_eq!(gs["m_ShaderRequirements"], 8171);

    let b = build(&format!("Pass {{ {tessellation} }}"));
    assert_eq!(b.json["stageCounts"], serde_json::json!([4]));
    let p = &passes(&b)[0];
    assert_eq!(p["m_ProgramMask"], 54);
    assert_eq!(sub(p, "progHull")["m_GpuProgramType"], 21);
    assert_eq!(sub(p, "progDomain")["m_GpuProgramType"], 22);
    assert_eq!(sub(p, "progVertex")["m_ShaderRequirements"], 1_298_411);

    let b = build(&format!(
        "GrabPass {{ \"_Back\" }} UsePass \"None/X\" Pass {{ {geometry} }}"
    ));
    assert_eq!(b.warnings.len(), 1, "{:?}", b.warnings);
    let p = passes(&b);
    assert_eq!(p.len(), 2);
    assert_eq!(
        (&p[0]["m_Type"], &p[0]["m_TextureName"]),
        (&2.into(), &"_Back".into())
    );
    let tree = builder::typetrees::TypeTrees::unity_2022_3_22f1();
    builder::json_value::value_from_json(tree.class(48).unwrap(), &b.json).unwrap();
}

#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn passes_without_code_and_our_own_shaders_compile() {
    let commands = r#"Shader "T" {
        Properties {
            _Color ("C", Color) = (1,1,1,1) _Shine ("S", Range(0,1)) = 0.5
            _MainTex ("T", 2D) = "white" {} _Matrix ("M", Vector) = (0,0,0,0)
        }
        SubShader {
            AlphaTest Greater [_Shine] Fog { Color (0,0,0,0) }
            Pass {
                Material { Diffuse [_Color] Ambient [_Color] Specular (1,1,1) Shininess [_Shine] }
                Lighting On SeparateSpecular On
                SetTexture [_MainTex] { matrix [_Turn] combine texture * primary DOUBLE, primary }
                SetTexture [_MainTex] { constantColor [_Color]
                    combine previous lerp (constant) texture QUAD, one - texture * constant }
                SetTexture [_MainTex] { combine previous dot3 texture }
                SetTexture [_MainTex] { combine previous +- texture alpha }
            }
            Pass { Lighting Off Fog { Mode Off } SetTexture [_MainTex] { } }
        }
    }"#;
    let b = build_shader(commands, &options(&[])).unwrap();
    assert_eq!(b.warnings, Vec::<String>::new());
    let passes = &b.json["m_ParsedForm"]["m_SubShaders"][0]["m_Passes"];
    assert_eq!(passes.as_array().unwrap().len(), 2);
    assert_eq!(passes[0]["m_State"]["fogColor"]["name"], "<noninit>");
    assert_eq!(passes[1]["m_State"]["fogMode"], 0);

    let toon = root().join("crates/import/assets/toon");
    for (file, passes) in [("Toon.shader", 3), ("ToonOutline.shader", 4)] {
        let opts = ShaderOptions {
            source_dir: toon.clone(),
            ..options(&["_ALPHATEST_ON", "_ALPHABLEND_ON"])
        };
        let b = build_shader(&std::fs::read_to_string(toon.join(file)).unwrap(), &opts).unwrap();
        assert_eq!(b.warnings, Vec::<String>::new(), "{file}");
        let built = &b.json["m_ParsedForm"]["m_SubShaders"][0]["m_Passes"];
        assert_eq!(built.as_array().unwrap().len(), passes, "{file}");
    }
}

#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn a_pass_that_does_not_compile_is_left_out() {
    let pass = |body: &str| {
        format!(
            "Pass {{ HLSLPROGRAM
                #pragma vertex vert
                #pragma fragment frag
                float4 vert(float4 p : POSITION) : SV_Position {{ return p; }}
                float4 frag() : SV_Target {{ {body} }}
            ENDHLSL }}"
        )
    };
    let shader = |passes: String| format!("Shader \"T\" {{ SubShader {{ {passes} }} }}");
    let (good, bad) = (pass("return 1;"), pass("return nothing;"));

    let b = build_shader(&shader(format!("{bad} {good}")), &options(&[])).unwrap();
    let passes = &b.json["m_ParsedForm"]["m_SubShaders"][0]["m_Passes"];
    assert_eq!(passes.as_array().unwrap().len(), 1);
    let [warning] = &b.warnings[..] else {
        panic!("{:?}", b.warnings);
    };
    assert!(warning.contains("a pass is left out") && warning.contains("nothing"));

    let e = build_shader(&shader(bad), &options(&[])).err();
    assert!(e.is_some_and(|e| e.contains("nothing")));
}

/// Materials that share a shader keep a texture only if this says so. It has to say the same as a
/// build, which it stands in for, and must not leave a texture out that it isn't sure about.
#[test]
fn the_textures_a_shader_reads_are_known_without_building_it() {
    let shader = |glow: &str, extra: &str| {
        format!(
            "Shader \"T\" {{ SubShader {{ Pass {{ HLSLPROGRAM
                #pragma unbound_constant _Glow {glow}
                #pragma vertex vert
                #pragma fragment frag
                #pragma shader_feature _ LEAFY
                Texture2D _Always, _Glowing, _Leaves, _Measured, _Unread;
                SamplerState sampler_Always;
                float4 _Measured_TexelSize;
                float _Glow;
                float4 vert(float4 at : POSITION) : SV_Position {{ return at; }}
                float4 frag(float4 at : SV_Position) : SV_Target {{
                    float4 color = _Always.Sample(sampler_Always, at.xy * _Measured_TexelSize.zw);
                    if (_Glow > 0) color += _Glowing.Sample(sampler_Always, at.xy);
                    #ifdef LEAFY
                    color += _Leaves.Sample(sampler_Always, at.xy);
                    #endif
                    return color;
                }}
            ENDHLSL }} {extra} }} }}"
        )
    };
    let all = ["_Always", "_Glowing", "_Leaves", "_Measured", "_Unread"];
    let all = BTreeSet::from(all.map(str::to_string));
    for (glow, keywords, read) in [
        ("0.0", &[][..], &["_Always", "_Measured"][..]),
        ("1.0", &[], &["_Always", "_Glowing", "_Measured"]),
        ("0.0", &["LEAFY"], &["_Always", "_Leaves", "_Measured"]),
    ] {
        let (text, opts) = (shader(glow, ""), options(keywords));
        let said = textures_read(&text, &opts, &all).unwrap();
        assert!(said.iter().eq(read), "{glow} {keywords:?}: {said:?}");
        let built = build_shader(&text, &opts).unwrap().textures;
        assert_eq!(said, &built & &all, "{glow} {keywords:?}");
    }

    let broken = |tags: &str| {
        let pass = format!(
            "Pass {{ {tags} HLSLPROGRAM
                #pragma vertex vert
                #pragma fragment frag
                float4 vert(float4 at : POSITION) : SV_Position {{ return at; }}
                float4 frag() : SV_Target {{ return nothing; }}
            ENDHLSL }}"
        );
        textures_read(&shader("0.0", &pass), &options(&[]), &all)
    };
    assert!(broken("").is_err_and(|e| e.contains("nothing")));
    assert!(broken("Tags { \"LightMode\"=\"Never\" }").is_ok());
    let seen_all = BTreeSet::from(["_Always".to_string()]);
    let text = shader("0.0", "");
    assert_eq!(textures_read(&text, &options(&[]), &seen_all), Ok(seen_all));
}
