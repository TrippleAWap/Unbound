//! The precomputed data of freeform 2D blend trees (`Blend2dDataConstant`): child magnitudes,
//! pair vectors and inverse average magnitudes, and each child's neighbours. Replays Unity
//! 2022.3's `mecanim::animation::PrecomputeFreeform` (editor `0x1415940e0`) with the
//! prefiltering paths of `GetWeightsFreeformDirectional` (`0x1415934a0`, with
//! `GetWeightFreeformDirectional` `0x141592cc0`) and `GetWeightsFreeformCartesian`
//! (`0x141593020`), keeping Unity's operand order so results match bit for bit.
//!
//! Pairs are indexed `j * n + i`. The angles go through the C runtime's `acosf`, which on
//! Windows is the same UCRT function Unity calls.

/// `BlendTreeType::FreeformDirectional2D`.
pub const FREEFORM_DIRECTIONAL: u32 = 2;
/// `BlendTreeType::FreeformCartesian2D`.
pub const FREEFORM_CARTESIAN: u32 = 3;

/// What `PrecomputeFreeform` fills in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Freeform {
    /// `m_ChildMagnitudeArray` (directional only).
    pub magnitudes: Vec<f32>,
    /// `m_ChildPairVectorArray`, `n * n`.
    pub pair_vectors: Vec<[f32; 2]>,
    /// `m_ChildPairAvgMagInvArray`, `n * n`.
    pub pair_avg_mag_inv: Vec<f32>,
    /// `m_ChildNeighborListArray`.
    pub neighbors: Vec<Vec<u32>>,
}

/// `sqrtss`, or the CRT's `sqrtf` for negative input (NaN either way).
fn sqrt(x: f32) -> f32 {
    x.sqrt()
}

/// The clamp before `acosf`: `max(x, -1)` then `min(.., 1)`, with NaN becoming -1 as
/// Unity's compare-and-select does.
fn clamp_cos(x: f32) -> f32 {
    let x = if x > -1.0 { x } else { -1.0 };
    if 1.0 > x { x } else { 1.0 }
}

/// The angle and relative magnitude difference between children `i` and `j`.
fn directional_pair(p: &[[f32; 2]], mag: &[f32], avg: f32, i: usize, j: usize) -> [f32; 2] {
    let y = (mag[j] - mag[i]) * avg;
    if mag[j] == 0.0 || mag[i] == 0.0 {
        return [0.0, y];
    }
    let [xi, yi] = p[i];
    let [xj, yj] = p[j];
    let len_i = sqrt(xi * xi + yi * yi);
    let len_j = sqrt(xj * xj + yj * yj);
    let cos = (xj * xi + yj * yi) / (len_j * len_i);
    let mut angle = clamp_cos(cos).acos();
    if 0.0 > yj * xi - xj * yi {
        angle = -angle;
    }
    [angle, y]
}

/// Precomputes a freeform tree of `blend_type` over child `positions`.
pub fn precompute(blend_type: u32, positions: &[[f32; 2]]) -> Freeform {
    let n = positions.len();
    let mut out = Freeform {
        pair_vectors: vec![[0.0; 2]; n * n],
        pair_avg_mag_inv: vec![0.0; n * n],
        ..Freeform::default()
    };
    match blend_type {
        FREEFORM_DIRECTIONAL => {
            out.magnitudes = positions
                .iter()
                .map(|&[x, y]| sqrt(x * x + y * y))
                .collect();
            let mag = &out.magnitudes;
            for i in 0..n {
                for j in 0..n {
                    let k = j * n + i;
                    let avg = 2.0 / (mag[i] + mag[j]);
                    out.pair_avg_mag_inv[k] = avg;
                    out.pair_vectors[k] = directional_pair(positions, mag, avg, i, j);
                }
            }
        }
        FREEFORM_CARTESIAN => {
            for i in 0..n {
                for j in 0..n {
                    let k = j * n + i;
                    let dx = positions[j][0] - positions[i][0];
                    let dy = positions[j][1] - positions[i][1];
                    out.pair_avg_mag_inv[k] = 1.0 / (dx * dx + dy * dy);
                    out.pair_vectors[k] = [dx, dy];
                }
            }
        }
        _ => return Freeform::default(),
    }
    out.neighbors = neighbors(blend_type, positions, &out);
    out
}

