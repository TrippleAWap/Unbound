//! Avatar assets (class 90) for models: the skeleton and, for humanoids, Mecanim's human
//! skeleton with each bone's muscle frame, as Unity's importer computes them.
//!
//! The rules come from comparing avatars Unity 6000.0.67f1 built (`examples/model_check.rs`):
//! a muscle frame's x runs along the bone in the T-pose, z is the axis the bone mainly bends
//! around, and the frame at rest is turned from there toward the middle of the muscle's range.

use std::collections::HashMap;

use super::humanoid_map::find_bones;
use super::settings::{HumanDescription, MuscleRange};
use super::{Model, Transform, crc32};
use crate::body::{body_frame, mass_center, mat_to_quat};
use crate::humanoid::{BONE_NAMES, bone_index};
use crate::math::{Quat, Vec3, cross, dot, normalize, qconj, qmul, qnorm, qrotate, scale, sub};
use crate::yaml::Node as Yaml;
use crate::yaml_edit::{flag, float, map_of, packed, text, vector};

const FORWARD: Vec3 = [0.0, 0.0, 1.0];
const RIGHT: Vec3 = [1.0, 0.0, 0.0];
const LEFT: Vec3 = [-1.0, 0.0, 0.0];
const UP: Vec3 = [0.0, 1.0, 0.0];
const DOWN: Vec3 = [0.0, -1.0, 0.0];

/// Body bones; each hand's fingers follow them in [`BONE_NAMES`].
const BODY_BONES: usize = 25;
const HAND_BONES: usize = 15;

/// Mecanim's share of the body's weight per body bone.
const MASSES: [f32; BODY_BONES] = {
    const TOTAL: f32 = 82.5;
    [
        12.0 / TOTAL,
        10.0 / TOTAL,
        10.0 / TOTAL,
        4.0 / TOTAL,
        4.0 / TOTAL,
        0.8 / TOTAL,
        0.8 / TOTAL,
        2.5 / TOTAL,
        12.0 / TOTAL,
        12.0 / TOTAL,
        1.0 / TOTAL,
        4.0 / TOTAL,
        0.5 / TOTAL,
        0.5 / TOTAL,
        2.0 / TOTAL,
        2.0 / TOTAL,
        1.5 / TOTAL,
        1.5 / TOTAL,
        0.5 / TOTAL,
        0.5 / TOTAL,
        0.2 / TOTAL,
        0.2 / TOTAL,
        0.0,
        0.0,
        0.0,
    ]
};

/// The body bone that carries on where bone `i` ends or, when that one is missing, above it.
fn parent_bone(i: usize) -> Option<usize> {
    Some(match i {
        0 => return None,
        1 | 2 | 7 => 0,
        3..=6 | 16..=19 => i - 2,
        8..=11 => i - 1,
        12 | 13 => 9,
        14 | 15 => i - 2,
        20 | 21 => i - 15,
        22..=24 => 11,
        _ if (i - BODY_BONES).is_multiple_of(3) => 18 + (i - BODY_BONES) / HAND_BONES,
        _ => i - 1,
    })
}

/// The bone the muscle frame of bone `i` points at.
fn next_bone(i: usize) -> Option<usize> {
    Some(match i {
        0 => 7,
        1..=4 | 12..=17 => i + 2,
        7..=10 => i + 1,
        _ if i >= BODY_BONES && (i - BODY_BONES) % 3 < 2 => i + 1,
        _ => return None,
    })
}

/// How one bone moves.
struct Muscle {
    /// The way the bone points in the ideal T-pose.
    along: Vec3,
    /// What it mainly bends around (the frame's z).
    around: Vec3,
    /// Tangents of half the angles, around y and z, from the T-pose to the middle of the range.
    middle: [f32; 2],
    signs: Vec3,
    /// Degrees.
    min: Vec3,
    max: Vec3,
}

