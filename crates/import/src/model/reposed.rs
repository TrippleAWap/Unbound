//! Humanoid Avatar assets with some bones moved, as Unity's `AvatarBuilder` makes them for a
//! changed hierarchy.

use std::collections::HashMap;

use unity_assets::value::Value;

use super::avatar::{Rig, build_rigged};
use super::settings::{HumanDescription, MuscleRange};
use super::{Model, Node, Transform};
use crate::humanoid::{f3, f4, ints};
use crate::math::Vec3;
use crate::yaml::Node as Yaml;
use crate::yaml_edit::text;

/// Body bones, then both hands', as indices into the human skeleton.
const BONE_LISTS: [&str; 3] = [
    "m_HumanBoneIndex",
    "m_LeftHand.data.m_HandBoneIndex",
    "m_RightHand.data.m_HandBoneIndex",
];

/// The Avatar object `avatar` with the transforms at some paths at other local positions.
pub fn reposed(avatar: &Value, moved: &HashMap<String, Vec3>) -> Result<Yaml, String> {
    let constant = avatar.get("m_Avatar").ok_or("m_Avatar missing")?;
    let human = constant
        .path("m_Human.data")
        .ok_or("the avatar isn't humanoid")?;
    let paths = skeleton_paths(avatar, constant)?;
    let name = avatar.get("m_Name").and_then(Value::as_str).unwrap_or("");
    let parents = parents(constant.path("m_AvatarSkeleton.data"));
    if parents.len() != paths.len() {
        return Err("the avatar's skeleton is damaged".into());
    }
    let moved_pose = |field: &str| -> Result<Vec<Transform>, String> {
        let mut pose = pose(constant.path(field), paths.len())?;
        for (t, path) in pose.iter_mut().zip(&paths) {
            if let Some(&position) = moved.get(path) {
                t.position = position;
            }
        }
        Ok(pose)
    };
    let rest = moved_pose("m_DefaultPose.data")?;
    let mut model = Model::default();
    for ((path, parent), local) in paths.iter().zip(parents).zip(rest) {
        let mut node = Node::new(path.rsplit('/').next().unwrap_or(path), parent);
        node.local = local;
        let index = model.nodes.len();
        if let Some(p) = parent {
            model.nodes[p].children.push(index);
        }
        model.nodes.push(node);
    }

    let skeleton_nodes = ints(constant.get("m_HumanSkeletonIndexArray"));
    let mut nodes = Vec::new();
    let mut limits = Vec::new();
    for bone in BONE_LISTS.iter().flat_map(|list| ints(human.path(list))) {
        let in_human = usize::try_from(bone).ok();
        let node = in_human.and_then(|b| usize::try_from(*skeleton_nodes.get(b)?).ok());
        nodes.push(node.filter(|&n| n < paths.len()));
        limits.push(in_human.and_then(|b| limit(human, b)));
    }
    let number = |field: &str, default: f32| {
        let value = human.get(field).and_then(Value::as_f32);
        value.unwrap_or(default)
    };
    let usual = HumanDescription::default();
    let description = HumanDescription {
        arm_twist: number("m_ArmTwist", usual.arm_twist),
        forearm_twist: number("m_ForeArmTwist", usual.forearm_twist),
        upper_leg_twist: number("m_UpperLegTwist", usual.upper_leg_twist),
        leg_twist: number("m_LegTwist", usual.leg_twist),
        arm_stretch: number("m_ArmStretch", usual.arm_stretch),
        leg_stretch: number("m_LegStretch", usual.leg_stretch),
        feet_spacing: number("m_FeetSpacing", usual.feet_spacing),
        translations: is_set(human, "m_HasTDoF"),
        ..usual
    };
    let rig = Rig {
        description: &description,
        nodes,
        limits,
        t_pose: Some(moved_pose("m_AvatarSkeletonPose.data")?),
    };
    let mut out = build_rigged(&model, Some(rig))?;
    out.set("m_Name", text(name));
    Ok(out)
}

fn is_set(human: &Value, field: &str) -> bool {
    human.get(field).and_then(Value::as_i64).unwrap_or(0) != 0
}

/// The path of each transform of the avatar's skeleton.
fn skeleton_paths(avatar: &Value, constant: &Value) -> Result<Vec<String>, String> {
    let names = avatar.get("m_TOS").and_then(Value::as_pairs);
    let by_hash: HashMap<u32, &str> = names
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(hash, path)| Some((hash.as_i64()? as u32, path.as_str()?)))
        .collect();
    let ids = ints(constant.path("m_AvatarSkeleton.data.m_ID"));
    let named = ids.iter().map(|&id| by_hash.get(&(id as u32)));
    named
        .map(|path| Ok(path.ok_or("a transform has no name")?.to_string()))
        .collect()
}

/// Parents come before their children, so an index that doesn't is taken for none.
fn parents(skeleton: Option<&Value>) -> Vec<Option<usize>> {
    let nodes = skeleton.and_then(|s| s.get("m_Node")?.as_array());
    let nodes = nodes.unwrap_or(&[]).iter().enumerate();
    nodes
        .map(|(i, n)| {
            let parent = n.get("m_ParentId").and_then(Value::as_i64)?;
            usize::try_from(parent).ok().filter(|&p| p < i)
        })
        .collect()
}

fn pose(pose: Option<&Value>, len: usize) -> Result<Vec<Transform>, String> {
    let transforms = pose.and_then(|p| p.get("m_X")?.as_array()).unwrap_or(&[]);
    let read = |t: &Value| {
        Some(Transform {
            position: f3(t.get("t"))?,
            rotation: f4(t.get("q"))?,
            scale: f3(t.get("s"))?,
        })
    };
    let read: Option<Vec<Transform>> = transforms.iter().map(read).collect();
    let read = read.filter(|p| p.len() == len);
    read.ok_or_else(|| "the avatar's pose is damaged".into())
}

/// How far a bone of the human skeleton turns.
fn limit(human: &Value, bone: usize) -> Option<MuscleRange> {
    let skeleton = human.path("m_Skeleton.data")?;
    let axes = skeleton.get("m_Node")?.as_array()?.get(bone)?;
    let axes = usize::try_from(axes.get("m_AxesId")?.as_i64()?).ok()?;
    let limit = skeleton.get("m_AxesArray")?.as_array()?.get(axes)?;
    let end = |field: &str| Some(f3(limit.path(field))?.map(f32::to_degrees));
    Some(MuscleRange {
        min: end("m_Limit.m_Min")?,
        max: end("m_Limit.m_Max")?,
        center: [0.0; 3],
    })
}
