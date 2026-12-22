//! Reads a gzip file from many places at once. Deflate can only be read from its start, but
//! whoever has read it once can note places to continue from: where a block starts, and the
//! 32 KB of output before it that the block may refer to (zlib's `zran` example).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Mutex, PoisonError};

use flate2::Crc;
use zlib_rs::{Inflate, InflateFlush, Status};

use crate::parallel;

/// How far back a deflate block can refer.
pub(crate) const WINDOW: usize = 32 << 10;
const WINDOW_BITS: u8 = 15;
/// Added to the window's bits when a gzip header comes first.
const GZIP: u8 = 16;
/// Output between two places to continue from. Their windows are most of an index.
const SEGMENT: u64 = if cfg!(test) { 1 << 20 } else { 16 << 20 };
/// Output handed over at a time.
const CHUNK: usize = 1 << 20;
/// Chunks that may wait to be taken.
const WAITING_CHUNKS: usize = 8;
const INPUT: usize = 256 << 10;
/// Input that is certainly enough for [`PROBE`].
const LEAST_INPUT: usize = 64 << 10;
/// Input that may have been taken in but not used yet when a block ends: a bit buffer.
const BUFFERED: usize = 8;
/// Output that tells the bit a block starts at from the others it could be.
const PROBE: usize = 4 << 10;

/// A stretch of the output that can be read without what comes before it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Segment {
    /// Where its first block starts in the file, in bits.
    pub start_bit: u64,
    /// The output right before it.
    pub window: Vec<u8>,
    pub start: u64,
    pub len: u64,
    pub crc: u32,
}

fn damaged() -> String {
    "the package's compressed data is damaged".into()
}

fn unreadable(e: std::io::Error) -> String {
    format!("reading the package: {e}")
}

/// Deflate data that makes no output and ends `bits` bits (less than 8) into its last byte,
/// where that byte's upper bits are the first ones of `next`: with it before them, blocks that
/// start inside a byte can be read from there. Moving their bits instead would break stored
/// blocks, which are aligned.
fn lead_in(bits: u32, next: u8) -> Vec<u8> {
    let mut out = Bits::default();
    if bits % 2 == 1 {
        out.empty_dynamic_block();
    }
    while out.len % 8 != bits {
        out.empty_fixed_block();
    }
    if let Some(last) = out.bytes.last_mut().filter(|_| bits > 0) {
        *last |= next >> bits << bits;
    }
    out.bytes
}

/// Bits as deflate packs them, the lowest first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    len: u32,
}

impl Bits {
    fn push(&mut self, value: u32, bits: u32) {
        for i in 0..bits {
            if self.len.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let last = self.bytes.last_mut().expect("just pushed");
            *last |= ((value >> i & 1) as u8) << (self.len % 8);
            self.len += 1;
        }
    }

    /// 10 bits: not the last block, fixed codes, end of block.
    fn empty_fixed_block(&mut self) {
        self.push(0, 1);
        self.push(1, 2);
        self.push(0, 7);
    }

    /// 91 bits (RFC 1951, 3.2.7): codes for the end of the block and two distances only.
    fn empty_dynamic_block(&mut self) {
        const DISTANCES: u32 = 2;
        const CODE_LENGTHS: u32 = 18;
        self.push(0, 1);
        self.push(2, 2);
        self.push(0, 5);
        self.push(DISTANCES - 1, 5);
        self.push(CODE_LENGTHS - 4, 4);
        // In the order 16, 17, 18, 0, 8 … 1: one bit each for "repeat zero" (18) and "one" (1).
        for i in 0..CODE_LENGTHS {
            self.push(u32::from(i == 2 || i == 17), 3);
        }
        let (one, repeat_zero) = (0, 1);
        for zeros in [138, 118] {
            self.push(repeat_zero, 1);
            self.push(zeros - 11, 7);
        }
        for _ in 0..1 + DISTANCES {
            self.push(one, 1);
        }
        self.push(0, 1);
    }
}

/// Deflate's output from a [`Segment`]'s start on.
struct Continued<R> {
    bytes: R,
    inflate: Inflate,
    input: Vec<u8>,
    used: usize,
    filled: usize,
}

