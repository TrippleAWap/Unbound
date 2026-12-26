//! The parts of block-compressed texels that stand on their own: the colors of a BC1 or BC3 block,
//! one channel of a BC3, BC4 or BC5 block, or a whole BC7 block. Each has the ends of a range of
//! colors, then where on it every texel is (its steps).

/// Texels of a 4×4 block, four bytes each. Channels a unit doesn't have are 0.
pub(super) type Texels = [u8; 64];

/// How far from the first end to the second each of BC7's 4-bit steps is, of 64.
const BC7_STEPS: [u8; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    /// BC1's: two RGB565 ends and 2-bit steps.
    Color {
        /// Of BC3, where the order of the ends says nothing.
        always_four: bool,
    },
    /// BC4's: two 8-bit ends and 3-bit steps.
    Channel,
    Bc7,
}

/// The steps of a unit, ready to find the ends that fit other texels best.
#[derive(Clone, Debug)]
pub(super) struct Steps {
    /// How much each texel has of the second end, 0 to 1.
    of_second: [f32; 16],
    /// Sums over all texels of the shares of the first end squared, of both multiplied and of the
    /// second squared.
    sums: [f32; 3],
}

impl Unit {
    pub fn size(self) -> usize {
        match self {
            Unit::Color { .. } | Unit::Channel => 8,
            Unit::Bc7 => 16,
        }
    }

    /// Where the steps start.
    pub fn ends_size(self) -> usize {
        match self {
            Unit::Color { .. } => 4,
            Unit::Channel => 2,
            Unit::Bc7 => 8,
        }
    }

    pub fn channels(self) -> usize {
        match self {
            Unit::Color { .. } => 3,
            Unit::Channel => 1,
            Unit::Bc7 => 4,
        }
    }

    pub fn decode(self, unit: &[u8]) -> Texels {
        let mut texels = [0; 64];
        match self {
            Unit::Color { always_four } => {
                let palette = color_palette(unit, always_four);
                let steps = u32::from_le_bytes([unit[4], unit[5], unit[6], unit[7]]);
                for (i, texel) in texels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *texel = palette[(steps >> (2 * i)) as usize & 3];
                }
            }
            Unit::Channel => {
                let palette = channel_palette(unit[0], unit[1]);
                for (i, texel) in texels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    texel[0] = palette[channel_step(unit, i)];
                }
            }
            Unit::Bc7 => {
                let mut pixels = [0; 16];
                texture2ddecoder::decode_bc7_block(unit, &mut pixels);
                for (texel, pixel) in texels.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                    *texel = pixel.to_le_bytes();
                }
            }
        }
        texels
    }

    /// The steps of `unit`, if other ends can be found for them.
    pub fn steps(self, unit: &[u8]) -> Option<Steps> {
        let of_second: [f32; 16] = match self {
            Unit::Color { .. } => {
                let steps = u32::from_le_bytes([unit[4], unit[5], unit[6], unit[7]]);
                if ends565(unit)[0] <= ends565(unit)[1] {
                    return None;
                }
                const SHARES: [f32; 4] = [0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0];
                std::array::from_fn(|i| SHARES[(steps >> (2 * i)) as usize & 3])
            }
            Unit::Channel => {
                if unit[0] <= unit[1] {
                    return None;
                }
                std::array::from_fn(|i| match channel_step(unit, i) {
                    0 => 0.0,
                    1 => 1.0,
                    step => (step - 1) as f32 / 7.0,
                })
            }
            Unit::Bc7 => {
                if !is_mode_6(unit) {
                    return None;
                }
                let bits = u128::from_le_bytes(unit.try_into().ok()?);
                // The first texel's step is a bit shorter: its highest is always 0.
                std::array::from_fn(|i| {
                    let step = match i {
                        0 => (bits >> 65) & 7,
                        i => (bits >> (64 + 4 * i)) & 15,
                    };
                    f32::from(BC7_STEPS[step as usize]) / 64.0
                })
            }
        };
        let mut sums = [0.0; 3];
        for second in of_second {
            let first = 1.0 - second;
            sums[0] += first * first;
            sums[1] += first * second;
            sums[2] += second * second;
        }
        let steps = Steps { of_second, sums };
        // With one step for all texels, any ends around their color would do.
        (steps.determinant() > 1e-3).then_some(steps)
    }

    /// `unit` with the ends that come closest to `ends` ([`Steps::fit`]). `None` if its steps would mean
    /// something else with them.
    pub fn with_ends_for(self, unit: &[u8], ends: &[[f32; 2]; 4]) -> Option<[u8; 16]> {
        let mut made = [0; 16];
        made[..self.size()].copy_from_slice(unit);
        let end = |of: usize, channel: usize| ends[channel][of];
        match self {
            Unit::Color { .. } => {
                let [first, second] = [0, 1].map(|of| {
                    let step = |channel, most: f32| {
                        (end(of, channel) * most / 255.0).round().clamp(0.0, most) as u16
                    };
                    (step(0, 31.0) << 11) | (step(1, 63.0) << 5) | step(2, 31.0)
                });
                // In BC1 the steps would mean other colors. In BC3 they shouldn't, but not all
                // that reads it knows.
                if first <= second {
                    return None;
                }
                made[..2].copy_from_slice(&first.to_le_bytes());
                made[2..4].copy_from_slice(&second.to_le_bytes());
            }
            Unit::Channel => {
                let [first, second] = [0, 1].map(|of| end(of, 0).round().clamp(0.0, 255.0) as u8);
                if first <= second {
                    return None;
                }
                made[..2].copy_from_slice(&[first, second]);
            }
            Unit::Bc7 => {
                // The lowest bit of each end is one for all its channels. That of the second is
                // among the steps.
                let low_of_second = unit[8] & 1;
                let quantized = |of: usize, low: u8| {
                    [0, 1, 2, 3].map(|channel| {
                        let high = (end(of, channel) - f32::from(low)) / 2.0;
                        high.round().clamp(0.0, 127.0) as u8
                    })
                };
                let error = |low: u8| -> f32 {
                    let of = quantized(0, low);
                    (0..4)
                        .map(|c| (f32::from((of[c] << 1) | low) - end(0, c)).powi(2))
                        .sum()
                };
                let low = u8::from(error(1) < error(0));
                let (first, second) = (quantized(0, low), quantized(1, low_of_second));
                let mut bits = 1u64 << 6;
                for channel in 0..4 {
                    // The decoder's texels are blue first, blocks red first.
                    let from = [2, 1, 0, 3][channel];
                    bits |= u64::from(first[from]) << (7 + 14 * channel);
                    bits |= u64::from(second[from]) << (14 + 14 * channel);
                }
                bits |= u64::from(low) << 63;
                made[..8].copy_from_slice(&bits.to_le_bytes());
            }
        }
        Some(made)
    }
}

