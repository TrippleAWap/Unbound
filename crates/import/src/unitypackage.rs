//! `.unitypackage` reading: a gzip-compressed tar with one folder per asset GUID holding
//! `pathname` (the project path, first line), `asset` (the file; absent for folders) and
//! `asset.meta` (its importer settings).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use crate::gzip_index::{self, Segment};
use crate::package_index::{Index, IndexFile};

/// File contents, shared: cloning an asset (or a whole project) copies no bytes.
pub type Bytes = Arc<[u8]>;

/// One asset of a package.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackageAsset {
    /// Project path, e.g. `Assets/Avatar/Body.mat`.
    pub path: String,
    /// File contents; `None` for folders.
    pub data: Option<Bytes>,
    /// `.meta` file contents.
    pub meta: Option<Bytes>,
}

/// Which of an asset's files a tar entry is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Path,
    Data,
    Meta,
}

/// A file in the package's tar.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub guid: String,
    pub kind: Kind,
    /// Where its contents are in the tar.
    pub start: u64,
    pub len: u64,
}

impl Entry {
    fn named(name: &str, start: u64, len: u64) -> Option<Entry> {
        let (guid, file) = name.trim_start_matches("./").split_once('/')?;
        let kind = match file {
            "pathname" => Kind::Path,
            "asset" => Kind::Data,
            "asset.meta" => Kind::Meta,
            // `preview.png` thumbnails and anything else.
            _ => return None,
        };
        Some(Entry {
            guid: guid.to_string(),
            kind,
            start,
            len,
        })
    }
}

/// Contents up to this long are read in place; for a longer one the tar has to show first that
/// it isn't a damaged size.
const TRUSTED_LEN: u64 = 256 << 20;

/// Reads a `.unitypackage` into assets keyed by GUID (32 lowercase hex digits).
///
/// The tar is read as it inflates: only the entries' contents are kept, not the whole archive.
pub fn read(gz: impl Read + Send) -> Result<BTreeMap<String, PackageAsset>, String> {
    gzip_index::read_once(gz, read_tar).and_then(|((entries, files), _)| assets(entries, files))
}

/// [`read`] for a file. `indexes`: a folder to keep indexes in, which let the package be read
/// on every core the next time.
pub fn read_file(
    path: &Path,
    indexes: Option<&Path>,
) -> Result<BTreeMap<String, PackageAsset>, String> {
    let index_file = indexes.and_then(|dir| IndexFile::of(path, dir));
    if let Some(Index { segments, entries }) = index_file.as_ref().and_then(IndexFile::load)
        && let Ok(files) = read_entries(path, &segments, &entries)
    {
        return assets(entries, files);
    }
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ((entries, files), segments) = gzip_index::read_once(file, read_tar)?;
    if let Some(f) = index_file.filter(|_| !segments.is_empty()) {
        let index = Index { segments, entries };
        f.save(&index);
        return assets(index.entries, files);
    }
    assets(entries, files)
}

fn read_tar(tar: &mut impl Read) -> Result<(Vec<Entry>, Vec<Bytes>), String> {
    let mut tar = Counted { bytes: tar, at: 0 };
    let (mut entries, mut files) = (Vec::new(), Vec::new());
    let mut long_name = None;
    while let Some((name, len)) = next_entry(&mut tar, &mut long_name)? {
        match Entry::named(&name, tar.at, len) {
            Some(e) => {
                files.push(contents(&mut tar, &name, len)?);
                entries.push(e);
            }
            None => skip(&mut tar, len)?,
        }
        skip(&mut tar, padding(len))?;
    }
    Ok((entries, files))
}

fn read_entries(
    path: &Path,
    segments: &[Segment],
    entries: &[Entry],
) -> Result<Vec<Bytes>, String> {
    let mut files: Vec<Bytes> = entries.iter().map(|e| zeros(e.len as usize)).collect();
    let starts = entries.iter().map(|e| e.start);
    let bytes = files
        .iter_mut()
        .map(|f| Arc::get_mut(f).expect("not shared yet"));
    gzip_index::fill(path, segments, starts.zip(bytes).collect())?;
    Ok(files)
}

fn assets(
    entries: Vec<Entry>,
    files: Vec<Bytes>,
) -> Result<BTreeMap<String, PackageAsset>, String> {
    let mut assets: BTreeMap<String, PackageAsset> = BTreeMap::new();
    for (e, data) in entries.into_iter().zip(files) {
        let a = assets.entry(e.guid).or_default();
        match e.kind {
            Kind::Path => {
                let text = String::from_utf8_lossy(&data);
                a.path = text.lines().next().unwrap_or_default().trim().to_string();
            }
            Kind::Data => a.data = Some(data),
            Kind::Meta => a.meta = Some(data),
        }
    }
    assets.retain(|_, a| !a.path.is_empty());
    for (guid, a) in &assets {
        if a.path.split('/').any(|c| c == ".." || c.is_empty()) || a.path.starts_with('/') {
            return Err(format!("{guid}: unsafe path {:?}", a.path));
        }
    }
    Ok(assets)
}

