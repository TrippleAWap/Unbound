//! What to repeat, and what not, so that the stream comes out shortest.

use super::{
    class_of, length_kind, Bits, Model, Part, State, ALIGN_BITS, DICTIONARY, FAR, LENGTH_KINDS,
    LONGEST, POSITIONS, SHORTEST,
};

/// Data gone through at a time.
pub(crate) const PIECE: usize = 1 << 19;

/// Earlier places looked at for each byte.
const PLACES: usize = 96;
/// Bytes after which the way found to be cheapest is taken, and prices are worked out anew.
const SETTLED_AFTER: usize = 4096;
/// No place.
const NOWHERE: u32 = u32::MAX;

/// `count` bytes as they are, then `len` bytes again from `distance` before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Step {
    pub count: u16,
    pub len: u16,
    pub distance: u32,
}

/// Data that becomes one stream, and where its bytes were before.
pub(crate) struct Block<'a> {
    data: &'a [u8],
    /// Per byte: the last place before it with the same [`slot`] for its first four.
    before: Vec<u32>,
}

/// Where `bytes` are in a table of `1 << slot_bits`.
fn slot(bytes: u32, slot_bits: u32) -> usize {
    (bytes.wrapping_mul(0x9E37_79B1) >> (32 - slot_bits)) as usize
}

/// How many bytes are the same from both places on, up to `end` for the later one.
fn same(data: &[u8], earlier: usize, at: usize, end: usize) -> usize {
    let (a, b) = (&data[earlier..], &data[at..end]);
    let mut len = 0;
    while let (Some(x), Some(y)) = (a[len..].first_chunk(), b[len..].first_chunk()) {
        let different = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if different != 0 {
            return len + (different.trailing_zeros() / 8) as usize;
        }
        len += 8;
    }
    let rest = a[len..].iter().zip(&b[len..]);
    len + rest.take_while(|(x, y)| x == y).count()
}

impl<'a> Block<'a> {
    pub fn new(data: &'a [u8]) -> Block<'a> {
        // With fewer slots than bytes, most of what shares one isn't the same.
        let slot_bits = data.len().max(1).ilog2().clamp(8, 24);
        let mut latest = vec![NOWHERE; 1 << slot_bits];
        let place = |(i, bytes): (usize, &[u8])| {
            let bytes = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            std::mem::replace(&mut latest[slot(bytes, slot_bits)], i as u32)
        };
        let mut before: Vec<u32> = data.windows(4).enumerate().map(place).collect();
        before.resize(data.len(), NOWHERE);
        Block { data, before }
    }

    /// How the piece that starts at `start` is best put together.
    pub fn steps(&self, start: usize) -> Vec<Step> {
        let end = self.data.len().min(start + PIECE);
        let mut search = Search {
            block: self,
            end,
            near: Near::new(),
            found: Vec::new(),
        };
        let mut model = Model::new();
        let mut prices = Prices::new(&mut model);
        let mut priced = start;
        let mut path = Path::default();
        let mut steps = Steps::default();
        let mut at = start;
        while at < end {
            if at - priced >= SETTLED_AFTER {
                prices = Prices::new(&mut model);
                priced = at;
            }
            path.find(&mut search, &mut model, &prices, at);
            for part in path.parts.drain(..).rev() {
                model.code(&mut Learn, self.data, at, part);
                at += part.len();
                steps.push(part);
            }
        }
        steps.finish()
    }
}

/// Parts put together as [`Step`]s.
#[derive(Default)]
struct Steps {
    done: Vec<Step>,
    /// Bytes since the last repetition.
    count: u16,
}

impl Steps {
    fn push(&mut self, part: Part) {
        if part == Part::Byte && self.count < u16::MAX {
            self.count += 1;
            return;
        }
        let (len, distance) = match part {
            Part::Again { len, distance } => (len as u16, distance),
            Part::Byte => (0, 0),
        };
        self.done.push(Step {
            count: self.count,
            len,
            distance,
        });
        self.count = u16::from(part == Part::Byte);
    }

