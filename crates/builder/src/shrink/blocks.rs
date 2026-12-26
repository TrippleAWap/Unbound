//! Block-compressed texels that repeat more. Every part of a block ([`Unit`]) may become one that
//! came before it, or take only the steps of one with new ends, whichever is worth it: the bits
//! that saves against how much the texels change.

use super::units::{Steps, Texels, Unit, Wanted};

/// Units this many positions back or less are looked at.
const WINDOW: usize = 256;
/// Different steps looked at.
const STEPS_WINDOW: usize = 64;

/// Bits it takes to say that a unit goes on repeating where the one before it did.
const GOES_ON: f32 = 2.0;
/// Bits it takes to say where to repeat from.
const REPEATS: f32 = 22.0;
/// Bits a byte takes that doesn't repeat.
const NEW_BYTE: f32 = 7.2;

/// How much more a change counts where all texels are nearly the same: there it shows as an edge.
const FLAT_WEIGHT: f32 = 10.0;
/// Standard deviation of the texels from which on nothing more is added.
const BUSY: f32 = 18.0;
/// The most the squared difference of a texel may be on average, weighted.
const MOST: f32 = 60.0;

struct Known {
    unit: [u8; 16],
    at: usize,
    texels: Texels,
    /// Of each channel's values.
    sums: [i32; 4],
}

impl Known {
    /// The least the texels of both can differ, from the sums of their channels alone.
    fn least_difference(&self, sums: &[i32; 4]) -> f32 {
        let squares = (0..4)
            .map(|i| (self.sums[i] - sums[i]) as f32)
            .map(|d| d * d);
        squares.sum::<f32>() / 16.0
    }
}

struct KnownSteps {
    /// A unit that has them.
    unit: [u8; 16],
    steps: Steps,
}

/// A ring of what was seen last of one kind of unit.
#[derive(Default)]
struct Seen {
    units: Vec<Known>,
    next_unit: usize,
    steps: Vec<KnownSteps>,
    next_steps: usize,
}

struct Choice {
    unit: [u8; 16],
    texels: Texels,
    /// Where it repeats another unit from.
    from: Option<usize>,
    cost: f32,
}

/// Changes `data`, blocks of `units` each. `tolerance`: the squared difference of a texel that is
/// worth a bit.
pub(super) fn repeat_more(data: &mut [u8], units: &[Unit], tolerance: f32) {
    let mut seen: Vec<Seen> = units.iter().map(|_| Seen::default()).collect();
    // Of all units so far, to go on repeating.
    let mut all: Vec<([u8; 16], Texels)> = Vec::new();
    let mut from: Option<usize> = None;
    let block_size: usize = units.iter().map(|u| u.size()).sum();
    for block in data.chunks_exact_mut(block_size) {
        let mut rest = block;
        for (kind, seen) in units.iter().zip(&mut seen) {
            let (unit, after) = rest.split_at_mut(kind.size());
            rest = after;
            let at = all.len();
            let goes_on = from
                .map(|f| f + 1)
                .filter(|f| (at - f).is_multiple_of(units.len()));
            let goes_on = goes_on.map(|f| (f, &all[f]));
            let chosen = choose(*kind, unit, seen, goes_on, tolerance);
            unit.copy_from_slice(&chosen.unit[..kind.size()]);
            from = chosen.from;
            seen.note(*kind, &chosen, at);
            all.push((chosen.unit, chosen.texels));
        }
    }
}

fn choose(
    kind: Unit,
    unit: &[u8],
    seen: &Seen,
    goes_on: Option<(usize, &([u8; 16], Texels))>,
    tolerance: f32,
) -> Choice {
    let texels = kind.decode(unit);
    let weight = weight(&texels, kind.channels());
    let per_square = weight / (16.0 * tolerance);
    let most = MOST * 16.0 / weight;
    let mut own = [0; 16];
    own[..unit.len()].copy_from_slice(unit);
    let mut best = Choice {
        unit: own,
        texels,
        from: None,
        cost: unit.len() as f32 * NEW_BYTE,
    };
    let mut try_unit = |unit: &[u8; 16], other: &Texels, from: Option<usize>, bits: f32| {
        if bits >= best.cost {
            return;
        }
        let error = difference(&texels, other) as f32;
        let cost = bits + error * per_square;
        if cost < best.cost && error <= most {
            best = Choice {
                unit: *unit,
                texels: *other,
                from,
                cost,
            };
        }
    };
    if let Some((at, (unit, other))) = goes_on {
        try_unit(unit, other, Some(at), GOES_ON);
    }
    let sums = channel_sums(&texels);
    for known in &seen.units {
        if known.least_difference(&sums) > most {
            continue;
        }
        try_unit(&known.unit, &known.texels, Some(known.at), REPEATS);
    }
    let bits = REPEATS + kind.ends_size() as f32 * NEW_BYTE;
    if bits >= best.cost {
        return best;
    }
    let wanted = Wanted::new(&texels, kind.channels());
    for known in &seen.steps {
        if bits >= best.cost {
            break;
        }
        let (ends, least) = known.steps.fit(&wanted);
        if bits + least * per_square >= best.cost || least > most {
            continue;
        }
        let size = kind.size();
        let Some(made) = kind.with_ends_for(&known.unit[..size], &ends) else {
            continue;
        };
        let other = kind.decode(&made[..size]);
        let error = difference(&texels, &other) as f32;
        let cost = bits + error * per_square;
        if cost < best.cost && error <= most {
            best = Choice {
                unit: made,
                texels: other,
                from: None,
                cost,
            };
        }
    }
    best
}

