//! Controllers compiled for a player build against Unity 2022.3's own (`tools/unity-ref`:
//! `RefControllers.Run` wrote `fixtures/unity-ref/controllers`: every `.controller`, `.anim`
//! and `.mask` as the editor saved it, with its `.meta`, and `compiled.unity3d`, the bundle
//! Unity built from them). Every field must match, floats by bit pattern. Object references
//! point into the project here and into the bundle there, so only whether they are set is
//! compared; `m_TOS` is a hash map whose order isn't kept, so it is compared as a set.

use std::collections::BTreeMap;
use std::path::Path;

use import::project::Project;
use import::unitypackage::PackageAsset;
use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::SerializedFile;
use unity_assets::value::{ReadLimits, Value};

fn is_pptr(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.type_name.starts_with("PPtr<"))
}

/// Paths where `a` and `b` differ (floats by bits), at most `max`.
fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, max: usize) {
    if out.len() >= max {
        return;
    }
    match (a, b) {
        (Value::Float(x), Value::Float(y)) if x.to_bits() != y.to_bits() => {
            out.push(format!("{path}: {x:e} vs {y:e}"))
        }
        (Value::Object(x), Value::Object(y)) if is_pptr(a) && is_pptr(b) => {
            let set = |o: &unity_assets::value::Object| {
                o.get("m_PathID").and_then(Value::as_i64).unwrap_or(0) != 0
            };
            if set(x) != set(y) {
                out.push(format!("{path}: set {} vs {}", set(x), set(y)));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let xk: Vec<&str> = x.fields.iter().map(|f| f.0.as_str()).collect();
            let yk: Vec<&str> = y.fields.iter().map(|f| f.0.as_str()).collect();
            if xk != yk {
                out.push(format!("{path}: fields {xk:?} vs {yk:?}"));
                return;
            }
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
        (Value::Map(x), Value::Map(y)) if path.ends_with("m_TOS") => {
            let set = |m: &Vec<(Value, Value)>| {
                m.iter()
                    .map(|(k, v)| (format!("{k:?}"), format!("{v:?}")))
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let (sx, sy) = (set(x), set(y));
            for e in sx.difference(&sy) {
                out.push(format!("{path}: extra {e:?}"));
            }
            for e in sy.difference(&sx) {
                out.push(format!("{path}: missing {e:?}"));
            }
        }
        (Value::Map(x), Value::Map(y)) => {
            if x.len() != y.len() {
                out.push(format!("{path}: {} vs {} entries", x.len(), y.len()));
            }
            for (i, ((ka, va), (kb, vb))) in x.iter().zip(y).enumerate() {
                diff(ka, kb, &format!("{path}{{{i}}}.key"), out, max);
                diff(va, vb, &format!("{path}{{{i}}}"), out, max);
            }
        }
        (Value::Float(_), Value::Float(_)) => {}
        _ if a != b => out.push(format!("{path}: {a:?} vs {b:?}")),
        _ => {}
    }
}

/// The fixture's assets, keyed by the GUIDs in their `.meta` files.
fn project(dir: &Path) -> (Project, BTreeMap<String, String>) {
    let mut assets = BTreeMap::new();
    let mut by_name = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_owned();
        if name.ends_with(".meta") || name.ends_with(".unity3d") {
            continue;
        }
        let meta = std::fs::read_to_string(p.with_file_name(format!("{name}.meta"))).unwrap();
        let guid = meta
            .lines()
            .find_map(|l| l.strip_prefix("guid: "))
            .unwrap()
            .trim()
            .to_owned();
        by_name.insert(name.clone(), guid.clone());
        assets.insert(
            guid,
            PackageAsset {
                path: format!("Assets/RefControllers/{name}"),
                data: Some(std::fs::read(&p).unwrap().into()),
                meta: Some(meta.into_bytes().into()),
            },
        );
    }
    (Project::from_assets(assets), by_name)
}

#[test]
fn controllers_compile_as_unity_does() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unity-ref/controllers");
    let (mut project, guids) = project(&dir);
    let bundle = std::fs::read(dir.join("compiled.unity3d")).unwrap();
    let b = UnityFsBundle::parse(bundle, &LoadOptions::default()).unwrap();
    let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for o in f.objects.iter().filter(|o| o.class_id == 91) {
        let unity = f.read_value(o, &ReadLimits::default()).unwrap();
        let name = unity
            .get("m_Name")
            .and_then(Value::as_str)
            .unwrap()
            .to_owned();
        let guid = &guids[&format!("{name}.controller")];
        let ours = match import::controller_build::build(&mut project, guid) {
            Ok(v) => v,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        // It must serialize with the player tree, and read back unchanged.
        let tree = project.trees().class(91).unwrap();
        let bytes = unity_assets::write::write_value(tree, &ours).unwrap();
        let mut r = unity_assets::reader::Reader::new(&bytes, unity_assets::reader::Endian::Little);
        let back = unity_assets::value::read_object(tree, &mut r, &ReadLimits::default());
        let mut d = Vec::new();
        match back {
            Ok(back) => diff(&back, &ours, "(read back)", &mut d, 4),
            Err(e) => d.push(format!("read back: {e}")),
        }
        diff(&ours, &unity, "", &mut d, 16);
        if !d.is_empty() {
            failures.push(format!("{name}:\n  {}", d.join("\n  ")));
        }
        checked += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(checked, 8);
}
