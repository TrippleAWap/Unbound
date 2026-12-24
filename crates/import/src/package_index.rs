//! What a package was found to hold the last time it was read, kept so the next time can start
//! reading it in many places ([`crate::gzip_index`]).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use unity_assets::typehash::Md4;

use crate::gzip_index::{Segment, WINDOW};
use crate::unitypackage::{Entry, Kind};

/// Bump when the layout changes.
const VERSION: &[u8; 8] = b"ubpkidx1";
/// Indexes kept: about 1 MB each.
const MAX_INDEXES: usize = 64;
const EXTENSION: &str = "index";
/// No index is near this long.
const MAX_LEN: u64 = 1 << 30;

#[derive(Debug, PartialEq)]
pub(crate) struct Index {
    pub segments: Vec<Segment>,
    pub entries: Vec<Entry>,
}

/// Where the index of a package is, or would be.
pub(crate) struct IndexFile {
    path: PathBuf,
    /// The package's length and when it was changed.
    package: [u64; 2],
}

impl IndexFile {
    pub fn of(package: &Path, dir: &Path) -> Option<IndexFile> {
        let about = std::fs::metadata(package).ok()?;
        let changed = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let mut name = Md4::new();
        name.update(package.canonicalize().ok()?.as_os_str().as_encoded_bytes());
        let name: String = name.finish().iter().map(|b| format!("{b:02x}")).collect();
        Some(IndexFile {
            path: dir.join(name).with_extension(EXTENSION),
            package: [about.len(), changed.as_nanos() as u64],
        })
    }

    pub fn load(&self) -> Option<Index> {
        let file = std::fs::File::open(&self.path).ok()?;
        let mut bytes = Vec::new();
        let mut index = flate2::read::ZlibDecoder::new(file).take(MAX_LEN);
        index.read_to_end(&mut bytes).ok()?;
        let mut bytes = Fields(&bytes);
        let current = bytes.take(VERSION.len())? == VERSION
            && [bytes.number()?, bytes.number()?] == self.package;
        current.then(|| Index::read(&mut bytes)).flatten()
    }

    /// Without an index the package is only slower to read, so failing to write it is fine.
    pub fn save(&self, index: &Index) {
        let mut bytes = VERSION.to_vec();
        for n in self.package {
            bytes.extend(n.to_le_bytes());
        }
        index.write(&mut bytes);
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        let Ok(packed) = packed.write_all(&bytes).and_then(|()| packed.finish()) else {
            return;
        };
        let temporary = (self.path).with_extension(format!("{}.tmp", std::process::id()));
        if let Some(dir) = self.path.parent()
            && std::fs::create_dir_all(dir).is_ok()
            && builder::files::write(&temporary, &packed).is_ok()
        {
            if std::fs::rename(&temporary, &self.path).is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
            remove_oldest(dir);
        }
    }
}

fn remove_oldest(dir: &Path) {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut indexes: Vec<_> = files
        .filter(|f| f.path().extension().is_some_and(|e| e == EXTENSION))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    indexes.sort();
    let extra = indexes.len().saturating_sub(MAX_INDEXES);
    for (_, path) in &indexes[..extra] {
        let _ = std::fs::remove_file(path);
    }
}

impl Index {
    fn write(&self, out: &mut Vec<u8>) {
        fn list(out: &mut Vec<u8>, len: usize) {
            out.extend((len as u64).to_le_bytes());
        }
        list(out, self.segments.len());
        for s in &self.segments {
            for n in [s.start_bit, s.start, s.len, s.crc.into()] {
                out.extend(n.to_le_bytes());
            }
            list(out, s.window.len());
            out.extend(&s.window);
        }
        list(out, self.entries.len());
        for e in &self.entries {
            for n in [e.kind as u64, e.start, e.len] {
                out.extend(n.to_le_bytes());
            }
            list(out, e.guid.len());
            out.extend(e.guid.as_bytes());
        }
    }

    fn read(from: &mut Fields<'_>) -> Option<Index> {
        let mut index = Index {
            segments: Vec::new(),
            entries: Vec::new(),
        };
        for _ in 0..from.number()? {
            let [start_bit, start, len, crc] = from.numbers()?;
            let window = from.bytes()?;
            if window.len() > WINDOW {
                return None;
            }
            index.segments.push(Segment {
                start_bit,
                window: window.to_vec(),
                start,
                len,
                crc: crc.try_into().ok()?,
            });
        }
        for _ in 0..from.number()? {
            let [kind, start, len] = from.numbers()?;
            let kinds = [Kind::Path, Kind::Data, Kind::Meta];
            index.entries.push(Entry {
                guid: String::from_utf8(from.bytes()?.to_vec()).ok()?,
                kind: *kinds.iter().find(|k| **k as u64 == kind)?,
                start,
                len,
            });
        }
        Some(index)
    }
}

struct Fields<'b>(&'b [u8]);

impl<'b> Fields<'b> {
    fn take(&mut self, n: usize) -> Option<&'b [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_le_bytes)
    }

    fn numbers<const N: usize>(&mut self) -> Option<[u64; N]> {
        let mut out = [0; N];
        for n in &mut out {
            *n = self.number()?;
        }
        Some(out)
    }

    fn bytes(&mut self) -> Option<&'b [u8]> {
        let n = self.number()?;
        self.take(usize::try_from(n).ok()?)
    }
}
