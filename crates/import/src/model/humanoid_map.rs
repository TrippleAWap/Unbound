//! Finding the human bones of a skeleton by its bones' names and places.

use super::Model;
use super::settings::HumanBone;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

/// A bone's name taken apart.
struct Name {
    words: Vec<String>,
    /// The words without their side, run together.
    core: String,
    side: Option<Side>,
}

/// Bones that follow or steer the real ones.
const HELPERS: &[&str] = &[
    "twist", "roll", "ik", "pole", "target", "ctrl", "control", "helper", "end", "nub", "tip",
    "dummy", "offset", "phys", "collider",
];

const HIPS: &[&str] = &["hips", "hip", "pelvis", "下半身", "センター"];
const NECK: &[&str] = &["neck", "首"];
const HEAD: &[&str] = &["head", "頭"];
const JAW: &[&str] = &["jaw", "あご"];
const EYE: &[&str] = &["eye", "eyeball", "faceeye", "目"];
const SHOULDER: &[&str] = &["shoulder", "clavicle", "collar", "collarbone", "肩"];
const UPPER_ARM: &[&str] = &["upperarm", "uparm", "uarm", "arm", "腕"];
const LOWER_ARM: &[&str] = &["lowerarm", "forearm", "loarm", "elbow", "ひじ", "肘"];
const HAND: &[&str] = &["hand", "wrist", "手首"];
const UPPER_LEG: &[&str] = &["upperleg", "upleg", "thigh", "uleg", "足"];
const LOWER_LEG: &[&str] = &["lowerleg", "loleg", "calf", "shin", "knee", "ひざ", "膝"];
/// The thigh, unless another bone is called that; the shin then.
const LEG: &[&str] = &["leg"];
const FOOT: &[&str] = &["foot", "ankle", "足首"];
const TOES: &[&str] = &["toe", "toes", "toebase", "ball", "つま先"];
const FINGERS: [(&str, &[&str]); 5] = [
    ("Thumb", &["thumb", "親指"]),
    ("Index", &["index", "pointer", "人指", "人差指"]),
    ("Middle", &["middle", "中指"]),
    ("Ring", &["ring", "薬指"]),
    ("Little", &["little", "pinky", "pinkie", "小指"]),
];

fn take_apart(name: &str) -> Name {
    let local = name.rsplit(':').next().unwrap_or(name);
    let mut words: Vec<String> = Vec::new();
    let mut previous = ' ';
    for c in local.chars() {
        let continues = c.is_alphabetic()
            && previous.is_alphabetic()
            && !(c.is_uppercase() && previous.is_lowercase())
            && !matches!(previous, '左' | '右');
        if c.is_alphabetic() {
            if !continues {
                words.push(String::new());
            }
            let word = words.last_mut().expect("pushed above");
            word.extend(c.to_lowercase());
        }
        previous = c;
    }
    let side_of = |w: &str| match w {
        "l" | "left" | "左" => Some(Side::Left),
        "r" | "right" | "右" => Some(Side::Right),
        _ => None,
    };
    let mut side = words.iter().find_map(|w| side_of(w));
    if side.is_none() {
        // `leftarm`, all in lower case.
        for (prefix, s) in [("left", Side::Left), ("right", Side::Right)] {
            for w in &mut words {
                if let Some(rest) = w.strip_prefix(prefix) {
                    side = Some(s);
                    *w = rest.to_owned();
                }
            }
        }
    }
    let core = words.iter().filter(|w| side_of(w).is_none());
    Name {
        core: core.map(String::as_str).collect(),
        side,
        words,
    }
}

impl Name {
    fn is_helper(&self) -> bool {
        self.words.iter().any(|w| HELPERS.contains(&w.as_str()))
    }

    /// Whether the name, less a rig's prefix (`Bip001 `, `J_Bip_`), is one of `names`.
    fn is(&self, names: &[&str]) -> bool {
        !self.is_helper()
            && names.iter().any(|n| {
                self.core == *n
                    || self.words.last().is_some_and(|w| w == n)
                    || (n.len() > 4 && self.core.ends_with(n))
            })
    }

    fn mentions(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.core.contains(n))
    }
}

struct Finder<'a> {
    model: &'a Model,
    names: Vec<Name>,
}