    fn finish(mut self) -> Vec<Step> {
        if self.count > 0 {
            self.done.push(Step {
                count: self.count,
                ..Step::default()
            });
        }
        self.done
    }
}

impl Part {
    fn len(self) -> usize {
        match self {
            Part::Byte => 1,
            Part::Again { len, .. } => len as usize,
        }
    }
}

/// Changes the odds as writing does.
struct Learn;

impl Bits for Learn {
    #[inline(always)]
    fn bit(&mut self, odds: &mut u16, bit: bool) {
        super::more_likely(odds, bit);
    }

    fn even_bits(&mut self, _: u32, _: u32) {}
}

/// Sixteenths of a bit.
type Price = u32;
const BIT: Price = 16;

/// What a bit costs, by how likely it is, of 128: minus the logarithm.
const PRICES: [u8; 128] = {
    let mut prices = [0; 128];
    let mut i = 0;
    while i < prices.len() {
        // Squaring doubles the logarithm, so each round gives one more binary digit of it.
        let (mut likelihood, mut log) = ((i as u32) << 4 | 8, 0);
        let mut round = 0;
        while round < 4 {
            likelihood *= likelihood;
            log <<= 1;
            while likelihood >= 1 << 16 {
                likelihood >>= 1;
                log += 1;
            }
            round += 1;
        }
        prices[i] = (11 * BIT - 15 - log) as u8;
        i += 1;
    }
    prices
};

#[inline(always)]
fn price(odds: u16, bit: bool) -> Price {
    let likelihood = if bit { 2047 - odds } else { odds };
    Price::from(PRICES[usize::from(likelihood >> 4) & 127])
}

/// Adds up what bits cost, and leaves the odds as they are.
struct Cost(Price);

impl Bits for Cost {
    #[inline(always)]
    fn bit(&mut self, odds: &mut u16, bit: bool) {
        self.0 += price(*odds, bit);
    }

    fn even_bits(&mut self, count: u32, _: u32) {
        self.0 += count * BIT;
    }
}

#[inline(always)]
fn cost(code: impl FnOnce(&mut Cost)) -> Price {
    let mut cost = Cost(0);
    code(&mut cost);
    cost.0
}

/// Prices of lengths and distances, worked out once for many.
struct Prices {
    lengths: Vec<[Price; POSITIONS]>,
    known_lengths: Vec<[Price; POSITIONS]>,
    near: [[Price; NEAR]; LENGTH_KINDS],
    classes: [[Price; 64]; LENGTH_KINDS],
    align: [Price; 1 << ALIGN_BITS],
}

/// All bits of distances up to this have odds of their own.
const NEAR: usize = 1 << (FAR / 2);

impl Prices {
    fn new(model: &mut Model) -> Prices {
        let of_lengths = |lengths: &mut super::Lengths| {
            let mut of = |len: u32| {
                std::array::from_fn(|position| match len {
                    0..SHORTEST => 0,
                    _ => cost(|c| lengths.code(c, position, len)),
                })
            };
            (0..=LONGEST as u32).map(&mut of).collect()
        };
        let kinds: [u32; LENGTH_KINDS] = std::array::from_fn(|kind| SHORTEST + kind as u32);
        Prices {
            lengths: of_lengths(&mut model.lengths),
            known_lengths: of_lengths(&mut model.known_lengths),
            near: kinds
                .map(|len| std::array::from_fn(|i| cost(|c| model.distance(c, len, i as u32 + 1)))),
            classes: kinds.map(|len| {
                let odds = &mut model.classes[length_kind(len)];
                std::array::from_fn(|class| {
                    let class = class as u32;
                    let even_bits = (class / 2).saturating_sub(1 + ALIGN_BITS);
                    even_bits * BIT + cost(|c| c.tree(odds, 6, class))
                })
            }),
            align: std::array::from_fn(|low| {
                cost(|c| c.reverse_tree(&mut model.align, ALIGN_BITS, low as u32))
            }),
        }
    }

