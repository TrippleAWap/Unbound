//! Reactive Move and Merge Motion.

use super::placing::{number, parts};
use super::*;

const MOVE: &str = "34bd6a44656b4f2aa58598c1d54e2454";
const MERGE_MOTION: &str = "229dd561ca024a6588e388160921a70f";
const PARAMETERS: &str = "71a96d4ea0c344f39e277d82035bf9bd";
const TREE: &str = "99999999999999999999999999999999";

/// The constraint fields a clip of the avatar's animates, with the values it gives them.
fn animated(b: &Built, attribute: &str) -> Vec<f32> {
    let project = b.session.project();
    let mut out = Vec::new();
    for (guid, asset) in &project.assets {
        if asset.path.starts_with("Packages/") {
            continue;
        }
        for d in project.documents(guid).ok().flatten().unwrap_or_default() {
            let curves = d.body.get("m_FloatCurves").map_or(&[][..], |c| c.items());
            for c in curves {
                if c.get("attribute").and_then(|a| a.as_str()) != Some(attribute) {
                    continue;
                }
                assert_eq!(number(c, "classID"), 114.0);
                assert_ne!(number(c, "script.fileID"), 0.0);
                let keys = c.get("curve").unwrap().get("m_Curve").unwrap();
                out.push(number(&keys.items()[0], "value"));
            }
        }
    }
    out.sort_by(f32::total_cmp);
    out.dedup();
    out
}

#[test]
fn an_object_moves_while_its_switch_is_on() {
    let mut p = Prefab::avatar();
    let sword = p.add("Sword", Some(1), [0.0, 1.0, 0.0]);
    let hand = p.add("Hand", Some(1), [1.0, 1.0, 0.0]);
    for (name, fixes) in [("Hold", 0), ("Drop", 1)] {
        let switch = p.add(name, Some(1), [0.0; 3]);
        let fields = format!(
            "  m_inverted: 0\n  m_toMove: {}\n  m_whereTo: {}\n  m_fixToWorld: {fixes}\n  m_setPosition: 1\n  m_setRotation: 1\n  m_setScale: 0\n  m_transitionTime: 0\n",
            to("Sword", sword),
            to("Hand", hand)
        );
        p.tool(switch, MOVE, &fields);
        let control = format!(
            "  Control:\n    type: 102\n    parameter: {{name: {name}}}\n    value: 1\n  isSynced: 1\n"
        );
        p.tool(switch, "3b29d45007c5493d926d2cd45a489529", &control);
    }
    let b = build(assets(PREFAB, &p));
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    assert!(parts(&b, "VRCScaleConstraint").is_empty());
    for class in ["VRCPositionConstraint", "VRCRotationConstraint"] {
        let [constraint] = &parts(&b, class)[..] else {
            panic!("one {class}");
        };
        assert_eq!(number(constraint, "GlobalWeight"), 0.0);
        assert_eq!(number(constraint, "Sources.totalLength"), 1.0);
        let source = "Sources.source0.SourceTransform.fileID";
        assert_eq!(number(constraint, source), (hand * 10 + 1) as f32);
    }
    let position = &parts(&b, "VRCPositionConstraint")[0];
    assert_eq!(number(position, "PositionAtRest.y"), 1.0);
    for field in ["GlobalWeight", "FreezeToWorld", "Sources.source0.Weight"] {
        assert_eq!(animated(&b, field), [0.0, 1.0], "{field}");
    }
}

/// A blend tree asset that plays `WAVE` by the parameter Amount.
fn tree() -> Vec<u8> {
    let child = |threshold: u8, motion: &str| {
        format!(
            "  - serializedVersion: 2\n    m_Motion: {motion}\n    m_Threshold: {threshold}\n    m_Position: {{x: 0, y: 0}}\n    m_TimeScale: 1\n    m_CycleOffset: 0\n    m_DirectBlendParameter: Blend\n    m_Mirror: 0\n"
        )
    };
    let wave = format!("{{fileID: 7400000, guid: {WAVE}, type: 2}}");
    format!(
        "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!206 &20600000\nBlendTree:\n  m_Name: Tree\n  m_Childs:\n{}{}  m_BlendParameter: Amount\n  m_BlendParameterY: Blend\n  m_MinThreshold: 0\n  m_MaxThreshold: 1\n  m_UseAutomaticThresholds: 0\n  m_NormalizedBlendValues: 0\n  m_BlendType: 0\n",
        child(0, "{fileID: 7400002}"),
        child(1, &wave)
    )
    .into_bytes()
    .into_iter()
    .chain(still())
    .collect()
}