impl Finder<'_> {
    fn is_below(&self, mut node: usize, ancestor: usize) -> bool {
        while let Some(p) = self.model.nodes[node].parent {
            if p == ancestor {
                return true;
            }
            node = p;
        }
        false
    }

    /// The first node below `above` called one of `names`; parents come before children, so
    /// this is the topmost of its branch.
    fn find(&self, names: &[&str], side: Option<Side>, above: Option<usize>) -> Option<usize> {
        (1..self.names.len()).find(|&i| {
            self.names[i].side == side
                && self.names[i].is(names)
                && above.is_none_or(|a| self.is_below(i, a))
        })
    }

    /// The nodes strictly between `top` and `bottom`, from the top.
    fn between(&self, top: usize, bottom: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = self.model.nodes[bottom].parent;
        while let Some(n) = at.filter(|&n| n != top) {
            out.push(n);
            at = self.model.nodes[n].parent;
        }
        out.reverse();
        out
    }

    fn finger(&self, hand: usize, names: &[&str]) -> Vec<usize> {
        let all = (hand + 1..self.names.len()).filter(|&i| self.is_below(i, hand));
        let first = all.clone().find(|&i| {
            let n = &self.names[i];
            n.mentions(names) && !n.is_helper() && !n.mentions(&["metacarpal"])
        });
        let mut out: Vec<usize> = first.into_iter().collect();
        while let Some(&last) = out.last()
            && out.len() < 3
        {
            let children = &self.model.nodes[last].children;
            let next = children.iter().find(|&&c| !self.names[c].is_helper());
            match next {
                Some(&c) => out.push(c),
                None => break,
            }
        }
        out
    }
}

