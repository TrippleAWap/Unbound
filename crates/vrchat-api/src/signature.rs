//! An rsync (librsync) signature of a file, which VRChat uploads alongside each asset bundle so
//! the server can compute deltas against later versions.
//!
//! # Format (librsync `rs_sig_file`)
//!
//! Big-endian. A 12-byte header, then one entry per fixed-size block of the file:
//!
//! ```text
//! u32  magic            0x72730137 = RS_BLAKE2_SIG_MAGIC (BLAKE2b strong sums)
//! u32  block_len        bytes per block (2048)
//! u32  strong_sum_len   strong-sum bytes kept per block (32 = full BLAKE2b-256)
//! per block (the file split into block_len chunks; the last may be shorter):
//!   u32            weak_sum     rolling checksum (Adler-like), big-endian
//!   u8[strong_len] strong_sum   BLAKE2b-256 of the block, truncated to strong_sum_len
//! ```
//!
//! The weak (rolling) sum uses librsync's `RS_CHAR_OFFSET` of 31:
//! `s1 = Σ (byte_i + 31)`, `s2 = Σ s1ᵢ`, both mod 2¹⁶, and `weak = (s2 << 16) | s1`.
//!
//! These values are the defaults the VRChat SDK uses: it calls `librsync.net`'s
//! `Librsync.ComputeSignature` with `MagicNumber.Blake2Signature`, `BlockLength = 2048`,
//! `StrongSumLength = 32` (confirmed by reading the SDK's bundled source and `librsync.net.dll`,
//! `com.vrchat.base` 3.10.7). An MD4 variant (`0x72730136`) also exists and is selectable via
//! [`sign`], but VRChat does not use it.

use crate::digest::{blake2b256, md4};

/// `RS_BLAKE2_SIG_MAGIC`: strong sums are BLAKE2b-256. This is what the VRChat SDK writes.
pub const BLAKE2_MAGIC: u32 = 0x7273_0137;
/// `RS_MD4_SIG_MAGIC`: strong sums are MD4 (not used by VRChat; kept for completeness).
pub const MD4_MAGIC: u32 = 0x7273_0136;
/// librsync's default block length.
pub const BLOCK_LEN: u32 = 2048;
/// Full BLAKE2b-256 strong-sum length, in bytes.
pub const BLAKE2_STRONG_LEN: u32 = 32;
/// Full MD4 strong-sum length, in bytes.
pub const MD4_STRONG_LEN: u32 = 16;
/// librsync's `RS_CHAR_OFFSET`, added to every byte in the rolling sum.
const CHAR_OFFSET: u32 = 31;

/// A computed signature: the on-the-wire bytes plus the block parameters used.
pub struct Signature {
    pub bytes: Vec<u8>,
    pub magic: u32,
    pub block_len: u32,
    pub strong_sum_len: u32,
}

impl Signature {
    /// The signature's size in bytes, for the `signatureSizeInBytes` field.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
}

/// The librsync rolling (weak) checksum of one block, with `RS_CHAR_OFFSET`.
pub fn weak_sum(block: &[u8]) -> u32 {
    let mut s1: u32 = 0;
    let mut s2: u32 = 0;
    for &b in block {
        s1 = s1.wrapping_add(u32::from(b).wrapping_add(CHAR_OFFSET));
        s2 = s2.wrapping_add(s1);
    }
    ((s2 & 0xffff) << 16) | (s1 & 0xffff)
}

/// The strong sum of one block for the given magic: BLAKE2b-256 or MD4, truncated to `len` bytes.
pub fn strong_sum(block: &[u8], magic: u32, len: usize) -> Vec<u8> {
    if magic == MD4_MAGIC {
        md4(block)[..len.min(16)].to_vec()
    } else {
        blake2b256(block)[..len.min(32)].to_vec()
    }
}

/// Computes the signature of `data` the way the VRChat SDK does: BLAKE2b, 2048-byte blocks.
pub fn vrchat_signature(data: &[u8]) -> Signature {
    sign(data, BLAKE2_MAGIC, BLOCK_LEN, BLAKE2_STRONG_LEN)
}

/// Computes a signature with explicit parameters.
pub fn sign(data: &[u8], magic: u32, block_len: u32, strong_sum_len: u32) -> Signature {
    let cap = if magic == MD4_MAGIC { 16 } else { 32 };
    let strong = (strong_sum_len as usize).min(cap);
    let block = block_len.max(1) as usize;
    let blocks = data.chunks(block);
    let mut bytes = Vec::with_capacity(12 + data.len().div_ceil(block) * (4 + strong));
    bytes.extend_from_slice(&magic.to_be_bytes());
    bytes.extend_from_slice(&block_len.to_be_bytes());
    bytes.extend_from_slice(&strong_sum_len.to_be_bytes());
    for chunk in blocks {
        bytes.extend_from_slice(&weak_sum(chunk).to_be_bytes());
        bytes.extend_from_slice(&strong_sum(chunk, magic, strong));
    }
    Signature {
        bytes,
        magic,
        block_len,
        strong_sum_len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest::{blake2b256, hex};

    #[test]
    fn header_is_blake2_magic_block_and_strong_len() {
        let sig = vrchat_signature(b"hello");
        assert_eq!(&sig.bytes[0..4], &BLAKE2_MAGIC.to_be_bytes());
        assert_eq!(&sig.bytes[4..8], &BLOCK_LEN.to_be_bytes());
        assert_eq!(&sig.bytes[8..12], &BLAKE2_STRONG_LEN.to_be_bytes());
        assert_eq!(sig.size(), sig.bytes.len());
    }

    #[test]
    fn one_entry_per_block_with_short_last_block() {
        // 2048*2 + 10 bytes => 3 blocks (two full, one short).
        let data = vec![7u8; 2048 * 2 + 10];
        let sig = vrchat_signature(&data);
        let entry = 4 + BLAKE2_STRONG_LEN as usize;
        assert_eq!(sig.bytes.len(), 12 + 3 * entry);
    }

    #[test]
    fn block_entry_is_weak_then_blake2_strong_sum() {
        // Single short block: the entry's weak and strong sums are computed independently here.
        let block = b"the quick brown fox";
        let sig = vrchat_signature(block);
        assert_eq!(&sig.bytes[12..16], &weak_sum(block).to_be_bytes());
        assert_eq!(&sig.bytes[16..48], &blake2b256(block));
    }

    #[test]
    fn weak_sum_matches_the_defined_recurrence() {
        // s1 = Σ(b+31); s2 = Σ running s1, both mod 2^16.
        let block = [1u8, 2, 3, 4];
        let (mut s1, mut s2) = (0u32, 0u32);
        for b in block {
            s1 += u32::from(b) + 31;
            s2 += s1;
        }
        assert_eq!(weak_sum(&block), ((s2 & 0xffff) << 16) | (s1 & 0xffff));
    }

    #[test]
    fn empty_input_is_header_only() {
        let sig = vrchat_signature(b"");
        assert_eq!(sig.bytes.len(), 12);
    }

    #[test]
    fn strong_sum_blake2_and_md4_truncate() {
        let b2 = strong_sum(b"abc", BLAKE2_MAGIC, 8);
        assert_eq!(b2.len(), 8);
        assert_eq!(hex(&b2), &hex(&blake2b256(b"abc"))[..16]);
        let m4 = strong_sum(b"abc", MD4_MAGIC, 8);
        assert_eq!(hex(&m4), &hex(&md4(b"abc"))[..16]);
    }
}