/// Zeroed by the system as it is first written to, on whichever thread does.
fn zeros(len: usize) -> Bytes {
    // SAFETY: zero is a value of `u8`.
    unsafe { Arc::<[u8]>::new_zeroed_slice(len).assume_init() }
}

/// A reader that knows where it is.
struct Counted<R> {
    bytes: R,
    at: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.bytes.read(buf)?;
        self.at += n as u64;
        Ok(n)
    }
}

/// Writes assets as a `.unitypackage` Unity (and [`read`]) can import.
pub fn write(assets: &BTreeMap<String, PackageAsset>, out: impl Write) -> Result<(), String> {
    let io = |e: std::io::Error| format!("writing the package: {e}");
    // Mostly textures, which barely compress: favor speed.
    let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::fast());
    for (guid, a) in assets {
        if let Some(d) = &a.data {
            let converted = crate::mesh_cache::decode(d).map(|m| crate::mesh_yaml::file(&m));
            let d = converted.as_deref().unwrap_or(d);
            entry(&mut gz, &format!("{guid}/asset"), d).map_err(io)?;
        }
        if let Some(m) = &a.meta {
            entry(&mut gz, &format!("{guid}/asset.meta"), m).map_err(io)?;
        }
        entry(&mut gz, &format!("{guid}/pathname"), a.path.as_bytes()).map_err(io)?;
    }
    // Two zero blocks end a tar.
    gz.write_all(&[0; 1024]).map_err(io)?;
    gz.finish().and_then(|mut w| w.flush()).map_err(io)
}

/// One regular file of a ustar archive. `name` is a GUID and a short fixed name.
fn entry(out: &mut impl Write, name: &str, data: &[u8]) -> std::io::Result<()> {
    let mut h = [0u8; 512];
    let mut put = |at: usize, s: &[u8]| h[at..at + s.len()].copy_from_slice(s);
    put(0, name.as_bytes());
    put(100, b"0000644\0");
    put(108, b"0000000\0");
    put(116, b"0000000\0");
    put(124, format!("{:011o}\0", data.len()).as_bytes());
    put(136, b"00000000000\0");
    // The checksum counts its own field as spaces.
    put(148, b"        ");
    put(156, b"0");
    put(257, b"ustar\x0000");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.write_all(&h)?;
    out.write_all(data)?;
    let pad = data.len().next_multiple_of(512) - data.len();
    out.write_all(&[0; 512][..pad])
}

fn padding(len: u64) -> u64 {
    len.next_multiple_of(512) - len
}

fn skip(tar: &mut impl Read, len: u64) -> Result<(), String> {
    let r = std::io::copy(&mut tar.take(len), &mut std::io::sink());
    r.map(drop).map_err(|e| format!("tar: {e}"))
}

/// The contents of the entry `name`, `len` bytes long.
fn contents(tar: &mut impl Read, name: &str, len: u64) -> Result<Bytes, String> {
    let error = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => format!("tar: entry {name:?} runs past the end"),
        _ => format!("tar: {e}"),
    };
    if len <= TRUSTED_LEN {
        let mut data = zeros(len as usize);
        let bytes = Arc::get_mut(&mut data).expect("not shared yet");
        tar.read_exact(bytes).map_err(error)?;
        return Ok(data);
    }
    let mut data = Vec::new();
    let read = tar.take(len).read_to_end(&mut data).map_err(error)?;
    if read as u64 != len {
        return Err(error(std::io::ErrorKind::UnexpectedEof.into()));
    }
    Ok(data.into())
}

