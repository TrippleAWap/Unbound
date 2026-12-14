//! Bounds-checked binary reader with switchable endianness (spec §1).

use crate::error::{Error, Result};

/// Byte order of multi-byte values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    /// Little-endian (Windows/Android SerializedFile data).
    Little,
    /// Big-endian (bundle header, blocks info, SerializedFile header).
    Big,
}

/// A cursor over a byte slice. Positions are absolute within the slice, so `align` is relative
/// to the slice start (spec §1: alignment is relative to the SerializedFile stream).
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    endian: Endian,
}

macro_rules! read_num {
    ($name:ident, $t:ty) => {
        #[doc = concat!("Reads a `", stringify!($t), "` in the current endianness.")]
        pub fn $name(&mut self) -> Result<$t> {
            const N: usize = std::mem::size_of::<$t>();
            let b: [u8; N] = self.array()?;
            Ok(match self.endian {
                Endian::Little => <$t>::from_le_bytes(b),
                Endian::Big => <$t>::from_be_bytes(b),
            })
        }
    };
}

impl<'a> Reader<'a> {
    /// Creates a reader at offset 0.
    pub fn new(data: &'a [u8], endian: Endian) -> Self {
        Self {
            data,
            pos: 0,
            endian,
        }
    }

    /// Current absolute position.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Total length of the underlying slice.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// True when the underlying slice is empty.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Bytes left after the current position.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Current endianness.
    pub fn endian(&self) -> Endian {
        self.endian
    }

    /// Changes the endianness for subsequent reads.
    pub fn set_endian(&mut self, endian: Endian) {
        self.endian = endian;
    }

    /// Moves to an absolute position (may equal the length).
    pub fn seek(&mut self, pos: usize) -> Result<()> {
        if pos > self.data.len() {
            return Err(Error::UnexpectedEof {
                offset: pos,
                needed: 0,
                available: 0,
            });
        }
        self.pos = pos;
        Ok(())
    }

    /// Pads the position up to a multiple of `n` (a power of two or any non-zero value).
    pub fn align(&mut self, n: usize) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let rem = self.pos % n;
        if rem != 0 {
            let target = self.pos + (n - rem);
            // Padding at the very end of a stream is tolerated by clamping.
            self.pos = target.min(self.data.len());
        }
        Ok(())
    }

    /// Returns the next `n` bytes and advances.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.remaining() {
            return Err(Error::UnexpectedEof {
                offset: self.pos,
                needed: n,
                available: self.remaining(),
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// Reads a fixed-size array.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let s = self.bytes(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(s);
        Ok(out)
    }

    /// Reads one byte.
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    /// Reads one signed byte.
    pub fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    /// Reads a byte as a bool (non-zero = true).
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    read_num!(u16, u16);
    read_num!(i16, i16);
    read_num!(u32, u32);
    read_num!(i32, i32);
    read_num!(u64, u64);
    read_num!(i64, i64);
    read_num!(f32, f32);
    read_num!(f64, f64);

    /// Reads a null-terminated string (lossy UTF-8). Fails if no terminator is found.
    pub fn cstring(&mut self) -> Result<String> {
        let rest = &self.data[self.pos.min(self.data.len())..];
        let Some(end) = rest.iter().position(|&b| b == 0) else {
            return Err(Error::UnexpectedEof {
                offset: self.pos,
                needed: rest.len() + 1,
                available: rest.len(),
            });
        };
        let s = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.pos += end + 1;
        Ok(s)
    }

    /// Reads an `i32` count and checks it is non-negative and that `count * min_elem_size`
    /// bytes could still follow.
    pub fn count(&mut self, min_elem_size: usize) -> Result<usize> {
        let at = self.pos;
        let n = self.i32()?;
        if n < 0 {
            return Err(Error::malformed(format!(
                "negative count {n} at offset {at}"
            )));
        }
        let n = n as usize;
        if n.saturating_mul(min_elem_size) > self.remaining() {
            return Err(Error::limit(format!(
                "count {n} at offset {at} exceeds remaining {} bytes",
                self.remaining()
            )));
        }
        Ok(n)
    }

    /// Reads an aligned string: `i32 len`, bytes, align 4 (spec §1).
    pub fn aligned_string(&mut self) -> Result<String> {
        let n = self.count(1)?;
        let s = String::from_utf8_lossy(self.bytes(n)?).into_owned();
        self.align(4)?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endian_and_align() {
        let d = [0x00, 0x00, 0x00, 0x08, 0x08, 0, 0, 0, b'a', b'b', 0, 0xFF];
        let mut r = Reader::new(&d, Endian::Big);
        assert_eq!(r.u32().unwrap(), 8);
        r.set_endian(Endian::Little);
        assert_eq!(r.u32().unwrap(), 8);
        assert_eq!(r.cstring().unwrap(), "ab");
        assert_eq!(r.position(), 11);
        r.align(4).unwrap();
        assert_eq!(r.position(), 12);
        assert!(r.u8().is_err());
    }

    #[test]
    fn aligned_string_and_bad_count() {
        let d = [3, 0, 0, 0, b'x', b'y', b'z', 0, 0xFF, 0xFF, 0xFF, 0x7F];
        let mut r = Reader::new(&d, Endian::Little);
        assert_eq!(r.aligned_string().unwrap(), "xyz");
        assert_eq!(r.position(), 8);
        assert!(r.aligned_string().is_err());
    }

    #[test]
    fn unterminated_cstring_errors() {
        let mut r = Reader::new(b"abc", Endian::Little);
        assert!(r.cstring().is_err());
    }
}