    #[inline(always)]
    fn distance(&self, len: usize, distance: u32) -> Price {
        let value = distance - 1;
        let kind = length_kind(len as u32);
        match self.near[kind].get(value as usize) {
            Some(price) => *price,
            None => {
                let low = value as usize % self.align.len();
                self.classes[kind][class_of(value) as usize] + self.align[low]
            }
        }
    }
}

/// The latest places of two and of three bytes. Repetitions this short are only worth it from
/// nearby, so a piece needs no others than its own.
struct Near {
    twos: Vec<u32>,
    threes: Vec<u32>,
}

impl Near {
    const SLOT_BITS: u32 = 16;

    fn new() -> Near {
        Near {
            twos: vec![NOWHERE; 1 << Self::SLOT_BITS],
            threes: vec![NOWHERE; 1 << Self::SLOT_BITS],
        }
    }

    /// Where the two and the three bytes at `at` were last; now they are there.
    fn pass(&mut self, data: &[u8], at: usize) -> [u32; 2] {
        let Some([a, b, c]) = data[at..].first_chunk() else {
            return [NOWHERE; 2];
        };
        let two = &mut self.twos[usize::from(u16::from_le_bytes([*a, *b]))];
        let three = u32::from_le_bytes([*a, *b, *c, 0]);
        let three = &mut self.threes[slot(three, Self::SLOT_BITS)];
        [two, three].map(|place| std::mem::replace(place, at as u32))
    }
}

/// Finds what repeats.
struct Search<'a> {
    block: &'a Block<'a>,
    end: usize,
    near: Near,
    /// Lengths and distances of what the current bytes repeat: ever longer, from ever farther.
    found: Vec<(usize, u32)>,
}

impl Search<'_> {
    /// Fills [`Self::found`] for the bytes at `at`.
    fn look(&mut self, at: usize) {
        self.found.clear();
        let data = self.block.data;
        let end = self.end.min(at + LONGEST);
        let mut longest = SHORTEST as usize - 1;
        let mut look = |place: u32| {
            let earlier = place as usize;
            // Most places aren't better, as the byte that would make them so shows.
            if at + longest < end && data[at + longest] == data[earlier + longest] {
                let len = same(data, earlier, at, end);
                if len > longest {
                    longest = len;
                    self.found.push((len, (at - earlier) as u32));
                }
            }
            longest
        };
        let in_reach = |place: u32| place != NOWHERE && at - place as usize <= DICTIONARY;
        for place in self.near.pass(data, at) {
            if in_reach(place) {
                look(place);
            }
        }
        let mut place = self.block.before[at];
        for _ in 0..PLACES {
            if !in_reach(place) || look(place) >= LONGEST {
                break;
            }
            place = self.block.before[place as usize];
        }
    }
}

/// The cheapest way found to a place.
#[derive(Clone, Copy)]
struct Way {
    price: Price,
    /// Its last part, but for `then`.
    part: Part,
    /// If not 0, this many bytes are then repeated from the last distance. If `part` is a
    /// repetition too, a byte comes in between.
    then: u32,
    /// Of what comes next.
    state: State,
    last: [u32; 4],
}

const NO_WAY: Way = Way {
    price: Price::MAX,
    part: Part::Byte,
    then: 0,
    state: State::NEW,
    last: [1; 4],
};

impl Way {
    /// Its last parts, the very last first.
    fn parts(&self) -> impl Iterator<Item = Part> + use<> {
        let part = self.part;
        let distance = match part {
            Part::Again { distance, .. } => distance,
            Part::Byte => self.last[0],
        };
        let then = (self.then > 0).then_some(Part::Again {
            len: self.then,
            distance,
        });
        let between = (self.then > 0 && part != Part::Byte).then_some(Part::Byte);
        then.into_iter().chain(between).chain([part])
    }

    /// Turns the state and distances of where it comes from into those of where it leads.
    fn arrive(&mut self) {
        let mut parts = [None; 3];
        for (slot, part) in parts.iter_mut().zip(self.parts()) {
            *slot = Some(part);
        }
        for part in parts.into_iter().rev().flatten() {
            self.state = self.state.after(part, &self.last);
            if let Part::Again { distance, .. } = part {
                super::remember(&mut self.last, distance);
            }
        }
    }
}

