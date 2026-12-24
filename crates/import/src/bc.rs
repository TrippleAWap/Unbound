//! Block compression of decoded textures into BC1 (opaque) and BC3 (with alpha), the DXT1 and
//! DXT5 formats Unity's importer picks on PC at its default ("Normal Quality") compression.
//! Cuts a texture's GPU memory to 1/8 (BC1) or 1/4 (BC3) of RGBA8.
//!
//! The encoder is our own: endpoints along each block's principal color axis, refined once by
//! least squares, then nearest-palette indices. Its blocks are close to Unity's but not
//! identical, so reference comparisons keep textures uncompressed.

use std::ops::Range;

/// One 4×4 block of RGBA texels, row by row.
type Block = [[u8; 4]; 16];

/// Compresses an RGBA8 image (`width`×`height`, both multiples of 4 for mip 0; smaller mips
/// are padded by repeating edge texels) into BC1 (`alpha` false) or BC3 blocks.
pub fn compress(rgba: &[u8], width: u32, height: u32, alpha: bool) -> Vec<u8> {
    compress_rows(rgba, width, height, alpha, 0..height.div_ceil(4))
}

/// [`compress`] for some of the rows of blocks.
pub fn compress_rows(
    rgba: &[u8],
    width: u32,
    height: u32,
    alpha: bool,
    rows: Range<u32>,
) -> Vec<u8> {
    let bw = width.div_ceil(4);
    let block_bytes = if alpha { 16 } else { 8 };
    let mut out = Vec::with_capacity(bw as usize * rows.len() * block_bytes);
    for by in rows {
        for bx in 0..bw {
            let mut block: Block = [[0; 4]; 16];
            for (i, px) in block.iter_mut().enumerate() {
                let x = (bx * 4 + (i as u32 % 4)).min(width - 1);
                let y = (by * 4 + (i as u32 / 4)).min(height - 1);
                let at = ((y * width + x) * 4) as usize;
                px.copy_from_slice(&rgba[at..at + 4]);
            }
            if alpha {
                out.extend_from_slice(&alpha_block(&block));
            }
            out.extend_from_slice(&color_block(&block));
        }
    }
    out
}

/// Whether any texel is not fully opaque.
pub fn has_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
}

fn to565(c: [f32; 3]) -> u16 {
    let q = |v: f32, max: f32| (v.clamp(0.0, 255.0) * max / 255.0).round() as u16;
    (q(c[0], 31.0) << 11) | (q(c[1], 63.0) << 5) | q(c[2], 31.0)
}

fn from565(c: u16) -> [f32; 3] {
    let r = f32::from((c >> 11) & 31);
    let g = f32::from((c >> 5) & 63);
    let b = f32::from(c & 31);
    // The bit replication decoders use, as floats.
    [
        (r * 8.0 + (r / 4.0).floor()).min(255.0),
        (g * 4.0 + (g / 16.0).floor()).min(255.0),
        (b * 8.0 + (b / 4.0).floor()).min(255.0),
    ]
}