/// Samples a 101 x 101 grid over the children's bounds grown by half on each side; wherever
/// child `c`'s weight is limited by child `k`, `k` is a neighbour of `c`.
fn neighbors(blend_type: u32, positions: &[[f32; 2]], d: &Freeform) -> Vec<Vec<u32>> {
    let n = positions.len();
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (10000.0f32, -10000.0f32, 10000.0, -10000.0);
    for &[x, y] in positions {
        min_x = if min_x > x { x } else { min_x };
        max_x = if x > max_x { x } else { max_x };
        min_y = if min_y > y { y } else { min_y };
        max_y = if y > max_y { y } else { max_y };
    }
    let half_x = (max_x - min_x) * 0.5;
    let half_y = (max_y - min_y) * 0.5;
    let (min_x, max_x) = (min_x - half_x, max_x + half_x);
    let (min_y, max_y) = (min_y - half_y, max_y + half_y);
    let mut matrix = vec![false; n * n];
    let mut ws = vec![[0.0f32; 2]; n];
    let mut limited_by = vec![-1i32; n];
    for i in 0..=100u32 {
        let fx = i as f32 * 0.01;
        for j in 0..=100u32 {
            let fy = j as f32 * 0.01;
            let y = (1.0 - fy) * min_y + fy * max_y;
            let x = (1.0 - fx) * min_x + fx * max_x;
            match blend_type {
                FREEFORM_DIRECTIONAL => {
                    directional_limits(d, positions, x, y, &mut ws, &mut limited_by)
                }
                _ => cartesian_limits(d, positions, x, y, &mut ws, &mut limited_by),
            }
            for (c, &k) in limited_by.iter().enumerate() {
                if k >= 0 {
                    matrix[c * n + k as usize] = true;
                }
            }
        }
    }
    (0..n)
        .map(|i| {
            (0..n as u32)
                .filter(|&j| matrix[i * n + j as usize])
                .collect()
        })
        .collect()
}

/// `GetWeightsFreeformCartesian` with prefiltering: for each child, the other child giving
/// the smallest weight, or -1 when some weight is not positive.
fn cartesian_limits(
    d: &Freeform,
    p: &[[f32; 2]],
    x: f32,
    y: f32,
    ws: &mut [[f32; 2]],
    out: &mut [i32],
) {
    let n = p.len();
    for (w, c) in ws.iter_mut().zip(p) {
        *w = [x - c[0], y - c[1]];
    }
    for i in 0..n {
        out[i] = -1;
        let mut min = 1.0f32;
        let v = ws[i];
        for j in 0..n {
            if j == i {
                continue;
            }
            let k = n * j + i;
            let pv = d.pair_vectors[k];
            let t = (pv[1] * v[1] + pv[0] * v[0]) * d.pair_avg_mag_inv[k];
            let w = 1.0 - t;
            if 0.0 >= w {
                out[i] = -1;
                break;
            }
            if min > w {
                out[i] = j as i32;
            }
            min = if w < min { w } else { min };
        }
    }
}

/// `GetWeightFreeformDirectional`: child `i`'s weight against child `j`.
fn directional_weight(
    d: &Freeform,
    p: &[[f32; 2]],
    ws: &[[f32; 2]],
    i: usize,
    j: usize,
    input: [f32; 2],
) -> f32 {
    let n = p.len();
    let k = n * j + i;
    let [mut a, pv_y] = d.pair_vectors[k];
    let mut b = ws[i][0];
    let scaled = d.pair_avg_mag_inv[k] * ws[i][1];
    if p[i] == [0.0, 0.0] {
        a = ws[j][0];
    } else if p[j] == [0.0, 0.0] {
        a = b;
    } else if a == 0.0 || input == [0.0, 0.0] {
        b = a;
    }
    let num = a * b + pv_y * scaled;
    let den = a * a + pv_y * pv_y;
    1.0 - num / den
}

/// `GetWeightsFreeformDirectional` with prefiltering ([`cartesian_limits`]), the weights
/// starting from `1 - |angle| / pi`.
fn directional_limits(
    d: &Freeform,
    p: &[[f32; 2]],
    x: f32,
    y: f32,
    ws: &mut [[f32; 2]],
    out: &mut [i32],
) {
    let n = p.len();
    let in_mag = sqrt(x * x + y * y);
    if x == 0.0 && y == 0.0 {
        for (w, m) in ws.iter_mut().zip(&d.magnitudes) {
            *w = [0.0, in_mag - m];
        }
    } else {
        for c in 0..n {
            let [px, py] = p[c];
            let angle = if px == 0.0 && py == 0.0 {
                0.0
            } else {
                let dot = py * y + x * px;
                let len = sqrt(py * py + px * px);
                let mut a = clamp_cos(dot / (len * in_mag)).acos();
                if 0.0 > px * y - py * x {
                    a = -a;
                }
                a
            };
            ws[c] = [angle, in_mag - d.magnitudes[c]];
        }
    }
    for i in 0..n {
        out[i] = -1;
        let mut min = 1.0 - ws[i][0].abs() * std::f32::consts::FRAC_1_PI;
        for j in 0..n {
            if j == i {
                continue;
            }
            let w = directional_weight(d, p, ws, i, j, [x, y]);
            if 0.0 >= w {
                out[i] = -1;
                break;
            }
            if min > w {
                out[i] = j as i32;
            }
            min = if w < min { w } else { min };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cartesian_pairs_are_differences_and_inverse_squared_lengths() {
        let f = precompute(FREEFORM_CARTESIAN, &[[0.0, 0.0], [1.0, 0.0], [0.0, 2.0]]);
        // j = 1, i = 0.
        assert_eq!(f.pair_vectors[3], [1.0, 0.0]);
        assert_eq!(f.pair_avg_mag_inv[3], 1.0);
        // j = 2, i = 1.
        assert_eq!(f.pair_vectors[7], [-1.0, 2.0]);
        assert_eq!(f.pair_avg_mag_inv[7], 0.2);
        assert!(f.magnitudes.is_empty());
        assert_eq!(f.neighbors.len(), 3);
    }
}