fn muscle(bone: usize) -> Muscle {
    let name = BONE_NAMES[bone];
    let is_left = name.starts_with("Left");
    let part = name.strip_prefix(if is_left { "Left" } else { "Right" });
    let (outward, side) = if is_left { (LEFT, 1.0) } else { (RIGHT, -1.0) };
    let limits = |min: Vec3, max: Vec3| (min, max);
    let even = |v: Vec3| (scale(v, -1.0), v);
    let (along, around, middle, signs, (min, max)) = match part.unwrap_or(name) {
        "UpperLeg" => (
            DOWN,
            RIGHT,
            [0.0, -0.268],
            [side, side, 1.0],
            limits([-60.0, -60.0, -90.0], [60.0, 60.0, 50.0]),
        ),
        "LowerLeg" => (
            DOWN,
            RIGHT,
            [0.0, 0.839],
            [side, 1.0, -1.0],
            even([90.0, 0.0, 80.0]),
        ),
        "Foot" => (
            DOWN,
            RIGHT,
            [0.0; 2],
            [1.0, side, 1.0],
            even([0.0, 30.0, 50.0]),
        ),
        "Toes" => (FORWARD, RIGHT, [0.0; 2], [1.0; 3], even([0.0, 0.0, 50.0])),
        "Shoulder" => (
            outward,
            FORWARD,
            [0.0; 2],
            [1.0, 1.0, -side],
            limits([0.0, -15.0, -15.0], [0.0, 15.0, 30.0]),
        ),
        "UpperArm" => (
            outward,
            FORWARD,
            [-0.268, 0.364 * side],
            [side, 1.0, -side],
            limits([-90.0, -100.0, -60.0], [90.0, 100.0, 100.0]),
        ),
        "LowerArm" => (
            outward,
            UP,
            [0.0, 0.839 * side],
            [side, 1.0, -side],
            even([90.0, 0.0, 80.0]),
        ),
        "Hand" => (
            outward,
            FORWARD,
            [0.0; 2],
            [1.0, 1.0, -side],
            even([0.0, 40.0, 80.0]),
        ),
        "Eye" => (
            FORWARD,
            RIGHT,
            [0.0; 2],
            [1.0, side, -1.0],
            limits([0.0, -20.0, -10.0], [0.0, 20.0, 15.0]),
        ),
        "Jaw" => (
            FORWARD,
            RIGHT,
            [0.0, 0.09],
            [1.0, 1.0, -1.0],
            even([0.0, 10.0, 10.0]),
        ),
        "ThumbProximal" => (
            outward,
            UP,
            [0.125, 0.125 * side],
            [-side, -1.0, side],
            even([0.0, 25.0, 20.0]),
        ),
        "ThumbIntermediate" | "ThumbDistal" => (
            outward,
            UP,
            [0.0, -0.2 * side],
            [-side, 1.0, side],
            limits([0.0, 0.0, -40.0], [0.0, 0.0, 35.0]),
        ),
        finger if finger.ends_with("Proximal") => {
            let (spread, range) = match finger {
                "IndexProximal" => (-0.08, 20.0),
                "MiddleProximal" => (-0.04, 7.5),
                "RingProximal" => (0.04, 7.5),
                _ => (0.08, 20.0),
            };
            let spread_sign = if spread < 0.0 { -1.0 } else { 1.0 };
            (
                outward,
                FORWARD,
                [spread, 0.3 * side],
                [-side, spread_sign, -side],
                even([0.0, range, 50.0]),
            )
        }
        finger if finger.ends_with("Intermediate") || finger.ends_with("Distal") => (
            outward,
            FORWARD,
            [0.0, 0.33 * side],
            [-side, 1.0, -side],
            even([0.0, 0.0, 45.0]),
        ),
        "UpperChest" => (UP, LEFT, [0.0; 2], [1.0; 3], even([20.0; 3])),
        _ => (UP, LEFT, [0.0; 2], [1.0; 3], even([40.0; 3])),
    };
    Muscle {
        along,
        around,
        middle,
        signs,
        min,
        max,
    }
}

/// Bones whose muscle frame ignores where the bone really points.
fn points_ideally(bone: usize) -> bool {
    matches!(
        BONE_NAMES[bone],
        "Head"
            | "LeftFoot"
            | "RightFoot"
            | "LeftToes"
            | "RightToes"
            | "LeftEye"
            | "RightEye"
            | "Jaw"
    )
}

/// Length of bones without anything to measure to.
const DEFAULT_LENGTH: f32 = 0.1;

/// The human bones of a model posed in its T-pose.
struct Body<'a> {
    model: &'a Model,
    /// The node of each bone in [`BONE_NAMES`].
    nodes: Vec<Option<usize>>,
    /// The T-pose, relative to the root.
    posed: Vec<Transform>,
}

