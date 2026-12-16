//! BC7 compression, the format Unity's importer picks on PC for "High Quality" compression
//! (`textureCompression: 2`, VRChat avatars' usual setting).
//!
//! Our own encoder, mode 6 only: one subset, RGBA endpoints of 7 bits plus a p-bit each and
//! 4-bit indices. Endpoints come from the block's principal axis in RGBA, refined once by least
//! squares; each endpoint's p-bit is chosen by trying all four combinations. Unity's encoder
//! also uses BC7's partitioned modes, so its blocks differ from ours (not visibly at this
//! quality; byte-identical texture data is not a goal).

/// BC7 4-bit index weights (out of 64).
const WEIGHTS: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

type Px = [f32; 4];

/// Threads [`compress`] uses on large images (the importer's cap, so the PC stays responsive).
const THREADS: u32 = 3;

/// Compresses an RGBA8 image (rows as given; edge texels repeat to fill partial blocks) into
/// BC7 blocks, 16 bytes per 4×4 block. Large images are split by block rows over a few threads.
pub fn compress(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (bw, bh) = (width.div_ceil(4), height.div_ceil(4));
    let rows = |r: std::ops::Range<u32>| {
        let mut out = Vec::with_capacity((bw * r.len() as u32) as usize * 16);
        for by in r {
            for bx in 0..bw {
                let px: [Px; 16] = std::array::from_fn(|i| {
                    let x = (bx * 4 + (i as u32 % 4)).min(width - 1);
                    let y = (by * 4 + (i as u32 / 4)).min(height - 1);
                    let at = ((y * width + x) * 4) as usize;
                    std::array::from_fn(|k| f32::from(rgba[at + k]))
                });
                out.extend_from_slice(&block(&px));
            }
        }
        out
    };
    if bw * bh < 4096 {
        return rows(0..bh);
    }
    let per = bh.div_ceil(THREADS);
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..THREADS)
            .map(|t| {
                let r = (t * per).min(bh)..((t + 1) * per).min(bh);
                s.spawn(move || rows(r))
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("no panics in block encoding"))
            .collect()
    })
}

/// An endpoint quantized to 7 bits per channel plus a p-bit: `(c7 << 1) | p`.
fn quantize(c: Px, p: u8) -> ([u8; 4], [u8; 4]) {
    let q: [u8; 4] = std::array::from_fn(|k| {
        // Nearest 7-bit value whose 8-bit expansion with this p-bit is closest.
        let v = ((c[k].clamp(0.0, 255.0) - f32::from(p)) / 2.0).round();
        v.clamp(0.0, 127.0) as u8
    });
    let full = q.map(|v| (v << 1) | p);
    (q, full)
}

fn palette(e0: [u8; 4], e1: [u8; 4]) -> [Px; 16] {
    std::array::from_fn(|i| {
        let w = WEIGHTS[i];
        std::array::from_fn(|k| {
            ((64 - w) * u32::from(e0[k]) + w * u32::from(e1[k]) + 32).wrapping_shr(6) as f32
        })
    })
}

fn dist(a: &Px, b: &Px) -> f32 {
    (0..4).map(|k| (a[k] - b[k]).powi(2)).sum()
}

