//! Photoshop files as textures: the flattened picture every `.psd` saved with "Maximize
//! Compatibility" (the default) ends with. Layers are not composited.

use crate::texture::Image;

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?)).ok()
}

/// Width and height.
pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    let side = |at| u32::try_from(be32(b, at)?).ok();
    Some((side(18)?, side(14)?))
}

/// Decodes the flattened picture: 8 or 16 bits per channel, grayscale or RGB; a fourth (second,
/// for grayscale) channel is alpha.
pub fn decode(b: &[u8]) -> Result<Image, String> {
    let short = "psd: the file is cut short";
    let version = be16(b, 4).ok_or(short)?;
    let channels = be16(b, 12).ok_or(short)?;
    let (h, w) = (be32(b, 14).ok_or(short)?, be32(b, 18).ok_or(short)?);
    let depth = be16(b, 22).ok_or(short)?;
    let mode = be16(b, 24).ok_or(short)?;
    // Version 2 is PSB (over 30000 pixels a side).
    if version != 1 || w == 0 || h == 0 || w > 30000 || h > 30000 {
        return Err("psd: large documents (.psb) are not read".into());
    }
    let colors = match mode {
        1 => 1,
        3 => 3,
        m => {
            return Err(format!(
                "psd: color mode {m} is not read (RGB and gray are)"
            ));
        }
    };
    if !matches!(depth, 8 | 16) || channels < colors {
        return Err(format!(
            "psd: {channels} channels of {depth} bits are not read"
        ));
    }
    // Color mode data, image resources, layers: each a length and its bytes.
    let mut at = 26usize;
    for _ in 0..3 {
        at = at
            .checked_add(4 + be32(b, at).ok_or(short)?)
            .filter(|&a| a <= b.len())
            .ok_or(short)?;
    }
    let packed = match be16(b, at).ok_or(short)? {
        0 => false,
        1 => true,
        c => return Err(format!("psd: compression {c} is not read")),
    };
    at += 2;
    let bytes = depth / 8;
    let row = w * bytes;
    let used = channels.min(colors + 1);
    let mut planes = vec![Vec::with_capacity(w * h); used];
    let mut data = if packed { at + channels * h * 2 } else { at };
    for (c, plane) in planes.iter_mut().enumerate() {
        for y in 0..h {
            let line = if packed {
                let n = be16(b, at + (c * h + y) * 2).ok_or(short)?;
                let line = unpack(b.get(data..data + n).ok_or(short)?, row).ok_or(short)?;
                data += n;
                line
            } else {
                let line = b.get(data..data + row).ok_or(short)?.to_vec();
                data += row;
                line
            };
            plane.extend(line.iter().step_by(bytes));
        }
    }
    let rgba = (0..w * h)
        .flat_map(|i| {
            let color = |c: usize| planes[if colors == 1 { 0 } else { c }][i];
            let alpha = planes.get(colors).map_or(255, |p| p[i]);
            [color(0), color(1), color(2), alpha]
        })
        .collect();
    Ok(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

/// A PackBits row of `len` bytes.
fn unpack(mut b: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let (&n, rest) = b.split_first()?;
        b = match n as i8 {
            -128 => rest,
            n @ 0.. => {
                let (lit, rest) = rest.split_at_checked(n as usize + 1)?;
                out.extend_from_slice(lit);
                rest
            }
            n => {
                let (&v, rest) = rest.split_first()?;
                out.resize(out.len() + 1 + usize::from(n.unsigned_abs()), v);
                rest
            }
        };
    }
    (out.len() == len).then_some(out)
}

#[cfg(test)]
mod tests {
    /// A 2x1 picture: red, half-transparent blue.
    fn file(packed: bool) -> Vec<u8> {
        let mut b = b"8BPS\0\x01\0\0\0\0\0\0\0\x04\0\0\0\x01\0\0\0\x02\0\x08\0\x03".to_vec();
        b.extend([0; 12]);
        let rows: [[u8; 2]; 4] = [[255, 0], [0, 0], [0, 255], [255, 128]];
        if packed {
            b.extend([0, 1]);
            // A run for the second row, literals for the others.
            for n in [3u8, 2, 3, 3] {
                b.extend([0, n]);
            }
            for r in rows {
                match r {
                    [0, 0] => b.extend([255, 0]),
                    [x, y] => b.extend([1, x, y]),
                }
            }
        } else {
            b.extend([0, 0]);
            b.extend(rows.concat());
        }
        b
    }

    #[test]
    fn reads_the_flattened_picture() {
        for packed in [false, true] {
            let img = super::decode(&file(packed)).unwrap();
            assert_eq!((img.width, img.height), (2, 1));
            assert_eq!(img.rgba, [255, 0, 0, 255, 0, 0, 255, 128]);
        }
    }

    #[test]
    fn a_file_cut_short_is_an_error() {
        let f = file(true);
        for n in 0..f.len() {
            assert!(super::decode(&f[..n]).is_err(), "{n} bytes");
        }
    }
}