impl Body<'_> {
    fn position(&self, bone: usize) -> Option<Vec3> {
        Some(self.posed[self.nodes[bone]?].position)
    }

    fn next(&self, bone: usize) -> Option<Vec3> {
        let mut at = next_bone(bone);
        while let Some(b) = at {
            if let Some(p) = self.position(b) {
                return Some(p);
            }
            at = next_bone(b);
        }
        None
    }

    fn above(&self, bone: usize) -> Option<usize> {
        let mut at = parent_bone(bone);
        while let Some(b) = at.filter(|&b| self.nodes[b].is_none()) {
            at = parent_bone(b);
        }
        at
    }

    /// The bone's length and direction in the T-pose.
    fn extent(&self, bone: usize) -> (f32, Vec3) {
        let m = muscle(bone);
        let Some(here) = self.position(bone) else {
            return (DEFAULT_LENGTH, m.along);
        };
        let length = |v: Vec3| dot(v, v).sqrt();
        if !points_ideally(bone)
            && let Some(next) = self.next(bone)
        {
            let v = sub(next, here);
            let l = length(v);
            return (l, if l > 0.0 { normalize(v) } else { m.along });
        }
        let above = self.above(bone);
        let from_above = above.and_then(|a| Some(length(sub(here, self.position(a)?))));
        let from_above = from_above.unwrap_or(DEFAULT_LENGTH);
        match BONE_NAMES[bone] {
            "LeftFoot" | "RightFoot" => (here[1], m.along),
            "LeftToes" | "RightToes" => (from_above * 0.25, m.along),
            "Head" => (from_above, m.along),
            "LeftEye" | "RightEye" | "Jaw" => (DEFAULT_LENGTH, m.along),
            name => {
                let share = if name.ends_with("Hand") { 0.25 } else { 0.5625 };
                let along = above.map_or(m.along, |a| self.extent(a).1);
                (from_above * share, along)
            }
        }
    }

    fn axes(&self, bone: usize, limit: Option<&MuscleRange>) -> Yaml {
        let m = muscle(bone);
        let (length, along) = self.extent(bone);
        let frame = |along: Vec3, around: Vec3| -> Quat {
            let y = normalize(cross(around, along));
            mat_to_quat(along, y, cross(along, y))
        };
        let rest = frame(along, m.around);
        let ideal = mat_to_quat(m.along, cross(m.around, m.along), m.around);
        let [y, z] = m.middle;
        let bend = qnorm([0.0, y, z, 1.0]);
        let to_middle = qmul(qmul(ideal, bend), qconj(ideal));
        let middle = frame(qrotate(to_middle, along), qrotate(to_middle, m.around));

        let node = self.nodes[bone].expect("only mapped bones have axes");
        // The hips turn relative to the whole model, whatever they hang from.
        let parent = match bone {
            0 => 0,
            _ => self.model.nodes[node].parent.unwrap_or(0),
        };
        let local = |to: usize, q: Quat| qmul(qconj(self.posed[to].rotation), q);
        let (min, max) = limit.map_or((m.min, m.max), |l| (l.min, l.max));
        axes_yaml(
            local(parent, middle),
            local(node, rest),
            m.signs,
            [min, max].map(|v| v.map(f32::to_radians)),
            length,
        )
    }
}

fn axes_yaml(pre: Quat, post: Quat, signs: Vec3, limits: [Vec3; 2], length: f32) -> Yaml {
    /// Mecanim's composition of the three muscles: swing in y and z, then roll.
    const ZY_ROLL: u32 = 1;
    map_of([
        ("m_PreQ", vector(&pre)),
        ("m_PostQ", vector(&post)),
        ("m_Sgn", vector(&signs)),
        (
            "m_Limit",
            map_of([("m_Min", vector(&limits[0])), ("m_Max", vector(&limits[1]))]),
        ),
        ("m_Length", float(length)),
        ("m_Type", text(ZY_ROLL)),
    ])
}

/// The description a model gets when its settings leave the mapping to Unity.
pub fn describe(model: &Model) -> Result<HumanDescription, String> {
    Ok(HumanDescription {
        bones: find_bones(model)?,
        ..HumanDescription::default()
    })
}

