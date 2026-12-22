//! Small 4×4 matrix helpers in Unity's conventions: `m[row][col]`, column vectors
//! (`v' = M v`), left-handed world, quaternions as `[x, y, z, w]`.

/// A 4×4 matrix, `m[row][col]`.
pub type Mat4 = [[f32; 4]; 4];

/// Identity.
pub const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// `a * b`.
pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut r = [[0.0; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

/// Transforms a point.
pub fn point(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

/// Transforms a direction (no translation).
pub fn vector(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// Translation · rotation · scale, as `Transform.localToWorldMatrix` composes them.
pub fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Mat4 {
    let [x, y, z, w] = q;
    let r = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let mut m = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * s[j];
        }
        m[i][3] = t[i];
    }
    m
}

/// An affine transform: 3×3 rotation-scale plus translation, `m[row][col]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    /// Rotation times scale.
    pub rs: [[f32; 3]; 3],
    /// Translation.
    pub t: [f32; 3],
}

impl Affine {
    /// A transform's local TRS (Unity's quaternion-to-matrix, columns scaled).
    pub fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Self {
        let [x, y, z, w] = q;
        let (x2, y2, z2) = (x * 2.0, y * 2.0, z * 2.0);
        let (xx, yy, zz) = (x * x2, y * y2, z * z2);
        let (xy, xz, yz) = (x * y2, x * z2, y * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        let r = [
            [1.0 - (yy + zz), xy - wz, xz + wy],
            [xy + wz, 1.0 - (xx + zz), yz - wx],
            [xz - wy, yz + wx, 1.0 - (xx + yy)],
        ];
        Affine {
            rs: std::array::from_fn(|i| std::array::from_fn(|j| r[i][j] * s[j])),
            t,
        }
    }

    /// `self * b`, each element summed as `a0 b0 + (a1 b1 + a2 b2)`, translation last.
    pub fn mul(&self, b: &Affine) -> Affine {
        let a = self;
        let dot =
            |i: usize, v: [f32; 3]| a.rs[i][0] * v[0] + (a.rs[i][1] * v[1] + a.rs[i][2] * v[2]);
        Affine {
            rs: std::array::from_fn(|i| {
                std::array::from_fn(|j| dot(i, [b.rs[0][j], b.rs[1][j], b.rs[2][j]]))
            }),
            t: std::array::from_fn(|i| dot(i, b.t) + a.t[i]),
        }
    }

    /// As a 4×4 matrix.
    pub fn to_mat4(&self) -> Mat4 {
        let mut m = IDENTITY;
        for ((row, rs), t) in m.iter_mut().zip(&self.rs).zip(self.t) {
            row[..3].copy_from_slice(rs);
            row[3] = t;
        }
        m
    }
}

/// `Transform.localToWorldMatrix` as Unity 2022.3 computes it: the node's local transform,
/// then each ancestor's multiplied in from the left (leaf to root), with
/// [`Affine::mul`]'s summation order. Bit-exact against Unity on every transform of a
/// 578-node avatar (tools/unity-ref `REF_SKIN` dump, `transforms.json`).
pub fn local_to_world(locals: &[Affine], parents: &[Option<usize>], node: usize) -> Affine {
    let mut g = locals[node];
    let mut n = parents[node];
    while let Some(p) = n {
        g = locals[p].mul(&g);
        n = parents[p];
    }
    g
}

/// A `Matrix4x4f` from its serialized fields `e00 e01 e02 e03 e10 …` (row-major).
pub fn from_serialized(e: &[f32; 16]) -> Mat4 {
    std::array::from_fn(|r| std::array::from_fn(|c| e[r * 4 + c]))
}

/// Transpose.
pub fn transpose(m: &Mat4) -> Mat4 {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
}

/// General inverse (cofactors); returns identity for singular input.
pub fn inverse(m: &Mat4) -> Mat4 {
    let a: Vec<f32> = m.iter().flatten().copied().collect();
    let mut inv = [0.0f32; 16];
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15]
        + a[9] * a[7] * a[14]
        + a[13] * a[6] * a[11]
        - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15]
        - a[8] * a[7] * a[14]
        - a[12] * a[6] * a[11]
        + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15]
        + a[8] * a[7] * a[13]
        + a[12] * a[5] * a[11]
        - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14]
        - a[8] * a[6] * a[13]
        - a[12] * a[5] * a[10]
        + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15]
        - a[9] * a[3] * a[14]
        - a[13] * a[2] * a[11]
        + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15]
        + a[8] * a[3] * a[14]
        + a[12] * a[2] * a[11]
        - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15]
        - a[8] * a[3] * a[13]
        - a[12] * a[1] * a[11]
        + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14]
        + a[8] * a[2] * a[13]
        + a[12] * a[1] * a[10]
        - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15]
        + a[5] * a[3] * a[14]
        + a[13] * a[2] * a[7]
        - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15]
        - a[4] * a[3] * a[14]
        - a[12] * a[2] * a[7]
        + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15]
        + a[4] * a[3] * a[13]
        + a[12] * a[1] * a[7]
        - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14]
        - a[4] * a[2] * a[13]
        - a[12] * a[1] * a[6]
        + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11]
        - a[5] * a[3] * a[10]
        - a[9] * a[2] * a[7]
        + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11]
        + a[4] * a[3] * a[10]
        + a[8] * a[2] * a[7]
        - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11]
        - a[4] * a[3] * a[9]
        - a[8] * a[1] * a[7]
        + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10]
        + a[4] * a[2] * a[9]
        + a[8] * a[1] * a[6]
        - a[8] * a[2] * a[5];
    let det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    if det.abs() < 1e-20 {
        return IDENTITY;
    }
    std::array::from_fn(|r| std::array::from_fn(|c| inv[r * 4 + c] / det))
}

