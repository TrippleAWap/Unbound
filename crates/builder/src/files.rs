//! Writing files.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// Windows took 9 s for 219 MB in one write, and 0.2 s in pieces of this size.
const PIECE: usize = 1 << 20;

/// [`std::fs::write`], quick for large files too.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    bytes.chunks(PIECE).try_for_each(|c| file.write_all(c))
}
