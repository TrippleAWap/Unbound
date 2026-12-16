//! The humanoid summary of a compiled clip: the root at its start and stop, the feet's start
//! goals and the pose difference between start and stop (`InitClipMuscleDeltaValues`), with
//! Unity's SSE arithmetic replayed lane by lane so results match bit for bit.

/// Four f32 lanes, as one SSE register.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct F4(pub [f32; 4]);

impl F4 {
    fn splat(x: f32) -> F4 {
        F4([x; 4])
    }

    /// `pshufd`/`shufps x, x, imm`: lane `i` takes lane `(imm >> 2i) & 3`.
    fn shuf(self, imm: u8) -> F4 {
        F4(std::array::from_fn(|i| {
            self.0[((imm >> (2 * i)) & 3) as usize]
        }))
    }

    fn zip(self, o: F4, f: impl Fn(f32, f32) -> f32) -> F4 {
        F4(std::array::from_fn(|i| f(self.0[i], o.0[i])))
    }

    fn mul(self, o: F4) -> F4 {
        self.zip(o, |a, b| a * b)
    }

    fn add(self, o: F4) -> F4 {
        self.zip(o, |a, b| a + b)
    }

    fn sub(self, o: F4) -> F4 {
        self.zip(o, |a, b| a - b)
    }

    /// `minps`: the second operand when either is NaN.
    fn min(self, o: F4) -> F4 {
        self.zip(o, |a, b| if a < b { a } else { b })
    }

    /// Flips the sign of x, y and z (`pxor` with `[-0, -0, -0, 0]`).
    fn neg_xyz(self) -> F4 {
        F4([-self.0[0], -self.0[1], -self.0[2], self.0[3]])
    }

    /// `movlhps a, b`: `[a.x, a.y, b.x, b.y]`.
    fn movlhps(self, b: F4) -> F4 {
        F4([self.0[0], self.0[1], b.0[0], b.0[1]])
    }

    /// `rsqrtps`: the CPU's approximate reciprocal square root.
    /// [uncertain] the approximation differs between CPU vendors, as it does for Unity itself;
    /// other architectures fall back to the exact value.
    fn rsqrt(self) -> F4 {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::{_mm_loadu_ps, _mm_rsqrt_ps, _mm_storeu_ps};
            let mut out = [0f32; 4];
            // SAFETY: SSE is part of the x86_64 baseline; both pointers cover four f32s.
            unsafe {
                _mm_storeu_ps(
                    out.as_mut_ptr(),
                    _mm_rsqrt_ps(_mm_loadu_ps(self.0.as_ptr())),
                )
            };
            F4(out)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            F4(self.0.map(|x| 1.0 / x.sqrt()))
        }
    }
}

/// `math::normalize` of a quaternion: one Newton step on `rsqrtps`, each lane with its own
/// dot product (lanes sum in different orders).
pub(crate) fn normalize(q: F4) -> F4 {
    let sq = q.mul(q);
    let s1 = sq.shuf(0x39).add(sq);
    let n = s1.shuf(0x4e).add(s1);
    let r = n
        .rsqrt()
        .mul(F4::splat(f32::from_bits(0x3f7f_fffd)))
        .min(F4::splat(f32::MAX));
    let half = F4::splat(0.5).mul(r);
    let nrr = n.mul(r).mul(r);
    F4::splat(f32::from_bits(0x4040_0001))
        .sub(nrr)
        .mul(half)
        .mul(q)
}

/// A rigid transform as Mecanim keeps it (`trsX`; scale stays one here).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Xform {
    pub t: F4,
    pub q: F4,
}

impl Xform {
    pub const IDENTITY: Xform = Xform {
        t: F4([0.0; 4]),
        q: F4([0.0, 0.0, 0.0, 1.0]),
    };

    /// `GetClipX`: translation from slots `base..base+3`, rotation from the next four (missing
    /// values 0, w 1), normalized.
    pub fn from_values(get: impl Fn(usize) -> Option<f32>, base: usize) -> Xform {
        let v = |i: usize, d: f32| get(base + i).unwrap_or(d);
        Xform {
            t: F4([v(0, 0.0), v(1, 0.0), v(2, 0.0), 0.0]),
            q: normalize(F4([v(3, 0.0), v(4, 0.0), v(5, 0.0), v(6, 1.0)])),
        }
    }

