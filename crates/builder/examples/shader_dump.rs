//! Dev tool: a bundle's shaders in short: passes (type, name, program mask, stages), stage
//! counts, and each blob entry's program type and header bytes. For comparing with Unity.
//!
//! `cargo run -p builder --example shader_dump -- <bundle>`

use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::{SerializedFile, is_serialized_file};
use unity_assets::value::{ReadLimits, Value};

fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Int(i)) => *i,
        Some(Value::UInt(u)) => *u as i64,
        _ => -1,
    }
}

fn list(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: shader_dump <bundle>");
    let b = UnityFsBundle::parse(std::fs::read(path).unwrap(), &LoadOptions::default()).unwrap();
    for n in b.nodes() {
        let bytes = b.read_node(n).unwrap();
        if !is_serialized_file(&bytes) {
            continue;
        }
        let f = SerializedFile::parse(bytes).unwrap();
        for o in f.objects.iter().filter(|o| o.class_id == 48) {
            let v = f.read_value(o, &ReadLimits::default()).unwrap();
            let form = v.get("m_ParsedForm").unwrap();
            println!(
                "shader {:?} fallback {:?} stageCounts {:?} deps {:?}",
                form.get("m_Name"),
                form.get("m_FallbackName"),
                v.get("stageCounts"),
                list(v.get("m_Dependencies")).len(),
            );
            for (i, sub) in list(form.get("m_SubShaders")).iter().enumerate() {
                for p in list(sub.get("m_Passes")) {
                    let stages: Vec<String> = [
                        "progVertex",
                        "progFragment",
                        "progGeometry",
                        "progHull",
                        "progDomain",
                    ]
                    .iter()
                    .map(|s| {
                        let s = p.get(s);
                        let g = |k| s.and_then(|s| s.get(k));
                        let n: Vec<usize> = list(g("m_PlayerSubPrograms"))
                            .iter()
                            .map(|t| list(Some(t)).len())
                            .collect();
                        format!("{n:?}")
                    })
                    .collect();
                    println!(
                        "  sub {i} type {} name {:?} state name {:?} use {:?} tex {:?} mask {} tags {:?} platforms {:?} stages {}",
                        int(p.get("m_Type")),
                        p.get("m_Name"),
                        p.get("m_State").and_then(|s| s.get("m_Name")),
                        p.get("m_UseName"),
                        p.get("m_TextureName"),
                        int(p.get("m_ProgramMask")),
                        p.get("m_Tags").and_then(|t| t.get("tags")),
                        p.get("m_Platforms"),
                        stages.join(" ")
                    );
                }
            }
            let Some(Value::Bytes(blob)) = v.get("compressedBlob") else {
                continue;
            };
            let first = |k: &str| int(list(list(v.get(k)).first()).first());
            let (len, size) = (first("compressedLengths"), first("decompressedLengths"));
            let raw = lz4_flex::block::decompress(&blob[..len as usize], size as usize).unwrap();
            let word = |i: usize| i32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
            for e in 0..word(0) as usize {
                let (at, n) = (word(4 + e * 12) as usize, word(8 + e * 12));
                let Some(dx) = raw[at..at + n as usize]
                    .windows(4)
                    .position(|w| w == b"DXBC")
                else {
                    println!("  entry {e}: {n} bytes, parameters");
                    continue;
                };
                println!(
                    "  entry {e}: {n} bytes, version {} type {} header {:?}",
                    word(at),
                    word(at + 4),
                    &raw[at + dx - 38..at + dx - 28]
                );
            }
        }
    }
}
