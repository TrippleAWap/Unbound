//! Our surface shader expansion vs Unity 2022.3.22f1's ("Show generated code" output).

use std::path::Path;

fn read(rel: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
        .replace("\r\n", "\n")
}

/// (reference shader under tools/unity-ref/template/Assets/RefShaders, Unity's expansion under
/// fixtures/unity-ref/shaders)
const CASES: &[(&str, &str)] = &[
    ("RefSurface", "ref-surface"),
    ("RefSurfaceEmission", "ref-surfaceemission"),
    ("RefSurfaceNoTarget", "ref-surfacenotarget"),
    ("RefSurfaceAddShadow", "ref-surfaceaddshadow"),
    ("RefSurfaceNormal", "ref-surfacenormal"),
    ("RefSurfaceLambert", "ref-surfacelambert"),
    ("RefSurfaceAlpha", "ref-surfacealpha"),
    ("RefSurfaceOcclusion", "ref-surfaceocclusion"),
    ("RefSurfaceVertexColor", "ref-surfacevertexcolor"),
    ("RefSurfaceNormalShadow", "ref-surfacenormalshadow"),
    ("RefSurfaceCutout", "ref-surfacecutout"),
    ("RefSurfaceVert", "ref-surfacevert"),
    ("RefSurfaceWorldPos", "ref-surfaceworldpos"),
    ("RefSurfaceWorldPosAlbedo", "ref-surfaceworldposalbedo"),
    ("RefSurfaceViewDirAlbedo", "ref-surfaceviewdiralbedo"),
];

#[test]
fn expands_ref_surfaces_like_unity() {
    let mut failures = Vec::new();
    for (shader, fixture) in CASES {
        let ours = match shaderlab::surface::expand(&read(&format!(
            "tools/unity-ref/template/Assets/RefShaders/{shader}.shader"
        ))) {
            Ok(o) => o,
            Err(e) => {
                failures.push(format!("{shader}: {e}"));
                continue;
            }
        };
        let unity = read(&format!(
            "fixtures/unity-ref/shaders/{fixture}.generated.shader"
        ));
        if ours != unity {
            let (o, u): (Vec<_>, Vec<_>) = (ours.lines().collect(), unity.lines().collect());
            let i = o
                .iter()
                .zip(&u)
                .position(|(a, b)| a != b)
                .unwrap_or(o.len().min(u.len()));
            failures.push(format!(
                "{shader}: differs at line {}:\n ours: {:?}\nunity: {:?}\n({} vs {} lines)",
                i + 1,
                o.get(i),
                u.get(i),
                o.len(),
                u.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
