//! Pictures brighter than white: OpenEXR and Radiance (`.hdr`) files, stored for PC as Unity
//! does: BC6H, or half floats where that can't hold them (transparency, odd sizes, no
//! compression).

use crate::texture::{self, ImportSettings, Imported2D, format};

/// A linear color with alpha.
type Texel = [f32; 4];

struct Picture {
    width: usize,
    height: usize,
    texels: Vec<Texel>,
}

pub(crate) fn file_format(file: &[u8]) -> Option<image::ImageFormat> {
    match file {
        [0x76, 0x2f, 0x31, 0x01, ..] => Some(image::ImageFormat::OpenExr),
        [b'#', b'?', ..] => Some(image::ImageFormat::Hdr),
        _ => None,
    }
}

/// Whether a texture file holds colors beyond 0-1.
pub fn is_hdr(file: &[u8]) -> bool {
    file_format(file).is_some()
}

fn decode(file: &[u8]) -> Result<Picture, String> {
    let format = file_format(file).ok_or("not an EXR or HDR picture")?;
    let img = image::load_from_memory_with_format(file, format).map_err(|e| e.to_string())?;
    let img = img.into_rgba32f();
    let texels = img.as_raw().as_chunks::<4>().0.to_vec();
    Ok(Picture {
        width: img.width() as usize,
        height: img.height() as usize,
        texels,
    })
}

/// The picture in 8 bits, too bright colors cut off.
pub fn decode_clamped(file: &[u8]) -> Result<texture::Image, String> {
    let p = decode(file)?;
    let srgb = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let c = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0 + 0.5) as u8
    };
    let bytes = |[r, g, b, a]: &Texel| [srgb(*r), srgb(*g), srgb(*b), (a * 255.0) as u8];
    Ok(texture::Image {
        width: p.width as u32,
        height: p.height as u32,
        rgba: p.texels.iter().flat_map(bytes).collect(),
    })
}

fn halved(p: &Picture) -> Picture {
    let (width, height) = ((p.width / 2).max(1), (p.height / 2).max(1));
    let mut texels = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let at = |dx: usize, dy: usize| {
                let x = (2 * x + dx).min(p.width - 1);
                p.texels[(2 * y + dy).min(p.height - 1) * p.width + x]
            };
            let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            texels.push(std::array::from_fn(|c| {
                four.iter().map(|t| t[c]).sum::<f32>() * 0.25
            }));
        }
    }
    Picture {
        width,
        height,
        texels,
    }
}

/// Imports the file for PC, like [`texture::import_2d_pc`].
pub fn import_pc(file: &[u8], settings: &ImportSettings) -> Result<Imported2D, String> {
    let picture = decode(file)?;
    let blend = |[a, b, c, d]: [Texel; 4], fx: f32, fy: f32| -> Texel {
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    };
    let faces: Vec<Picture> = if settings.cubemap {
        let (w, h) = (picture.width, picture.height);
        let (size, faces) = texture::cube_face_pixels(w, h, &picture.texels, blend)?;
        let face = |texels| Picture {
            width: size,
            height: size,
            texels,
        };
        faces.into_iter().map(face).collect()
    } else {
        let rows = picture.texels.chunks_exact(picture.width).rev();
        let texels = rows.flatten().copied().collect();
        vec![Picture { texels, ..picture }]
    };

    let mut levels = Vec::new();
    let mut size = (0, 0);
    let mut stored_as = format::BC6H;
    let is_transparent = faces.iter().flat_map(|f| &f.texels).any(|t| t[3] < 1.0);
    for mut p in faces {
        while p.width.max(p.height) > settings.max_size.max(1) as usize {
            p = halved(&p);
        }
        size = (p.width as u32, p.height as u32);
        let has_blocks = p.width.is_multiple_of(4) && p.height.is_multiple_of(4);
        if is_transparent || !has_blocks || settings.compression == 0 {
            stored_as = format::RGBA_HALF;
        }
        loop {
            levels.push(if stored_as == format::BC6H {
                compress(&p)
            } else {
                halves(&p)
            });
            if !settings.mipmaps || p.width.max(p.height) == 1 {
                break;
            }
            p = halved(&p);
        }
    }
    Ok(Imported2D {
        settings: ImportSettings {
            srgb: false,
            ..settings.clone()
        },
        format: stored_as,
        width: size.0,
        height: size.1,
        levels,
    })
}

fn halves(p: &Picture) -> Vec<u8> {
    let channels = p.texels.iter().flatten();
    channels
        .flat_map(|c| f32_to_f16(*c).to_le_bytes())
        .collect()
}

/// The half float nearest to `v`; larger ones become the largest.
fn f32_to_f16(v: f32) -> u16 {
    const LARGEST: f32 = 65504.0;
    let sign = if v.is_sign_negative() { 0x8000 } else { 0 };
    let v = if v.is_nan() {
        0.0
    } else {
        v.abs().min(LARGEST)
    };
    // Below the smallest normal half, halves are multiples of 2^-24.
    const SMALLEST_NORMAL: f32 = 6.103_515_6e-5;
    if v < SMALLEST_NORMAL {
        return sign | (v * 16_777_216.0).round() as u16;
    }
    const REBIAS: u32 = (127 - 15) << 23;
    let half = ((v.to_bits() - REBIAS + 0x1000) >> 13).min(0x7bff);
    sign | half as u16
}

/// A color as BC6H interpolates it: the bits of half floats, scaled to 16 bits.
fn working_color(t: &Texel) -> [f32; 3] {
    const LARGEST_HALF: u16 = 0x7bff;
    std::array::from_fn(|c| {
        let half = f32_to_f16(t[c].max(0.0)).min(LARGEST_HALF);
        f32::from(half) * 64.0 / 31.0
    })
}