/// `Camera.projectionMatrix` (OpenGL convention, what `unity_CameraProjection` holds).
pub fn perspective_gl(fov_y_deg: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y_deg.to_radians() / 2.0).tan();
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [
            0.0,
            0.0,
            -(far + near) / (far - near),
            -2.0 * far * near / (far - near),
        ],
        [0.0, 0.0, -1.0, 0.0],
    ]
}

/// `GL.GetGPUProjectionMatrix(proj, false)` on D3D: reversed Z in `[0, 1]`, no Y flip.
pub fn gpu_projection(gl: &Mat4) -> Mat4 {
    // z_d3d = 0.5 * (w - z_gl): maps GL -1 (near) → 1 and +1 (far) → 0.
    let mut m = *gl;
    for c in 0..4 {
        m[2][c] = 0.5 * (gl[3][c] - gl[2][c]);
    }
    m
}

/// `GL.GetGPUProjectionMatrix(proj, true)` on D3D: as [`gpu_projection`], and Y negated,
/// because Unity renders into render textures upside down there (their row 0 is the image's
/// bottom, as in OpenGL).
pub fn gpu_projection_rt(gl: &Mat4) -> Mat4 {
    let mut m = gpu_projection(gl);
    flip_y(&mut m);
    m
}

/// Negates a projection's clip Y (its second row).
pub fn flip_y(m: &mut Mat4) {
    for x in &mut m[1] {
        *x = -*x;
    }
}

/// Quaternion product `a * b` (`[x, y, z, w]`).
pub fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// Conjugate (the inverse of a unit quaternion).
pub fn qconj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// Normalized quaternion.
pub fn qnorm(q: [f32; 4]) -> [f32; 4] {
    let l = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    if l > 1e-12 {
        q.map(|x| x / l)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// Rotates a vector.
pub fn qrotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let p = qmul(qmul(q, [v[0], v[1], v[2], 0.0]), qconj(q));
    [p[0], p[1], p[2]]
}

/// Whether a ray (from its origin on) meets an axis-aligned box.
pub fn ray_box(o: [f32; 3], d: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (mut near, mut far) = (0.0f32, f32::MAX);
    for k in 0..3 {
        if d[k].abs() < 1e-12 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near <= far
}

/// Where a ray hits a triangle (either side), in units of `d`.
pub fn ray_triangle(
    o: [f32; 3],
    d: [f32; 3],
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) -> Option<f32> {
    let sub = |p: [f32; 3], q: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| p[k] - q[k]) };
    let dot = |p: [f32; 3], q: [f32; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let cross = |p: [f32; 3], q: [f32; 3]| {
        [
            p[1] * q[2] - p[2] * q[1],
            p[2] * q[0] - p[0] * q[2],
            p[0] * q[1] - p[1] * q[0],
        ]
    };
    let (ab, ac) = (sub(b, a), sub(c, a));
    let p = cross(d, ac);
    let det = dot(ab, p);
    if det == 0.0 {
        return None;
    }
    let ao = sub(o, a);
    let u = dot(ao, p) / det;
    let q = cross(ao, ab);
    let v = dot(d, q) / det;
    let t = dot(ac, q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &Mat4, b: &Mat4) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn inverse_of_trs() {
        let q = [0.2f32, 0.3, -0.1, 0.927];
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        let m = trs([1.0, 2.0, 3.0], q.map(|v| v / n), [2.0, 1.0, 0.5]);
        assert!(close(&mul(&m, &inverse(&m)), &IDENTITY));
    }

    #[test]
    fn quaternion_rotation_matches_matrix() {
        let q = qnorm([0.3, -0.2, 0.5, 0.8]);
        let m = trs([0.0; 3], q, [1.0; 3]);
        let v = [0.3, 1.0, -2.0];
        let (a, b) = (qrotate(q, v), vector(&m, v));
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5));
    }

    #[test]
    fn reversed_z() {
        let p = gpu_projection(&perspective_gl(60.0, 1.0, 0.1, 100.0));
        let depth = |z: f32| {
            let c: [f32; 4] = std::array::from_fn(|i| p[i][2] * z + p[i][3]);
            c[2] / c[3]
        };
        assert!((depth(-0.1) - 1.0).abs() < 1e-5);
        assert!(depth(-100.0).abs() < 1e-5);
    }

    #[test]
    fn rays_hit_triangles_and_boxes() {
        let tri = [[0.0, 0.0, 2.0], [1.0, 0.0, 2.0], [0.0, 1.0, 2.0]];
        let hit = |o, d| ray_triangle(o, d, tri[0], tri[1], tri[2]);
        assert_eq!(hit([0.2, 0.2, 0.0], [0.0, 0.0, 1.0]), Some(2.0));
        assert_eq!(hit([0.2, 0.2, 4.0], [0.0, 0.0, -1.0]), Some(2.0));
        assert_eq!(hit([0.8, 0.8, 0.0], [0.0, 0.0, 1.0]), None);
        assert_eq!(hit([0.2, 0.2, 4.0], [0.0, 0.0, 1.0]), None);
        let boxed = |o, d| ray_box(o, d, [-1.0; 3], [1.0; 3]);
        assert!(boxed([0.0, 0.0, -5.0], [0.0, 0.0, 1.0]));
        assert!(boxed([0.0; 3], [1.0, 0.0, 0.0]));
        assert!(!boxed([0.0, 0.0, -5.0], [0.0, 0.0, -1.0]));
        assert!(!boxed([2.0, 0.0, -5.0], [0.0, 0.0, 1.0]));
    }
}
