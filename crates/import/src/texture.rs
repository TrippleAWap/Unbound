//! Source textures (PNG) and the `TextureImporter` settings in their `.meta` files that change
//! how they sample: color space, normal-map encoding, wrap, filter, mipmaps, max size.

use crate::yaml::{self, Node};

/// `TextureImporter` settings that matter for rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportSettings {
    /// `sRGBTexture`: color data (decoded to linear when sampled).
    pub srgb: bool,
    /// `textureType: 1`: normal map (stored as BC5 on PC: RG with B = 0, A = 1).
    pub normal_map: bool,
    /// `enableMipMap`.
    pub mipmaps: bool,
    /// `filterMode`: 0 point, 1 bilinear, 2 trilinear.
    pub filter: u32,
    /// `aniso` level (−1 = project default).
    pub aniso: i32,
    /// `wrapU`/`wrapV`: 0 repeat, 1 clamp, 2 mirror, 3 mirror once; −1 = default (repeat).
    pub wrap: [i32; 2],
    /// `maxTextureSize` of the Standalone platform override, else the default platform.
    pub max_size: u32,
    /// `alphaIsTransparency` (Unity dilates color under transparent pixels).
    pub alpha_is_transparency: bool,
    /// `textureShape: 2`: imported as a cubemap (`generateCubemap` picks the source layout).
    pub cubemap: bool,
}

impl Default for ImportSettings {
    fn default() -> Self {
        ImportSettings {
            srgb: true,
            normal_map: false,
            mipmaps: true,
            filter: 1,
            aniso: 1,
            wrap: [-1, -1],
            max_size: 2048,
            alpha_is_transparency: false,
            cubemap: false,
        }
    }
}

impl ImportSettings {
    /// Reads a `.meta` file's `TextureImporter` (defaults for anything missing).
    pub fn from_meta(meta: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(meta).map_err(|e| format!(".meta: {e}"))?;
        let root = yaml::parse_mapping(text).map_err(|e| format!(".meta: {e}"))?;
        let mut s = ImportSettings::default();
        let Some(ti) = root.get("TextureImporter") else {
            return Ok(s);
        };
        let int = |n: Option<&Node>| n.and_then(Node::as_i64);
        let path = |p: &str| p.split('.').try_fold(ti, |n, k| n.get(k));
        if let Some(v) = int(path("mipmaps.sRGBTexture")) {
            s.srgb = v != 0;
        }
        if let Some(v) = int(path("mipmaps.enableMipMap")) {
            s.mipmaps = v != 0;
        }
        if let Some(v) = int(path("textureType")) {
            s.normal_map = v == 1;
        }
        if let Some(v) = int(path("textureSettings.filterMode")) {
            s.filter = v.clamp(0, 2) as u32;
        }
        if let Some(v) = int(path("textureSettings.aniso")) {
            s.aniso = v as i32;
        }
        for (i, k) in ["textureSettings.wrapU", "textureSettings.wrapV"]
            .iter()
            .enumerate()
        {
            if let Some(v) = int(path(k)) {
                s.wrap[i] = v as i32;
            }
        }
        if let Some(v) = int(path("alphaIsTransparency")) {
            s.alpha_is_transparency = v != 0;
        }
        if let Some(v) = int(path("textureShape")) {
            s.cubemap = v == 2;
        }
        if let Some(v) = int(path("maxTextureSize")) {
            s.max_size = v as u32;
        }
        let platforms = ti.get("platformSettings").map(Node::items).unwrap_or(&[]);
        for target in ["DefaultTexturePlatform", "Standalone"] {
            let p = platforms.iter().find(|p| {
                p.get("buildTarget").and_then(Node::as_str) == Some(target)
                    && (target == "DefaultTexturePlatform"
                        || int(p.get("overridden")).unwrap_or(0) != 0)
            });
            if let Some(v) = p.and_then(|p| int(p.get("maxTextureSize"))) {
                s.max_size = v as u32;
            }
        }
        Ok(s)
    }
}

/// An RGBA8 image.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Rows top to bottom, 4 bytes per pixel.
    pub rgba: Vec<u8>,
}

/// Decodes a PNG to RGBA8 (16-bit channels are truncated, palettes expanded).
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().map_err(|e| format!("png: {e}"))?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("png: image too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| format!("png: {e}"))?;
    let (w, h) = (info.width, info.height);
    let px = (w * h) as usize;
    let src = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => src
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => src
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("png: palette not expanded".into()),
    };
    if rgba.len() != px * 4 {
        return Err("png: unexpected buffer size".into());
    }
    Ok(Image {
        width: w,
        height: h,
        rgba,
    })
}

