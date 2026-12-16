//! Prints the compiled clips (`m_MuscleClip`) of a bundle in readable form: the streamed
//! clip's frames and keys, the dense and constant curves, the index array and the bindings.
//!
//! `cargo run -p import --example clip_dump -- <bundle> [clip name]`

use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::{SerializedFile, is_serialized_file};
use unity_assets::value::{ReadLimits, Value};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: clip_dump <bundle> [clip name]");
    let only = args.next();
    let b = UnityFsBundle::parse(std::fs::read(&path).expect("read"), &LoadOptions::default())
        .expect("bundle");
    for n in b.nodes().to_vec() {
        let bytes = b.read_node(&n).expect("node");
        if !is_serialized_file(&bytes) {
            continue;
        }
        let f = SerializedFile::parse(bytes).expect("serialized file");
        for o in f.objects.iter().filter(|o| o.class_id == 74) {
            let v = f.read_value(o, &ReadLimits::default()).expect("clip");
            let name = v.get("m_Name").and_then(Value::as_str).unwrap_or("");
            if only.as_deref().is_some_and(|w| w != name) {
                continue;
            }
            dump(name, &v);
        }
    }
}

fn floats(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|x| x.as_f32().unwrap_or(f32::NAN))
        .collect()
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    v.and_then(Value::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|x| x.as_i64().unwrap_or(i64::MIN))
        .collect()
}

fn dump(name: &str, v: &Value) {
    println!(
        "== {name} (m_MuscleClipSize {:?})",
        v.get("m_MuscleClipSize")
    );
    let mc = v.get("m_MuscleClip").expect("m_MuscleClip");
    let clip = mc.path("m_Clip.data").expect("m_Clip.data");
    let s = clip.get("m_StreamedClip").expect("streamed");
    let words = ints(s.get("data"));
    println!(
        "streamed: {} words, curveCount {:?}, discreteCurveCount {:?}",
        words.len(),
        s.get("curveCount"),
        s.get("discreteCurveCount")
    );
    let f = |w: i64| f32::from_bits(w as u32);
    let mut i = 0;
    while i + 1 < words.len() {
        let (time, count) = (f(words[i]), words[i + 1] as usize);
        i += 2;
        let mut keys = Vec::new();
        for _ in 0..count {
            if i + 5 > words.len() {
                break;
            }
            keys.push(format!(
                "#{} [{:e} {:e} {:e} {:e}]",
                words[i],
                f(words[i + 1]),
                f(words[i + 2]),
                f(words[i + 3]),
                f(words[i + 4])
            ));
            i += 5;
        }
        println!("  t={time:e} ({count}) {}", keys.join(" "));
    }
    let d = clip.get("m_DenseClip").expect("dense");
    let samples = floats(d.get("m_SampleArray"));
    println!(
        "dense: frames {:?} curves {:?} rate {:?} begin {:?}, {} samples",
        d.get("m_FrameCount"),
        d.get("m_CurveCount"),
        d.get("m_SampleRate"),
        d.get("m_BeginTime"),
        samples.len()
    );
    println!("  first samples: {:?}", &samples[..samples.len().min(12)]);
    println!(
        "constant: {:?}",
        floats(clip.get("m_ConstantClip").and_then(|c| c.get("data")))
    );
    let idx = ints(mc.get("m_IndexArray"));
    let used: Vec<String> = idx
        .iter()
        .enumerate()
        .filter(|(_, x)| **x != -1)
        .map(|(i, x)| format!("{i}->{x}"))
        .collect();
    println!(
        "index array: {} entries, set: {}",
        idx.len(),
        used.join(" ")
    );
    let deltas: Vec<String> = mc
        .get("m_ValueArrayDelta")
        .and_then(Value::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|d| {
            format!(
                "({:?},{:?})",
                d.get("m_Start").and_then(Value::as_f32).unwrap_or(f32::NAN),
                d.get("m_Stop").and_then(Value::as_f32).unwrap_or(f32::NAN)
            )
        })
        .collect();
    println!("value deltas: {}", deltas.join(" "));
    println!(
        "start {:?} stop {:?} reference pose {}",
        mc.get("m_StartTime"),
        mc.get("m_StopTime"),
        floats(mc.get("m_ValueArrayReferencePose")).len()
    );
    for g in v
        .path("m_ClipBindingConstant.genericBindings")
        .and_then(Value::as_array)
        .unwrap_or(&[])
    {
        let x = |k: &str| g.get(k).and_then(Value::as_i64).unwrap_or(-1);
        println!(
            "  binding path {} attribute {} typeID {} customType {} pptr {} int {}",
            x("path"),
            x("attribute"),
            x("typeID"),
            x("customType"),
            x("isPPtrCurve"),
            x("isIntCurve")
        );
    }
}
