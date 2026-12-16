//! Dev tool: checks our generated MonoBehaviour type trees against the ones a Unity-built bundle
//! carries: script ID, properties hash and every node field, per script.
//!
//! `cargo run -p builder --example tree_check -- <unity bundle>`

use builder::typetrees::TypeTrees;
use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::{SerializedFile, is_serialized_file};
use unity_assets::typehash::{script_id, script_properties_hash};

fn main() {
    let path = std::env::args().nth(1).expect("usage: tree_check <bundle>");
    let trees = TypeTrees::unity_2022_3_22f1();
    let b = UnityFsBundle::parse(std::fs::read(&path).expect("read"), &LoadOptions::default())
        .expect("parse bundle");
    let (mut same, mut differ, mut unknown) = (0, 0, 0);
    for n in b.nodes().to_vec() {
        let bytes = b.read_node(&n).expect("node");
        if !is_serialized_file(&bytes) {
            continue;
        }
        let f = SerializedFile::parse(bytes).expect("serialized");
        for t in f.types.iter().filter(|t| t.class_id == 114) {
            let Some(id) = t.script_id else { continue };
            let ours = trees
                .scripts()
                .iter()
                .find(|s| script_id(&s.class_name, &s.namespace, &s.assembly) == id);
            let Some(s) = ours else {
                unknown += 1;
                println!("no tree of ours: script {}", hex(&id));
                continue;
            };
            let name = format!("{}.{}", s.namespace, s.class_name);
            let mut problems = Vec::new();
            let hash =
                script_properties_hash(&s.class_name, &s.namespace, &s.assembly, s.tree.nodes());
            if t.old_type_hash != Some(hash) {
                problems.push("properties hash differs".to_owned());
            }
            match &t.type_tree {
                None => problems.push("bundle has no tree".to_owned()),
                Some(theirs) => {
                    let (a, b) = (s.tree.nodes(), theirs.nodes());
                    if a.len() != b.len() {
                        problems.push(format!("{} nodes, Unity has {}", a.len(), b.len()));
                    }
                    for (i, (x, y)) in a.iter().zip(b).enumerate() {
                        let key = |n: &unity_assets::typetree::TypeTreeNode| {
                            (
                                n.level,
                                n.type_name.clone(),
                                n.name.clone(),
                                n.byte_size,
                                n.type_flags,
                                n.version,
                                n.meta_flag,
                            )
                        };
                        if key(x) != key(y) {
                            problems.push(format!(
                                "node {i}: ours {:?}\n          unity {:?}",
                                key(x),
                                key(y)
                            ));
                            break;
                        }
                    }
                }
            }
            if problems.is_empty() {
                same += 1;
                println!("same: {name}");
            } else {
                differ += 1;
                println!("DIFFERS: {name}");
                for p in problems {
                    println!("    {p}");
                }
            }
        }
    }
    println!("{same} same, {differ} differ, {unknown} without a tree of ours");
    if differ > 0 {
        std::process::exit(1);
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
