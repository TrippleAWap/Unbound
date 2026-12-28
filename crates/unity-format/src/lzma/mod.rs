//! LZMA1 streams made on many threads. The format is one long chain in which every bit depends on
//! those before it, but choosing what to repeat, which takes nearly all the time, needs only the
//! data. So that is done for pieces of the data side by side ([`Block::steps`]), and what they
//! chose is then written into a single stream ([`stream`]).

mod parse;

pub(crate) use parse::{Block, Step, PIECE};

/// How far back a reader can repeat, Unity's setting.
pub(crate) const DICTIONARY: usize = 8 << 20;
/// Bits of a position (`pb`) and of the last byte (`lc`) that the coding depends on, Unity's too.
const POSITION_BITS: u32 = 2;
const LAST_BYTE_BITS: u32 = 3;
const POSITIONS: usize = 1 << POSITION_BITS;

/// `block` as Unity stores it: `[props u8][dictSize u32 LE]`, then the stream of these steps.
pub(crate) fn stream(block: &[u8], steps: impl Iterator<Item = Step>) -> Vec<u8> {
    let mut encoder = Encoder::new(block.len() / 4);
    encoder
        .out
        .push((POSITION_BITS * 45 + LAST_BYTE_BITS) as u8);
    encoder.out.extend((DICTIONARY as u32).to_le_bytes());
    let mut model = Model::new();
    let mut at = 0;
    for step in steps {
        for _ in 0..step.count {
            model.code(&mut encoder, block, at, Part::Byte);
            at += 1;
        }
        let (len, distance) = (u32::from(step.len), step.distance);
        // One byte again is only possible from where the last ones came from. Another piece may have
        // had others.
        let part = match len {
            0 => continue,
            1 if distance != model.last[0] => Part::Byte,
            _ => Part::Again { len, distance },
        };
        model.code(&mut encoder, block, at, part);
        at += len as usize;
    }
    encoder.finish()
}

/// What a stream is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Byte,
    /// `len` bytes again from `distance` before.
    Again {
        len: u32,
        distance: u32,
    },
}

/// Takes the bits of a stream: to write them, or only to learn from or price them.
trait Bits {
    /// `odds`: how likely it is a 0, of 2048.
    fn bit(&mut self, odds: &mut u16, bit: bool);

    /// The lowest `count` bits of `value`, highest first, all as likely 0 as 1.
    fn even_bits(&mut self, count: u32, value: u32);

    /// The lowest `count` bits of `value`, highest first, each with odds that depend on those
    /// before it.
    #[inline(always)]
    fn tree(&mut self, odds: &mut [u16], count: u32, value: u32) {
        let mut node = 1;
        for i in (0..count).rev() {
            let bit = value >> i & 1;
            self.bit(&mut odds[node], bit != 0);
            node = node << 1 | bit as usize;
        }
    }

    /// [`Self::tree`], lowest bit first. `odds` starts at that of the first bit.
    #[inline(always)]
    fn reverse_tree(&mut self, odds: &mut [u16], count: u32, value: u32) {
        let mut node = 1;
        for i in 0..count {
            let bit = value >> i & 1;
            self.bit(&mut odds[node - 1], bit != 0);
            node = node << 1 | bit as usize;
        }
    }
}

const EVEN: u16 = 1024;

/// The lengths of one kind of repetition.
struct Lengths {
    is_longer: [u16; 2],
    short: [[u16; 8]; POSITIONS],
    middle: [[u16; 8]; POSITIONS],
    long: [u16; 256],
}

impl Lengths {
    const NEW: Lengths = Lengths {
        is_longer: [EVEN; 2],
        short: [[EVEN; 8]; POSITIONS],
        middle: [[EVEN; 8]; POSITIONS],
        long: [EVEN; 256],
    };

    #[inline(always)]
    fn code(&mut self, bits: &mut impl Bits, position: usize, len: u32) {
        let more = len - SHORTEST;
        bits.bit(&mut self.is_longer[0], more >= 8);
        if more < 8 {
            return bits.tree(&mut self.short[position], 3, more);
        }
        bits.bit(&mut self.is_longer[1], more >= 16);
        if more < 16 {
            bits.tree(&mut self.middle[position], 3, more - 8);
        } else {
            bits.tree(&mut self.long, 8, more - 16);
        }
    }
}