/// The name and size of the next regular-file entry of a ustar/GNU tar, with GNU long names
/// and pax `path` records; `None` at the end. Its contents and padding are left to read.
fn next_entry(
    tar: &mut impl Read,
    long_name: &mut Option<String>,
) -> Result<Option<(String, u64)>, String> {
    loop {
        let mut header = [0u8; 512];
        match tar.read_exact(&mut header) {
            Ok(()) => {}
            // Archives may end without the zero blocks.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(format!("tar: {e}")),
        }
        if header.iter().all(|&b| b == 0) {
            return Ok(None);
        }
        let field = |a: usize, b: usize| {
            let f = &header[a..b];
            let end = f.iter().position(|&c| c == 0).unwrap_or(f.len());
            String::from_utf8_lossy(&f[..end]).into_owned()
        };
        let size_text = field(124, 136);
        let size = u64::from_str_radix(size_text.trim(), 8)
            .map_err(|_| format!("tar: bad size {size_text:?}"))?;
        let kind = header[156];
        let mut name = field(0, 100);
        let prefix = field(345, 500);
        if !prefix.is_empty() && &header[257..262] == b"ustar" {
            name = format!("{prefix}/{name}");
        }
        if matches!(kind, b'0' | 0) {
            return Ok(Some((long_name.take().unwrap_or(name), size)));
        }
        if !matches!(kind, b'L' | b'x') {
            *long_name = None;
            skip(tar, size + padding(size))?;
            continue;
        }
        let data = contents(tar, &name, size)?;
        skip(tar, padding(size))?;
        let text = String::from_utf8_lossy(&data);
        if kind == b'L' {
            *long_name = text.split('\0').next().map(str::to_string);
            continue;
        }
        // pax records: "<len> key=value\n".
        for record in text.lines() {
            let value = record.split_once(' ').map(|(_, kv)| kv);
            if let Some(path) = value.and_then(|kv| kv.strip_prefix("path=")) {
                *long_name = Some(path.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_packages_read_back() {
        let mut assets = BTreeMap::new();
        for (g, data) in [
            ("a", Some(vec![7u8; 1000])),
            ("b", None),
            ("c", Some(vec![])),
        ] {
            assets.insert(
                g.repeat(32),
                PackageAsset {
                    path: format!("Assets/{g}.bin"),
                    data: data.map(Into::into),
                    meta: Some(b"guid: x\n"[..].into()),
                },
            );
        }
        let mut out = Vec::new();
        write(&assets, &mut out).unwrap();
        assert_eq!(read(&out[..]).unwrap(), assets);
    }

    /// Files of every size around the segments', in an order that has them cross their ends.
    #[test]
    fn an_index_reads_the_same_package() {
        let dir = std::env::temp_dir().join(format!("unbound-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut seed = 1u32;
        let mut noise = |n: usize| -> Vec<u8> {
            let byte = |_| {
                seed = seed.wrapping_mul(0x915F_77F5).wrapping_add(1);
                b"0123456789 key: value"[(seed >> 20) as usize % 21]
            };
            (0..n).map(byte).collect()
        };
        let mut written = BTreeMap::new();
        for (i, len) in [0, 3, 1_300_000, 512, 1 << 16, 2_500_000, 700, 600_000]
            .into_iter()
            .enumerate()
        {
            let asset = PackageAsset {
                path: format!("Assets/{i}.anim"),
                data: Some(noise(len).into()),
                meta: Some(noise(100).into()),
            };
            written.insert(format!("{i}").repeat(32), asset);
        }
        let package = dir.join("a.unitypackage");
        // The fastest compression makes one endless block, with nowhere to continue from.
        let mut tar = Vec::new();
        for (guid, a) in &written {
            for (name, data) in [("asset", &a.data), ("asset.meta", &a.meta)] {
                entry(&mut tar, &format!("{guid}/{name}"), data.as_ref().unwrap()).unwrap();
            }
            entry(&mut tar, &format!("{guid}/pathname"), a.path.as_bytes()).unwrap();
        }
        let file = File::create(&package).unwrap();
        let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::new(5));
        gz.write_all(&tar).and_then(|()| gz.finish()).unwrap();

        let indexes = dir.join("indexes");
        let index = || IndexFile::of(&package, &indexes).unwrap().load();
        assert!(index().is_none());
        assert_eq!(read_file(&package, Some(&indexes)).unwrap(), written);
        let Index { segments, entries } = index().expect("an index");
        assert!(segments.len() >= 3, "{}", segments.len());
        let files = read_entries(&package, &segments, &entries).unwrap();
        assert_eq!(assets(entries.clone(), files).unwrap(), written);
        assert_eq!(read_file(&package, Some(&indexes)).unwrap(), written);

        // Not the file the index is of: noticed, whatever its time says.
        let mut other = std::fs::read(&package).unwrap();
        let middle = other.len() / 2;
        other[middle] ^= 0x10;
        std::fs::write(&package, other).unwrap();
        assert!(read_entries(&package, &segments, &entries).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn tar_file(out: &mut Vec<u8>, name: &str, data: &[u8]) {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        let size = format!("{:011o}", data.len());
        h[124..135].copy_from_slice(size.as_bytes());
        h[156] = b'0';
        h[257..262].copy_from_slice(b"ustar");
        out.extend_from_slice(&h);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }

    #[test]
    fn reads_guid_folders() {
        let mut tar = Vec::new();
        let g = "0123456789abcdef0123456789abcdef";
        tar_file(&mut tar, &format!("{g}/pathname"), b"Assets/A.mat\n00");
        tar_file(&mut tar, &format!("./{g}/asset"), b"mat");
        tar_file(&mut tar, &format!("{g}/asset.meta"), b"meta");
        tar.extend_from_slice(&[0; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let assets = read(&gz.finish().unwrap()[..]).unwrap();
        let a = &assets[g];
        assert_eq!(a.path, "Assets/A.mat");
        assert_eq!(a.data.as_deref(), Some(&b"mat"[..]));
        assert_eq!(a.meta.as_deref(), Some(&b"meta"[..]));
    }
}