/// The four-color palette of endpoints `c0` > `c1`.
fn palette(c0: u16, c1: u16) -> [[f32; 3]; 4] {
    let (a, b) = (from565(c0), from565(c1));
    let mix = |wa: f32, wb: f32| std::array::from_fn(|k| (a[k] * wa + b[k] * wb) / 3.0);
    [a, b, mix(2.0, 1.0), mix(1.0, 2.0)]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

/// Indices into `palette` and their total error.
fn assign(px: &[[f32; 3]; 16], pal: &[[f32; 3]; 4]) -> ([u8; 16], f32) {
    let mut idx = [0u8; 16];
    let mut err = 0.0;
    for (i, p) in px.iter().enumerate() {
        let (best, e) = (0..4)
            .map(|k| (k, dist(*p, pal[k])))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("four entries");
        idx[i] = best as u8;
        err += e;
    }
    (idx, err)
}

/// Endpoints in 4-color mode (c0 > c1), from two colors.
fn endpoints(a: [f32; 3], b: [f32; 3]) -> (u16, u16) {
    let (c0, c1) = (to565(a), to565(b));
    if c0 >= c1 { (c0, c1) } else { (c1, c0) }
}

fn color_block(block: &Block) -> [u8; 8] {
    let px: [[f32; 3]; 16] =
        std::array::from_fn(|i| std::array::from_fn(|k| f32::from(block[i][k])));
    let mean: [f32; 3] = std::array::from_fn(|k| px.iter().map(|p| p[k]).sum::<f32>() / 16.0);
    // Principal axis by power iteration on the covariance.
    let mut cov = [[0.0f32; 3]; 3];
    for p in &px {
        let d: [f32; 3] = std::array::from_fn(|k| p[k] - mean[k]);
        for r in 0..3 {
            for c in 0..3 {
                cov[r][c] += d[r] * d[c];
            }
        }
    }
    let mut axis = [1.0f32, 1.0, 1.0];
    for _ in 0..8 {
        let n: [f32; 3] = std::array::from_fn(|r| (0..3).map(|c| cov[r][c] * axis[c]).sum());
        let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            break;
        }
        axis = n.map(|v| v / len);
    }
    let proj = |p: &[f32; 3]| (0..3).map(|k| (p[k] - mean[k]) * axis[k]).sum::<f32>();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in &px {
        let t = proj(p);
        lo = lo.min(t);
        hi = hi.max(t);
    }
    let at = |t: f32| std::array::from_fn(|k| mean[k] + axis[k] * t);
    let (mut c0, mut c1) = endpoints(at(hi), at(lo));
    let (mut idx, err) = assign(&px, &palette(c0, c1));
    if c0 != c1 {
        // One least-squares refinement of the endpoints for the chosen indices.
        let w = [
            (1.0, 0.0),
            (0.0, 1.0),
            (2.0 / 3.0, 1.0 / 3.0),
            (1.0 / 3.0, 2.0 / 3.0),
        ];
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut ax, mut bx) = ([0.0f32; 3], [0.0f32; 3]);
        for (i, p) in px.iter().enumerate() {
            let (wa, wb) = w[usize::from(idx[i])];
            aa += wa * wa;
            ab += wa * wb;
            bb += wb * wb;
            for k in 0..3 {
                ax[k] += wa * p[k];
                bx[k] += wb * p[k];
            }
        }
        let det = aa * bb - ab * ab;
        if det.abs() > 1e-6 {
            let a: [f32; 3] = std::array::from_fn(|k| (ax[k] * bb - bx[k] * ab) / det);
            let b: [f32; 3] = std::array::from_fn(|k| (bx[k] * aa - ax[k] * ab) / det);
            let (n0, n1) = endpoints(a, b);
            if n0 != n1 {
                let (i2, e2) = assign(&px, &palette(n0, n1));
                if e2 < err {
                    (c0, c1, idx) = (n0, n1, i2);
                }
            }
        }
    }
    if c0 == c1 {
        // A flat block: every index on c0 (4-color mode needs c0 > c1, so equal endpoints
        // fall into 3-color mode, where index 0 is still c0).
        idx = [0; 16];
    }
    let mut bits = 0u32;
    for (i, &k) in idx.iter().enumerate() {
        bits |= u32::from(k) << (2 * i);
    }
    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&bits.to_le_bytes());
    out
}

