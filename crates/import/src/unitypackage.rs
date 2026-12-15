//! `.unitypackage` reading: a gzip-compressed tar with one folder per asset GUID holding
//! `pathname` (the project path, first line), `asset` (the file; absent for folders) and
//! `asset.meta` (its importer settings).

use std::collections::BTreeMap;
use std::io::Read;

/// One asset of a package.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackageAsset {
    /// Project path, e.g. `Assets/Avatar/Body.mat`.
    pub path: String,
    /// File contents; `None` for folders.
    pub data: Option<Vec<u8>>,
    /// `.meta` file contents.
    pub meta: Option<Vec<u8>>,
}

/// Reads a `.unitypackage` into assets keyed by GUID (32 lowercase hex digits).
pub fn read(gz: impl Read) -> Result<BTreeMap<String, PackageAsset>, String> {
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_end(&mut tar)
        .map_err(|e| format!("gzip: {e}"))?;
    let mut assets: BTreeMap<String, PackageAsset> = BTreeMap::new();
    for entry in tar_entries(&tar)? {
        let (name, data) = entry?;
        let name = name.trim_start_matches("./");
        let Some((guid, kind)) = name.split_once('/') else {
            continue;
        };
        let a = assets.entry(guid.to_string()).or_default();
        match kind {
            "pathname" => {
                let text = String::from_utf8_lossy(data);
                a.path = text.lines().next().unwrap_or_default().trim().to_string();
            }
            "asset" => a.data = Some(data.to_vec()),
            "asset.meta" => a.meta = Some(data.to_vec()),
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

type TarEntry<'a> = Result<(String, &'a [u8]), String>;

/// Regular-file entries of a ustar/GNU tar, with GNU long names and pax `path` records.
fn tar_entries(tar: &[u8]) -> Result<impl Iterator<Item = TarEntry<'_>>, String> {
    let mut pos = 0usize;
    let mut long_name: Option<String> = None;
    Ok(std::iter::from_fn(move || {
        loop {
            let header = tar.get(pos..pos + 512)?;
            if header.iter().all(|&b| b == 0) {
                return None;
            }
            let field = |a: usize, b: usize| {
                let f = &header[a..b];
                let end = f.iter().position(|&c| c == 0).unwrap_or(f.len());
                String::from_utf8_lossy(&f[..end]).into_owned()
            };
            let size_text = field(124, 136);
            let Ok(size) = usize::from_str_radix(size_text.trim(), 8) else {
                return Some(Err(format!("tar: bad size {size_text:?} at {pos}")));
            };
            let kind = header[156];
            let mut name = field(0, 100);
            let prefix = field(345, 500);
            if !prefix.is_empty() && &header[257..262] == b"ustar" {
                name = format!("{prefix}/{name}");
            }
            let start = pos + 512;
            let Some(data) = tar.get(start..start + size) else {
                return Some(Err(format!("tar: entry {name:?} runs past the end")));
            };
            pos = start + size.div_ceil(512) * 512;
            match kind {
                b'L' => {
                    let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
                    long_name = Some(String::from_utf8_lossy(&data[..end]).into_owned());
                }
                b'x' => {
                    // pax records: "<len> key=value\n".
                    for rec in String::from_utf8_lossy(data).lines() {
                        if let Some(p) = rec
                            .split_once(' ')
                            .and_then(|(_, kv)| kv.strip_prefix("path="))
                        {
                            long_name = Some(p.to_string());
                        }
                    }
                }
                b'0' | 0 => {
                    let name = long_name.take().unwrap_or(name);
                    return Some(Ok((name, data)));
                }
                _ => long_name = None,
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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