fn compress(p: &Picture) -> Vec<u8> {
    let mut out = Vec::with_capacity(p.width.div_ceil(4) * p.height.div_ceil(4) * 16);
    for y in (0..p.height).step_by(4) {
        for x in (0..p.width).step_by(4) {
            let block = std::array::from_fn(|i| {
                let (x, y) = ((x + i % 4).min(p.width - 1), (y + i / 4).min(p.height - 1));
                working_color(&p.texels[y * p.width + x])
            });
            out.extend(compress_block(&block));
        }
    }
    out
}

/// How far between the ends each index is, in 64ths.
const WEIGHTS: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// One block in the mode with one pair of 10-bit ends and 4-bit indices (D3D's mode 11).
fn compress_block(colors: &[[f32; 3]; 16]) -> [u8; 16] {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mean: [f32; 3] = std::array::from_fn(|c| colors.iter().map(|t| t[c]).sum::<f32>() / 16.0);
    let away = colors.map(|t| std::array::from_fn(|c| t[c] - mean[c]));

    // The line most of the block's colors lie along, by power iteration.
    let mut axis = away
        .into_iter()
        .max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b)))
        .unwrap_or_default();
    for _ in 0..4 {
        let mut next = [0.0; 3];
        for d in away {
            let along = dot(d, axis);
            next = std::array::from_fn(|c| next[c] + d[c] * along);
        }
        let largest = next.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if largest == 0.0 {
            break;
        }
        axis = next.map(|v| v / largest);
    }
    let length = dot(axis, axis).max(f32::MIN_POSITIVE);
    let along = away.map(|d| dot(d, axis) / length);
    let low = along.iter().copied().fold(f32::INFINITY, f32::min);
    let high = along.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let end = |at: f32| -> [u32; 3] {
        std::array::from_fn(|c| ((mean[c] + axis[c] * at) / 64.0).clamp(0.0, 1023.0) as u32)
    };
    let mut ends = [end(low), end(high)];

    // What the decoder makes of the ends.
    let whole = |e: [u32; 3]| {
        e.map(|q| match q {
            0 => 0.0,
            1023 => 65535.0,
            q => (((q << 16) + 0x8000) >> 10) as f32,
        })
    };
    let (from, to) = (whole(ends[0]), whole(ends[1]));
    let mut indices = colors.map(|t| {
        let error = |w: u32| {
            let w = w as f32 / 64.0;
            let d = std::array::from_fn(|c| from[c] + (to[c] - from[c]) * w - t[c]);
            dot(d, d)
        };
        let nearest = (0..16).min_by(|a, b| {
            let (a, b) = (WEIGHTS[*a as usize], WEIGHTS[*b as usize]);
            error(a).total_cmp(&error(b))
        });
        nearest.unwrap_or(0)
    });
    // The first index has no top bit.
    if indices[0] >= 8 {
        ends.reverse();
        indices = indices.map(|i| 15 - i);
    }

    let mut bits: u128 = 0b00011;
    let mut at = 5;
    let mut put = |value: u32, count: u32| {
        bits |= u128::from(value) << at;
        at += count;
    };
    for channel in ends.iter().flatten() {
        put(*channel, 10);
    }
    for (i, index) in indices.iter().enumerate() {
        put(*index, if i == 0 { 3 } else { 4 });
    }
    bits.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::texture::{TextureFormat, decode_texture_hdr};

    fn hdr_file(width: usize, height: usize, color: impl Fn(usize, usize) -> [f32; 3]) -> Vec<u8> {
        let pixels: Vec<image::Rgb<f32>> = (0..width * height)
            .map(|i| image::Rgb(color(i % width, i / width)))
            .collect();
        let mut out = Vec::new();
        image::codecs::hdr::HdrEncoder::new(&mut out)
            .encode(&pixels, width, height)
            .unwrap();
        out
    }

    #[test]
    fn bright_colors_survive() {
        let color = |x: usize, y: usize| [1.0, 2.0, 0.25].map(|c| c * (x + y + 1) as f32);
        let file = hdr_file(8, 8, color);
        let t = import_pc(&file, &ImportSettings::default()).unwrap();
        assert_eq!((t.format, t.width, t.levels.len()), (format::BC6H, 8, 4));
        let shown = decode_texture_hdr(TextureFormat::BC6H, 8, 8, &t.levels[0]).unwrap();
        for y in 0..8 {
            for x in 0..8 {
                let expected = color(x, 7 - y);
                let texel = shown.rgba[y * 8 + x];
                for (a, b) in texel.iter().zip(expected) {
                    assert!(
                        (a - b).abs() < 0.12 * b.max(1.0),
                        "{x} {y}: {texel:?} {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn halves_are_the_nearest_ones() {
        let expected = [
            (0.0, 0),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (65504.0, 0x7bff),
            (1e9, 0x7bff),
            (5.960_464_5e-8, 1),
            (0.333_251_95, 0x3555),
        ];
        for (v, half) in expected {
            assert_eq!(f32_to_f16(v), half, "{v}");
        }
    }

    #[test]
    fn panoramas_become_cubes() {
        let file = hdr_file(16, 8, |_, y| [if y < 4 { 4.0 } else { 0.0 }; 3]);
        let settings = ImportSettings {
            cubemap: true,
            mipmaps: false,
            compression: 0,
            ..ImportSettings::default()
        };
        let t = import_pc(&file, &settings).unwrap();
        assert_eq!(
            (t.format, t.width, t.levels.len()),
            (format::RGBA_HALF, 4, 6)
        );
        let first = |level: &[u8]| u16::from_le_bytes([level[0], level[1]]);
        assert_eq!(first(&t.levels[2]), f32_to_f16(4.0));
        assert_eq!(first(&t.levels[3]), 0);
    }
}
