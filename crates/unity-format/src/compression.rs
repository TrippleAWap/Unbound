//! Block decompression for UnityFS (spec §2.5).

use std::io::Write;

use lzma_rust2::{LzmaOptions, LzmaWriter};

use crate::error::{Error, Result};

/// Compression type stored in the low 6 bits of archive / storage-block flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionType {
    /// Stored.
    None,
    /// Raw LZMA1 with a 5-byte props header and no size field.
    Lzma,
    /// Raw LZ4 block format.
    Lz4,
    /// LZ4HC (same decoder as LZ4).
    Lz4Hc,
    /// LZHAM, removed by Unity and unsupported.
    Lzham,
}

impl CompressionType {
    /// Decodes `flags & 0x3F`.
    pub fn from_flags(flags: u32) -> Result<Self> {
        match flags & 0x3F {
            0 => Ok(Self::None),
            1 => Ok(Self::Lzma),
            2 => Ok(Self::Lz4),
            3 => Ok(Self::Lz4Hc),
            4 => Ok(Self::Lzham),
            other => Err(Error::UnsupportedCompression(other)),
        }
    }
}

/// Decompresses `src` into exactly `out_len` bytes.
pub fn decompress(kind: CompressionType, src: &[u8], out_len: usize) -> Result<Vec<u8>> {
    match kind {
        CompressionType::None => {
            if src.len() < out_len {
                return Err(Error::malformed(format!(
                    "stored block has {} bytes, expected {out_len}",
                    src.len()
                )));
            }
            Ok(src[..out_len].to_vec())
        }
        CompressionType::Lz4 | CompressionType::Lz4Hc => {
            // An LZ4 block cannot expand by more than 255x (one length byte adds at most 255
            // output bytes), so reject impossible sizes before allocating the output.
            if out_len > src.len().saturating_mul(255) {
                return Err(Error::Decompression {
                    kind: "lz4",
                    reason: format!("{} bytes cannot decompress to {out_len}", src.len()),
                });
            }
            let mut out = vec![0u8; out_len];
            let n = lz4_flex::block::decompress_into(src, &mut out).map_err(|e| {
                Error::Decompression {
                    kind: "lz4",
                    reason: e.to_string(),
                }
            })?;
            if n != out_len {
                return Err(Error::Decompression {
                    kind: "lz4",
                    reason: format!("produced {n} bytes, expected {out_len}"),
                });
            }
            Ok(out)
        }
        CompressionType::Lzma => decompress_lzma(src, out_len),
        CompressionType::Lzham => Err(Error::UnsupportedCompression(4)),
    }
}

/// Raw LZMA1: `[props u8][dictSize u32 LE]` then the stream; size comes from the caller.
fn decompress_lzma(src: &[u8], out_len: usize) -> Result<Vec<u8>> {
    if src.len() < 5 {
        return Err(Error::Decompression {
            kind: "lzma",
            reason: "missing 5-byte props header".into(),
        });
    }
    if src[0] >= 9 * 5 * 5 {
        return Err(Error::Decompression {
            kind: "lzma",
            reason: format!("invalid props byte {:#x}", src[0]),
        });
    }
    let opts = lzma_rs::decompress::Options {
        unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(out_len as u64)),
        // Bound the dictionary to what the output could ever reference.
        memlimit: Some(out_len.max(4096)),
        allow_incomplete: false,
    };
    let mut input = src;
    // The declared size is untrusted until the stream really produces it: start small and grow.
    let mut out = Vec::with_capacity(out_len.min(src.len().saturating_mul(8).max(4096)));
    lzma_rs::lzma_decompress_with_options(&mut input, &mut out, &opts).map_err(|e| {
        Error::Decompression {
            kind: "lzma",
            reason: e.to_string(),
        }
    })?;
    if out.len() != out_len {
        return Err(Error::Decompression {
            kind: "lzma",
            reason: format!("produced {} bytes, expected {out_len}", out.len()),
        });
    }
    Ok(out)
}

/// Raw LZMA1 as Unity stores it: `[props u8][dictSize u32 LE]` then the stream, no size field.
pub(crate) fn lzma_raw(data: &[u8]) -> Result<Vec<u8>> {
    // Unity's settings: 8 MiB dictionary, lc 3, lp 0, pb 2.
    let options = LzmaOptions::with_preset(6);
    let pack = || {
        let mut w = LzmaWriter::new_no_header(Vec::new(), &options, false)?;
        w.write_all(data)?;
        let props = w.props();
        Ok((props, w.finish()?))
    };
    let (props, stream) = pack().map_err(|e: std::io::Error| Error::Decompression {
        kind: "lzma",
        reason: format!("compress: {e}"),
    })?;
    let mut out = Vec::with_capacity(5 + stream.len());
    out.push(props);
    out.extend_from_slice(&options.dict_size.to_le_bytes());
    out.extend_from_slice(&stream);
    Ok(out)
}

#[cfg(any(test, feature = "synthetic"))]
pub(crate) fn lzma_raw_for_test(data: &[u8]) -> Vec<u8> {
    lzma_raw(data).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_mask() {
        assert_eq!(
            CompressionType::from_flags(0x243).unwrap(),
            CompressionType::Lz4Hc
        );
        assert_eq!(
            CompressionType::from_flags(0x41).unwrap(),
            CompressionType::Lzma
        );
        assert!(CompressionType::from_flags(5).is_err());
    }

    #[test]
    fn lz4_roundtrip() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 17) as u8).collect();
        let c = lz4_flex::block::compress(&data);
        assert_eq!(
            decompress(CompressionType::Lz4, &c, data.len()).unwrap(),
            data
        );
        assert!(decompress(CompressionType::Lz4, &c, data.len() + 1).is_err());
        assert!(decompress(CompressionType::Lz4, &[0xFF, 0xFF], 10).is_err());
    }

    #[test]
    fn declared_size_does_not_drive_allocation() {
        // A tiny block claiming a terabyte must fail without allocating the claimed size.
        assert!(decompress(CompressionType::Lz4, &[0x00, 0x00], 1 << 40).is_err());
        let c = lzma_raw_for_test(b"small");
        assert!(decompress(CompressionType::Lzma, &c, 1 << 40).is_err());
        assert!(decompress(CompressionType::None, &[1, 2], 1 << 40).is_err());
    }

    #[test]
    fn lzma_raw_roundtrip() {
        let data: Vec<u8> = b"hello unity hello unity hello unity".repeat(20);
        let c = lzma_raw_for_test(&data);
        assert_eq!(c[0], 0x5D);
        assert_eq!(
            decompress(CompressionType::Lzma, &c, data.len()).unwrap(),
            data
        );
        assert!(decompress(CompressionType::Lzma, &c[..3], data.len()).is_err());
    }
}