/// The cheapest way through some of the data.
#[derive(Default)]
struct Path {
    /// To each place from the first on.
    ways: Vec<Way>,
    /// What was found, last part first.
    parts: Vec<Part>,
}

impl Path {
    fn find(&mut self, search: &mut Search<'_>, model: &mut Model, prices: &Prices, start: usize) {
        self.ways.clear();
        self.ways.push(Way {
            price: 0,
            state: model.state,
            last: model.last,
            ..NO_WAY
        });
        let mut i = 0;
        loop {
            if i > 0 {
                self.ways[i].arrive();
            }
            if i >= SETTLED_AFTER || start + i == search.end {
                break;
            }
            if let Some(long) = self.go_on(search, model, prices, i, start + i) {
                let inside = start + i + 1..start + i + long.len();
                inside.for_each(|at| _ = search.near.pass(search.block.data, at));
                self.parts.push(long);
                break;
            }
            i += 1;
        }
        while i > 0 {
            let first = self.parts.len();
            self.parts.extend(self.ways[i].parts());
            i -= self.parts[first..].iter().map(|p| p.len()).sum::<usize>();
        }
    }

    /// Adds the ways on from place `i`, which is `at` in the data. If as much as
    /// possible is repeated, gives that instead.
    fn go_on(
        &mut self,
        search: &mut Search<'_>,
        model: &mut Model,
        prices: &Prices,
        i: usize,
        at: usize,
    ) -> Option<Part> {
        let data = search.block.data;
        let end = search.end.min(at + LONGEST);
        let from = self.ways[i];
        let known = from.last.map(|distance| match distance as usize {
            distance if distance <= at => same(data, at - distance, at, end),
            _ => 0,
        });
        search.look(at);

        let longest_known = known.into_iter().zip(from.last).rev().max_by_key(|k| k.0);
        let longest_found = search.found.last().copied();
        let mut longest = [longest_known, longest_found].into_iter().flatten();
        // Nothing is better than the most there can be.
        if let Some((len, distance)) = longest.find(|(len, _)| *len == LONGEST) {
            return Some(again(len, distance));
        }

        let mut ways = Ways {
            ways: &mut self.ways,
            i,
            at,
            from,
            data,
            end: search.end,
            prices,
        };
        let (state, position) = (from.state, at % POSITIONS);
        let is_again = model.is_again[state.0][position];
        let byte = from.price
            + price(is_again, false)
            + cost(|c| model.byte(c, data, at, state, from.last[0]));
        ways.offer(1, byte, Part::Byte, 0);
        if known[0] == 0 {
            ways.and_more(model, Part::Byte, byte);
        }

        let is_again = from.price + price(is_again, true);
        let is_known = is_again + price(model.is_known[state.0], true);
        if known[0] > 0 {
            let one = is_known
                + price(model.is_older[0][state.0], false)
                + price(model.is_long[state.0][position], false);
            ways.offer(1, one, again(1, from.last[0]), 0);
        }
        for (which, (most, distance)) in known.into_iter().zip(from.last).enumerate() {
            if most < SHORTEST as usize || from.last[..which].contains(&distance) {
                continue;
            }
            let mut is_this = is_known + cost(|c| model.which(c, state, which));
            if which == 0 {
                is_this += price(model.is_long[state.0][position], true);
            }
            let price = |len: usize| is_this + prices.known_lengths[len][position];
            for len in SHORTEST as usize..=most {
                ways.offer(len, price(len), again(len, distance), 0);
            }
            ways.and_more(model, again(most, distance), price(most));
        }

        let is_new = is_again + price(model.is_known[state.0], false);
        let mut least = SHORTEST as usize;
        for &(most, distance) in &search.found {
            if !from.last.contains(&distance) {
                let price = |len: usize| {
                    is_new + prices.lengths[len][position] + prices.distance(len, distance)
                };
                for len in least..=most {
                    ways.offer(len, price(len), again(len, distance), 0);
                }
                ways.and_more(model, again(most, distance), price(most));
            }
            least = most + 1;
        }
        None
    }
}