impl Steps {
    fn determinant(&self) -> f32 {
        self.sums[0] * self.sums[2] - self.sums[1] * self.sums[1]
    }

    /// The ends of each channel that bring these steps closest to what is `wanted`, and the least
    /// the squared differences then add up to.
    pub fn fit(&self, wanted: &Wanted) -> ([[f32; 2]; 4], f32) {
        let mut ends = [[0.0; 2]; 4];
        let mut error = wanted.squares;
        let scale = 1.0 / self.determinant();
        let [aa, ab, bb] = self.sums;
        for (channel, ends) in ends.iter_mut().enumerate().take(wanted.channels) {
            let products: [f32; 16] =
                std::array::from_fn(|i| wanted.values[channel][i] * self.of_second[i]);
            let second = sum(products);
            let first = wanted.sums[channel] - second;
            *ends = [
                (first * bb - second * ab) * scale,
                (second * aa - first * ab) * scale,
            ];
            error -= ends[0] * first + ends[1] * second;
        }
        (ends, error.max(0.0))
    }
}

/// Texels to find ends for, by channel.
pub(super) struct Wanted {
    channels: usize,
    values: [[f32; 16]; 4],
    sums: [f32; 4],
    /// Sum of all values squared.
    squares: f32,
}

impl Wanted {
    pub fn new(texels: &Texels, channels: usize) -> Wanted {
        let values: [[f32; 16]; 4] =
            std::array::from_fn(|c| std::array::from_fn(|i| f32::from(texels[i * 4 + c])));
        let used = &values[..channels];
        Wanted {
            channels,
            sums: values.map(sum),
            squares: used.iter().map(|v| sum(v.map(|v| v * v))).sum(),
            values,
        }
    }
}

/// In four parts at a time, which one instruction adds up.
fn sum(values: [f32; 16]) -> f32 {
    let mut parts = [0.0; 4];
    for four in values.as_chunks::<4>().0 {
        (0..4).for_each(|i| parts[i] += four[i]);
    }
    parts[0] + parts[1] + parts[2] + parts[3]
}