/// Bytes repeated at least, but for one from the last distance, and at most.
const SHORTEST: u32 = 2;
const LONGEST: usize = SHORTEST as usize + 16 + 255;
/// Distances have their highest bits coded apart, by how long the repetition is.
const LENGTH_KINDS: usize = 4;
/// Size classes of distances from which on not all bits have odds of their own.
const FAR: u32 = 14;
const ALIGN_BITS: u32 = 4;

fn length_kind(len: u32) -> usize {
    (len - SHORTEST).min(LENGTH_KINDS as u32 - 1) as usize
}

/// The size class of a distance less one: its two highest bits and how many follow.
fn class_of(value: u32) -> u32 {
    match value {
        0..4 => value,
        _ => {
            let highest = value.ilog2();
            highest << 1 | (value >> (highest - 1) & 1)
        }
    }
}

/// What the last few parts were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State(usize);

impl State {
    const COUNT: usize = 12;
    const NEW: State = State(0);

    fn is_after_repetition(self) -> bool {
        self.0 >= 7
    }

    /// The state after `part`. `last`: the last distances before it.
    fn after(self, part: Part, last: &[u32; 4]) -> State {
        let after_byte = !self.is_after_repetition();
        State(match part {
            Part::Byte => match self.0 {
                0..4 => 0,
                4..10 => self.0 - 3,
                _ => self.0 - 6,
            },
            Part::Again { distance, .. } if !last.contains(&distance) => {
                if after_byte {
                    7
                } else {
                    10
                }
            }
            Part::Again { len: 1, .. } if after_byte => 9,
            Part::Again { .. } if after_byte => 8,
            Part::Again { .. } => 11,
        })
    }
}

/// Makes `distance` the first of the last ones. Gives which of them it was.
fn remember(last: &mut [u32; 4], distance: u32) -> Option<usize> {
    let known = last.iter().position(|d| *d == distance);
    last[..=known.unwrap_or(3)].rotate_right(1);
    last[0] = distance;
    known
}

/// What the coding of the next part depends on.
struct Model {
    state: State,
    /// Distances of the last repetitions, the latest first.
    last: [u32; 4],
    is_again: [[u16; POSITIONS]; State::COUNT],
    is_known: [u16; State::COUNT],
    is_older: [[u16; State::COUNT]; 3],
    is_long: [[u16; POSITIONS]; State::COUNT],
    /// By the highest bits of the byte before.
    bytes: Vec<[u16; 0x300]>,
    lengths: Lengths,
    known_lengths: Lengths,
    classes: [[u16; 64]; LENGTH_KINDS],
    near: [u16; 115],
    align: [u16; 1 << ALIGN_BITS],
}

impl Model {
    fn new() -> Model {
        Model {
            state: State::NEW,
            last: [1; 4],
            is_again: [[EVEN; POSITIONS]; State::COUNT],
            is_known: [EVEN; State::COUNT],
            is_older: [[EVEN; State::COUNT]; 3],
            is_long: [[EVEN; POSITIONS]; State::COUNT],
            bytes: vec![[EVEN; 0x300]; 1 << LAST_BYTE_BITS],
            lengths: Lengths::NEW,
            known_lengths: Lengths::NEW,
            classes: [[EVEN; 64]; LENGTH_KINDS],
            near: [EVEN; 115],
            align: [EVEN; 1 << ALIGN_BITS],
        }
    }

    /// Codes the `part` of `data` that starts at `at`.
    #[inline(always)]
    fn code(&mut self, bits: &mut impl Bits, data: &[u8], at: usize, part: Part) {
        let (position, state) = (at % POSITIONS, self.state);
        self.state = state.after(part, &self.last);
        let again = &mut self.is_again[state.0][position];
        bits.bit(again, part != Part::Byte);
        let Part::Again { len, distance } = part else {
            return self.byte(bits, data, at, state, self.last[0]);
        };
        let known = remember(&mut self.last, distance);
        bits.bit(&mut self.is_known[state.0], known.is_some());
        let Some(known) = known else {
            self.lengths.code(bits, position, len);
            return self.distance(bits, len, distance);
        };
        self.which(bits, state, known);
        if known == 0 {
            bits.bit(&mut self.is_long[state.0][position], len != 1);
        }
        if len != 1 {
            self.known_lengths.code(bits, position, len);
        }
    }