/// Where a bone should point in the T-pose and how far from there it may, in degrees.
fn ideal_direction(bone: usize) -> Option<(Vec3, f32)> {
    let along = muscle(bone).along;
    let degrees = match BONE_NAMES[bone] {
        "Spine" | "Chest" | "UpperChest" | "Neck" => 30.0,
        "LeftUpperLeg" | "RightUpperLeg" => 15.0,
        "LeftLowerLeg" | "RightLowerLeg" | "LeftShoulder" | "RightShoulder" => 20.0,
        "LeftUpperArm" | "RightUpperArm" | "LeftLowerArm" | "RightLowerArm" => 5.0,
        name if name.contains("Thumb") => {
            return Some((normalize([along[0], 0.0, 1.0]), 8.5));
        }
        _ if bone >= BODY_BONES => 10.0,
        _ => return None,
    };
    Some((along, degrees))
}

/// Turns the bones of a pose that stray too far from the T-pose back into it.
fn straighten(body: &mut Body, locals: &mut [Transform]) {
    // Parents first: turning one moves the ones below it.
    let mut order: Vec<(usize, usize)> = (0..BONE_NAMES.len())
        .filter_map(|b| Some((body.nodes[b]?, b)))
        .collect();
    order.sort_unstable();
    for (node, bone) in order {
        let (Some((ideal, degrees)), Some(here), Some(next)) =
            (ideal_direction(bone), body.position(bone), body.next(bone))
        else {
            continue;
        };
        let along = normalize(sub(next, here));
        let angle = dot(along, ideal).clamp(-1.0, 1.0).acos();
        let excess = angle - degrees.to_radians();
        if excess <= 0.0 {
            continue;
        }
        let axis = match normalize(cross(along, ideal)) {
            [0.0, 0.0, 0.0] => FORWARD,
            axis => axis,
        };
        let (sin, cos) = (excess * 0.5).sin_cos();
        let turn = [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos];
        let parent = body.model.nodes[node].parent.unwrap_or(0);
        let turned = qmul(turn, body.posed[node].rotation);
        locals[node].rotation = qmul(qconj(body.posed[parent].rotation), turned);
        body.posed = body.model.from_root(locals);
    }
}

/// Everything of `m_Avatar` that describes the human.
struct Human {
    yaml: Yaml,
    /// The human skeleton's nodes.
    nodes: Vec<usize>,
}

/// A description with its bones found among a model's nodes.
pub(super) struct Rig<'a> {
    pub description: &'a HumanDescription,
    /// The node of each bone in [`BONE_NAMES`].
    pub nodes: Vec<Option<usize>>,
    /// Limits of the bones that don't have the default ones.
    pub limits: Vec<Option<MuscleRange>>,
    /// The T-pose; `None` takes the bind pose and straightens it.
    pub t_pose: Option<Vec<Transform>>,
}

/// The Avatar object of a model. `human`: how it maps to a human; `None` for a generic rig.
pub fn build(model: &Model, human: Option<&HumanDescription>) -> Result<Yaml, String> {
    let rig = human.map(|h| find_rig(model, h)).transpose()?;
    let mut avatar = build_rigged(model, rig)?;
    if let Some(human) = human {
        avatar.set("m_HumanDescription", description_yaml(model, human));
    }
    Ok(avatar)
}

/// The description as Unity keeps it in the avatar, for tools to change and build again.
fn description_yaml(model: &Model, human: &HumanDescription) -> Yaml {
    let bones = human.bones.iter().map(|b| {
        let limit = b.limit.unwrap_or(MuscleRange {
            min: [0.0; 3],
            max: [0.0; 3],
            center: [0.0; 3],
        });
        let limit = map_of([
            ("m_Min", vector(&limit.min)),
            ("m_Max", vector(&limit.max)),
            ("m_Value", vector(&limit.center)),
            ("m_Length", float(0.0)),
            ("m_Modified", flag(b.limit.is_some())),
        ]);
        map_of([
            ("m_BoneName", text(&b.bone)),
            ("m_HumanName", text(&b.human)),
            ("m_Limit", limit),
        ])
    });
    let parents: HashMap<&str, &str> = (model.nodes.iter())
        .filter_map(|n| Some((n.name.as_str(), model.nodes[n.parent?].name.as_str())))
        .collect();
    let bone = |name: &str, t: &Transform| {
        map_of([
            ("m_Name", text(name)),
            ("m_ParentName", text(parents.get(name).unwrap_or(&""))),
            ("m_Position", vector(&t.position)),
            ("m_Rotation", vector(&t.rotation)),
            ("m_Scale", vector(&t.scale)),
        ])
    };
    let skeleton: Vec<Yaml> = if human.skeleton.is_empty() {
        let nodes = model.nodes.iter();
        nodes.map(|n| bone(&n.name, &n.local)).collect()
    } else {
        let given = human.skeleton.iter();
        given
            .map(|b| {
                let pose = Transform {
                    position: b.position,
                    rotation: b.rotation,
                    scale: b.scale,
                };
                bone(&b.name, &pose)
            })
            .collect()
    };
    map_of([
        ("serializedVersion", text(3)),
        ("m_Human", Yaml::Seq(bones.collect())),
        ("m_Skeleton", Yaml::Seq(skeleton)),
        ("m_ArmTwist", float(human.arm_twist)),
        ("m_ForeArmTwist", float(human.forearm_twist)),
        ("m_UpperLegTwist", float(human.upper_leg_twist)),
        ("m_LegTwist", float(human.leg_twist)),
        ("m_ArmStretch", float(human.arm_stretch)),
        ("m_LegStretch", float(human.leg_stretch)),
        ("m_FeetSpacing", float(human.feet_spacing)),
        ("m_GlobalScale", float(1.0)),
        ("m_RootMotionBoneName", text("")),
        ("m_HasTranslationDoF", flag(human.translations)),
        ("m_HasExtraRoot", flag(false)),
        ("m_SkeletonHasParents", flag(true)),
    ])
}