fn channel_sums(texels: &Texels) -> [i32; 4] {
    let mut sums = [0; 4];
    for texel in texels.as_chunks::<4>().0 {
        (0..4).for_each(|i| sums[i] += i32::from(texel[i]));
    }
    sums
}

/// How much a change of these texels counts: more, the more alike they are.
fn weight(texels: &Texels, channels: usize) -> f32 {
    let variance = |channel: usize| {
        let values = texels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|t| f32::from(t[channel]));
        let mean = values.clone().sum::<f32>() / 16.0;
        values.map(|v| (v - mean) * (v - mean)).sum::<f32>() / 16.0
    };
    let most = (0..channels).map(variance).fold(0.0, f32::max);
    let busy = (most / (BUSY * BUSY)).min(1.0);
    FLAT_WEIGHT + (1.0 - FLAT_WEIGHT) * busy
}

fn difference(a: &Texels, b: &Texels) -> u32 {
    let squares = a.iter().zip(b).map(|(a, b)| {
        let d = i32::from(i16::from(*a) - i16::from(*b));
        (d * d) as u32
    });
    squares.sum()
}

impl Seen {
    fn note(&mut self, kind: Unit, chosen: &Choice, at: usize) {
        if let Some(known) = self.units.iter_mut().find(|k| k.unit == chosen.unit) {
            known.at = at;
            return;
        }
        let known = Known {
            unit: chosen.unit,
            at,
            texels: chosen.texels,
            sums: channel_sums(&chosen.texels),
        };
        put(&mut self.units, &mut self.next_unit, WINDOW, known);
        let (from, size) = (kind.ends_size(), kind.size());
        let steps = &chosen.unit[from..size];
        if self.steps.iter().any(|k| k.unit[from..size] == *steps) {
            return;
        }
        if let Some(steps) = kind.steps(&chosen.unit[..size]) {
            let unit = chosen.unit;
            let known = KnownSteps { unit, steps };
            put(&mut self.steps, &mut self.next_steps, STEPS_WINDOW, known);
        }
    }
}

/// Puts `item` in a ring of at most `size`, in place of the oldest.
fn put<T>(ring: &mut Vec<T>, next: &mut usize, size: usize, item: T) {
    if ring.len() < size {
        ring.push(item);
    } else {
        ring[*next] = item;
        *next = (*next + 1) % size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BC4 blocks of a slope with a little noise, which never repeat.
    fn noisy() -> Vec<u8> {
        let mut state = 1u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        let block = |i: usize| {
            let low = 60 + (i / 8) as u8;
            let mut block = [low + 3 + next() % 3, low, 0, 0, 0, 0, 0, 0];
            block[2..].iter_mut().for_each(|b| *b = next());
            block
        };
        (0..512).flat_map(block).collect()
    }

    fn different_blocks(data: &[u8]) -> usize {
        let blocks = data.as_chunks::<8>().0.iter();
        blocks.collect::<std::collections::HashSet<_>>().len()
    }

    #[test]
    fn repeats_more_and_changes_little() {
        let before = noisy();
        let mut after = before.clone();
        repeat_more(&mut after, &[Unit::Channel], 2.0);
        assert!(different_blocks(&after) < different_blocks(&before) * 3 / 4);
        for (a, b) in before.as_chunks::<8>().0.iter().zip(after.as_chunks().0) {
            let b: &[u8; 8] = b;
            let error = difference(&Unit::Channel.decode(a), &Unit::Channel.decode(b));
            assert!(error as f32 <= MOST * 16.0, "{a:?} {b:?}: {error}");
        }
    }

    #[test]
    fn never_makes_a_texel_see_through() {
        // Red blocks, then a red one of which one texel is see-through.
        let red = [0x00, 0xF8, 0x00, 0x00, 0, 0, 0, 0];
        let hole = [0x00, 0x00, 0x00, 0xF8, 0x57, 0x55, 0x55, 0x55];
        let mut data = [red, red, hole, red].concat();
        let before = data.clone();
        let color = Unit::Color { always_four: false };
        repeat_more(&mut data, &[color], 1000.0);
        let texels =
            |data: &[u8]| -> Vec<u8> { data.chunks(8).flat_map(|b| color.decode(b)).collect() };
        assert_eq!(texels(&data), texels(&before));
    }
}
