//! Dev tool: lists the objects of a player's `unity_builtin_extra` (path ID, class, name), to
//! see which built-in assets a bundle may reference there.
//!
//! `cargo run -p unity-format --example builtin_ids -- <unity_builtin_extra>`

use unity_assets::serialized::SerializedFile;
use unity_assets::value::ReadLimits;

/// A length-prefixed ASCII string at `at`.
fn string(d: &[u8], at: usize) -> Option<&str> {
    let n = u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
    let s = std::str::from_utf8(d.get(at + 4..at + 4 + n)?).ok()?;
    (n > 0 && s.bytes().all(|b| (0x20..0x7f).contains(&b))).then_some(s)
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: builtin_ids <unity_builtin_extra>");
    let f = SerializedFile::parse(std::fs::read(path).expect("read")).expect("serialized file");
    println!(
        "unity {} type trees {}",
        f.unity_version, f.enable_type_tree
    );
    let mut objects: Vec<_> = f.objects.iter().collect();
    objects.sort_by_key(|o| o.path_id);
    for o in objects {
        // With type trees (the editor's copy) a shader's ShaderLab name is a field.
        if f.enable_type_tree {
            let v = f.read_value(o, &ReadLimits::default()).expect("object");
            let name = v
                .get("m_ParsedForm")
                .and_then(|p| p.get("m_Name"))
                .or_else(|| v.get("m_Name"))
                .and_then(|n| n.as_str());
            println!("{} {} {}", o.path_id, o.class_id, name.unwrap_or_default());
            continue;
        }
        let d = f.object_bytes(o);
        // A shader's own m_Name is empty; its ShaderLab name follows its keywords and passes, as
        // the last strings with a slash or a capital before the custom editor.
        let name = string(d, 0).map(str::to_owned).or_else(|| {
            (o.class_id == 48).then(|| {
                let names: Vec<&str> = (0..d.len().saturating_sub(8))
                    .step_by(4)
                    .filter_map(|i| string(d, i))
                    .filter(|s| s.len() > 3)
                    .collect();
                names
                    .iter()
                    .rev()
                    .take(4)
                    .rev()
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
        });
        println!("{} {} {}", o.path_id, o.class_id, name.unwrap_or_default());
    }
}