/// The human bones of a model, or what is missing.
pub fn find_bones(model: &Model) -> Result<Vec<HumanBone>, String> {
    let names = model.nodes.iter().map(|n| take_apart(&n.name)).collect();
    let f = Finder { model, names };
    let mut found: Vec<(String, usize)> = Vec::new();
    let need = |what: &str, n: Option<usize>| n.ok_or_else(|| format!("no bone for {what}"));
    let sides = [(Side::Left, "Left"), (Side::Right, "Right")];

    let left_thigh = f
        .find(UPPER_LEG, Some(Side::Left), None)
        .or_else(|| f.find(LEG, Some(Side::Left), None));
    let named_hips = f
        .find(HIPS, None, None)
        .filter(|&h| left_thigh.is_none_or(|l| f.is_below(l, h)));
    let hips = named_hips.or_else(|| left_thigh.and_then(|l| model.nodes[l].parent));
    let hips = need("Hips", hips)?;
    found.push(("Hips".into(), hips));

    let head = need("Head", f.find(HEAD, None, Some(hips)))?;
    let neck = f
        .find(NECK, None, Some(hips))
        .filter(|&n| f.is_below(head, n));
    let spine = f.between(hips, neck.unwrap_or(head));
    let torso = ["Spine", "Chest", "UpperChest"];
    if spine.is_empty() {
        return Err("no bone for Spine".into());
    }
    found.extend(torso.iter().zip(&spine).map(|(b, n)| ((*b).to_owned(), *n)));
    found.extend(neck.map(|n| ("Neck".to_owned(), n)));
    found.push(("Head".into(), head));
    found.extend(f.find(JAW, None, Some(head)).map(|n| ("Jaw".to_owned(), n)));

    for (side, label) in sides {
        let s = Some(side);
        let mut add = |bone: &str, node: usize| found.push((format!("{label}{bone}"), node));
        if let Some(n) = f.find(EYE, s, Some(head)) {
            add("Eye", n);
        }

        let elbow = need("LowerArm", f.find(LOWER_ARM, s, Some(hips)))?;
        let mut arms = f.between(hips, elbow).into_iter().rev();
        let upper = arms.clone().find(|&n| f.names[n].is(UPPER_ARM));
        let upper = need("UpperArm", upper.or_else(|| arms.next()))?;
        let mut above = f.between(hips, upper).into_iter().rev();
        if let Some(n) = above.find(|&n| f.names[n].is(SHOULDER) && f.names[n].side == s) {
            add("Shoulder", n);
        }
        let hand = need("Hand", f.find(HAND, s, Some(elbow)))?;
        add("UpperArm", upper);
        add("LowerArm", elbow);
        add("Hand", hand);

        let foot = need("Foot", f.find(FOOT, s, Some(hips)))?;
        let mut legs = f.between(hips, foot).into_iter().rev();
        let is_leg = |n: &usize| f.names[*n].side == s && !f.names[*n].is_helper();
        let shin = legs
            .clone()
            .find(|n| is_leg(n) && f.names[*n].is(LOWER_LEG));
        let shin = need("LowerLeg", shin.or_else(|| legs.find(is_leg)))?;
        let thigh = f.between(hips, shin).into_iter().rev().find(is_leg);
        add("UpperLeg", need("UpperLeg", thigh)?);
        add("LowerLeg", shin);
        add("Foot", foot);
        if let Some(n) = f.find(TOES, s, Some(foot)) {
            add("Toes", n);
        }

        for (finger, names) in FINGERS {
            let joints = ["Proximal", "Intermediate", "Distal"];
            for (joint, node) in joints.iter().zip(f.finger(hand, names)) {
                add(&format!("{finger}{joint}"), node);
            }
        }
    }
    let bone = |(human, node): (String, usize)| HumanBone {
        human,
        bone: model.nodes[node].name.clone(),
        limit: None,
    };
    Ok(found.into_iter().map(bone).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Node;

    /// A skeleton from `name` and `parent` lines.
    fn skeleton(bones: &[(&str, &str)]) -> Model {
        let mut m = Model::default();
        m.nodes.push(Node::new("root", None));
        for (name, parent) in bones {
            let p = m.nodes.iter().position(|n| n.name == *parent).unwrap_or(0);
            let i = m.nodes.len();
            m.nodes.push(Node::new(*name, Some(p)));
            m.nodes[p].children.push(i);
        }
        m
    }

    fn found(m: &Model) -> Vec<(String, String)> {
        let bones = find_bones(m).unwrap();
        bones.into_iter().map(|b| (b.human, b.bone)).collect()
    }

    fn has(found: &[(String, String)], human: &str, bone: &str) {
        let got = found.iter().find(|f| f.0 == human).map(|f| f.1.as_str());
        assert_eq!(got, Some(bone), "{human}");
    }

    #[test]
    fn mixamo_names() {
        let mut bones = vec![
            ("mixamorig:Hips", ""),
            ("mixamorig:Spine", "mixamorig:Hips"),
            ("mixamorig:Spine1", "mixamorig:Spine"),
            ("mixamorig:Spine2", "mixamorig:Spine1"),
            ("mixamorig:Neck", "mixamorig:Spine2"),
            ("mixamorig:Head", "mixamorig:Neck"),
            ("mixamorig:HeadTop_End", "mixamorig:Head"),
        ];
        let names: Vec<String> = ["Left", "Right"]
            .iter()
            .flat_map(|s| {
                [
                    "Shoulder",
                    "Arm",
                    "ForeArm",
                    "Hand",
                    "HandIndex1",
                    "HandIndex2",
                    "HandIndex3",
                    "HandIndex4",
                    "UpLeg",
                    "Leg",
                    "Foot",
                    "ToeBase",
                ]
                .map(|b| format!("mixamorig:{s}{b}"))
            })
            .collect();
        for side in names.chunks(12) {
            for (i, n) in side.iter().enumerate() {
                let parent = match i {
                    0 => "mixamorig:Spine2",
                    8 => "mixamorig:Hips",
                    _ => &side[i - 1],
                };
                bones.push((n, parent));
            }
        }
        let f = found(&skeleton(&bones));
        has(&f, "UpperChest", "mixamorig:Spine2");
        has(&f, "Head", "mixamorig:Head");
        has(&f, "LeftUpperArm", "mixamorig:LeftArm");
        has(&f, "LeftUpperLeg", "mixamorig:LeftUpLeg");
        has(&f, "RightLowerLeg", "mixamorig:RightLeg");
        has(&f, "LeftIndexDistal", "mixamorig:LeftHandIndex3");
        has(&f, "RightToes", "mixamorig:RightToeBase");
        assert_eq!(f.len(), 6 + 2 * 11);
    }

    #[test]
    fn blender_names() {
        let f = found(&skeleton(&[
            ("Hips", ""),
            ("Spine", "Hips"),
            ("Chest", "Spine"),
            ("Neck", "Chest"),
            ("Head", "Neck"),
            ("Eye_L", "Head"),
            ("Eye_R", "Head"),
            ("Left shoulder", "Chest"),
            ("Left arm", "Left shoulder"),
            ("Left arm twist", "Left arm"),
            ("Left elbow", "Left arm"),
            ("Left wrist", "Left elbow"),
            ("Thumb0_L", "Left wrist"),
            ("Thumb1_L", "Thumb0_L"),
            ("Thumb2_L", "Thumb1_L"),
            ("Right shoulder", "Chest"),
            ("Right arm", "Right shoulder"),
            ("Right elbow", "Right arm"),
            ("Right wrist", "Right elbow"),
            ("Left leg", "Hips"),
            ("Left knee", "Left leg"),
            ("Left ankle", "Left knee"),
            ("Left toe", "Left ankle"),
            ("Right leg", "Hips"),
            ("Right knee", "Right leg"),
            ("Right ankle", "Right knee"),
        ]));
        has(&f, "Chest", "Chest");
        has(&f, "LeftEye", "Eye_L");
        has(&f, "LeftUpperArm", "Left arm");
        has(&f, "LeftHand", "Left wrist");
        has(&f, "LeftThumbDistal", "Thumb2_L");
        has(&f, "RightUpperLeg", "Right leg");
        has(&f, "LeftLowerLeg", "Left knee");
        has(&f, "LeftToes", "Left toe");
    }

    #[test]
    fn says_what_is_missing() {
        let m = skeleton(&[("Hips", ""), ("Spine", "Hips")]);
        assert_eq!(find_bones(&m).unwrap_err(), "no bone for Head");
    }
}