/// Nearest palette entry per texel and the total error. The palette lies on the segment
/// from entry 0 to entry 15, so each texel's projection onto it picks the candidates: the
/// entries around it are searched instead of all sixteen.
fn assign(px: &[Px; 16], pal: &[Px; 16]) -> ([u8; 16], f32) {
    let d: Px = std::array::from_fn(|k| pal[15][k] - pal[0][k]);
    let len2 = d.iter().map(|v| v * v).sum::<f32>();
    let mut idx = [0u8; 16];
    let mut err = 0.0;
    for (i, p) in px.iter().enumerate() {
        let t = if len2 > 0.0 {
            ((0..4).map(|k| (p[k] - pal[0][k]) * d[k]).sum::<f32>() / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let w = t * 64.0;
        let guess = WEIGHTS.partition_point(|&x| (x as f32) < w).min(15);
        let (best, e) = (guess.saturating_sub(2)..=(guess + 1).min(15))
            .map(|j| (j, dist(p, &pal[j])))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("candidates");
        idx[i] = best as u8;
        err += e;
    }
    (idx, err)
}

/// The best quantization of endpoints `a`, `b` over the four p-bit combinations.
fn fit(px: &[Px; 16], a: Px, b: Px) -> (f32, [u8; 4], [u8; 4], [u8; 2], [u8; 16]) {
    let mut best = (f32::MAX, [0; 4], [0; 4], [0; 2], [0; 16]);
    for p0 in 0..2 {
        for p1 in 0..2 {
            let (q0, f0) = quantize(a, p0);
            let (q1, f1) = quantize(b, p1);
            let (idx, err) = assign(px, &palette(f0, f1));
            if err < best.0 {
                best = (err, q0, q1, [p0, p1], idx);
            }
        }
    }
    best
}

fn block(px: &[Px; 16]) -> [u8; 16] {
    let mean: Px = std::array::from_fn(|k| px.iter().map(|p| p[k]).sum::<f32>() / 16.0);
    let mut cov = [[0.0f32; 4]; 4];
    for p in px {
        let d: Px = std::array::from_fn(|k| p[k] - mean[k]);
        for r in 0..4 {
            for c in 0..4 {
                cov[r][c] += d[r] * d[c];
            }
        }
    }
    let mut axis = [1.0f32, 1.0, 1.0, 1.0];
    for _ in 0..8 {
        let n: Px = std::array::from_fn(|r| (0..4).map(|c| cov[r][c] * axis[c]).sum());
        let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            break;
        }
        axis = n.map(|v| v / len);
    }
    let proj = |p: &Px| (0..4).map(|k| (p[k] - mean[k]) * axis[k]).sum::<f32>();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in px {
        let t = proj(p);
        lo = lo.min(t);
        hi = hi.max(t);
    }
    let at = |t: f32| -> Px { std::array::from_fn(|k| mean[k] + axis[k] * t) };
    let mut best = fit(px, at(lo), at(hi));

    // One least-squares refinement of the endpoints for the chosen indices.
    let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    let (mut ax, mut bx) = ([0.0f32; 4], [0.0f32; 4]);
    for (i, p) in px.iter().enumerate() {
        let wb = WEIGHTS[usize::from(best.4[i])] as f32 / 64.0;
        let wa = 1.0 - wb;
        aa += wa * wa;
        ab += wa * wb;
        bb += wb * wb;
        for k in 0..4 {
            ax[k] += wa * p[k];
            bx[k] += wb * p[k];
        }
    }
    let det = aa * bb - ab * ab;
    if det.abs() > 1e-6 {
        let a: Px = std::array::from_fn(|k| (ax[k] * bb - bx[k] * ab) / det);
        let b: Px = std::array::from_fn(|k| (bx[k] * aa - ax[k] * ab) / det);
        let refined = fit(px, a, b);
        if refined.0 < best.0 {
            best = refined;
        }
    }

    // Greedy ±1 steps of each 7-bit endpoint channel while the error drops.
    for _ in 0..2 {
        let mut improved = false;
        for e in 0..2 {
            for k in 0..4 {
                for d in [-1i16, 1] {
                    let (mut q0, mut q1) = (best.1, best.2);
                    let q = if e == 0 { &mut q0 } else { &mut q1 };
                    let v = i16::from(q[k]) + d;
                    if !(0..=127).contains(&v) {
                        continue;
                    }
                    q[k] = v as u8;
                    let full = |q: [u8; 4], p: u8| q.map(|c| (c << 1) | p);
                    let (idx, err) = assign(px, &palette(full(q0, best.3[0]), full(q1, best.3[1])));
                    if err < best.0 {
                        best = (err, q0, q1, best.3, idx);
                        improved = true;
                    }
                }
            }
        }
        if !improved {
            break;
        }
    }

    let (_, mut q0, mut q1, mut p, mut idx) = best;
    // The anchor (texel 0) index is stored without its top bit, so it must be < 8.
    if idx[0] >= 8 {
        std::mem::swap(&mut q0, &mut q1);
        p.swap(0, 1);
        idx = idx.map(|i| 15 - i);
    }
    let mut bits = Bits::default();
    bits.push(1 << 6, 7); // mode 6
    for k in 0..4 {
        bits.push(u128::from(q0[k]), 7);
        bits.push(u128::from(q1[k]), 7);
    }
    bits.push(u128::from(p[0]), 1);
    bits.push(u128::from(p[1]), 1);
    bits.push(u128::from(idx[0]), 3);
    for &i in &idx[1..] {
        bits.push(u128::from(i), 4);
    }
    debug_assert_eq!(bits.len, 128);
    bits.value.to_le_bytes()
}

#[derive(Default)]
struct Bits {
    value: u128,
    len: u32,
}

impl Bits {
    fn push(&mut self, v: u128, n: u32) {
        self.value |= v << self.len;
        self.len += n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes mode 6 blocks (the only mode we write), per the BC7 format.
    fn decode(data: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        for (b, blk) in data.chunks(16).enumerate() {
            let v = u128::from_le_bytes(blk.try_into().unwrap());
            assert_eq!(v & 0x7f, 1 << 6, "mode 6");
            let field = |at: u32, n: u32| ((v >> at) & ((1 << n) - 1)) as u8;
            let (p0, p1) = (field(63, 1), field(64, 1));
            let e0: [u8; 4] = std::array::from_fn(|k| (field(7 + 14 * k as u32, 7) << 1) | p0);
            let e1: [u8; 4] = std::array::from_fn(|k| (field(14 + 14 * k as u32, 7) << 1) | p1);
            let (bx, by) = (b as u32 % w.div_ceil(4), b as u32 / w.div_ceil(4));
            for i in 0..16u32 {
                let idx = if i == 0 {
                    field(65, 3)
                } else {
                    field(68 + 4 * (i - 1), 4)
                };
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x >= w || y >= h {
                    continue;
                }
                let wt = WEIGHTS[usize::from(idx)];
                let at = ((y * w + x) * 4) as usize;
                for k in 0..4 {
                    out[at + k] =
                        (((64 - wt) * u32::from(e0[k]) + wt * u32::from(e1[k]) + 32) >> 6) as u8;
                }
            }
        }
        out
    }

    fn rmse(a: &[u8], b: &[u8]) -> f64 {
        let s: f64 = a
            .iter()
            .zip(b)
            .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
            .sum();
        (s / a.len() as f64).sqrt()
    }

    fn ramp(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        (0..w * h).flat_map(|i| f(i % w, i / w)).collect()
    }

    #[test]
    fn line_gradient_round_trips_closely() {
        // Every channel a function of x: one endpoint line fits each block.
        let img = ramp(64, 32, |x, _| {
            [(x * 4) as u8, (x * 3) as u8, 200, (255 - x * 2) as u8]
        });
        let back = decode(&compress(&img, 64, 32), 64, 32);
        assert!(rmse(&img, &back) < 1.0, "rmse {}", rmse(&img, &back));
    }

    #[test]
    fn planar_gradient_stays_close() {
        // R along x, G along y: no single line fits, the error stays small anyway.
        let img = ramp(64, 32, |x, y| [(x * 4) as u8, (y * 8) as u8, 200, 255]);
        let back = decode(&compress(&img, 64, 32), 64, 32);
        assert!(rmse(&img, &back) < 3.0, "rmse {}", rmse(&img, &back));
    }

    #[test]
    fn flat_and_partial_blocks() {
        // 6×5: partial blocks on both edges. A flat color comes back within 1: mode 6 shares
        // one p-bit across an endpoint's channels, so odd and even channels can't all be exact.
        let img: Vec<u8> = [17u8, 130, 254, 1].repeat(30);
        let data = compress(&img, 6, 5);
        assert_eq!(data.len(), 4 * 16);
        let back = decode(&data, 6, 5);
        assert!(
            img.iter().zip(&back).all(|(a, b)| a.abs_diff(*b) <= 1),
            "{back:?}"
        );
    }

    #[test]
    fn threads_match_one_thread() {
        // 512×512 is split over threads; its rows must come out as one thread makes them.
        let img = ramp(512, 512, |x, y| [x as u8, y as u8, (x ^ y) as u8, 255]);
        let whole = compress(&img, 512, 512);
        let top = compress(&img[..512 * 256 * 4], 512, 256);
        assert_eq!(&whole[..top.len()], &top[..]);
        assert_eq!(decode(&whole, 512, 512).len(), img.len());
    }

    #[test]
    fn noisy_blocks_stay_bounded() {
        // Pseudo-random texels: the worst case for one subset; still far better than 8 bits off.
        let mut s = 0x1234_5678u32;
        let img: Vec<u8> = (0..32 * 32 * 4)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s >> 24) as u8
            })
            .collect();
        let back = decode(&compress(&img, 32, 32), 32, 32);
        assert!(rmse(&img, &back) < 60.0, "rmse {}", rmse(&img, &back));
    }
}
