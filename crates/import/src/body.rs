//! Mecanim's body: the frame and center of mass it derives from human bone positions, indexed
//! as in [`crate::humanoid::BONE_NAMES`].

use crate::math::{Quat, Vec3, add, cross, normalize, qnorm, scale};

/// Mecanim's body orientation from human bone positions (`human::HumanComputeOrientation`,
/// read from the 2022.3.22f1 player): y = normalize(mid upper arms − mid upper legs),
/// x̂ = normalize((RUL − LUL) + (RUA − LUA)), z = x̂ × y and x = y × z. z and x are left
/// unnormalized (length sin∠(x̂, y)) and go through [`mat_to_quat`] as they are, which is
/// what makes Unity's frame drift from an orthonormal one under chest yaw or roll.
/// Unity's `bodyRotation` is this · conj(`m_RootX.q`).
pub fn body_frame(pos: &dyn Fn(usize) -> Option<Vec3>) -> Option<Quat> {
    let (ll, rl, la, ra) = (pos(1)?, pos(2)?, pos(14)?, pos(15)?);
    let y: Vec3 = std::array::from_fn(|k| (ra[k] + la[k]) * 0.5 - (rl[k] + ll[k]) * 0.5);
    let x: Vec3 = std::array::from_fn(|k| (rl[k] - ll[k]) + (ra[k] - la[k]));
    let (y, x) = (direction(y)?, direction(x)?);
    let z = cross(x, y);
    let x = cross(y, z);
    Some(mat_to_quat(x, y, z))
}

fn direction(v: Vec3) -> Option<Vec3> {
    Some(normalize(v)).filter(|d| *d != [0.0; 3])
}

/// Mecanim's body position: the mass-weighted mean of each present human bone's mass point
/// (`human::HumanComputeRootXform` and `HumanComputeBoneMassCenter`, read from the
/// 2022.3.22f1 player). Mass points are Unity's, including its left forearm using the upper
/// arm instead of the forearm (the right side uses the forearm).
pub fn mass_center(pos: &dyn Fn(usize) -> Option<Vec3>, masses: &[f32]) -> Option<Vec3> {
    let mid = |a: usize, b: usize| Some(scale(add(pos(a)?, pos(b)?), 0.5));
    const THIRD: f32 = 0.333_333_34;
    let point = |i: usize| -> Option<Vec3> {
        let has = |j: usize| pos(j).is_some();
        let top = |c: usize| {
            if has(10) && has(12) && has(13) {
                Some(scale(
                    add(add(add(pos(c)?, pos(10)?), pos(12)?), pos(13)?),
                    0.25,
                ))
            } else {
                Some(scale(add(add(pos(14)?, pos(c)?), pos(15)?), THIRD))
            }
        };
        match i {
            0 => Some(scale(add(add(pos(2)?, pos(1)?), pos(7)?), THIRD)),
            1..=4 => mid(i + 2, i),
            7 if has(8) => mid(8, 7),
            7 => Some(add(
                scale(add(pos(15)?, pos(14)?), 0.45),
                scale(pos(7)?, 0.1),
            )),
            8 if has(9) => mid(9, 8),
            8 | 9 => top(i),
            10 => mid(11, 10),
            12 | 13 => mid(i + 2, i),
            14 | 15 => mid(i + 2, i),
            16 => mid(18, 14),
            17 => mid(19, 17),
            _ => pos(i),
        }
    };
    let mut c = [0.0f32; 3];
    let mut total = 0.0;
    for (i, &m) in masses.iter().enumerate().take(25) {
        if pos(i).is_none() {
            continue;
        }
        let p = point(i)?;
        for k in 0..3 {
            c[k] += p[k] * m;
        }
        total += m;
    }
    (total > 0.0).then(|| c.map(|x| x / total))
}