impl<R: Read> Continued<R> {
    /// `bytes` starts with the byte the first block starts in, `bits` into it.
    fn new(mut bytes: R, bits: u32, window: &[u8]) -> Result<Self, String> {
        let mut inflate = Inflate::new(false, WINDOW_BITS);
        if !window.is_empty() {
            inflate.set_dictionary(window).map_err(|_| damaged())?;
        }
        let mut first = [0];
        if bits > 0 {
            bytes.read_exact(&mut first).map_err(unreadable)?;
        }
        let mut input = lead_in(bits, first[0]);
        let filled = input.len();
        input.resize(LEAST_INPUT, 0);
        Ok(Continued {
            bytes,
            inflate,
            input,
            used: 0,
            filled,
        })
    }

    fn fill(&mut self, out: &mut [u8]) -> Result<(), String> {
        let mut done = 0;
        while done < out.len() {
            if self.used == self.filled {
                self.used = 0;
                self.filled = self.bytes.read(&mut self.input).map_err(unreadable)?;
                if self.filled == 0 {
                    return Err(damaged());
                }
            }
            let (before_in, before_out) = (self.inflate.total_in(), self.inflate.total_out());
            let input = &self.input[self.used..self.filled];
            let status = self
                .inflate
                .decompress(input, &mut out[done..], InflateFlush::NoFlush)
                .map_err(|_| damaged())?;
            self.used += (self.inflate.total_in() - before_in) as usize;
            done += (self.inflate.total_out() - before_out) as usize;
            if status == Status::StreamEnd && done < out.len() {
                return Err(damaged());
            }
        }
        Ok(())
    }
}

