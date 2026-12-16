//! Our Shader assets vs Unity 2022.3.22f1 builds of tools/unity-ref/template/Assets/RefShaders
//! (fixtures/unity-ref/shaders).
#![cfg(windows)]

use std::path::{Path, PathBuf};

use builder::shader::{BuiltShader, ShaderOptions, build_shader};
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
