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

#[test]
fn expands_ref_surface_like_unity() {
    let ours = shaderlab::surface::expand(&read(
        "tools/unity-ref/template/Assets/RefShaders/RefSurface.shader",
    ))
    .unwrap();
    let unity = read("fixtures/unity-ref/shaders/ref-surface.generated.shader");
    if ours != unity {
        let (o, u): (Vec<_>, Vec<_>) = (ours.lines().collect(), unity.lines().collect());
        let i = o
            .iter()
            .zip(&u)
            .position(|(a, b)| a != b)
            .unwrap_or(o.len().min(u.len()));
        panic!(
            "differs at line {}:\n ours: {:?}\nunity: {:?}\n({} vs {} lines)",
            i + 1,
            o.get(i),
            u.get(i),
            o.len(),
            u.len()
        );
    }
}
