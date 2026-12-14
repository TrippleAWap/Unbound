// Adapted from texture2ddecoder 0.1.2 (https://github.com/UniversalGameExtraction/texture2ddecoder),
// which is dual licensed MIT OR Apache-2.0; it is used here under the MIT license.
//
// Copyright (c) the texture2ddecoder contributors
//
// Permission is hereby granted, free of charge, to any
// person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the
// Software without restriction, including without
// limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of
// the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice
// shall be included in all copies or substantial portions
// of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
// ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
// TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
// PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
// SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
// CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
// IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
//
// Changes from the original src/bcn/bc6.rs (with the tables it uses from src/bcn/consts.rs and the
// bit reader from src/bitreader.rs):
// - A block decodes to 16 RGB texels as IEEE 754 half-float bit patterns instead of 8-bit BGRA
//   clamped to 0..=1.
// - Only the unsigned variant (BC6H_UF16) is kept; the signed paths are removed.
// - The per-mode endpoint bit layouts are tables generated from the original match arms, and the
//   mode table lists only the 14 valid modes. Only the 32 partitions BC6H can address are kept.
// - The bit reader works on the block as one 128-bit integer, so no input can index out of bounds.
// - Unsigned endpoints are unquantized as in the Direct3D 11 reference: the maximum value
//   `2^bits - 1` maps to 0xFFFF. The original tested `2^(bits-1)` instead, which sent that
//   mid-range endpoint to 65504 and the maximum one slightly below it. `decode::<true>` keeps the
//   original behavior for the differential test only.
// - Mode 0x0F (16-bit endpoints, 4-bit deltas) masks the summed endpoints to 16 bits. The original
//   computed `1u16 << 16` there, which panics with overflow checks and gives a zero mask without.

//! BC6H unsigned half-float (`BC6H_UF16`, Unity `TextureFormat` 24) decoding to half-float texels.
//!
//! A block decodes to 16 RGB texels as IEEE 754 half-float bit patterns, row-major from the block's
//! first row: the texel order of the 8-bit BCn decoders. Reserved modes decode to zero, like the
//! original decoder. No input can make the decoder panic.

/// Channel indices into the endpoint arrays.
const R: u8 = 0;
const G: u8 = 1;
const B: u8 = 2;

/// One run of a mode's endpoint layout: `(channel, endpoint, bit count, shift)`. The next
/// `bit count` bits of the block go to bits `shift..` of endpoint `endpoint` (0 = w, 1 = x, 2 = y,
/// 3 = z in the Direct3D naming) of `channel`.
type Step = (u8, u8, u8, u8);

