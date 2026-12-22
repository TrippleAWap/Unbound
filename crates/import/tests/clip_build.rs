//! Clips compiled for a player build against Unity 2022.3's own (`tools/unity-ref`:
//! `RefClipRules.Run` wrote clip-weighted, `RefClipBindings.Run` clip-bindings; each holds
//! every `<clip>.anim` as the editor saved it and `compiled.unity3d`, the bundle Unity built
//! from them). Every field must match, floats by bit pattern, except the object references in
//! `pptrCurveMapping` and the bindings' `script`, which point into the project here and into
//! the bundle there (only checked to be set alike), and the
//! average root speeds, which `clip_pose::average_speed` computes to within a few ULP only.

use std::collections::BTreeMap;
use std::path::Path;

use import::project::Project;
use import::unitypackage::PackageAsset;
use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::SerializedFile;
use unity_assets::value::{ReadLimits, Value};

/// Paths where `a` and `b` differ (floats by bits), at most `max`.
fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, max: usize) {
    if out.len() >= max {
        return;
    }
    match (a, b) {
        (Value::Float(x), Value::Float(y))
            if path.contains(".m_Average") && (x - y).abs() <= 1e-5 * y.abs().max(1.0) => {}
        (Value::Float(x), Value::Float(y)) if x.to_bits() != y.to_bits() => {
            out.push(format!("{path}: {x:e} vs {y:e}"))
        }
        (Value::Object(x), Value::Object(y)) => {
            for ((k, va), (_, vb)) in x.fields.iter().zip(&y.fields) {
                diff(va, vb, &format!("{path}.{k}"), out, max);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                out.push(format!("{path}: {} vs {} elements", x.len(), y.len()));
            }
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                diff(va, vb, &format!("{path}[{i}]"), out, max);
            }
        }
        (Value::Float(_), Value::Float(_)) => {}
        _ if path.contains("pptrCurveMapping[") => {}
        _ if path.contains(".script.m_FileID") => {}
        (Value::Int(x), Value::Int(y))
            if path.contains(".script.m_PathID") && (*x == 0) == (*y == 0) => {}
        _ if a != b => out.push(format!("{path}: {a:?} vs {b:?}")),
        _ => {}
    }
}

#[test]
fn weighted_clips_compile_as_unity_does() {
    check("clip-weighted", 12);
}

#[test]
fn clip_bindings_compile_as_unity_does() {
    check("clip-bindings", 12);
}

fn check(fixture: &str, count: usize) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/unity-ref")
        .join(fixture);
    let bundle = std::fs::read(dir.join("compiled.unity3d")).unwrap();
    let b = UnityFsBundle::parse(bundle, &LoadOptions::default()).unwrap();
    let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for o in f.objects.iter().filter(|o| o.class_id == 74) {
        let unity = f.read_value(o, &ReadLimits::default()).unwrap();
        let name = unity
            .get("m_Name")
            .and_then(Value::as_str)
            .unwrap()
            .to_owned();
        let guid = "0123456789abcdef0123456789abcdef".to_string();
        let mut assets = BTreeMap::new();
        assets.insert(
            guid.clone(),
            PackageAsset {
                path: format!("Assets/{name}.anim"),
                data: Some(
                    std::fs::read(dir.join(format!("{name}.anim")))
                        .unwrap()
                        .into(),
                ),
                meta: None,
            },
        );
        let ours = import::clip_build::build(&mut Project::from_assets(assets), &guid).unwrap();
        let mut d = Vec::new();
        diff(&ours, &unity, "", &mut d, 12);
        if !d.is_empty() {
            failures.push(format!("{name}:\n  {}", d.join("\n  ")));
        }
        checked += 1;
    }
    assert_eq!(checked, count);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