pub(super) fn build_rigged(model: &Model, rig: Option<Rig<'_>>) -> Result<Yaml, String> {
    let paths: Vec<String> = (0..model.nodes.len()).map(|n| model.path(n)).collect();
    let hashes: Vec<u32> = paths.iter().map(|p| crc32(p)).collect();
    let mut rest: Vec<Transform> = model.nodes.iter().map(|n| n.local).collect();
    rest[0] = Transform::IDENTITY;
    let mut pose = rest.clone();
    let described = rig
        .map(|r| build_human(model, r, &hashes, &mut pose))
        .transpose()?;
    let Human { yaml: human, nodes } = described.unwrap_or_else(|| Human {
        yaml: empty_human(),
        nodes: Vec::new(),
    });
    let mut reverse = vec![u32::MAX; model.nodes.len()];
    for (i, &n) in nodes.iter().enumerate() {
        reverse[n] = i as u32;
    }
    if nodes.is_empty() {
        reverse.clear();
    }
    let names = model.nodes.iter().enumerate().map(|(i, n)| match i {
        0 => 0,
        _ => crc32(&n.name),
    });
    let parents: Vec<Option<usize>> = model.nodes.iter().map(|n| n.parent).collect();
    let no_axes = |_: usize| None;
    let size = 744 + 116 * paths.len() + (68 + 96) * nodes.len();
    let index: Vec<u32> = nodes.iter().map(|&n| n as u32).collect();
    let avatar = map_of([
        ("serializedVersion", text(3)),
        (
            "m_AvatarSkeleton",
            data(skeleton_yaml(&parents, &hashes, no_axes, Vec::new())),
        ),
        ("m_AvatarSkeletonPose", data(pose_yaml(&pose))),
        ("m_DefaultPose", data(pose_yaml(&rest))),
        ("m_SkeletonNameIDArray", packed(names)),
        ("m_Human", data(human)),
        ("m_HumanSkeletonIndexArray", packed(index)),
        ("m_HumanSkeletonReverseIndexArray", packed(reverse)),
        ("m_RootMotionBoneIndex", text(-1)),
        ("m_RootMotionBoneX", transform_yaml(&Transform::IDENTITY)),
        (
            "m_RootMotionSkeleton",
            data(skeleton_yaml(&[], &[], no_axes, Vec::new())),
        ),
        ("m_RootMotionSkeletonPose", data(pose_yaml(&[]))),
        ("m_RootMotionSkeletonIndexArray", packed([])),
    ]);
    let names = hashes.iter().zip(&paths);
    Ok(map_of([
        ("m_ObjectHideFlags", text(0)),
        ("m_Name", text(format!("{}Avatar", model.nodes[0].name))),
        ("m_AvatarSize", text(size)),
        ("m_Avatar", avatar),
        (
            "m_TOS",
            Yaml::Map(names.map(|(h, p)| (h.to_string(), text(p))).collect()),
        ),
    ]))
}