/// Applies import settings that change texel values: color dilation under transparent pixels,
/// the size limit (box-filtered halving, as a stand-in for Unity's resampler) and the BC5
/// layout of normal maps.
pub fn apply_import(mut img: Image, s: &ImportSettings) -> Image {
    if s.alpha_is_transparency && !s.normal_map {
        dilate_transparent(&mut img);
    }
    while img.width.max(img.height) > s.max_size.max(1) && img.width > 1 && img.height > 1 {
        img = half(&img);
    }
    if s.normal_map {
        for p in img.rgba.chunks_exact_mut(4) {
            p[2] = 0;
            p[3] = 255;
        }
    }
    img
}

/// How far [`dilate_transparent`] spreads color, in 4-neighbour steps.
pub const DILATE_STEPS: u8 = 31;

/// `alphaIsTransparency`: Unity's importer fills the color of fully transparent texels from
/// opaque ones (alpha > 0) so filtering doesn't pull in the hidden color. Measured against
/// Unity 2022.3's imported pixels: [`DILATE_STEPS`] rounds of 4-neighbour growth, each new
/// texel copying its first already-filled neighbour in the order x−1, x+1, row−1, row+1
/// [uncertain: the order only changes a few texels]. Texels further away keep their color.
/// Alpha is unchanged.
pub fn dilate_transparent(img: &mut Image) {
    const UNFILLED: u8 = u8::MAX;
    let (w, h) = (img.width as usize, img.height as usize);
    let mut at: Vec<u8> = img
        .rgba
        .chunks_exact(4)
        .map(|p| if p[3] > 0 { 0 } else { UNFILLED })
        .collect();
    let mut frontier: Vec<usize> = (0..w * h).filter(|&i| at[i] == 0).collect();
    if frontier.len() == w * h {
        return;
    }
    let neighbours = |i: usize| {
        let (x, y) = (i % w, i / w);
        [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (y > 0).then(|| i - w),
            (y + 1 < h).then(|| i + w),
        ]
    };
    for step in 1..=DILATE_STEPS {
        let mut next = Vec::new();
        for &f in &frontier {
            for t in neighbours(f).into_iter().flatten() {
                if at[t] != UNFILLED {
                    continue;
                }
                let src = neighbours(t)
                    .into_iter()
                    .flatten()
                    .find(|&n| at[n] < step)
                    .expect("t borders the frontier");
                at[t] = step;
                img.rgba.copy_within(src * 4..src * 4 + 3, t * 4);
                next.push(t);
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
}

/// Cubemap faces (+X, −X, +Y, −Y, +Z, −Z) of a strip layout: six square faces stacked
/// vertically or side by side, as Unity's `FullCubemap` import detects them. Rows stay top to
/// bottom (Unity's cubemap faces are not flipped). Other layouts (crosses, lat-long) are not
/// supported yet.
pub fn cube_faces(img: &Image) -> Result<Vec<Image>, String> {
    let (w, h) = (img.width as usize, img.height as usize);
    let (size, vertical) = if h == 6 * w {
        (w, true)
    } else if w == 6 * h {
        (h, false)
    } else {
        return Err(format!("cubemap layout {w}x{h} is not a 1x6 or 6x1 strip"));
    };
    Ok((0..6)
        .map(|f| {
            let mut rgba = Vec::with_capacity(size * size * 4);
            for y in 0..size {
                let (sx, sy) = if vertical {
                    (0, f * size + y)
                } else {
                    (f * size, y)
                };
                let at = (sy * w + sx) * 4;
                rgba.extend_from_slice(&img.rgba[at..at + size * 4]);
            }
            Image {
                width: size as u32,
                height: size as u32,
                rgba,
            }
        })
        .collect())
}

/// The next smaller mip level (2×2 box filter; sRGB images should be filtered in linear, see
/// [`mip_chain`]).
pub fn half(img: &Image) -> Image {
    let (w, h) = ((img.width / 2).max(1), (img.height / 2).max(1));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let mut sum = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (2 * x + dx).min(img.width - 1);
                    let sy = (2 * y + dy).min(img.height - 1);
                    sum += u32::from(img.rgba[((sy * img.width + sx) * 4 + c) as usize]);
                }
                rgba[((y * w + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
            }
        }
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}

/// Full mip chain, level 0 first. sRGB color channels are averaged in linear space.
pub fn mip_chain(base: Image, srgb: bool) -> Vec<Image> {
    let to_lin: Vec<f32> = (0..256)
        .map(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let to_srgb = |l: f32| {
        let c = if l <= 0.0031308 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    };
    let mut chain = vec![base];
    loop {
        let img = chain.last().expect("non-empty");
        if img.width == 1 && img.height == 1 {
            break;
        }
        let next = if srgb {
            let (w, h) = ((img.width / 2).max(1), (img.height / 2).max(1));
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (2 * x + dx).min(img.width - 1);
                        let sy = (2 * y + dy).min(img.height - 1);
                        let i = ((sy * img.width + sx) * 4) as usize;
                        for c in 0..3 {
                            sum[c] += to_lin[img.rgba[i + c] as usize];
                        }
                        sum[3] += f32::from(img.rgba[i + 3]);
                    }
                    let o = ((y * w + x) * 4) as usize;
                    for c in 0..3 {
                        rgba[o + c] = to_srgb(sum[c] / 4.0);
                    }
                    rgba[o + 3] = (sum[3] / 4.0 + 0.5) as u8;
                }
            }
            Image {
                width: w,
                height: h,
                rgba,
            }
        } else {
            half(img)
        };
        chain.push(next);
    }
    chain
}

#[cfg(test)]
mod tests {
    #[test]
    fn dilates_color_under_transparent_texels() {
        // 40×1: one opaque red texel at x = 0, then transparent black.
        let mut rgba = vec![0u8; 40 * 4];
        rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
        let mut img = super::Image {
            width: 40,
            height: 1,
            rgba,
        };
        super::dilate_transparent(&mut img);
        let px = |x: usize| &img.rgba[x * 4..x * 4 + 4];
        assert_eq!(px(1), [255, 0, 0, 0]);
        assert_eq!(px(31), [255, 0, 0, 0]);
        assert_eq!(
            px(32),
            [0, 0, 0, 0],
            "stops after {} steps",
            super::DILATE_STEPS
        );

        // Ties go to x−1 before x+1: texel 1 sits between red (0) and green (2).
        let mut img = super::Image {
            width: 3,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 255],
        };
        super::dilate_transparent(&mut img);
        assert_eq!(&img.rgba[4..8], [255, 0, 0, 0]);
    }

    use super::*;

    #[test]
    fn reads_importer_settings() {
        let meta = b"fileFormatVersion: 2
guid: 1234
TextureImporter:
  mipmaps:
    enableMipMap: 1
    sRGBTexture: 0
  maxTextureSize: 2048
  textureSettings:
    filterMode: 2
    aniso: 4
    wrapU: 1
    wrapV: 0
  textureType: 1
  platformSettings:
  - buildTarget: DefaultTexturePlatform
    maxTextureSize: 1024
  - buildTarget: Standalone
    maxTextureSize: 512
    overridden: 1
";
        let s = ImportSettings::from_meta(meta).unwrap();
        assert!(!s.srgb && s.normal_map && s.mipmaps);
        assert_eq!((s.filter, s.aniso, s.wrap, s.max_size), (2, 4, [1, 0], 512));
    }

    #[test]
    fn splits_vertical_cube_strip() {
        // 1x6 strip of 1-pixel faces, face f colored f.
        let img = Image {
            width: 1,
            height: 6,
            rgba: (0..6u8).flat_map(|f| [f, 0, 0, 255]).collect(),
        };
        let faces = cube_faces(&img).unwrap();
        assert_eq!(faces.len(), 6);
        assert_eq!(faces[4].rgba, vec![4, 0, 0, 255]);
        assert!(
            cube_faces(&Image {
                width: 2,
                height: 3,
                rgba: vec![0; 24]
            })
            .is_err()
        );
    }

    #[test]
    fn mips_reach_one_pixel() {
        let img = Image {
            width: 4,
            height: 2,
            rgba: vec![255; 32],
        };
        let chain = mip_chain(img, true);
        let sizes: Vec<_> = chain.iter().map(|i| (i.width, i.height)).collect();
        assert_eq!(sizes, [(4, 2), (2, 1), (1, 1)]);
        assert_eq!(chain[2].rgba, [255; 4]);
    }
}