/// The output of a gzip file, inflated on another thread.
pub(crate) struct Output {
    chunks: Receiver<Vec<u8>>,
    used_up: Sender<Vec<u8>>,
    chunk: Vec<u8>,
    at: usize,
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.chunk.len() {
            let Ok(next) = self.chunks.recv() else {
                return Ok(0);
            };
            let old = std::mem::replace(&mut self.chunk, next);
            // The other side may be done already.
            let _ = self.used_up.send(old);
            self.at = 0;
        }
        let n = buf.len().min(self.chunk.len() - self.at);
        buf[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Lets `take` read what is in `gz`, and finds the segments it can be read in the next time
/// (none if something is wrong with it past what `take` read).
pub(crate) fn read_once<T>(
    gz: impl Read + Send,
    take: impl FnOnce(&mut Output) -> Result<T, String>,
) -> Result<(T, Vec<Segment>), String> {
    let (chunks_in, chunks) = sync_channel(WAITING_CHUNKS);
    let (used_up, empty) = channel();
    std::thread::scope(|s| {
        let inflating = s.spawn(move || Inflating::new(gz, chunks_in, empty).run());
        let mut output = Output {
            chunks,
            used_up,
            chunk: Vec::new(),
            at: 0,
        };
        let taken = take(&mut output);
        if taken.is_ok() {
            while output
                .chunks
                .recv()
                .is_ok_and(|c| output.used_up.send(c).is_ok())
            {}
        }
        drop(output);
        let segments = inflating.join().expect("inflating doesn't panic");
        match (taken, segments) {
            (Ok(t), segments) => Ok((t, segments.unwrap_or_default())),
            (Err(_), Err(e)) => Err(e),
            (Err(e), Ok(_)) => Err(e),
        }
    })
}

struct Inflating<R> {
    gz: R,
    out: SyncSender<Vec<u8>>,
    empty: Receiver<Vec<u8>>,
    inflate: Inflate,
    input: Vec<u8>,
    used: usize,
    filled: usize,
    chunk: Vec<u8>,
    at: usize,
    /// The output right before `chunk`.
    window: Vec<u8>,
    segments: Vec<Segment>,
    /// Of the output since the last segment's start, up to `summed` in `chunk`.
    crc: Crc,
    summed: usize,
}

/// What [`Inflating::step`] came to.
#[derive(PartialEq)]
enum Stop {
    Block,
    End,
    Elsewhere,
}

impl<R: Read> Inflating<R> {
    fn new(gz: R, out: SyncSender<Vec<u8>>, empty: Receiver<Vec<u8>>) -> Self {
        Inflating {
            gz,
            out,
            empty,
            inflate: Inflate::new(true, GZIP + WINDOW_BITS),
            input: vec![0; INPUT],
            used: 0,
            filled: 0,
            chunk: vec![0; CHUNK],
            at: 0,
            window: Vec::new(),
            segments: Vec::new(),
            crc: Crc::new(),
            summed: 0,
        }
    }

    fn run(mut self) -> Result<Vec<Segment>, String> {
        loop {
            let since = self
                .segments
                .last()
                .map(|s| self.inflate.total_out() - s.start);
            let wants_segment = since.is_none_or(|n| n >= SEGMENT);
            let stop = self.step(wants_segment, self.chunk.len())?;
            if stop == Stop::Block && self.start_segment()? == Stop::End || stop == Stop::End {
                break;
            }
            if self.at == self.chunk.len() && !self.send() {
                // Nobody reads on.
                return Ok(Vec::new());
            }
        }
        self.send();
        self.end_segment(self.inflate.total_out());
        Ok(self.segments)
    }

    /// Inflates up to `until` in the chunk, or to the next block if `to_block`.
    fn step(&mut self, to_block: bool, until: usize) -> Result<Stop, String> {
        if self.filled - self.used < LEAST_INPUT {
            self.read_input()?;
        }
        let flush = match to_block {
            true => InflateFlush::Block,
            false => InflateFlush::NoFlush,
        };
        let (before_in, before_out) = (self.inflate.total_in(), self.inflate.total_out());
        let input = &self.input[self.used..self.filled];
        let status = self
            .inflate
            .decompress(input, &mut self.chunk[self.at..until], flush)
            .map_err(|_| damaged())?;
        let read = self.inflate.total_in() - before_in;
        let written = self.inflate.total_out() - before_out;
        self.used += read as usize;
        self.at += written as usize;
        if status == Status::StreamEnd {
            return Ok(Stop::End);
        }
        if read == 0 && written == 0 && self.used == self.filled {
            return Err("the package's compressed data ends early".into());
        }
        // Only a block's end leaves both input and room for output.
        let stopped = to_block && self.used < self.filled && self.at < until;
        Ok(if stopped {
            Stop::Block
        } else {
            Stop::Elsewhere
        })
    }

    /// Reads on, keeping the bytes before what is left that a block may start in.
    fn read_input(&mut self) -> Result<(), String> {
        let keep = self.used.saturating_sub(BUFFERED);
        self.input.copy_within(keep..self.filled, 0);
        self.used -= keep;
        self.filled -= keep;
        while self.filled < self.input.len() {
            let n = self
                .gz
                .read(&mut self.input[self.filled..])
                .map_err(unreadable)?;
            if n == 0 {
                break;
            }
            self.filled += n;
        }
        Ok(())
    }

    /// Hands the chunk over. `false` if nobody takes it.
    fn send(&mut self) -> bool {
        self.crc.update(&self.chunk[self.summed..self.at]);
        self.window = self.window_here();
        let next = self.empty.try_recv().ok().filter(|c| !c.is_empty());
        let mut next = next.unwrap_or_else(|| vec![0; CHUNK]);
        next.resize(CHUNK, 0);
        let mut full = std::mem::replace(&mut self.chunk, next);
        full.truncate(self.at);
        self.at = 0;
        self.summed = 0;
        self.out.send(full).is_ok()
    }

    /// The last output, as far as a block can refer to it.
    fn window_here(&self) -> Vec<u8> {
        let new = &self.chunk[self.at.saturating_sub(WINDOW)..self.at];
        let old = &self.window[self.window.len().saturating_sub(WINDOW - new.len())..];
        [old, new].concat()
    }

    /// Starts a segment at the block that comes next, if what follows is enough to tell its
    /// first bit.
    fn start_segment(&mut self) -> Result<Stop, String> {
        if self.chunk.len() - self.at < PROBE && !self.send() {
            return Ok(Stop::Elsewhere);
        }
        if self.filled - self.used < LEAST_INPUT {
            self.read_input()?;
        }
        let window = self.window_here();
        let (start, from) = (self.inflate.total_out(), self.at);
        let read = self.inflate.total_in();
        let tail = self.used.min(BUFFERED);
        let input = self.input[self.used - tail..self.filled].to_vec();
        let first_bit = (read - tail as u64) * 8;

        let mut stop = Stop::Elsewhere;
        while self.at < from + PROBE && stop != Stop::End {
            stop = self.step(false, from + PROBE)?;
        }
        let written = &self.chunk[from..self.at];
        if written.len() < PROBE {
            return Ok(stop);
        }
        let mut probe = [0; PROBE];
        let starts_at = |bit: &usize| {
            let from_byte = &input[bit / 8..];
            Continued::new(from_byte, (bit % 8) as u32, &window)
                .and_then(|mut c| c.fill(&mut probe))
                .is_ok_and(|()| probe == *written)
        };
        if let Some(bit) = (0..=8 * tail).rev().find(starts_at) {
            self.crc.update(&self.chunk[self.summed..from]);
            self.summed = from;
            self.end_segment(start);
            self.segments.push(Segment {
                start_bit: first_bit + bit as u64,
                window,
                start,
                len: 0,
                crc: 0,
            });
        }
        Ok(stop)
    }

    fn end_segment(&mut self, end: u64) {
        if let Some(s) = self.segments.last_mut() {
            s.len = end - s.start;
            s.crc = self.crc.sum();
        }
        self.crc.reset();
    }
}

/// Part of a file to fill: where it is in the output, and its bytes.
pub(crate) type Piece<'b> = (u64, &'b mut [u8]);

/// Fills `pieces` (in the output's order) from the segments of the gzip file at `path`. Fails
/// if the file isn't what the segments were made of.
pub(crate) fn fill(
    path: &Path,
    segments: &[Segment],
    pieces: Vec<Piece<'_>>,
) -> Result<(), String> {
    let work: Vec<_> = (segments.iter())
        .zip(split_at_segments(segments, pieces)?)
        .map(|(s, pieces)| (s, Mutex::new(pieces)))
        .collect();
    let filled = parallel::map(&work, |(segment, pieces)| {
        let mut pieces = pieces.lock().unwrap_or_else(PoisonError::into_inner);
        let file = File::open(path).map_err(unreadable)?;
        fill_segment(file, segment, &mut pieces)
    });
    filled.into_iter().collect()
}

fn split_at_segments<'b>(
    segments: &[Segment],
    pieces: Vec<Piece<'b>>,
) -> Result<Vec<Vec<Piece<'b>>>, String> {
    let mut out: Vec<Vec<Piece<'b>>> = segments.iter().map(|_| Vec::new()).collect();
    let mut i = 0;
    for (mut start, mut bytes) in pieces {
        while !bytes.is_empty() {
            while segments.get(i).is_some_and(|s| s.start + s.len <= start) {
                i += 1;
            }
            let s = segments.get(i).filter(|s| s.start <= start);
            let s = s.ok_or("the index doesn't cover the package")?;
            let here = (s.start + s.len - start).min(bytes.len() as u64) as usize;
            let (now, later) = bytes.split_at_mut(here);
            out[i].push((start, now));
            start += here as u64;
            bytes = later;
        }
    }
    Ok(out)
}

