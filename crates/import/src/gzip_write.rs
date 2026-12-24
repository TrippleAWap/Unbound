//! Writes a gzip file on several cores: the input is cut into chunks that are compressed on
//! their own. Each starts a block, so [`crate::gzip_index`] can later read the file from many
//! places too.

use std::io::{Result, Write};

use flate2::{Compress, Compression, Crc, FlushCompress, Status};

use crate::parallel;

const CHUNK: usize = 1 << 20;
/// Chunks compressed together; that many are held in memory.
const BATCH: usize = 32;
/// Deflate, no flags, no time, compressed for speed (mostly textures, which barely shrink),
/// unknown system.
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 4, 255];
/// A last, empty block.
const END: [u8; 2] = [3, 0];

pub(crate) struct GzipWriter<W: Write> {
    out: W,
    waiting: Vec<u8>,
    crc: Crc,
}

impl<W: Write> GzipWriter<W> {
    pub fn new(mut out: W) -> Result<Self> {
        out.write_all(&HEADER)?;
        Ok(GzipWriter {
            out,
            waiting: Vec::with_capacity(BATCH * CHUNK),
            crc: Crc::new(),
        })
    }

    pub fn finish(mut self) -> Result<W> {
        self.compress_waiting()?;
        self.out.write_all(&END)?;
        self.out.write_all(&self.crc.sum().to_le_bytes())?;
        self.out.write_all(&self.crc.amount().to_le_bytes())?;
        Ok(self.out)
    }

    fn compress_waiting(&mut self) -> Result<()> {
        let chunks: Vec<&[u8]> = self.waiting.chunks(CHUNK).collect();
        for (crc, compressed) in parallel::map(&chunks, |chunk| compress(chunk)) {
            self.crc.combine(&crc);
            self.out.write_all(&compressed)?;
        }
        self.waiting.clear();
        Ok(())
    }
}

impl<W: Write> Write for GzipWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        if self.waiting.len() == BATCH * CHUNK {
            self.compress_waiting()?;
        }
        let taken = bytes.len().min(BATCH * CHUNK - self.waiting.len());
        self.waiting.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    /// Compresses only whole batches: [`Self::finish`] writes the rest.
    fn flush(&mut self) -> Result<()> {
        self.out.flush()
    }
}

/// Blocks that refer to nothing before them and end on a byte.
fn compress(chunk: &[u8]) -> (Crc, Vec<u8>) {
    let mut crc = Crc::new();
    crc.update(chunk);
    let mut deflate = Compress::new(Compression::fast(), false);
    let mut out = Vec::with_capacity(chunk.len() / 2);
    loop {
        out.reserve(CHUNK / 8);
        let rest = &chunk[deflate.total_in() as usize..];
        let status = deflate
            .compress_vec(rest, &mut out, FlushCompress::Sync)
            .expect("deflating can't fail");
        let is_flushed = deflate.total_in() as usize == chunk.len() && out.len() < out.capacity();
        if is_flushed || status == Status::StreamEnd {
            return (crc, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn what_is_written_reads_back() {
        let mut seed = 7u32;
        let mut noise = |n: usize| -> Vec<u8> {
            let byte = |_| {
                seed = seed.wrapping_mul(0x915F_77F5).wrapping_add(1);
                (seed >> 24) as u8
            };
            (0..n).map(byte).collect()
        };
        for len in [0, 1, CHUNK, CHUNK + 1, BATCH * CHUNK + 5] {
            let mut bytes = noise(len / 2);
            bytes.resize(len, 3);
            let mut gz = GzipWriter::new(Vec::new()).unwrap();
            gz.write_all(&bytes).unwrap();
            let gz = gz.finish().unwrap();
            let mut read = Vec::new();
            flate2::read::GzDecoder::new(&gz[..])
                .read_to_end(&mut read)
                .unwrap();
            assert!(read == bytes, "{len}");
        }
    }
}