fn is_mode_6(block: &[u8]) -> bool {
    block[0].trailing_zeros() == 6
}

pub(super) fn ends565(unit: &[u8]) -> [u16; 2] {
    [
        u16::from_le_bytes([unit[0], unit[1]]),
        u16::from_le_bytes([unit[2], unit[3]]),
    ]
}

fn color_palette(unit: &[u8], always_four: bool) -> [[u8; 4]; 4] {
    let ends = ends565(unit);
    let [a, b] = ends.map(|end| {
        let (r, g, b) = (end >> 11, (end >> 5) & 63, end & 31);
        [
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
        ]
    });
    let mix = |of_a: u16, of_b: u16| {
        let sum = of_a + of_b;
        let mixed = |i: usize| ((a[i] * of_a + b[i] * of_b + sum / 2) / sum) as u8;
        [mixed(0), mixed(1), mixed(2), 0]
    };
    if always_four || ends[0] > ends[1] {
        [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)]
    } else {
        // The last is see-through, so nothing else may stand in for it: it has the only 255 there.
        [mix(1, 0), mix(0, 1), mix(1, 1), [0, 0, 0, 255]]
    }
}

fn channel_palette(first: u8, second: u8) -> [u8; 8] {
    let (a, b) = (u16::from(first), u16::from(second));
    let mix = |step: u16, of: u16| ((a * (of - step) + b * step + of / 2) / of) as u8;
    let mut palette = [first, second, 0, 0, 0, 0, 0, 255];
    let of = if first > second { 7 } else { 5 };
    for step in 1..of {
        palette[usize::from(step) + 1] = mix(step, of);
    }
    palette
}

fn channel_step(unit: &[u8], texel: usize) -> usize {
    let steps = u64::from_le_bytes(std::array::from_fn(|i| unit[i])) >> 16;
    (steps >> (3 * texel)) as usize & 7
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(size: usize) -> Vec<Vec<u8>> {
        let mut state = 7u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        (0..200)
            .map(|_| (0..size).map(|_| next()).collect())
            .collect()
    }

    /// Decodes a block with the decoder the renderer uses.
    fn reference(
        decode: impl Fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>,
        block: &[u8],
    ) -> Vec<[u8; 4]> {
        let mut pixels = [0; 16];
        decode(block, 4, 4, &mut pixels).unwrap();
        pixels.iter().map(|p| p.to_le_bytes()).collect()
    }

    fn close(a: u8, b: u8) -> bool {
        a.abs_diff(b) <= 1
    }

    #[test]
    fn decodes_as_the_renderer_does() {
        for block in blocks(8) {
            let color = Unit::Color { always_four: false }.decode(&block);
            // Its texels are blue first.
            for (a, b) in color
                .as_chunks::<4>()
                .0
                .iter()
                .zip(reference(texture2ddecoder::decode_bc1, &block))
            {
                assert!(
                    (0..3).all(|i| close(a[i], b[2 - i])),
                    "{block:?}: {a:?} {b:?}"
                );
            }
            let channel = Unit::Channel.decode(&block);
            for (a, b) in channel
                .as_chunks::<4>()
                .0
                .iter()
                .zip(reference(texture2ddecoder::decode_bc4, &block))
            {
                assert!(close(a[0], b[2]), "{block:?}: {a:?} {b:?}");
            }
        }
    }

    /// Ends fitted to what a block already shows bring back about the same texels.
    #[test]
    fn finds_the_ends_again() {
        for kind in [Unit::Color { always_four: false }, Unit::Channel, Unit::Bc7] {
            let mut found = 0;
            for mut block in blocks(kind.size()) {
                if kind == Unit::Bc7 {
                    block[0] = block[0] & 0x80 | 0x40;
                }
                let Some(steps) = kind.steps(&block) else {
                    continue;
                };
                let texels = kind.decode(&block);
                let (ends, least) = steps.fit(&Wanted::new(&texels, kind.channels()));
                assert!(least < 16.0 * 4.0, "{kind:?} {block:?}: {least}");
                let Some(made) = kind.with_ends_for(&block, &ends) else {
                    continue;
                };
                let again = kind.decode(&made[..kind.size()]);
                let most = texels.iter().zip(&again).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(most <= Some(8), "{kind:?} {block:?}: {most:?}");
                found += 1;
            }
            assert!(found > 50, "{kind:?}: {found}");
        }
    }
}