/// Mecanim's matrix → quaternion (columns x, y, z), read from the 2022.3.22f1 player: the
/// branch comes from m00's sign, then m11 + m22 (m00 ≥ 0) or m11 − m22 (m00 < 0), and the
/// unscaled result is normalized. Columns need not be unit length (see [`body_frame`]).
pub fn mat_to_quat(x: Vec3, y: Vec3, z: Vec3) -> Quat {
    let ([m00, m10, m20], [m01, m11, m21], [m02, m12, m22]) = (x, y, z);
    let q = if m00 >= 0.0 {
        if m11 + m22 >= 0.0 {
            [m21 - m12, m02 - m20, m10 - m01, (1.0 + m00) + (m11 + m22)]
        } else {
            [(1.0 + m00) - (m11 + m22), m10 + m01, m02 + m20, m21 - m12]
        }
    } else if m11 - m22 >= 0.0 {
        [m10 + m01, (1.0 - m00) + (m11 - m22), m21 + m12, m02 - m20]
    } else {
        [m02 + m20, m21 + m12, (1.0 - m00) - (m11 - m22), m10 - m01]
    };
    qnorm(q)
}

#[cfg(test)]
mod tests {
    #[test]
    fn matrix_to_quaternion() {
        // 90° about y: x → -z, z → x.
        let q = super::mat_to_quat([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (q[1].abs() - h).abs() < 1e-6 && (q[3].abs() - h).abs() < 1e-6,
            "{q:?}"
        );
        // 180° about y (the frame of an avatar facing +z, x = left - right).
        let q = super::mat_to_quat([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        assert!((q[1].abs() - 1.0).abs() < 1e-6, "{q:?}");
    }

    #[test]
    fn body_frame_of_upright_figure() {
        // Upper legs and arms of a figure facing +z: left is -x, so Unity's frame is identity.
        let pts = |i: usize| match i {
            0 => Some([0.0, 1.0, 0.0]),
            1 => Some([-0.1, 0.9, 0.0]),
            2 => Some([0.1, 0.9, 0.0]),
            3 => Some([-0.1, 0.5, 0.0]),
            4 => Some([0.1, 0.5, 0.0]),
            7 => Some([0.0, 1.2, 0.0]),
            14 => Some([-0.2, 1.4, 0.0]),
            15 => Some([0.2, 1.4, 0.0]),
            _ => None,
        };
        let q = super::body_frame(&pts).unwrap();
        assert!((q[3].abs() - 1.0).abs() < 1e-6, "{q:?}");
        // Hips at (LUL + RUL + Spine) / 3, upper legs at their midpoints to the lower legs.
        let masses = [0.5f32, 0.25, 0.25];
        let c = super::mass_center(&pts, &masses).unwrap();
        let want = 0.5 * (0.9 + 0.9 + 1.2) / 3.0 + 0.5 * (0.9 + 0.5) / 2.0;
        assert!((c[1] - want).abs() < 1e-6 && c[0].abs() < 1e-6, "{c:?}");
    }

    #[test]
    fn body_frame_keeps_unity_skew() {
        // Arms yawed against the legs: x̂ is not perpendicular to y once the arm line also
        // tilts, and Unity converts the unnormalized columns as they are.
        let pts = |i: usize| match i {
            1 => Some([-0.1, 0.9, 0.0]),
            2 => Some([0.1, 0.9, 0.0]),
            14 => Some([-0.15, 1.35, -0.1]),
            15 => Some([0.15, 1.45, 0.1]),
            _ => None,
        };
        let q = super::body_frame(&pts).unwrap();
        // Same columns, orthonormalized first, give a different rotation.
        let y = super::direction([0.0, 0.5, 0.0]).unwrap();
        let x = super::direction([0.5, 0.1, 0.2]).unwrap();
        let z = super::direction(super::cross(x, y)).unwrap();
        let o = super::mat_to_quat(super::cross(y, z), y, z);
        let dot: f32 = (0..4).map(|k| q[k] * o[k]).sum();
        assert!(dot.abs() < 1.0 - 1e-7, "{q:?} {o:?}");
    }
}