/// A BC3 alpha block: 8-value mode (a0 > a1), nearest indices.
fn alpha_block(block: &Block) -> [u8; 8] {
    let a: [u8; 16] = std::array::from_fn(|i| block[i][3]);
    let (lo, hi) = (*a.iter().min().expect("16"), *a.iter().max().expect("16"));
    let mut out = [0u8; 8];
    out[0] = hi;
    out[1] = lo;
    if hi == lo {
        return out;
    }
    let (h, l) = (f32::from(hi), f32::from(lo));
    let values: [f32; 8] = std::array::from_fn(|k| match k {
        0 => h,
        1 => l,
        k => (h * (8 - k) as f32 + l * (k - 1) as f32) / 7.0,
    });
    let mut bits = 0u64;
    for (i, &v) in a.iter().enumerate() {
        let v = f32::from(v);
        let best = (0..8)
            .min_by(|&x, &y| (values[x] - v).abs().total_cmp(&(values[y] - v).abs()))
            .expect("eight values");
        bits |= (best as u64) << (3 * i);
    }
    out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes BC1/BC3 blocks back to RGBA (the formats' published decoding).
    fn decode(data: &[u8], w: u32, h: u32, alpha: bool) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        let bs = if alpha { 16 } else { 8 };
        for (b, blk) in data.chunks(bs).enumerate() {
            let (bx, by) = (b as u32 % w.div_ceil(4), b as u32 / w.div_ceil(4));
            let (ab, cb) = if alpha {
                blk.split_at(8)
            } else {
                (&[][..], blk)
            };
            let c0 = u16::from_le_bytes([cb[0], cb[1]]);
            let c1 = u16::from_le_bytes([cb[2], cb[3]]);
            let pal = if c0 > c1 {
                palette(c0, c1)
            } else {
                let (a, b) = (from565(c0), from565(c1));
                [a, b, std::array::from_fn(|k| (a[k] + b[k]) / 2.0), [0.0; 3]]
            };
            let bits = u32::from_le_bytes([cb[4], cb[5], cb[6], cb[7]]);
            for i in 0..16u32 {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x >= w || y >= h {
                    continue;
                }
                let c = pal[((bits >> (2 * i)) & 3) as usize];
                let at = ((y * w + x) * 4) as usize;
                for k in 0..3 {
                    out[at + k] = c[k].round() as u8;
                }
                out[at + 3] = if alpha {
                    let (a0, a1) = (f32::from(ab[0]), f32::from(ab[1]));
                    let mut eight = [0u8; 8];
                    eight[..6].copy_from_slice(&ab[2..8]);
                    let k = ((u64::from_le_bytes(eight) >> (3 * i)) & 7) as usize;
                    let v = match k {
                        0 => a0,
                        1 => a1,
                        k => (a0 * (8 - k) as f32 + a1 * (k - 1) as f32) / 7.0,
                    };
                    v.round() as u8
                } else {
                    255
                };
            }
        }
        out
    }

    fn gradient(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    128,
                    ((x + y) * 4 % 256) as u8,
                ]
            })
            .collect()
    }

    #[test]
    fn bc1_round_trips_a_gradient_closely() {
        // Along one color line per block, which BC1 represents (a 2D gradient inside a block
        // it cannot).
        let img: Vec<u8> = (0..16 * 8)
            .flat_map(|i| {
                let x = (i % 16) as u8;
                [x * 15, 40 + x * 8, 200 - x * 6, 255]
            })
            .collect();
        let back = decode(&compress(&img, 16, 8, false), 16, 8, false);
        for (a, b) in img.as_chunks::<4>().0.iter().zip(back.as_chunks::<4>().0) {
            for k in 0..3 {
                assert!(
                    (i32::from(a[k]) - i32::from(b[k])).abs() <= 12,
                    "{a:?} {b:?}"
                );
            }
            assert_eq!(b[3], 255);
        }
    }

    #[test]
    fn bc3_keeps_alpha() {
        let img = gradient(8, 8);
        let back = decode(&compress(&img, 8, 8, true), 8, 8, true);
        for (a, b) in img.as_chunks::<4>().0.iter().zip(back.as_chunks::<4>().0) {
            assert!(
                (i32::from(a[3]) - i32::from(b[3])).abs() <= 10,
                "{a:?} {b:?}"
            );
        }
    }

    #[test]
    fn flat_blocks_are_exact_and_small_mips_pad() {
        let img = [200u8, 100, 50, 255].repeat(4);
        let back = decode(&compress(&img, 2, 2, false), 2, 2, false);
        let want = from565(to565([200.0, 100.0, 50.0])).map(|v| v.round() as u8);
        for p in back.as_chunks::<4>().0 {
            assert_eq!(p[..3], want);
        }
    }
}