// Endpoint layouts by mode value, in bitstream order after the mode bits.
#[rustfmt::skip]
const MODE_0: &[Step] = &[
    (G, 2, 1, 4), (B, 2, 1, 4), (B, 3, 1, 4), (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0),
    (R, 1, 5, 0), (G, 3, 1, 4), (G, 2, 4, 0), (G, 1, 5, 0), (B, 3, 1, 0), (G, 3, 4, 0),
    (B, 1, 5, 0), (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 5, 0), (B, 3, 1, 2), (R, 3, 5, 0),
    (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_1: &[Step] = &[
    (G, 2, 1, 5), (G, 3, 1, 4), (G, 3, 1, 5), (R, 0, 7, 0), (B, 3, 1, 0), (B, 3, 1, 1),
    (B, 2, 1, 4), (G, 0, 7, 0), (B, 2, 1, 5), (B, 3, 1, 2), (G, 2, 1, 4), (B, 0, 7, 0),
    (B, 3, 1, 3), (B, 3, 1, 5), (B, 3, 1, 4), (R, 1, 6, 0), (G, 2, 4, 0), (G, 1, 6, 0),
    (G, 3, 4, 0), (B, 1, 6, 0), (B, 2, 4, 0), (R, 2, 6, 0), (R, 3, 6, 0),
];
#[rustfmt::skip]
const MODE_2: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 5, 0), (R, 0, 1, 10), (G, 2, 4, 0),
    (G, 1, 4, 0), (G, 0, 1, 10), (B, 3, 1, 0), (G, 3, 4, 0), (B, 1, 4, 0), (B, 0, 1, 10),
    (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 5, 0), (B, 3, 1, 2), (R, 3, 5, 0), (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_3: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 10, 0), (G, 1, 10, 0), (B, 1, 10, 0),
];
#[rustfmt::skip]
const MODE_6: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 4, 0), (R, 0, 1, 10), (G, 3, 1, 4),
    (G, 2, 4, 0), (G, 1, 5, 0), (G, 0, 1, 10), (G, 3, 4, 0), (B, 1, 4, 0), (B, 0, 1, 10),
    (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 4, 0), (B, 3, 1, 0), (B, 3, 1, 2), (R, 3, 4, 0),
    (G, 2, 1, 4), (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_7: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 9, 0), (R, 0, 1, 10), (G, 1, 9, 0),
    (G, 0, 1, 10), (B, 1, 9, 0), (B, 0, 1, 10),
];
#[rustfmt::skip]
const MODE_10: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 4, 0), (R, 0, 1, 10), (B, 2, 1, 4),
    (G, 2, 4, 0), (G, 1, 4, 0), (G, 0, 1, 10), (B, 3, 1, 0), (G, 3, 4, 0), (B, 1, 5, 0),
    (B, 0, 1, 10), (B, 2, 4, 0), (R, 2, 4, 0), (B, 3, 1, 1), (B, 3, 1, 2), (R, 3, 4, 0),
    (B, 3, 1, 4), (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_11: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 8, 0), (R, 0, 1, 11), (R, 0, 1, 10),
    (G, 1, 8, 0), (G, 0, 1, 11), (G, 0, 1, 10), (B, 1, 8, 0), (B, 0, 1, 11), (B, 0, 1, 10),
];
#[rustfmt::skip]
const MODE_14: &[Step] = &[
    (R, 0, 9, 0), (B, 2, 1, 4), (G, 0, 9, 0), (G, 2, 1, 4), (B, 0, 9, 0), (B, 3, 1, 4),
    (R, 1, 5, 0), (G, 3, 1, 4), (G, 2, 4, 0), (G, 1, 5, 0), (B, 3, 1, 0), (G, 3, 4, 0),
    (B, 1, 5, 0), (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 5, 0), (B, 3, 1, 2), (R, 3, 5, 0),
    (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_15: &[Step] = &[
    (R, 0, 10, 0), (G, 0, 10, 0), (B, 0, 10, 0), (R, 1, 4, 0), (R, 0, 1, 15), (R, 0, 1, 14),
    (R, 0, 1, 13), (R, 0, 1, 12), (R, 0, 1, 11), (R, 0, 1, 10), (G, 1, 4, 0), (G, 0, 1, 15),
    (G, 0, 1, 14), (G, 0, 1, 13), (G, 0, 1, 12), (G, 0, 1, 11), (G, 0, 1, 10), (B, 1, 4, 0),
    (B, 0, 1, 15), (B, 0, 1, 14), (B, 0, 1, 13), (B, 0, 1, 12), (B, 0, 1, 11), (B, 0, 1, 10),
];
#[rustfmt::skip]
const MODE_18: &[Step] = &[
    (R, 0, 8, 0), (G, 3, 1, 4), (B, 2, 1, 4), (G, 0, 8, 0), (B, 3, 1, 2), (G, 2, 1, 4),
    (B, 0, 8, 0), (B, 3, 1, 3), (B, 3, 1, 4), (R, 1, 6, 0), (G, 2, 4, 0), (G, 1, 5, 0),
    (B, 3, 1, 0), (G, 3, 4, 0), (B, 1, 5, 0), (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 6, 0),
    (R, 3, 6, 0),
];
#[rustfmt::skip]
const MODE_22: &[Step] = &[
    (R, 0, 8, 0), (B, 3, 1, 0), (B, 2, 1, 4), (G, 0, 8, 0), (G, 2, 1, 5), (G, 2, 1, 4),
    (B, 0, 8, 0), (G, 3, 1, 5), (B, 3, 1, 4), (R, 1, 5, 0), (G, 3, 1, 4), (G, 2, 4, 0),
    (G, 1, 6, 0), (G, 3, 4, 0), (B, 1, 5, 0), (B, 3, 1, 1), (B, 2, 4, 0), (R, 2, 5, 0),
    (B, 3, 1, 2), (R, 3, 5, 0), (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_26: &[Step] = &[
    (R, 0, 8, 0), (B, 3, 1, 1), (B, 2, 1, 4), (G, 0, 8, 0), (B, 2, 1, 5), (G, 2, 1, 4),
    (B, 0, 8, 0), (B, 3, 1, 5), (B, 3, 1, 4), (R, 1, 5, 0), (G, 3, 1, 4), (G, 2, 4, 0),
    (G, 1, 5, 0), (B, 3, 1, 0), (G, 3, 4, 0), (B, 1, 6, 0), (B, 2, 4, 0), (R, 2, 5, 0),
    (B, 3, 1, 2), (R, 3, 5, 0), (B, 3, 1, 3),
];
#[rustfmt::skip]
const MODE_30: &[Step] = &[
    (R, 0, 6, 0), (G, 3, 1, 4), (B, 3, 1, 0), (B, 3, 1, 1), (B, 2, 1, 4), (G, 0, 6, 0),
    (G, 2, 1, 5), (B, 2, 1, 5), (B, 3, 1, 2), (G, 2, 1, 4), (B, 0, 6, 0), (G, 3, 1, 5),
    (B, 3, 1, 3), (B, 3, 1, 5), (B, 3, 1, 4), (R, 1, 6, 0), (G, 2, 4, 0), (G, 1, 6, 0),
    (G, 3, 4, 0), (B, 1, 6, 0), (B, 2, 4, 0), (R, 2, 6, 0), (R, 3, 6, 0),
];

/// Subset of each texel (bit `i` = texel `i`) for the 32 two-subset partitions BC6H addresses.
#[rustfmt::skip]
const PARTITIONS: [u16; 32] = [
    0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80, 0xc800, 0xffec, 0xfe80, 0xe800,
    0xffe8, 0xff00, 0xfff0, 0xf000, 0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce,
    0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c,
];

/// Anchor texel of the second subset for each partition (the first subset's anchor is texel 0).
#[rustfmt::skip]
const ANCHORS: [u8; 32] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
];

/// Interpolation weights (out of 64) for 3-bit indices.
const WEIGHTS_3: [u8; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

/// Interpolation weights (out of 64) for 4-bit indices.
const WEIGHTS_4: [u8; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// Endpoint precision and bit layout of one valid mode.
struct Mode {
    /// Endpoints 1..=3 are stored as deltas from endpoint 0.
    transformed: bool,
    /// Two subsets with a 5-bit partition and 3-bit indices; otherwise one subset, 4-bit indices.
    two_subsets: bool,
    /// Endpoint precision in bits.
    endpoint_bits: u32,
    /// Precision of the stored deltas (or second endpoints) per channel.
    delta_bits: [u32; 3],
    /// Endpoint bit layout after the mode bits.
    layout: &'static [Step],
}

/// The mode with the 2-bit (0, 1) or 5-bit value `m`; `None` for reserved values.
fn mode(m: u8) -> Option<Mode> {
    let (transformed, two_subsets, endpoint_bits, delta_bits, layout) = match m {
        0 => (true, true, 10, [5, 5, 5], MODE_0),
        1 => (true, true, 7, [6, 6, 6], MODE_1),
        2 => (true, true, 11, [5, 4, 4], MODE_2),
        3 => (false, false, 10, [10, 10, 10], MODE_3),
        6 => (true, true, 11, [4, 5, 4], MODE_6),
        7 => (true, false, 11, [9, 9, 9], MODE_7),
        10 => (true, true, 11, [4, 4, 5], MODE_10),
        11 => (true, false, 12, [8, 8, 8], MODE_11),
        14 => (true, true, 9, [5, 5, 5], MODE_14),
        15 => (true, false, 16, [4, 4, 4], MODE_15),
        18 => (true, true, 8, [6, 5, 5], MODE_18),
        22 => (true, true, 8, [5, 6, 5], MODE_22),
        26 => (true, true, 8, [5, 5, 6], MODE_26),
        30 => (false, true, 6, [6, 6, 6], MODE_30),
        _ => return None,
    };
    Some(Mode {
        transformed,
        two_subsets,
        endpoint_bits,
        delta_bits,
        layout,
    })
}

/// Reads a block's bits from bit 0 upward (little-endian, least significant bit first). Reads past
/// bit 127 yield zero bits.
struct Bits {
    block: u128,
    pos: u32,
}

impl Bits {
    fn new(block: &[u8; 16]) -> Self {
        Self {
            block: u128::from_le_bytes(*block),
            pos: 0,
        }
    }

    /// Reads the next `n` bits (at most 16).
    fn read(&mut self, n: u32) -> u16 {
        let v = self.block.checked_shr(self.pos).unwrap_or(0) as u16 & low_mask(n);
        self.pos = self.pos.saturating_add(n);
        v
    }
}

/// The `n` low bits set (all 16 for `n >= 16`).
fn low_mask(n: u32) -> u16 {
    u16::MAX.checked_shr(16u32.saturating_sub(n)).unwrap_or(0)
}

/// Sign-extends the low `bits` bits of `v`.
fn sign_extend(v: u16, bits: u32) -> u16 {
    match bits {
        1..=16 => {
            let m = 1u16 << (bits - 1);
            (v ^ m).wrapping_sub(m)
        }
        _ => v,
    }
}

/// The block's mode and its endpoints after delta decoding and before unquantization, indexed
/// `[channel][endpoint]`, plus the reader positioned at the partition and index bits. `None` for
/// reserved modes.
fn endpoints(block: &[u8; 16]) -> Option<(Mode, [[u16; 4]; 3], Bits)> {
    let mut bits = Bits::new(block);
    let mut m = bits.read(2) as u8;
    if m & 2 != 0 {
        m |= (bits.read(3) as u8) << 2;
    }
    let mode = mode(m)?;
    let mut ep = [[0u16; 4]; 3];
    for &(channel, endpoint, count, shift) in mode.layout {
        ep[usize::from(channel)][usize::from(endpoint)] |= bits.read(u32::from(count)) << shift;
    }
    if mode.transformed {
        let mask = low_mask(mode.endpoint_bits);
        let endpoints = if mode.two_subsets { 4 } else { 2 };
        for (channel, &delta_bits) in ep.iter_mut().zip(&mode.delta_bits) {
            let base = channel[0];
            for e in channel.iter_mut().take(endpoints).skip(1) {
                *e = sign_extend(*e, delta_bits).wrapping_add(base) & mask;
            }
        }
    }
    Some((mode, ep, bits))
}

/// Unquantizes an unsigned endpoint of `bits` precision to 16 bits (Direct3D 11 reference). With
/// `COMPAT` the maximum-value test uses `2^(bits-1)` like texture2ddecoder 0.1.2; only the
/// differential test asks for that.
fn unquantize<const COMPAT: bool>(v: u16, bits: u32) -> u16 {
    if bits >= 15 {
        return v;
    }
    let v = u32::from(v);
    let max = if COMPAT {
        1 << bits.saturating_sub(1)
    } else {
        (1 << bits) - 1
    };
    if v == 0 {
        0
    } else if v == max {
        u16::MAX
    } else {
        (((v << 16) + 0x8000) >> bits).min(0xFFFF) as u16
    }
}

/// Decodes one 16-byte block to 16 RGB half-float texels (bit patterns), row-major from the
/// block's first row. Reserved modes decode to zero.
pub(crate) fn decode_block(block: &[u8; 16]) -> [[u16; 3]; 16] {
    decode::<false>(block)
}

fn decode<const COMPAT: bool>(block: &[u8; 16]) -> [[u16; 3]; 16] {
    let mut out = [[0u16; 3]; 16];
    let Some((mode, ep, mut bits)) = endpoints(block) else {
        return out;
    };
    let mut unq = [[0u16; 4]; 3];
    for (u, e) in unq.iter_mut().zip(&ep) {
        for (u, &e) in u.iter_mut().zip(e) {
            *u = unquantize::<COMPAT>(e, mode.endpoint_bits);
        }
    }
    let (partition, index_bits, weights): (usize, u32, &[u8]) = if mode.two_subsets {
        (usize::from(bits.read(5)) & 31, 3, &WEIGHTS_3)
    } else {
        (0, 4, &WEIGHTS_4)
    };
    for (i, texel) in out.iter_mut().enumerate() {
        let subset = if mode.two_subsets {
            usize::from((PARTITIONS[partition] >> i) & 1)
        } else {
            0
        };
        let anchor = if subset == 1 {
            usize::from(ANCHORS[partition])
        } else {
            0
        };
        let index = bits.read(index_bits - u32::from(i == anchor));
        let w = u32::from(weights.get(usize::from(index)).copied().unwrap_or(0));
        for (t, u) in texel.iter_mut().zip(&unq) {
            let (a, b) = (u32::from(u[2 * subset]), u32::from(u[2 * subset + 1]));
            let v = (a * (64 - w) + b * w + 32) >> 6;
            // finish_unquantize: scale the 16-bit magnitude by 31/64 into half-float bits.
            *t = ((v * 31) >> 6) as u16;
        }
    }
    out
}

/// Decodes a `width` x `height` image whose blocks are stored row-major to RGB half-float texels in
/// the same row order. `None` when `data` holds fewer blocks than the image needs; the output is
/// allocated only after that check.
pub(crate) fn decode_image(data: &[u8], width: usize, height: usize) -> Option<Vec<[u16; 3]>> {
    if width == 0 || height == 0 {
        return Some(Vec::new());
    }
    let blocks_x = width.div_ceil(4);
    let need = blocks_x.checked_mul(height.div_ceil(4))?.checked_mul(16)?;
    let (blocks, _) = data.get(..need)?.as_chunks::<16>();
    let mut out = vec![[0u16; 3]; width.checked_mul(height)?];
    for (b, block) in blocks.iter().enumerate() {
        let (x0, y0) = (b % blocks_x * 4, b / blocks_x * 4);
        for (i, texel) in decode_block(block).into_iter().enumerate() {
            let (x, y) = (x0 + i % 4, y0 + i / 4);
            if x < width && y < height {
                if let Some(o) = out.get_mut(y * width + x) {
                    *o = texel;
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod test_blocks {
    //! Block builders shared with the texture tests.

    /// Least-significant-bit-first writer for a 128-bit block.
    #[derive(Default)]
    pub struct Writer {
        v: u128,
        pos: u32,
    }

    impl Writer {
        /// Appends the low `n` bits of `value`.
        pub fn put(&mut self, value: u32, n: u32) -> &mut Self {
            self.v |= (u128::from(value) & ((1u128 << n) - 1)) << self.pos;
            self.pos += n;
            self
        }

        /// The finished block; every one of the 128 bits must have been written.
        pub fn block(&self) -> [u8; 16] {
            assert_eq!(self.pos, 128, "block has {} bits", self.pos);
            self.v.to_le_bytes()
        }
    }

    /// Mode 3 (`00011`): one subset, two 10-bit endpoints stored directly, 4-bit indices (3 for the
    /// anchor texel 0).
    pub fn mode3(e0: [u32; 3], e1: [u32; 3], indices: [u32; 16]) -> [u8; 16] {
        let mut w = Writer::default();
        w.put(0b00011, 5);
        for c in e0.into_iter().chain(e1) {
            w.put(c, 10);
        }
        for (i, x) in indices.into_iter().enumerate() {
            w.put(x, if i == 0 { 3 } else { 4 });
        }
        w.block()
    }

    /// A block whose 16 texels all have the 10-bit endpoint color `rgb`.
    pub fn solid(rgb: [u32; 3]) -> [u8; 16] {
        mode3(rgb, rgb, [0; 16])
    }
}

#[cfg(test)]
mod tests {
    use super::test_blocks::{mode3, solid, Writer};
    use super::*;
    use crate::mesh::f16_to_f32;

    /// Fixed-seed xorshift64 generator.
    struct XorShift(u64);

    impl XorShift {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn block(&mut self) -> [u8; 16] {
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&self.next().to_le_bytes());
            b[8..].copy_from_slice(&self.next().to_le_bytes());
            b
        }
    }

    /// The 2-bit or 5-bit mode value of a block.
    fn mode_value(block: &[u8; 16]) -> u8 {
        if block[0] & 2 != 0 {
            block[0] & 31
        } else {
            block[0] & 1
        }
    }

    /// texture2ddecoder's 8-bit conversion: `(f * 255)` clamped to `0..=255`, truncated.
    fn to_u8(h: u16) -> u8 {
        (f16_to_f32(h) * 255.0).clamp(0.0, 255.0) as u8
    }

    #[test]
    fn mode3_block_decodes_to_reference_halves() {
        let mut indices = [0; 16];
        indices[5] = 15;
        indices[10] = 8;
        let block = mode3([1023, 0, 512], [0, 1023, 256], indices);
        let t = decode_block(&block);
        // Endpoint 0: 1023 -> 0xFFFF -> 0x7BFF (65504); 0 -> 0; 512 -> 32800 -> 0x3E0F (~1.515).
        assert_eq!(t[0], [0x7BFF, 0x0000, 0x3E0F]);
        // Index 15 (weight 64) is endpoint 1: 0; 1023 -> 0x7BFF; 256 -> 16416 -> 0x1F0F.
        assert_eq!(t[5], [0x0000, 0x7BFF, 0x1F0F]);
        // Index 8 (weight 34): (a * 30 + b * 34 + 32) >> 6, then * 31 >> 6.
        assert_eq!(t[10], [0x3A20, 0x41DF, 0x2D97]);
        assert!(t
            .iter()
            .enumerate()
            .all(|(i, x)| i == 5 || i == 10 || *x == t[0]));
        assert_eq!(f16_to_f32(t[0][2]), 1.0 + 527.0 / 1024.0);
        // texture2ddecoder sends the mid-range endpoint 512 to 65504 and 1023 to 0x7BF0.
        assert_eq!(decode::<true>(&block)[0], [0x7BF0, 0x0000, 0x7BFF]);
    }

    #[test]
    fn solid_block_is_uniform() {
        let t = decode_block(&solid([300, 600, 900]));
        assert!(t.iter().all(|x| *x == t[0]));
        assert_ne!(t[0], [0; 3]);
        // 600 -> ((600 << 16) + 0x8000) >> 10 = 38432 -> 38432 * 31 >> 6 = 18615.
        assert_eq!(t[0][1], 18615);
    }

    #[test]
    fn mode15_sums_deltas_modulo_16_bits() {
        // Mode 0x0F: 16-bit base endpoints (bits 10..16 stored reversed), 4-bit signed deltas.
        let (r0, g0, b0) = (0x0000u32, 0x4000u32, 0xFFFFu32);
        let (dr, dg, db) = (0xF, 0x7, 0x1); // -1, +7, +1
        let mut w = Writer::default();
        w.put(0b01111, 5).put(r0, 10).put(g0, 10).put(b0, 10);
        for (base, delta) in [(r0, dr), (g0, dg), (b0, db)] {
            w.put(delta, 4);
            for bit in (10..16).rev() {
                w.put(base >> bit, 1);
            }
        }
        // Texel 0 (3-bit anchor) uses endpoint 0, every other texel endpoint 1.
        w.put(0, 3);
        for _ in 1..16 {
            w.put(15, 4);
        }
        let t = decode_block(&w.block());
        // Endpoint 0: 0 -> 0; 0x4000 -> 0x1F00; 0xFFFF -> 0x7BFF.
        assert_eq!(t[0], [0x0000, 0x1F00, 0x7BFF]);
        // Endpoint 1: 0 - 1 wraps to 0xFFFF -> 0x7BFF; 0x4007 -> 0x1F03; 0xFFFF + 1 wraps to 0.
        assert_eq!(t[1], [0x7BFF, 0x1F03, 0x0000]);
        assert!(t[1..].iter().all(|x| *x == t[1]));
    }

    #[test]
    fn reserved_modes_decode_to_zero() {
        let mut rng = XorShift(0x0123_4567_89AB_CDEF);
        for m in [19u8, 23, 27, 31] {
            let mut block = rng.block();
            block[0] = (block[0] & !31) | m;
            assert_eq!(decode_block(&block), [[0; 3]; 16], "mode {m}");
        }
    }

    #[test]
    fn matches_texture2ddecoder_byte_for_byte() {
        let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
        let mut compared = 0;
        let mut modes = [0u32; 32];
        for _ in 0..4096 {
            let block = rng.block();
            let m = mode_value(&block);
            // The reference computes `1u16 << 16` for mode 0x0F: a panic with overflow checks, a
            // zero delta mask without. That mode is covered by `mode15_sums_deltas_modulo_16_bits`.
            if m == 15 {
                continue;
            }
            let mut reference = [0u32; 16];
            texture2ddecoder::decode_bc6_unsigned(&block, 4, 4, &mut reference).unwrap();
            let ours = decode::<true>(&block);
            let reserved = mode(m).is_none();
            for (i, (px, texel)) in reference.iter().zip(ours).enumerate() {
                let [b, g, r, a] = px.to_le_bytes();
                assert_eq!(texel.map(to_u8), [r, g, b], "block {block:02x?} texel {i}");
                assert_eq!(
                    a,
                    if reserved { 0 } else { 255 },
                    "block {block:02x?} texel {i}"
                );
            }
            modes[usize::from(m)] += 1;
            compared += 1;
        }
        assert!(compared > 3500, "{compared} blocks compared");
        for m in [
            0u8, 1, 2, 3, 6, 7, 10, 11, 14, 18, 22, 26, 30, 19, 23, 27, 31,
        ] {
            assert!(modes[usize::from(m)] > 0, "mode {m} not exercised");
        }
    }

    #[test]
    fn reference_unquantization_differs_only_at_the_quirk_endpoints() {
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        let mut differing = 0;
        for _ in 0..20_000 {
            let block = rng.block();
            let Some((mode, ep, _)) = endpoints(&block) else {
                continue;
            };
            let bits = mode.endpoint_bits;
            let quirk = bits < 15
                && ep
                    .iter()
                    .flatten()
                    .any(|&e| u32::from(e) == 1 << (bits - 1) || u32::from(e) == (1 << bits) - 1);
            if decode::<true>(&block) != decode::<false>(&block) {
                assert!(quirk, "block {block:02x?} differs without a quirk endpoint");
                differing += 1;
            }
        }
        assert!(differing > 0);
    }

    #[test]
    fn arbitrary_blocks_never_panic() {
        let mut rng = XorShift(7);
        for _ in 0..100_000 {
            let _ = decode_block(&rng.block());
        }
        for m in 0u8..32 {
            for _ in 0..256 {
                let mut block = rng.block();
                block[0] = (block[0] & !31) | m;
                let _ = decode_block(&block);
            }
        }
        for fill in [0x00, 0xFF, 0xAA, 0x55] {
            let _ = decode_block(&[fill; 16]);
        }
    }

    #[test]
    fn image_places_blocks_and_crops_partial_ones() {
        let colors = [[100, 0, 0], [0, 200, 0], [0, 0, 300], [400, 400, 400]];
        let data: Vec<u8> = colors.iter().flat_map(|&c| solid(c)).collect();
        let img = decode_image(&data, 6, 5).unwrap();
        assert_eq!(img.len(), 30);
        for y in 0..5 {
            for x in 0..6 {
                let block = (y / 4) * 2 + x / 4;
                assert_eq!(
                    img[y * 6 + x],
                    decode_block(&solid(colors[block]))[0],
                    "texel {x},{y}"
                );
            }
        }
        assert!(decode_image(&data[..63], 6, 5).is_none());
        assert_eq!(decode_image(&data, 0, 5), Some(Vec::new()));
        assert!(decode_image(&[0; 16], usize::MAX, usize::MAX).is_none());
    }
}
