//! Dev tool: prints a bundle's structure (header, nodes, types, externals, objects).
//! Structure only; no asset content is extracted.
//!
//! `cargo run -p unity-format --example inspect -- <bundle> [--trees CLASSID,...] [--values CLASSID,...] [--all] [--old-flags]`
//! (`--values` prints the first object of each class; with `--all`, every one. `--tree N`
//! prints them as an indented tree, showing the first N elements of each array.)

use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::{is_serialized_file, SerializedFile};
use unity_assets::value::{ReadLimits, Value};
use unity_assets::LoadOptions;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .expect("usage: inspect <bundle> [--trees ids] [--values CLASSID,...]");
    let mut trees: Vec<i32> = Vec::new();
    let mut values: Vec<i32> = Vec::new();
    let mut old_flags = false;
    let mut all = false;
    let mut tree: Option<usize> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tree" => tree = args.next().and_then(|n| n.parse().ok()),
            "--trees" => {
                trees = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|s| s.parse().ok())
                    .collect()
            }
            "--values" => {
                values = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|s| s.parse().ok())
                    .collect()
            }
            "--old-flags" => old_flags = true,
            "--all" => all = true,
            _ => panic!("unknown arg {a}"),
        }
    }
    let data = std::fs::read(&path).expect("read");
    let mut opts = LoadOptions::default();
    if old_flags {
        // Unity 6 client caches set 0x400; under the old rule only 0x200 means encryption.
        opts.archive_flag_rule = unity_assets::ArchiveFlagRule::Old;
    }
    let b = UnityFsBundle::parse(data, &opts).expect("parse bundle");
    let h = b.header();
    println!(
        "bundle v{} {} {} size={} flags={:#x} info c/u={}/{}",
        h.version,
        h.unity_version,
        h.unity_revision,
        h.size,
        h.flags,
        h.compressed_blocks_info_size,
        h.uncompressed_blocks_info_size
    );
    for blk in b.blocks().take(4) {
        println!(
            "  block u={} c={} flags={:#x}",
            blk.uncompressed_size, blk.compressed_size, blk.flags
        );
    }
    println!("  blocks: {}", b.blocks().len());
    for n in b.nodes().to_vec() {
        println!(
            "node {:?} off={} size={} flags={}",
            n.path, n.offset, n.size, n.flags
        );
        let bytes = b.read_node(&n).expect("node");
        if !is_serialized_file(&bytes) {
            continue;
        }
        let f = SerializedFile::parse(bytes).expect("serialized");
        println!(
            "  sf v{} unity={} target={} typetree={} data_offset={} user={:?}",
            f.header.version,
            f.unity_version,
            f.target_platform,
            f.enable_type_tree,
            f.header.data_offset,
            f.user_information
        );
        for (i, t) in f.types.iter().enumerate() {
            println!(
                "  type[{i}] class={} stripped={} script_idx={} script_id={} old_hash={} deps={:?} nodes={}",
                t.class_id,
                t.is_stripped,
                t.script_type_index,
                t.script_id.map(hex).unwrap_or_default(),
                t.old_type_hash.map(hex).unwrap_or_default(),
                t.type_dependencies,
                t.type_tree.as_ref().map_or(0, |t| t.nodes().len())
            );
            if trees.contains(&t.class_id) {
                if let Some(tt) = &t.type_tree {
                    for n in tt.nodes() {
                        println!(
                            "    {}{} {} size={} flags={} meta={:#x} v={}",
                            "  ".repeat(n.level as usize),
                            n.type_name,
                            n.name,
                            n.byte_size,
                            n.type_flags,
                            n.meta_flag,
                            n.version
                        );
                    }
                }
            }
        }
        for (i, s) in f.script_types.iter().enumerate() {
            println!(
                "  script[{i}] file={} id={}",
                s.local_serialized_file_index, s.local_identifier_in_file
            );
        }
        for (i, e) in f.externals.iter().enumerate() {
            println!(
                "  external[{}] kind={} guid={} path={:?}",
                i + 1,
                e.kind,
                hex(e.guid),
                e.path
            );
        }
        println!("  ref_types: {}", f.ref_types.len());
        let mut counts = std::collections::BTreeMap::new();
        for o in &f.objects {
            *counts.entry(o.class_id).or_insert(0) += 1;
        }
        println!("  objects by class: {counts:?}");
        if !values.is_empty() {
            let mut shown = std::collections::BTreeSet::new();
            // First object of each requested class (every one with --all).
            for o in f
                .objects
                .iter()
                .filter(|o| values.contains(&o.class_id) && (shown.insert(o.class_id) || all))
            {
                if let Ok(v) = f.read_value(o, &ReadLimits::default()) {
                    match tree {
                        Some(n) => {
                            println!("  obj {} class {}:", o.path_id, o.class_id);
                            print_tree(&v, "", 2, n);
                        }
                        None => println!("  obj {} class {}: {:?}", o.path_id, o.class_id, v),
                    }
                }
            }
        }
    }
}

/// `v` as indented `name: value` lines; arrays and maps show their first `n` elements.
fn print_tree(v: &Value, name: &str, depth: usize, n: usize) {
    let pad = "  ".repeat(depth);
    match v {
        Value::Object(o) => {
            println!("{pad}{name} ({})", o.type_name);
            for (k, x) in &o.fields {
                print_tree(x, k, depth + 1, n);
            }
        }
        Value::Array(a) => {
            println!("{pad}{name} [{}]", a.len());
            for (i, x) in a.iter().take(n).enumerate() {
                print_tree(x, &format!("[{i}]"), depth + 1, n);
            }
        }
        Value::Map(m) => {
            println!("{pad}{name} {{{}}}", m.len());
            for (k, x) in m.iter().take(n) {
                print_tree(x, &format!("{{{k:?}}}"), depth + 1, n);
            }
        }
        Value::Bytes(b) => {
            let head: Vec<String> = b.iter().take(16).map(|x| format!("{x:02x}")).collect();
            println!("{pad}{name}: bytes[{}] {}", b.len(), head.join(""));
        }
        other => println!("{pad}{name}: {other:?}"),
    }
}

fn hex(b: [u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
