//! The humanoid part of an Avatar asset (class 90): which transforms are human bones and
//! the per-bone axes Unity computed (`m_PreQ`, `m_PostQ`, signs, limits), which map muscle
//! values to local rotations.

use unity_assets::value::Value;

use crate::project::Project;

/// Bones in Mecanim's body order (`m_HumanBoneIndex`), then the 15 finger bones of each
/// hand (`m_HandBoneIndex`: thumb, index, middle, ring, little; proximal → distal).
pub const BONE_NAMES: [&str; 55] = [
    "Hips",
    "LeftUpperLeg",
    "RightUpperLeg",
    "LeftLowerLeg",
    "RightLowerLeg",
    "LeftFoot",
    "RightFoot",
    "Spine",
    "Chest",
    "UpperChest",
    "Neck",
    "Head",
    "LeftShoulder",
    "RightShoulder",
    "LeftUpperArm",
    "RightUpperArm",
    "LeftLowerArm",
    "RightLowerArm",
    "LeftHand",
    "RightHand",
    "LeftToes",
    "RightToes",
    "LeftEye",
    "RightEye",
    "Jaw",
    "LeftThumbProximal",
    "LeftThumbIntermediate",
    "LeftThumbDistal",
    "LeftIndexProximal",
    "LeftIndexIntermediate",
    "LeftIndexDistal",
    "LeftMiddleProximal",
    "LeftMiddleIntermediate",
    "LeftMiddleDistal",
    "LeftRingProximal",
    "LeftRingIntermediate",
    "LeftRingDistal",
    "LeftLittleProximal",
    "LeftLittleIntermediate",
    "LeftLittleDistal",
    "RightThumbProximal",
    "RightThumbIntermediate",
    "RightThumbDistal",
    "RightIndexProximal",
    "RightIndexIntermediate",
    "RightIndexDistal",
    "RightMiddleProximal",
    "RightMiddleIntermediate",
    "RightMiddleDistal",
    "RightRingProximal",
    "RightRingIntermediate",
    "RightRingDistal",
    "RightLittleProximal",
    "RightLittleIntermediate",
    "RightLittleDistal",
];

/// Index of a bone in [`BONE_NAMES`].
pub fn bone_index(name: &str) -> Option<usize> {
    BONE_NAMES.iter().position(|b| *b == name)
}

/// A bone's muscle frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axes {
    /// Pre-rotation (`[x, y, z, w]`).
    pub pre_q: [f32; 4],
    /// Post-rotation.
    pub post_q: [f32; 4],
    /// Per-axis sign.
    pub sgn: [f32; 3],
    /// Lower limits (radians).
    pub min: [f32; 3],
    /// Upper limits (radians).
    pub max: [f32; 3],
    /// `m_Length`: the bone's length; for the feet, Mecanim's foot bottom height
    /// (`Animator.leftFeetBottomHeight` reads it).
    pub length: f32,
    /// `m_Type`: how the three angles compose into a rotation (Mecanim's FromAxes):
    /// 0 plain half-angle tangents, 1 ZY-roll, 2 its mirror (roll-ZY), 3 Euler angles.
    pub kind: u32,
}

/// One human bone.
#[derive(Debug, Clone, PartialEq)]
pub struct HumanBone {
    /// Transform path relative to the Animator.
    pub path: String,
    /// Muscle frame (absent for bones without muscles, e.g. Hips).
    pub axes: Option<Axes>,
    /// Position in the avatar's T-pose (`m_SkeletonPose`), relative to the root.
    pub t_pose: [f32; 3],
    /// Local position in the Avatar's skeleton pose (`m_AvatarSkeletonPose`). Mecanim puts
    /// human bones back there whenever it poses the humanoid, even if the scene moved them.
    pub local_position: Option<[f32; 3]>,
}

/// A humanoid avatar definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Humanoid {
    /// Bones by [`BONE_NAMES`] index; `None` when the avatar doesn't map that bone.
    pub bones: Vec<Option<HumanBone>>,
    /// `m_Scale`: body positions in clips are multiplied by it.
    pub scale: f32,
    /// `m_RootX`: the body (center of mass) frame in the rest pose, relative to the root.
    pub root_t: [f32; 3],
    /// Rotation part of `m_RootX`.
    pub root_q: [f32; 4],
    /// `m_HumanBoneMass` for the 25 body bones (center of mass weights).
    pub masses: Vec<f32>,
    /// `m_ArmTwist`, `m_ForeArmTwist`, `m_UpperLegTwist`, `m_LegTwist`: the share of a limb
    /// bone's twist it keeps (the rest goes to its child).
    pub twist: [f32; 4],
    /// `m_LegStretch`: how far foot IK may stretch the legs (a fraction of their length).
    pub leg_stretch: f32,
}