fn find_rig<'a>(model: &Model, description: &'a HumanDescription) -> Result<Rig<'a>, String> {
    let by_name: HashMap<&str, usize> = {
        let named = model.nodes.iter().enumerate().skip(1).rev();
        named.map(|(i, n)| (n.name.as_str(), i)).collect()
    };
    let mut nodes = vec![None; BONE_NAMES.len()];
    let mut limits: Vec<Option<MuscleRange>> = vec![None; BONE_NAMES.len()];
    for b in &description.bones {
        let human = b.human.replace(' ', "");
        let Some(bone) = bone_index(&human) else {
            return Err(format!("unknown human bone {}", b.human));
        };
        nodes[bone] = by_name.get(b.bone.as_str()).copied();
        limits[bone].clone_from(&b.limit);
    }
    let is_optional = |name: &str| {
        ["Chest", "Neck", "Shoulder", "Toes", "Eye", "Jaw"]
            .iter()
            .any(|o| name.ends_with(o))
    };
    let body_names = BONE_NAMES.iter().zip(&nodes).take(BODY_BONES);
    for (name, node) in body_names {
        if node.is_none() && !is_optional(name) {
            return Err(format!("no bone for {name}"));
        }
    }
    let t_pose = (!description.skeleton.is_empty()).then(|| {
        let mut pose: Vec<Transform> = model.nodes.iter().map(|n| n.local).collect();
        pose[0] = Transform::IDENTITY;
        for b in description.skeleton.iter().skip(1) {
            if let Some(&n) = by_name.get(b.name.as_str()) {
                pose[n] = Transform {
                    position: b.position,
                    rotation: qnorm(b.rotation),
                    scale: b.scale,
                };
            }
        }
        pose
    });
    Ok(Rig {
        description,
        nodes,
        limits,
        t_pose,
    })
}

fn build_human(
    model: &Model,
    rig: Rig<'_>,
    hashes: &[u32],
    pose: &mut [Transform],
) -> Result<Human, String> {
    let Rig {
        description,
        nodes,
        limits,
        t_pose,
    } = rig;
    let is_guessed = t_pose.is_none();
    match t_pose {
        Some(t_pose) => pose.copy_from_slice(&t_pose),
        None => pose[1..].copy_from_slice(&model.bind_pose()[1..]),
    }
    let mut body = Body {
        model,
        nodes,
        posed: model.from_root(pose),
    };
    if is_guessed {
        straighten(&mut body, pose);
    }

    // The human skeleton: the bones, what lies between them, and what the hips hang from.
    let hips = body.nodes[0].ok_or("no bone for Hips")?;
    let top = model.nodes[hips].parent.unwrap_or(0);
    let mut included = vec![false; model.nodes.len()];
    included[top] = true;
    for &n in body.nodes.iter().flatten() {
        let mut at = Some(n);
        while let Some(n) = at.filter(|&n| !included[n]) {
            included[n] = true;
            at = model.nodes[n].parent;
        }
    }
    let skeleton: Vec<usize> = (0..model.nodes.len())
        .filter(|&n| {
            included[n] && (n == top || model.nodes[n].parent.is_some_and(|p| included[p]))
        })
        .collect();
    let index_of: HashMap<usize, usize> =
        skeleton.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    let bone_at: HashMap<usize, usize> = {
        let mapped = body.nodes.iter().enumerate();
        mapped.filter_map(|(b, n)| Some(((*n)?, b))).collect()
    };
    let axes = skeleton.iter().filter(|&&n| n != top);
    let axes: Vec<Yaml> = axes
        .map(|n| match bone_at.get(n) {
            Some(&b) => body.axes(b, limits[b].as_ref()),
            None => {
                let rest = Transform::IDENTITY.rotation;
                axes_yaml(rest, rest, [1.0; 3], [[0.0; 3]; 2], DEFAULT_LENGTH)
            }
        })
        .collect();
    let parents: Vec<Option<usize>> = skeleton
        .iter()
        .map(|&n| {
            model.nodes[n]
                .parent
                .and_then(|p| index_of.get(&p))
                .copied()
        })
        .collect();
    let ids: Vec<u32> = skeleton.iter().map(|&n| hashes[n]).collect();
    let local: Vec<Transform> = skeleton.iter().map(|&n| pose[n]).collect();

    let mut masses = MASSES;
    for i in (1..BODY_BONES).rev() {
        if body.nodes[i].is_none()
            && let Some(p) = parent_bone(i)
        {
            masses[p] += masses[i];
            masses[i] = 0.0;
        }
    }
    let position = |b: usize| body.position(b);
    let center = mass_center(&position, &masses).ok_or("the body has no weight")?;
    let root = Transform {
        position: center,
        rotation: body_frame(&position).ok_or("arms and legs are in one place")?,
        scale: [1.0; 3],
    };
    let bone_index: Vec<u32> = {
        let index = |n: &Option<usize>| n.map_or(u32::MAX, |n| index_of[&n] as u32);
        body.nodes.iter().map(index).collect()
    };
    let (body_index, hands) = bone_index.split_at(BODY_BONES);
    let (left, right) = hands.split_at(HAND_BONES);
    let has_hand = |h: &[u32]| h.iter().any(|&b| b != u32::MAX);
    let mut axes_id = 0;
    let numbered = |n: usize| {
        (n > 0).then(|| {
            axes_id += 1;
            axes_id - 1
        })
    };
    let yaml = map_of([
        ("serializedVersion", text(2)),
        ("m_RootX", transform_yaml(&root)),
        (
            "m_Skeleton",
            data(skeleton_yaml(&parents, &ids, numbered, axes)),
        ),
        ("m_SkeletonPose", data(pose_yaml(&local))),
        ("m_LeftHand", data(hand_yaml(left))),
        ("m_RightHand", data(hand_yaml(right))),
        ("m_HumanBoneIndex", packed(body_index.iter().copied())),
        (
            "m_HumanBoneMass",
            Yaml::Seq(masses.iter().map(|m| float(*m)).collect()),
        ),
        ("m_Scale", float(center[1])),
        ("m_ArmTwist", float(description.arm_twist)),
        ("m_ForeArmTwist", float(description.forearm_twist)),
        ("m_UpperLegTwist", float(description.upper_leg_twist)),
        ("m_LegTwist", float(description.leg_twist)),
        ("m_ArmStretch", float(description.arm_stretch)),
        ("m_LegStretch", float(description.leg_stretch)),
        ("m_FeetSpacing", float(description.feet_spacing)),
        ("m_HasLeftHand", flag(has_hand(left))),
        ("m_HasRightHand", flag(has_hand(right))),
        ("m_HasTDoF", flag(description.translations)),
    ]);
    Ok(Human {
        yaml,
        nodes: skeleton,
    })
}