fn fill_segment(mut file: File, segment: &Segment, pieces: &mut [Piece<'_>]) -> Result<(), String> {
    let start = SeekFrom::Start(segment.start_bit / 8);
    file.seek(start).map_err(unreadable)?;
    let bits = (segment.start_bit % 8) as u32;
    let mut output = Continued::new(file, bits, &segment.window)?;
    let mut out = vec![0; INPUT];
    let mut crc = Crc::new();
    let mut at = segment.start;
    let end = segment.start + segment.len;
    let mut pieces = pieces.iter_mut().peekable();
    while at < end {
        let n = (end - at).min(out.len() as u64);
        let chunk = &mut out[..n as usize];
        output.fill(chunk)?;
        crc.update(chunk);
        while let Some((start, bytes)) = pieces.peek_mut().filter(|p| p.0 < at + n) {
            let from = at.max(*start);
            let to = (at + n).min(*start + bytes.len() as u64);
            bytes[(from - *start) as usize..(to - *start) as usize]
                .copy_from_slice(&chunk[(from - at) as usize..(to - at) as usize]);
            if to == at + n && to < *start + bytes.len() as u64 {
                break;
            }
            pieces.next();
        }
        at += n;
    }
    if crc.sum() == segment.crc {
        Ok(())
    } else {
        Err(damaged())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lead_in_makes_no_output() {
        // A stored block of "hi", after whose three bits of header the byte is filled up.
        let stored = [&[2, 0, 0xfd, 0xff][..], b"hi"].concat();
        for bits in 0..8 {
            let last_block = 1u16 << bits;
            let [first, second] = last_block.to_le_bytes();
            let rest = [&[second][..if bits > 5 { 1 } else { 0 }], &stored].concat();
            let block = [&[first][..], &rest].concat();
            let mut out = [0; 2];
            let mut continued = Continued::new(&block[..], bits, b"").unwrap();
            continued.fill(&mut out).unwrap();
            assert_eq!(&out, b"hi", "{bits}");
        }
    }
}