    /// `a` relative to `b` (`HumanPoseSub`'s transform part): `t = conj(b.q) * (a.t - b.t)`,
    /// `q = conj(b.q) * a.q`, in Unity's instruction order.
    pub fn sub(a: Xform, b: Xform) -> Xform {
        let c12 = F4([-2.0, 2.0, -2.0, 0.0]);
        let c13 = F4([-2.0, -2.0, 2.0, 0.0]);
        let c14 = F4([2.0, -2.0, -2.0, 0.0]);
        let x4 = b.q.neg_xyz();
        let x11 = x4;
        let x1 = a.q;
        let x8 = a.t.sub(b.t);
        // q
        let x5 = x4.movlhps(x4).mul(x1.shuf(0xf5));
        let x2 = x4.shuf(0xaf).mul(x1);
        let x0 = x1.shuf(0x88).mul(x4).shuf(0x1e);
        let x3 = x1.shuf(0xd2).mul(x4).sub(x0);
        let x3 = x3.sub(x2.shuf(0x8d));
        let x3 = x3.sub(x5.shuf(0x63));
        let q = x3.shuf(0xd2).neg_xyz();
        // t
        let p4 = x11.shuf(0x8e);
        let p2 = x11.shuf(0xdb);
        let p0 = x11.shuf(0x71);
        let x6 = x11.shuf(0xaa).mul(c14).mul(p4);
        let x7 = x11.shuf(0x55).mul(c12).mul(p0).sub(x6);
        let x3 = x11.shuf(0x00).mul(c12).mul(p0);
        let x5 = x11.shuf(0xaa).mul(c13).mul(p2).sub(x3);
        let x1 = x11.shuf(0x55).mul(c13).mul(p2);
        let x2 = x11.shuf(0x00).mul(c14).mul(p4).sub(x1);
        let x2 = x2.mul(x8.shuf(0xaa));
        let x5 = x5.mul(x8.shuf(0x55));
        let x7 = x7.mul(x8.shuf(0x00));
        let t = x7.add(x8).add(x5.add(x2));
        Xform { t, q }
    }
}

/// `InitClipMuscleAverageSpeed`: the root's mean velocity in its own frame and its mean yaw
/// rate over `(start, stop)`, from 20 steps (`t += dt`, as Unity accumulates it). `root_at`
/// gives the root at a time: the motion transform when `motion` (used as is), otherwise the
/// root transform, whose rotation is reduced to its yaw.
///
/// [uncertain] Unity reduces the rotation by a swing-twist about the up axis and applies the
/// orientation offset, mirror and keep-original settings in SSE code not replayed here; on
/// the `root` fixture y and z match bit for bit, x and the angular speed are 2 ULP off.
pub(crate) fn average_speed(
    (start, stop): (f32, f32),
    root_at: impl Fn(f32) -> Xform,
    motion: bool,
) -> ([f32; 3], f32) {
    const STEPS: u16 = 20;
    if stop <= start {
        return ([0.0; 3], 0.0);
    }
    let dt = (stop - start) / f32::from(STEPS);
    let at = |t: f32| {
        let mut x = root_at(t);
        if !motion {
            x.q = normalize(F4([0.0, x.q.0[1], 0.0, x.q.0[3]]));
        }
        x
    };
    let (mut speed, mut angular) = ([0f32; 3], 0f32);
    let mut t = start;
    let mut prev = at(t);
    for _ in 0..STEPS {
        t += dt;
        let x = at(t);
        let d = Xform::sub(x, prev);
        for (s, v) in speed.iter_mut().zip(d.t.0) {
            *s += v / dt;
        }
        angular += 2.0 * (d.q.0[1] / d.q.0[3]).atan() / dt;
        prev = x;
    }
    (
        speed.map(|s| s / f32::from(STEPS)),
        angular / f32::from(STEPS),
    )
}

/// The parts of a `HumanPose` a clip sets.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pose {
    pub root: Xform,
    pub goals: [Xform; 4],
    /// Body muscles (55), then left and right hand (20 each), in muscle-slot order.
    pub dofs: [f32; 95],
}

impl Pose {
    /// `GetHumanPose`: the pose of muscle-clip values, `slot(i)` giving muscle slot `i`'s
    /// value.
    pub fn from_values(slot: impl Fn(usize) -> Option<f32>) -> Pose {
        Pose {
            root: Xform::from_values(&slot, 7),
            goals: std::array::from_fn(|g| Xform::from_values(&slot, 14 + 7 * g)),
            dofs: std::array::from_fn(|i| slot(42 + i).unwrap_or(0.0)),
        }
    }

    /// `HumanPoseSub(a, b)`.
    pub fn sub(a: &Pose, b: &Pose) -> Pose {
        Pose {
            root: Xform::sub(a.root, b.root),
            goals: std::array::from_fn(|g| Xform::sub(a.goals[g], b.goals[g])),
            dofs: std::array::from_fn(|i| a.dofs[i] - b.dofs[i]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_of_a_quarter_turn() {
        // The `root` fixture: start at (0, 1, 0), stop at (0.5, 1.1, 2) turned 45° about y.
        let s = (std::f32::consts::FRAC_PI_8).sin();
        let start = Xform {
            t: F4([0.0, 1.0, 0.0, 0.0]),
            q: F4([0.0, 0.0, 0.0, 1.0]),
        };
        let stop = Xform {
            t: F4([0.5, 1.1, 2.0, 0.0]),
            q: F4([0.0, s, 0.0, (1.0 - s * s).sqrt()]),
        };
        let d = Xform::sub(start, stop);
        assert!((d.t.0[0] - 1.0606606).abs() < 1e-5, "{d:?}");
        assert!((d.t.0[2] + 1.767767).abs() < 1e-5, "{d:?}");
        assert!((d.q.0[1] + s).abs() < 1e-6, "{d:?}");
    }
}
