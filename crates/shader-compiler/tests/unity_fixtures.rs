//! Checks against Unity 2022.3.22f1 builds of `tools/unity-ref/template/Assets/RefShaders`
//! (fixtures in `fixtures/unity-ref/shaders`).

use std::path::{Path, PathBuf};

use shader_compiler::blob::{Entry, decode_blob};

fn fixture(name: &str) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/unity-ref/shaders")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Every entry of Unity's blobs decodes and re-encodes to the same bytes.
#[test]
fn blob_entries_round_trip() {
    for name in ["ref-unlit.d3d11.blob", "ref-inputs.d3d11.blob"] {
        let b = fixture(name);
        let entries = decode_blob(&b).unwrap();
        let mut reencoded = Vec::new();
        for e in &entries {
            let parsed = Entry::decode(e).unwrap();
            assert_eq!(&parsed.encode()[..], *e, "{name}");
            reencoded.push(parsed.encode());
        }
        assert_eq!(shader_compiler::blob::encode_blob(&reencoded), b, "{name}");
    }
}

/// `fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes` (tools/fetch-builtin-shaders.ps1).
#[cfg(windows)]
fn cg_includes() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes")
}

#[cfg(windows)]
fn cg_program(shader: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/unity-ref/template/Assets/RefShaders")
        .join(shader);
    let text = std::fs::read_to_string(p).unwrap();
    let start = text.find("CGPROGRAM").unwrap() + "CGPROGRAM".len();
    let end = text.find("ENDCG").unwrap();
    text[start..end].to_string()
}

/// Our compile reproduces the DXBC Unity stored, byte for byte, for every variant.
#[cfg(windows)]
#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn compile_matches_unity_dxbc() {
    use shader_compiler::unity::{BlockKind, Environment, Stage, VariantRequest, compile_variant};
    let env = Environment {
        cg_includes: cg_includes(),
        project_root: None,
        linear: true,
    };
    for (shader, blob, target) in [
        ("RefUnlit.shader", "ref-unlit.d3d11.blob", 25),
        ("RefInputs.shader", "ref-inputs.d3d11.blob", 30),
    ] {
        let src = cg_program(shader);
        let b = fixture(blob);
        let mut checked = 0;
        for e in decode_blob(&b).unwrap() {
            let Entry::Program(p) = Entry::decode(e).unwrap() else {
                continue;
            };
            let (stage, entry) = match p.program_type {
                15 => (Stage::Vertex, "vert"),
                17 => (Stage::Fragment, "frag"),
                t => panic!("program type {t}"),
            };
            let req = VariantRequest {
                source: &src,
                source_dir: PathBuf::from("."),
                kind: BlockKind::Cg,
                stage,
                entry,
                target,
                keywords: &p.keywords,
                off_keywords: None,
                dynamic_keywords: &[],
            };
            let ours = compile_variant(&env, &req).unwrap();
            assert!(
                ours.dxbc == p.dxbc,
                "{shader} {stage:?} {:?}: DXBC differs",
                p.keywords
            );
            checked += 1;
        }
        assert_eq!(checked, 6, "{shader}");
    }
}

/// `CGINCLUDE` text prepended to each `CGPROGRAM` block, per pass (reference shaders only:
/// no nested blocks or comments containing the markers).
#[cfg(windows)]
fn cg_passes(shader: &str) -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/unity-ref/template/Assets/RefShaders")
        .join(shader);
    let text = std::fs::read_to_string(p).unwrap();
    let block = |from: usize, open: &str| {
        let s = text[from..].find(open)? + from + open.len();
        let e = text[s..].find("ENDCG")? + s;
        Some((s, e))
    };
    let include = block(0, "CGINCLUDE").map_or(String::new(), |(s, e)| text[s..e].to_string());
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((s, e)) = block(at, "CGPROGRAM") {
        out.push(format!("{include}{}", &text[s..e]));
        at = e;
    }
    out
}

/// Our compile + entry builder reproduces Unity's whole d3d11 blob, byte for byte: stats,
/// resource counts, bind channels, parameter records with common parameters removed, and
/// entry deduplication across stages and passes.
#[cfg(windows)]
#[test]
#[ignore = "needs fixtures/large/builtin_shaders-2022.3.22f1 (tools/fetch-builtin-shaders.ps1)"]
fn blob_matches_unity() {
    use shader_compiler::entries::{BlobBuilder, CompiledVariant};
    use shader_compiler::unity::{BlockKind, Environment, Stage, VariantRequest, compile_variant};
    let env = Environment {
        cg_includes: cg_includes(),
        project_root: None,
        linear: true,
    };
    let variants: Vec<Vec<String>> = vec![
        vec![],
        vec!["STEREO_INSTANCING_ON".into()],
        vec!["UNITY_SINGLE_PASS_STEREO".into()],
    ];
    for (shader, blob, target) in [
        ("RefUnlit.shader", "ref-unlit.d3d11.blob", 25),
        ("RefInputs.shader", "ref-inputs.d3d11.blob", 30),
        ("RefStats.shader", "ref-stats.d3d11.blob", 25),
    ] {
        let mut b = BlobBuilder::default();
        for src in cg_passes(shader) {
            for (stage, entry) in [(Stage::Vertex, "vert"), (Stage::Fragment, "frag")] {
                let programs: Vec<_> = variants
                    .iter()
                    .map(|kw| {
                        let req = VariantRequest {
                            source: &src,
                            source_dir: PathBuf::from("."),
                            kind: BlockKind::Cg,
                            stage,
                            entry,
                            target,
                            keywords: kw,
                            off_keywords: None,
                            dynamic_keywords: &[],
                        };
                        compile_variant(&env, &req).unwrap()
                    })
                    .collect();
                let compiled: Vec<_> = programs
                    .iter()
                    .zip(&variants)
                    .map(|(p, kw)| CompiledVariant {
                        keywords: kw,
                        dxbc: &p.dxbc,
                        reflection: &p.reflection,
                        inputs: &p.inputs,
                        stats: &p.stats,
                    })
                    .collect();
                b.add_stage(&compiled).unwrap();
            }
        }
        let ours = b.finish();
        let unity = fixture(blob);
        if ours != unity {
            let (o, u) = (decode_blob(&ours).unwrap(), decode_blob(&unity).unwrap());
            for (i, (a, c)) in o.iter().zip(&u).enumerate() {
                assert_eq!(
                    Entry::decode(a).unwrap(),
                    Entry::decode(c).unwrap(),
                    "{shader} entry {i}"
                );
            }
            panic!("{shader}: {} entries vs Unity's {}", o.len(), u.len());
        }
    }
}