/// A clip in the tree's own file that leaves the shape at 0.
fn still() -> Vec<u8> {
    let clip = WAVE_CLIP.split_once("--- ").unwrap().1;
    let clip = clip
        .replace("7400000", "7400002")
        .replace("value: 60", "value: 0");
    format!("--- {clip}").into_bytes()
}

#[test]
fn a_motion_always_plays() {
    let (mut p, [_, _, outfit, ..]) = dressed();
    let fields = format!(
        "  BlendTree: {{fileID: 20600000, guid: {TREE}, type: 2}}\n  PathMode: 1\n  RelativePathRoot: {{referencePath: , targetObject: {{fileID: 0}}}}\n"
    );
    p.tool(outfit, MERGE_MOTION, &fields);
    p.tool(
        outfit,
        PARAMETERS,
        "  parameters:\n  - nameOrPrefix: Amount\n    remapTo: Outfit/Amount\n    internalParameter: 0\n    isPrefix: 0\n    syncType: 2\n    localOnly: 0\n    defaultValue: 0\n    saved: 0\n    hasExplicitDefaultValue: 1\n",
    );
    let mut all = assets(PREFAB, &p);
    all.insert(WAVE.into(), asset("Assets/Wave.anim", WAVE_CLIP.into()));
    all.insert(TREE.into(), asset("Assets/Tree.asset", tree()));
    let mut b = build(all);
    assert!(b.notes.is_empty(), "{:?}", b.notes);
    b.parameter("Outfit/Amount");
    for (amount, shrunk) in [(0.0, 0.0), (0.5, 30.0), (1.0, 60.0)] {
        let s = b.play(&[("Outfit/Amount", amount)]);
        let [_, weight] = b.weights(&s, "Body")[..] else {
            panic!("two shapes");
        };
        assert!((weight - shrunk).abs() < 1e-3, "{amount}: {weight}");
    }
}

#[test]
fn components_that_need_their_package_are_named() {
    const LEFT_OUT: [(Package, &str, &str); 6] = [
        (
            Package::ModularAvatar,
            "d1d979d3cedd4ddd969f414e2ea04fb8",
            "MMD Layer Control",
        ),
        (
            Package::ModularAvatar,
            "cd2b9ca1994e4dfcb0745960305b0b5f",
            "Native Facial Tracking",
        ),
        (
            Package::VrcFury,
            "2d4cd252f8c146639507ecd55bc2b48a",
            "Haptic Plug",
        ),
        (
            Package::VrcFury,
            "703106f8586c4f64b5aa39b6b4676684",
            "Haptic Socket",
        ),
        (
            Package::VrcFury,
            "f70fb861c8004cd4b5af94fd3fd7da0e",
            "Haptic Touch Receiver",
        ),
        (
            Package::VrcFury,
            "26089cfa1cdd4901ad7650f312669353",
            "Haptic Touch Sender",
        ),
    ];
    // One of them fails when it has neither this nor a mesh to measure.
    const SIZE: &str = "  autoLength: 0\n  length: 0.1\n  autoRadius: 0\n  radius: 0.1\n";
    for (package, script, name) in LEFT_OUT {
        let mut p = Prefab::avatar();
        let n = p.add("Outfit", Some(1), [0.0; 3]);
        p.tool(n, script, SIZE);
        let b = build(assets(PREFAB, &p));
        if is_real(package) {
            assert!(b.notes.is_empty(), "{name}: {:?}", b.notes);
            continue;
        }
        let [note] = &b.notes[..] else {
            panic!("{name}: {:?}", b.notes);
        };
        assert!(note.contains(name), "{note}");
        assert!(note.contains(package.id()), "{note}");
    }
}
