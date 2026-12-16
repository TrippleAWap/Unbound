//! Dev tool: semantic diff of two bundles (vrc-avatar-mcp addition). Objects are matched by
//! what they are, not by path ID: components by their GameObject's path below the root plus
//! type and index, assets by class and `m_Name`. PPtrs compare by the key of their target.
//!
//! `cargo run --release -p unity-format --example bundle_diff -- <a> <b> [--max N] [--ignore field,...]`
//! (`--max`: differences printed per object, default 12; `--ignore`: field names skipped
//! anywhere, e.g. `m_StreamData`.)

use std::collections::{BTreeMap, HashMap};

use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::{is_serialized_file, SerializedFile};
use unity_assets::value::{ReadLimits, Value};
use unity_assets::LoadOptions;

struct Bundle {
    /// Key → (class ID, value with PPtrs replaced by target keys).
    objects: BTreeMap<String, (i32, Value)>,
}

fn pptr(v: &Value) -> Option<(i64, i64)> {
    match v {
        Value::Object(o) if o.type_name.starts_with("PPtr<") => {
            Some((o.get("m_FileID")?.as_i64()?, o.get("m_PathID")?.as_i64()?))
        }
        _ => None,
    }
}

fn load(path: &str) -> Bundle {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let b = UnityFsBundle::parse(data, &LoadOptions::default()).expect("bundle");
    let node = b
        .nodes()
        .iter()
        .find(|n| !n.path.ends_with(".resS") && !n.path.ends_with(".resource"))
        .expect("serialized file node")
        .clone();
    let bytes = b.read_node(&node).expect("node");
    assert!(
        is_serialized_file(&bytes),
        "{path}: node is not a SerializedFile"
    );
    let f = SerializedFile::parse(bytes).expect("serialized file");
    let limits = ReadLimits::default();
    let mut values: HashMap<i64, (i32, Value)> = HashMap::new();
    for o in &f.objects {
        let v = f
            .read_value(o, &limits)
            .unwrap_or_else(|e| panic!("{path}: object {}: {e}", o.path_id));
        values.insert(o.path_id, (o.class_id, v));
    }
    let local = |v: Option<&Value>| pptr(v?).filter(|&(f, p)| f == 0 && p != 0).map(|p| p.1);

    // GameObject paths through the Transform hierarchy.
    let mut go_of_tr: HashMap<i64, i64> = HashMap::new();
    let mut father: HashMap<i64, i64> = HashMap::new();
    for (&id, (c, v)) in &values {
        if *c == 4 || *c == 224 {
            if let Some(go) = local(v.get("m_GameObject")) {
                go_of_tr.insert(id, go);
            }
            if let Some(p) = local(v.get("m_Father")) {
                father.insert(id, p);
            }
        }
    }
    let tr_of_go: HashMap<i64, i64> = go_of_tr.iter().map(|(&t, &g)| (g, t)).collect();
    // The bundle's main asset (the avatar root) is `<root>`; other hierarchies, such as
    // prefabs pulled in by references, are `<their name>`, so path ID order doesn't pair them.
    let main_root = values
        .values()
        .find(|(c, _)| *c == 142)
        .and_then(|(_, ab)| match ab.get("m_Container") {
            Some(Value::Map(m)) => local(m.first()?.1.get("asset")),
            _ => None,
        });
    let name = |id: i64| -> String {
        values
            .get(&id)
            .and_then(|(_, v)| v.get("m_Name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let go_path = |go: i64| -> String {
        let mut parts = Vec::new();
        let mut top = go;
        let mut t = tr_of_go.get(&go).copied();
        while let Some(tr) = t {
            top = go_of_tr[&tr];
            match father.get(&tr) {
                Some(&p) => {
                    parts.push(name(top));
                    t = Some(p);
                }
                None => break,
            }
        }
        parts.reverse();
        let root = if main_root.is_none_or(|m| m == top) {
            "<root>".to_owned()
        } else {
            format!("<{}>", name(top))
        };
        format!("{root}/{}", parts.join("/"))
    };
    let script_name = |v: &Value| -> String {
        local(v.get("m_Script"))
            .and_then(|s| values.get(&s))
            .and_then(|(_, m)| m.get("m_ClassName"))
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned()
    };

    // Keys, in path ID order so duplicate numbering is stable.
    let mut ids: Vec<i64> = values.keys().copied().collect();
    ids.sort_unstable();
    let mut keys: HashMap<i64, String> = HashMap::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for &id in &ids {
        let (c, v) = &values[&id];
        let ty = match v {
            Value::Object(o) => o.type_name.clone(),
            _ => format!("class{c}"),
        };
        let base = if *c == 1 {
            go_path(id)
        } else if let Some(go) = local(v.get("m_GameObject")) {
            let ty = if *c == 114 {
                format!("script:{}", script_name(v))
            } else {
                ty
            };
            format!("{}#{ty}", go_path(go))
        } else if *c == 142 {
            "AssetBundle".into()
        } else if *c == 115 {
            format!(
                "MonoScript:{}",
                v.get("m_ClassName").and_then(Value::as_str).unwrap_or("")
            )
        } else if *c == 114 {
            format!("script:{}:{}", script_name(v), name(id))
        } else {
            format!("{ty}:{}", name(id))
        };
        let n = seen.entry(base.clone()).or_default();
        let key = if *n == 0 {
            base.clone()
        } else {
            format!("{base}[{n}]")
        };
        *n += 1;
        keys.insert(id, key);
    }

    let externals: Vec<String> = f.externals.iter().map(|e| e.path.clone()).collect();
    let mut objects = BTreeMap::new();
    for (id, (c, mut v)) in values {
        rewrite(&mut v, &keys, &externals);
        objects.insert(keys[&id].clone(), (c, v));
    }
    Bundle { objects }
}

fn rewrite(v: &mut Value, keys: &HashMap<i64, String>, externals: &[String]) {
    if let Some((f, p)) = pptr(v) {
        *v = Value::String(match (f, p) {
            (_, 0) => "null".into(),
            (0, p) => format!("-> {}", keys.get(&p).cloned().unwrap_or(format!("?{p}"))),
            (f, p) => format!(
                "-> {}:{p}",
                externals
                    .get(f as usize - 1)
                    .cloned()
                    .unwrap_or(format!("file{f}"))
            ),
        });
        return;
    }
    match v {
        Value::Object(o) => o
            .fields
            .iter_mut()
            .for_each(|(_, x)| rewrite(x, keys, externals)),
        Value::Array(a) => a.iter_mut().for_each(|x| rewrite(x, keys, externals)),
        Value::Map(m) => m.iter_mut().for_each(|(k, x)| {
            rewrite(k, keys, externals);
            rewrite(x, keys, externals);
        }),
        _ => {}
    }
}

fn short(v: &Value) -> String {
    match v {
        Value::Bytes(b) => {
            let h = b.iter().fold(0xcbf29ce484222325u64, |h, &x| {
                (h ^ u64::from(x)).wrapping_mul(0x100000001b3)
            });
            format!("bytes[{}] {h:016x}", b.len())
        }
        Value::Array(a) => format!("array[{}]", a.len()),
        Value::Map(m) => format!("map[{}]", m.len()),
        Value::Object(o) => format!("{} {{..}}", o.type_name),
        Value::String(s) if s.len() > 80 => format!("{:?}..", &s[..80]),
        other => format!("{other:?}"),
    }
}

fn diff(a: &Value, b: &Value, path: &str, ignore: &[String], out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, va) in &x.fields {
                if ignore.contains(k) {
                    continue;
                }
                match y.get(k) {
                    Some(vb) => diff(va, vb, &format!("{path}.{k}"), ignore, out),
                    None => out.push(format!("{path}.{k}: only in A")),
                }
            }
            for (k, _) in &y.fields {
                if !ignore.contains(k) && x.get(k).is_none() {
                    out.push(format!("{path}.{k}: only in B"));
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                out.push(format!("{path}: array[{}] vs array[{}]", x.len(), y.len()));
            }
            for (i, (va, vb)) in x.iter().zip(y).enumerate() {
                diff(va, vb, &format!("{path}[{i}]"), ignore, out);
            }
        }
        (Value::Map(x), Value::Map(y)) => {
            if x.len() != y.len() {
                out.push(format!("{path}: map[{}] vs map[{}]", x.len(), y.len()));
            }
            for (i, ((ka, va), (kb, vb))) in x.iter().zip(y).enumerate() {
                diff(ka, kb, &format!("{path}{{{i}}}.key"), ignore, out);
                diff(va, vb, &format!("{path}{{{i}}}"), ignore, out);
            }
        }
        _ if a == b => {}
        // Same number, different integer variant (bool vs int) counts as equal.
        _ if a.as_i64().is_some() && a.as_i64() == b.as_i64() => {}
        _ => out.push(format!("{path}: {} vs {}", short(a), short(b))),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut max, mut ignore) = (12usize, Vec::new());
    let mut paths = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--max" => max = it.next().and_then(|s| s.parse().ok()).expect("--max N"),
            "--ignore" => {
                ignore = it
                    .next()
                    .expect("--ignore fields")
                    .split(',')
                    .map(str::to_owned)
                    .collect()
            }
            _ => paths.push(a.clone()),
        }
    }
    let [a, b] = &paths[..] else {
        panic!("usage: bundle_diff <a> <b> [--max N] [--ignore field,...]");
    };
    let (a, b) = (load(a), load(b));
    let mut by_class: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    let class_of = |k: &str, c: i32| -> String {
        if c == 1 {
            return "GameObject".into();
        }
        k.rsplit_once('#')
            .map(|(_, t)| t.split('[').next().unwrap_or(t).to_owned())
            .or_else(|| k.split_once(':').map(|(t, _)| t.to_owned()))
            .unwrap_or(format!("class{c}"))
    };
    for (k, (c, va)) in &a.objects {
        let cls = class_of(k, *c);
        match b.objects.get(k) {
            None => {
                by_class.entry(cls).or_default()[1] += 1;
                println!("only in A: {k}");
            }
            Some((_, vb)) => {
                let mut out = Vec::new();
                diff(va, vb, "", &ignore, &mut out);
                let e = by_class.entry(cls).or_default();
                if out.is_empty() {
                    e[0] += 1;
                } else {
                    e[3] += 1;
                    println!("differs: {k} ({} fields)", out.len());
                    for d in out.iter().take(max) {
                        println!("    {d}");
                    }
                }
            }
        }
    }
    for (k, (c, _)) in &b.objects {
        if !a.objects.contains_key(k) {
            by_class.entry(class_of(k, *c)).or_default()[2] += 1;
            println!("only in B: {k}");
        }
    }
    println!(
        "\n{:<40} {:>6} {:>6} {:>6} {:>6}",
        "type", "same", "onlyA", "onlyB", "diff"
    );
    for (c, [s, oa, ob, d]) in by_class {
        println!("{c:<40} {s:>6} {oa:>6} {ob:>6} {d:>6}");
    }
}