fn again(len: usize, distance: u32) -> Part {
    let len = len as u32;
    Part::Again { len, distance }
}

/// The ways on from one place.
struct Ways<'a> {
    ways: &'a mut Vec<Way>,
    /// The place, and where it is in the data.
    i: usize,
    at: usize,
    from: Way,
    data: &'a [u8],
    end: usize,
    prices: &'a Prices,
}

impl Ways<'_> {
    /// Takes the way `len` bytes on if it is the cheapest to there.
    #[inline(always)]
    fn offer(&mut self, len: usize, price: Price, part: Part, then: u32) {
        let to = self.i + len;
        if self.ways.len() <= to {
            self.ways.resize(to + 1, NO_WAY);
        }
        let way = &mut self.ways[to];
        if price < way.price {
            *way = Way {
                price,
                part,
                then,
                ..self.from
            };
        }
    }

    /// Offers `part`, which costs `price`, together with what repeats from the same distance after
    /// the byte that ended it, or after `part` if that is the byte.
    fn and_more(&mut self, model: &mut Model, part: Part, mut price: Price) {
        let (data, last) = (self.data, &self.from.last);
        let (mut at, mut state) = (self.at, self.from.state);
        let mut distance = last[0];
        if let Part::Again { len, distance: own } = part {
            (at, state, distance) = (at + len as usize, state.after(part, last), own);
        }
        let next = at + 1;
        if distance as usize > next || next >= self.end {
            return;
        }
        let end = self.end.min(next + LONGEST);
        let more = same(data, next - distance as usize, next, end);
        if more < SHORTEST as usize {
            return;
        }
        if part != Part::Byte {
            price += self::price(model.is_again[state.0][at % POSITIONS], false)
                + cost(|c| model.byte(c, data, at, state, distance));
        }
        let state = state.after(Part::Byte, last);
        let position = next % POSITIONS;
        price += self::price(model.is_again[state.0][position], true)
            + self::price(model.is_known[state.0], true)
            + self::price(model.is_older[0][state.0], false)
            + self::price(model.is_long[state.0][position], true)
            + self.prices.known_lengths[more][position];
        self.offer(next - self.at + more, price, part, more as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compression::{decompress, lzma_raw_for_test, CompressionType};

    /// Checks that `data` comes back the same, and gives its packed size.
    fn packed_size(data: &[u8]) -> usize {
        let packed = lzma_raw_for_test(data);
        let back = decompress(CompressionType::Lzma, &packed, data.len()).unwrap();
        assert!(back == data, "{} bytes came back changed", data.len());
        packed.len()
    }

    fn noise(len: usize) -> Vec<u8> {
        let mut state = 5u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        (0..len).map(|_| next()).collect()
    }

    #[test]
    fn comes_back_the_same() {
        for len in [0, 1, 2, 3, 4, 5, 9, 300, 70_000] {
            packed_size(&noise(len));
            packed_size(&vec![7; len]);
        }
        let numbers = (0..60_000u32).map(|i| (i * i / 7).to_string());
        let text = numbers.collect::<String>().into_bytes();
        assert!(packed_size(&text) < text.len() / 2);
        // All lengths, from many distances.
        let noise = noise(10_000);
        let copies = (0..3000).flat_map(|i| &noise[i * 31 % 9000..][..i % 290]);
        let copies: Vec<u8> = copies.copied().collect();
        assert!(packed_size(&copies) < copies.len() / 10);
    }

    #[test]
    fn pieces_repeat_those_before_them() {
        let half = noise(PIECE + PIECE / 2 + 1);
        let twice = [&half[..], &half].concat();
        assert!(packed_size(&twice) < half.len() + half.len() / 20);
        // Readers no longer have what is farther back.
        let far = [&half[..], &vec![0; DICTIONARY], &half].concat();
        assert!(packed_size(&far) > half.len() * 2);
    }
}
