//! `.unitypackage` reading: a gzip-compressed tar with one folder per asset GUID holding
//! `pathname` (the project path, first line), `asset` (the file; absent for folders) and
//! `asset.meta` (its importer settings).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::Arc;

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

/// Reads a `.unitypackage` into assets keyed by GUID (32 lowercase hex digits).
///
/// The tar is read as it inflates: only the entries' contents are kept, not the whole archive.
pub fn read(gz: impl Read) -> Result<BTreeMap<String, PackageAsset>, String> {
    let mut tar = std::io::BufReader::new(flate2::read::GzDecoder::new(gz));
    let mut assets: BTreeMap<String, PackageAsset> = BTreeMap::new();
    let mut long_name = None;
    while let Some((name, data)) = next_entry(&mut tar, &mut long_name)? {
        let name = name.trim_start_matches("./");
        let Some((guid, kind)) = name.split_once('/') else {
            continue;
        };
        let a = assets.entry(guid.to_string()).or_default();
        match kind {
            "pathname" => {
                let text = String::from_utf8_lossy(&data);
                a.path = text.lines().next().unwrap_or_default().trim().to_string();
            }
            "asset" => a.data = Some(data.into()),
            "asset.meta" => a.meta = Some(data.into()),
            // `preview.png` thumbnails and anything else.
            _ => {}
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

/// The next regular-file entry of a ustar/GNU tar, with GNU long names and pax `path`
/// records; `None` at the end.
fn next_entry(
    tar: &mut impl Read,
    long_name: &mut Option<String>,
) -> Result<Option<(String, Vec<u8>)>, String> {
    let io = |e: std::io::Error| format!("tar: {e}");
    loop {
        let mut header = [0u8; 512];
        match tar.read_exact(&mut header) {
            Ok(()) => {}
            // Archives may end without the zero blocks.
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(io(e)),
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
        // Exactly sized (`read_to_end` would leave up to twice the capacity), in chunks so a
        // corrupt size can't allocate more than the archive holds.
        let mut data = Vec::new();
        let mut left = size;
        while left > 0 {
            let n = left.min(64 << 20) as usize;
            let start = data.len();
            data.resize(start + n, 0);
            tar.read_exact(&mut data[start..])
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::UnexpectedEof => {
                        format!("tar: entry {name:?} runs past the end")
                    }
                    _ => io(e),
                })?;
            left -= n as u64;
        }
        data.shrink_to_fit();
        let pad = size.div_ceil(512) * 512 - size;
        std::io::copy(&mut tar.take(pad), &mut std::io::sink()).map_err(io)?;
        match kind {
            b'L' => {
                let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
                *long_name = Some(String::from_utf8_lossy(&data[..end]).into_owned());
            }
            b'x' => {
                // pax records: "<len> key=value\n".
                for rec in String::from_utf8_lossy(&data).lines() {
                    if let Some(p) = rec
                        .split_once(' ')
                        .and_then(|(_, kv)| kv.strip_prefix("path="))
                    {
                        *long_name = Some(p.to_string());
                    }
                }
            }
            b'0' | 0 => return Ok(Some((long_name.take().unwrap_or(name), data))),
            _ => *long_name = None,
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