    /// Which of the last distances it is.
    #[inline(always)]
    fn which(&mut self, bits: &mut impl Bits, state: State, known: usize) {
        for (i, is_older) in self.is_older.iter_mut().enumerate().take(known + 1) {
            bits.bit(&mut is_older[state.0], known > i);
        }
    }

    /// The byte at `at`. `last`: the last distance.
    #[inline(always)]
    fn byte(&mut self, bits: &mut impl Bits, data: &[u8], at: usize, state: State, last: u32) {
        let before = at.checked_sub(1).map_or(0, |i| data[i]);
        let odds = &mut self.bytes[usize::from(before >> (8 - LAST_BYTE_BITS))];
        let byte = u32::from(data[at]);
        if !state.is_after_repetition() {
            return bits.tree(&mut odds[..0x100], 8, byte);
        }
        // The repetition ended here, so the byte differs from the one that would have been next.
        let not = usize::from(data[at - last as usize]);
        let (mut node, mut same) = (1, 0x100);
        for i in (0..8).rev() {
            let expected = (not >> i & 1) * same;
            let bit = byte >> i & 1;
            bits.bit(&mut odds[same + expected + node], bit != 0);
            node = node << 1 | bit as usize;
            if (bit != 0) != (expected != 0) {
                same = 0;
            }
        }
    }

    #[inline(always)]
    fn distance(&mut self, bits: &mut impl Bits, len: u32, distance: u32) {
        let value = distance - 1;
        let class = class_of(value);
        bits.tree(&mut self.classes[length_kind(len)], 6, class);
        if class < 4 {
            return;
        }
        let low_bits = (class >> 1) - 1;
        let base = (2 | class & 1) << low_bits;
        let low = value - base;
        if class < FAR {
            let odds = &mut self.near[(base - class) as usize..];
            bits.reverse_tree(odds, low_bits, low);
        } else {
            bits.even_bits(low_bits - ALIGN_BITS, low >> ALIGN_BITS);
            bits.reverse_tree(&mut self.align, ALIGN_BITS, low);
        }
    }
}

#[inline(always)]
fn more_likely(odds: &mut u16, bit: bool) {
    if bit {
        *odds -= *odds >> 5;
    } else {
        *odds += (2048 - *odds) >> 5;
    }
}

struct Encoder {
    out: Vec<u8>,
    range: u32,
    low: u64,
    /// A byte that may still get one more, and how many 255s come after it.
    held: u8,
    full: usize,
}

impl Encoder {
    /// Below this, a range takes in another byte.
    const SMALL: u32 = 1 << 24;

    fn new(capacity: usize) -> Self {
        Encoder {
            out: Vec::with_capacity(capacity),
            range: u32::MAX,
            low: 0,
            held: 0,
            full: 0,
        }
    }

    fn put(&mut self) {
        let carry = (self.low >> 32) as u8;
        let byte = (self.low >> 24) as u8;
        if carry != 0 || byte != 0xff {
            self.out.push(self.held.wrapping_add(carry));
            let full = std::iter::repeat_n(0xffu8.wrapping_add(carry), self.full);
            self.out.extend(full);
            (self.held, self.full) = (byte, 0);
        } else {
            self.full += 1;
        }
        self.low = (self.low & 0x00ff_ffff) << 8;
    }

    fn widen(&mut self) {
        if self.range < Self::SMALL {
            self.range <<= 8;
            self.put();
        }
    }

    fn finish(mut self) -> Vec<u8> {
        (0..5).for_each(|_| self.put());
        self.out
    }
}

impl Bits for Encoder {
    #[inline(always)]
    fn bit(&mut self, odds: &mut u16, bit: bool) {
        let of_zero = (self.range >> 11) * u32::from(*odds);
        if bit {
            self.low += u64::from(of_zero);
            self.range -= of_zero;
        } else {
            self.range = of_zero;
        }
        more_likely(odds, bit);
        self.widen();
    }

    fn even_bits(&mut self, count: u32, value: u32) {
        for i in (0..count).rev() {
            self.range >>= 1;
            if value >> i & 1 != 0 {
                self.low += u64::from(self.range);
            }
            self.widen();
        }
    }
}
