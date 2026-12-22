//! What a character file says about its character besides its looks: which bones a human has,
//! how the face speaks and blinks, and what sways.

use super::Transform;
use super::settings::HumanBone;
use crate::math::{Quat, Vec3, add, cross, dot, qnorm, scale, sub};

#[derive(Debug, Clone, Default)]
pub struct Character {
    /// The human's bones; empty when the file doesn't name them.
    pub bones: Vec<HumanBone>,
    pub expressions: Vec<Expression>,
    /// Where the eyes look from, relative to the head bone.
    pub view: Option<Vec3>,
    pub springs: Vec<Spring>,
    pub colliders: Vec<Collider>,
}

/// A face VRChat drives by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    A,
    I,
    U,
    E,
    O,
    Blink,
    LookUp,
    LookDown,
}

#[derive(Debug, Clone)]
pub struct Expression {
    pub face: Face,
    pub parts: Vec<ShapeUse>,
}

/// A blend shape in use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeUse {
    pub mesh: usize,
    pub shape: usize,
    /// 0–1.
    pub weight: f32,
}

/// A chain of bones that sways: `root` and everything below it.
#[derive(Debug, Clone, PartialEq)]
pub struct Spring {
    pub root: usize,
    /// How hard it returns to its rest pose, 0–1.
    pub pull: f32,
    /// How much it swings on, 0–1.
    pub momentum: f32,
    /// How hard it falls, 0–1.
    pub gravity: f32,
    /// Meters.
    pub radius: f32,
    /// Indices into [`Character::colliders`].
    pub colliders: Vec<usize>,
}

/// A sphere, or a capsule when it has a `tail`; relative to its node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    pub node: usize,
    pub center: Vec3,
    pub tail: Option<Vec3>,
    pub radius: f32,
}

impl Collider {
    /// The middle, the full length (0 for a sphere) and the rotation from Y of the capsule.
    pub fn capsule(&self) -> (Vec3, f32, Quat) {
        let upright = Transform::IDENTITY.rotation;
        let Some(tail) = self.tail else {
            return (self.center, 0.0, upright);
        };
        let along = sub(tail, self.center);
        let length = dot(along, along).sqrt();
        let middle = scale(add(self.center, tail), 0.5);
        if length == 0.0 {
            return (middle, 0.0, upright);
        }
        const Y: Vec3 = [0.0, 1.0, 0.0];
        let [x, y, z] = cross(Y, along);
        let w = length + dot(Y, along);
        let rotation = if w > length * 1e-6 {
            qnorm([x, y, z, w])
        } else {
            [1.0, 0.0, 0.0, 0.0]
        };
        (middle, length + 2.0 * self.radius, rotation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::qrotate;

    #[test]
    fn capsules_point_from_center_to_tail() {
        for tail in [[0.0, 3.0, 0.0], [3.0, 0.0, 0.0], [0.0, -3.0, 0.0]] {
            let c = Collider {
                node: 0,
                center: [0.0; 3],
                tail: Some(tail),
                radius: 1.0,
            };
            let (middle, length, rotation) = c.capsule();
            assert_eq!(length, 5.0);
            let end = add(middle, qrotate(rotation, [0.0, 1.5, 0.0]));
            for (e, t) in end.iter().zip(tail) {
                assert!((e - t).abs() < 1e-5, "{tail:?}");
            }
        }
    }
}