fn empty_human() -> Yaml {
    map_of([
        ("serializedVersion", text(2)),
        ("m_RootX", transform_yaml(&Transform::IDENTITY)),
        (
            "m_Skeleton",
            data(skeleton_yaml(&[], &[], |_| None, Vec::new())),
        ),
        ("m_SkeletonPose", data(pose_yaml(&[]))),
        ("m_LeftHand", data(hand_yaml(&[]))),
        ("m_RightHand", data(hand_yaml(&[]))),
        ("m_HumanBoneIndex", packed([])),
        ("m_HumanBoneMass", Yaml::Seq(Vec::new())),
        ("m_Scale", float(1.0)),
    ])
}

fn data(v: Yaml) -> Yaml {
    map_of([("data", v)])
}

fn transform_yaml(t: &Transform) -> Yaml {
    map_of([
        ("t", vector(&t.position)),
        ("q", vector(&t.rotation)),
        ("s", vector(&t.scale)),
    ])
}

fn pose_yaml(pose: &[Transform]) -> Yaml {
    map_of([("m_X", Yaml::Seq(pose.iter().map(transform_yaml).collect()))])
}

fn hand_yaml(bones: &[u32]) -> Yaml {
    map_of([("m_HandBoneIndex", packed(bones.iter().copied()))])
}

fn skeleton_yaml(
    parents: &[Option<usize>],
    ids: &[u32],
    mut axes_of: impl FnMut(usize) -> Option<usize>,
    axes: Vec<Yaml>,
) -> Yaml {
    let or_none = |i: Option<usize>| i.map_or(-1, |i| i as i64);
    let nodes = parents.iter().enumerate().map(|(i, p)| {
        map_of([
            ("m_ParentId", text(or_none(*p))),
            ("m_AxesId", text(or_none(axes_of(i)))),
        ])
    });
    map_of([
        ("m_Node", Yaml::Seq(nodes.collect())),
        ("m_ID", packed(ids.iter().copied())),
        ("m_AxesArray", Yaml::Seq(axes)),
    ])
}
