//! Avatars tools build from a hierarchy.

use import::math::{Quat, Vec3};
use import::model::settings::{HumanBone, HumanDescription, MuscleRange, SkeletonBone};
use import::model::{Model, Node, Transform, avatar};
use import::yaml_edit;
use serde::Deserialize;

#[derive(Deserialize)]
struct Placed {
    name: String,
    parent: Option<usize>,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
}

impl Placed {
    fn transform(&self) -> Transform {
        Transform {
            position: self.position,
            rotation: self.rotation,
            scale: self.scale,
        }
    }
}

#[derive(Deserialize)]
struct Limit {
    min: Vec3,
    max: Vec3,
    center: Vec3,
}

#[derive(Deserialize)]
struct Bone {
    human: String,
    bone: String,
    limit: Option<Limit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Human {
    bones: Vec<Bone>,
    skeleton: Vec<Placed>,
    arm_twist: f32,
    forearm_twist: f32,
    upper_leg_twist: f32,
    leg_twist: f32,
    arm_stretch: f32,
    leg_stretch: f32,
    feet_spacing: f32,
    translations: bool,
}

impl From<Human> for HumanDescription {
    fn from(h: Human) -> Self {
        let bone = |b: Bone| HumanBone {
            human: b.human,
            bone: b.bone,
            limit: b
                .limit
                .map(|Limit { min, max, center }| MuscleRange { min, max, center }),
        };
        let posed = |b: Placed| SkeletonBone {
            position: b.position,
            rotation: b.rotation,
            scale: b.scale,
            name: b.name,
            parent: String::new(),
        };
        HumanDescription {
            bones: h.bones.into_iter().map(bone).collect(),
            skeleton: h.skeleton.into_iter().map(posed).collect(),
            arm_twist: h.arm_twist,
            forearm_twist: h.forearm_twist,
            upper_leg_twist: h.upper_leg_twist,
            leg_twist: h.leg_twist,
            arm_stretch: h.arm_stretch,
            leg_stretch: h.leg_stretch,
            feet_spacing: h.feet_spacing,
            translations: h.translations,
        }
    }
}

#[derive(Deserialize)]
pub struct Rig {
    /// Parents come before their children; the first is the root.
    nodes: Vec<Placed>,
    human: Option<Human>,
}

impl Rig {
    /// The Avatar object, as YAML.
    pub fn build(self) -> Result<String, String> {
        let mut model = Model::default();
        for (index, placed) in self.nodes.iter().enumerate() {
            let mut node = Node::new(placed.name.as_str(), placed.parent);
            node.local = placed.transform();
            match placed.parent {
                Some(parent) if parent < index => model.nodes[parent].children.push(index),
                None if index == 0 => {}
                _ => return Err("the hierarchy is out of order".into()),
            }
            model.nodes.push(node);
        }
        if model.nodes.is_empty() {
            return Err("the hierarchy is empty".into());
        }
        let human = self.human.map(HumanDescription::from);
        let built = avatar::build(&model, human.as_ref())?;
        Ok(yaml_edit::emit("Avatar", &built))
    }
}