fn f3(v: Option<&Value>) -> Option<[f32; 3]> {
    let v = v?;
    Some([
        v.get("x")?.as_f32()?,
        v.get("y")?.as_f32()?,
        v.get("z")?.as_f32()?,
    ])
}

fn f4(v: Option<&Value>) -> Option<[f32; 4]> {
    let v = v?;
    Some([
        v.get("x")?.as_f32()?,
        v.get("y")?.as_f32()?,
        v.get("z")?.as_f32()?,
        v.get("w")?.as_f32()?,
    ])
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

impl Humanoid {
    /// Reads the Avatar asset `guid`.
    pub fn load(project: &mut Project, guid: &str) -> Result<Humanoid, String> {
        let objects = project.objects(guid)?;
        let v = objects
            .iter()
            .find(|o| o.class_id == 90)
            .and_then(|o| o.value.as_ref())
            .ok_or("no Avatar in the asset")?;
        Self::from_value(v)
    }

    /// From an Avatar value.
    pub fn from_value(v: &Value) -> Result<Humanoid, String> {
        let avatar = v.get("m_Avatar").ok_or("m_Avatar missing")?;
        let human = avatar
            .path("m_Human.data")
            .ok_or("m_Human missing (not a humanoid avatar?)")?;
        let skel = human
            .path("m_Skeleton.data")
            .ok_or("human skeleton missing")?;
        let nodes = skel.get("m_Node").and_then(Value::as_array).unwrap_or(&[]);
        let ids = ints(skel.get("m_ID"));
        let axes: Vec<Axes> = skel
            .get("m_AxesArray")
            .and_then(Value::as_array)
            .unwrap_or(&[])
            .iter()
            .map(|a| {
                let lim = a.get("m_Limit");
                Some(Axes {
                    pre_q: f4(a.get("m_PreQ"))?,
                    post_q: f4(a.get("m_PostQ"))?,
                    sgn: f3(a.get("m_Sgn"))?,
                    min: f3(lim.and_then(|l| l.get("m_Min")))?,
                    max: f3(lim.and_then(|l| l.get("m_Max")))?,
                    length: a.get("m_Length").and_then(Value::as_f32).unwrap_or(0.0),
                    kind: a.get("m_Type").and_then(Value::as_i64).unwrap_or(1) as u32,
                })
            })
            .collect::<Option<_>>()
            .ok_or("malformed m_AxesArray")?;
        // T-pose: local transforms of the human skeleton's nodes, composed to root space.
        let xs = human
            .path("m_SkeletonPose.data")
            .and_then(|p| p.get("m_X"))
            .and_then(Value::as_array)
            .unwrap_or(&[]);
        let mut world: Vec<([f32; 3], [f32; 4])> = Vec::with_capacity(nodes.len());
        for (i, n) in nodes.iter().enumerate() {
            let x = xs.get(i);
            let t = f3(x.and_then(|x| x.get("t"))).unwrap_or([0.0; 3]);
            let q = f4(x.and_then(|x| x.get("q"))).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let parent = n
                .get("m_ParentId")
                .and_then(Value::as_i64)
                .and_then(|p| usize::try_from(p).ok())
                .filter(|&p| p < i);
            world.push(match parent {
                Some(p) => {
                    let (pp, pq) = world[p];
                    let r = rotate(pq, t);
                    ([pp[0] + r[0], pp[1] + r[1], pp[2] + r[2]], mul(pq, q))
                }
                None => (t, q),
            });
        }
        // The avatar skeleton (every transform) and its pose, by path hash.
        let avatar_ids = ints(
            avatar
                .path("m_AvatarSkeleton.data")
                .and_then(|d| d.get("m_ID")),
        );
        let avatar_xs = avatar
            .path("m_AvatarSkeletonPose.data")
            .and_then(|p| p.get("m_X"))
            .and_then(Value::as_array)
            .unwrap_or(&[]);
        let local_of = |hash: u32| -> Option<[f32; 3]> {
            let i = avatar_ids.iter().position(|&h| h as u32 == hash)?;
            f3(avatar_xs.get(i)?.get("t"))
        };
        // Path hash → path.
        let tos: Vec<(i64, String)> = v
            .get("m_TOS")
            .and_then(Value::as_pairs)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, p)| Some((k.as_i64()?, p.as_str()?.to_string())))
            .collect();
        let node_bone = |node: i64| -> Option<HumanBone> {
            let n = usize::try_from(node).ok()?;
            let id = *ids.get(n)?;
            // IDs are uint32 hashes; YAML stores them as their bytes, read back signed.
            let id = id as u32 as i64;
            let path = tos.iter().find(|(h, _)| *h as u32 as i64 == id)?.1.clone();
            let axes_id = nodes.get(n)?.get("m_AxesId")?.as_i64()?;
            Some(HumanBone {
                path,
                axes: usize::try_from(axes_id)
                    .ok()
                    .and_then(|i| axes.get(i).copied()),
                t_pose: world.get(n).map_or([0.0; 3], |w| w.0),
                local_position: local_of(id as u32),
            })
        };
        let mut bones: Vec<Option<HumanBone>> = ints(human.get("m_HumanBoneIndex"))
            .into_iter()
            .take(25)
            .map(node_bone)
            .collect();
        bones.resize(25, None);
        for hand in ["m_LeftHand", "m_RightHand"] {
            let idx = ints(human.path(&format!("{hand}.data.m_HandBoneIndex")));
            let mut h: Vec<Option<HumanBone>> = idx.into_iter().take(15).map(node_bone).collect();
            h.resize(15, None);
            bones.extend(h);
        }
        let root = human.get("m_RootX");
        Ok(Humanoid {
            bones,
            scale: human.get("m_Scale").and_then(Value::as_f32).unwrap_or(1.0),
            root_t: f3(root.and_then(|r| r.get("t"))).unwrap_or([0.0; 3]),
            root_q: f4(root.and_then(|r| r.get("q"))).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            masses: human
                .get("m_HumanBoneMass")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f32).collect())
                .unwrap_or_default(),
            twist: [
                "m_ArmTwist",
                "m_ForeArmTwist",
                "m_UpperLegTwist",
                "m_LegTwist",
            ]
            .map(|k| human.get(k).and_then(Value::as_f32).unwrap_or(0.5)),
            leg_stretch: human
                .get("m_LegStretch")
                .and_then(Value::as_f32)
                .unwrap_or(0.05),
        })
    }
}

fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let r = mul(mul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [r[0], r[1], r[2]]
}

/// Which bone and axis (0 = x twist, 1 = y, 2 = z) a muscle curve drives, by its clip
/// attribute name (`Spine Front-Back`, `LeftHand.Index.1 Stretched`, …).
pub fn muscle_target(name: &str) -> Option<(usize, usize)> {
    // Fingers: `<Side>Hand.<Finger>.<1|2|3> Stretched` and `<Side>Hand.<Finger>.Spread` in
    // clips; `<Side> <Finger> <1|2|3> Stretched` and `<Side> <Finger> Spread` in
    // `HumanTrait.MuscleName`.
    const FINGERS: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Little"];
    let trait_form = ["Left ", "Right "].iter().find_map(|side| {
        let rest = name.strip_prefix(side)?;
        let (finger, what) = rest.split_once(' ')?;
        FINGERS
            .contains(&finger)
            .then(|| (side.trim_end(), finger, what))
    });
    let clip_form = || {
        let (side, rest) = name
            .strip_prefix("LeftHand.")
            .map(|r| ("Left", r))
            .or_else(|| name.strip_prefix("RightHand.").map(|r| ("Right", r)))?;
        let (finger, what) = rest.split_once('.')?;
        Some((side, finger, what))
    };
    if let Some((side, finger, what)) = trait_form.or_else(clip_form) {
        let (joint, axis) = match what {
            "1 Stretched" => ("Proximal", 2),
            "2 Stretched" => ("Intermediate", 2),
            "3 Stretched" => ("Distal", 2),
            "Spread" => ("Proximal", 1),
            _ => return None,
        };
        return Some((bone_index(&format!("{side}{finger}{joint}"))?, axis));
    }
    let table: &[(&str, &str, usize)] = &[
        ("Spine Front-Back", "Spine", 2),
        ("Spine Left-Right", "Spine", 1),
        ("Spine Twist Left-Right", "Spine", 0),
        ("Chest Front-Back", "Chest", 2),
        ("Chest Left-Right", "Chest", 1),
        ("Chest Twist Left-Right", "Chest", 0),
        ("UpperChest Front-Back", "UpperChest", 2),
        ("UpperChest Left-Right", "UpperChest", 1),
        ("UpperChest Twist Left-Right", "UpperChest", 0),
        ("Neck Nod Down-Up", "Neck", 2),
        ("Neck Tilt Left-Right", "Neck", 1),
        ("Neck Turn Left-Right", "Neck", 0),
        ("Head Nod Down-Up", "Head", 2),
        ("Head Tilt Left-Right", "Head", 1),
        ("Head Turn Left-Right", "Head", 0),
        ("Left Eye Down-Up", "LeftEye", 2),
        ("Left Eye In-Out", "LeftEye", 1),
        ("Right Eye Down-Up", "RightEye", 2),
        ("Right Eye In-Out", "RightEye", 1),
        ("Jaw Close", "Jaw", 2),
        ("Jaw Left-Right", "Jaw", 1),
    ];
    if let Some((_, bone, axis)) = table.iter().find(|(m, _, _)| *m == name) {
        return Some((bone_index(bone)?, *axis));
    }
    // Limbs: `<Left|Right> <Part> <Motion>`.
    let (side, rest) = name
        .strip_prefix("Left ")
        .map(|r| ("Left", r))
        .or_else(|| name.strip_prefix("Right ").map(|r| ("Right", r)))?;
    let limbs: &[(&str, &str, usize)] = &[
        ("Upper Leg Front-Back", "UpperLeg", 2),
        ("Upper Leg In-Out", "UpperLeg", 1),
        ("Upper Leg Twist In-Out", "UpperLeg", 0),
        ("Lower Leg Stretch", "LowerLeg", 2),
        ("Lower Leg Twist In-Out", "LowerLeg", 0),
        ("Foot Up-Down", "Foot", 2),
        // The foot has no x (twist) range; Mecanim puts its twist on y.
        ("Foot Twist In-Out", "Foot", 1),
        ("Toes Up-Down", "Toes", 2),
        ("Shoulder Down-Up", "Shoulder", 2),
        ("Shoulder Front-Back", "Shoulder", 1),
        ("Arm Down-Up", "UpperArm", 2),
        ("Arm Front-Back", "UpperArm", 1),
        ("Arm Twist In-Out", "UpperArm", 0),
        ("Forearm Stretch", "LowerArm", 2),
        ("Forearm Twist In-Out", "LowerArm", 0),
        ("Hand Down-Up", "Hand", 2),
        ("Hand In-Out", "Hand", 1),
    ];
    let (_, part, axis) = limbs.iter().find(|(m, _, _)| *m == rest)?;
    Some((bone_index(&format!("{side}{part}"))?, *axis))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_muscle_names() {
        let b = |n| bone_index(n).unwrap();
        assert_eq!(muscle_target("Spine Front-Back"), Some((b("Spine"), 2)));
        assert_eq!(
            muscle_target("Left Arm Down-Up"),
            Some((b("LeftUpperArm"), 2))
        );
        assert_eq!(
            muscle_target("Right Forearm Stretch"),
            Some((b("RightLowerArm"), 2))
        );
        assert_eq!(
            muscle_target("LeftHand.Index.2 Stretched"),
            Some((b("LeftIndexIntermediate"), 2))
        );
        assert_eq!(
            muscle_target("RightHand.Thumb.Spread"),
            Some((b("RightThumbProximal"), 1))
        );
        assert_eq!(
            muscle_target("Left Index 2 Stretched"),
            Some((b("LeftIndexIntermediate"), 2))
        );
        assert_eq!(
            muscle_target("Right Thumb Spread"),
            Some((b("RightThumbProximal"), 1))
        );
        assert_eq!(muscle_target("Left Arm Twist In-Out").map(|x| x.1), Some(0));
        assert_eq!(muscle_target("RootT.x"), None);
    }
}
