//! Dev tool: apply one controlled change to a (Unity-built) bundle and re-emit it through our
//! writers, to bisect which difference makes VRChat reject our output.
//!
//! `cargo run -p unity-format --example mutate -- <in> <out> [ops...]`
//! - `--rename-root NAME`: rename the root GameObject (Unity names it after the prefab file).
//! - `--material-external`: drop the inlined Default-Material/Shader, point the renderer at
//!   `unity_builtin_extra` 10303 like our builder does.
//! - `--renumber`: replace Unity's hashed path IDs with 2, 3, ... (AssetBundle stays 1).

use std::collections::HashMap;

use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::SerializedFile;
use unity_assets::value::{Object, ReadLimits, Value};
use unity_assets::write::{
    write_value, BundleNode, BundleWriter, Compression, SerializedFileWriter, WriteObject,
};
use unity_assets::LoadOptions;

fn pptr(file: i64, path: i64) -> Value {
    Value::Object(Object {
        type_name: "PPtr<Object>".into(),
        fields: vec![
            ("m_FileID".into(), Value::Int(file)),
            ("m_PathID".into(), Value::Int(path)),
        ],
    })
}

fn pptr_parts(v: &Value) -> Option<(i64, i64)> {
    let o = v.as_object()?;
    if !o.type_name.starts_with("PPtr<") {
        return None;
    }
    Some((o.get("m_FileID")?.as_i64()?, o.get("m_PathID")?.as_i64()?))
}

/// Rewrites every local (file 0) PPtr path ID through `map`.
fn remap(v: &mut Value, map: &HashMap<i64, i64>) {
    if let Some((0, p)) = pptr_parts(v) {
        if let Some(&np) = map.get(&p) {
            v.set("m_PathID", Value::Int(np)).unwrap();
        }
        return;
    }
    match v {
        Value::Object(o) => o.fields.iter_mut().for_each(|(_, f)| remap(f, map)),
        Value::Array(a) => a.iter_mut().for_each(|x| remap(x, map)),
        Value::Map(m) => m.iter_mut().for_each(|(k, x)| {
            remap(k, map);
            remap(x, map);
        }),
        _ => {}
    }
}

struct Obj {
    path_id: i64,
    type_index: usize,
    class_id: i32,
    value: Value,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (input, output, ops) = (&args[0], &args[1], &args[2..]);
    let b = UnityFsBundle::parse(std::fs::read(input).expect("read"), &LoadOptions::default())
        .expect("parse bundle");
    let node = b.nodes()[0].clone();
    let f = SerializedFile::parse(b.read_node(&node).expect("node")).expect("sf");
    let mut objs: Vec<Obj> = f
        .objects
        .iter()
        .map(|o| Obj {
            path_id: o.path_id,
            type_index: o.type_index.unwrap(),
            class_id: o.class_id,
            value: f.read_value(o, &ReadLimits::default()).expect("value"),
        })
        .collect();
    let mut script_types = f.script_types.clone();
    let builtin_extra = 1 + f
        .externals
        .iter()
        .position(|e| e.path == "Resources/unity_builtin_extra")
        .expect("builtin_extra external") as i64;

    let mut i = 0;
    while i < ops.len() {
        match ops[i].as_str() {
            "--rename-root" => {
                i += 1;
                let go = objs
                    .iter_mut()
                    .find(|o| {
                        o.class_id == 1
                            && o.value
                                .get("m_Name")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.starts_with("prefab-id-v1_"))
                    })
                    .expect("root GameObject");
                go.value
                    .set("m_Name", Value::String(ops[i].clone()))
                    .unwrap();
            }
            "--material-external" => {
                let removed: Vec<i64> = objs
                    .iter()
                    .filter(|o| o.class_id == 21 || o.class_id == 48)
                    .map(|o| o.path_id)
                    .collect();
                objs.retain(|o| !removed.contains(&o.path_id));
                for o in objs.iter_mut().filter(|o| o.class_id == 23) {
                    o.value
                        .set(
                            "m_Materials",
                            Value::Array(vec![pptr(builtin_extra, 10303)]),
                        )
                        .unwrap();
                }
                let ab = objs.iter_mut().find(|o| o.class_id == 142).unwrap();
                let Some(Value::Array(pre)) = ab.value.get_mut("m_PreloadTable") else {
                    panic!("preload")
                };
                pre.retain(|p| match pptr_parts(p) {
                    Some((0, id)) => !removed.contains(&id),
                    Some((f, _)) => f != builtin_extra,
                    None => true,
                });
                pre.push(pptr(builtin_extra, 10303));
                let n = pre.len() as i64;
                let Some(Value::Map(c)) = ab.value.get_mut("m_Container") else {
                    panic!("container")
                };
                c[0].1.set("preloadSize", Value::Int(n)).unwrap();
            }
            "--renumber" => {
                let mut map = HashMap::new();
                let mut next = 2;
                for o in &objs {
                    if o.class_id != 142 {
                        map.insert(o.path_id, next);
                        next += 1;
                    }
                }
                for o in objs.iter_mut() {
                    if let Some(&p) = map.get(&o.path_id) {
                        o.path_id = p;
                    }
                    remap(&mut o.value, &map);
                }
                for s in script_types.iter_mut() {
                    if s.local_serialized_file_index == 0 {
                        if let Some(&p) = map.get(&s.local_identifier_in_file) {
                            s.local_identifier_in_file = p;
                        }
                    }
                }
            }
            op => panic!("unknown op {op}"),
        }
        i += 1;
    }

    let mut w = SerializedFileWriter::new(&f.unity_version, f.target_platform);
    w.types = f.types.clone();
    w.script_types = script_types;
    w.externals = f.externals.clone();
    w.ref_types = f.ref_types.clone();
    w.objects = objs
        .iter()
        .map(|o| WriteObject {
            path_id: o.path_id,
            type_index: o.type_index,
            data: write_value(f.types[o.type_index].type_tree.as_ref().unwrap(), &o.value)
                .expect("write value"),
        })
        .collect();
    let mut bw = BundleWriter::new(&b.header().unity_revision);
    bw.compression = Compression::Lz4;
    bw.nodes = vec![BundleNode {
        path: node.path.clone(),
        flags: node.flags,
        data: w.build().expect("sf"),
    }];
    std::fs::write(output, bw.build().expect("bundle")).expect("write");
    println!("wrote {output}");
}
