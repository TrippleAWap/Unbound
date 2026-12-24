//! Source textures (PNG, JPEG, TGA, BMP, TIFF, PSD) and the `TextureImporter` settings in their `.meta` files that change
//! how they sample: color space, normal-map encoding, wrap, filter, mipmaps, max size.

use std::ops::Range;

use builder::work;

use crate::yaml::{self, Node};
use crate::{bc, bc7};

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
    /// `textureCompression` of the Standalone platform override, else the default platform:
    /// 0 none, 1 normal quality, 2 high quality, 3 low quality.
    pub compression: i32,
    /// `textureFormat` of the Standalone override (a Unity `TextureFormat`), −1 = automatic.
    pub format: i32,
    /// `mipMapBias`.
    pub mip_bias: f32,
    /// `isReadable`: scripts may read its pixels.
    pub readable: bool,
    /// `streamingMipmaps`: large mips are loaded when they are near enough to see.
    pub streaming: bool,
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
            compression: 1,
            format: -1,
            mip_bias: 0.0,
            readable: false,
            streaming: false,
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
        if let Some(v) = int(path("isReadable")) {
            s.readable = v != 0;
        }
        if let Some(v) = int(path("streamingMipmaps")) {
            s.streaming = v != 0;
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
            if let Some(v) = p.and_then(|p| int(p.get("textureCompression"))) {
                s.compression = v as i32;
            }
            // The default platform's format is always automatic.
            if target == "Standalone"
                && let Some(v) = p.and_then(|p| int(p.get("textureFormat")))
            {
                s.format = v as i32;
            }
        }
        if let Some(v) = path("textureSettings.mipBias")
            .and_then(Node::as_str)
            .and_then(|v| v.parse::<f64>().ok())
        {
            s.mip_bias = v as f32;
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
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => src
            .as_chunks::<2>()
            .0
            .iter()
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

/// Texture file extensions [`decode`] reads.
pub const EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "tga", "bmp", "tif", "tiff", "psd", "exr", "hdr",
];

/// Whether `path` is a texture file [`decode`] reads.
pub fn is_texture(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("");
    EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// Decodes a texture file to RGBA8, by its content (TGA, which has no signature, is what is
/// left).
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    if crate::hdr::is_hdr(bytes) {
        return crate::hdr::decode_clamped(bytes);
    }
    let format = match bytes {
        [0x89, b'P', b'N', b'G', ..] => return decode_png(bytes),
        [b'8', b'B', b'P', b'S', ..] => return crate::psd::decode(bytes),
        _ => common_format(bytes),
    };
    let img = image::load_from_memory_with_format(bytes, format).map_err(|e| e.to_string())?;
    let img = img.into_rgba8();
    Ok(Image {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

/// The format of a file that is none of the ones with a reader of their own.
fn common_format(bytes: &[u8]) -> image::ImageFormat {
    use image::ImageFormat as F;
    match bytes {
        [0xff, 0xd8, ..] => F::Jpeg,
        [b'B', b'M', ..] => F::Bmp,
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => F::Tiff,
        _ => F::Tga,
    }
}

/// The size [`apply_import`] leaves a texture file with, read from the file's header.
pub fn imported_size(bytes: &[u8], s: &ImportSettings) -> Result<(u32, u32), String> {
    let (mut width, mut height) = match bytes {
        [0x89, b'P', b'N', b'G', ..] => {
            let reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info();
            reader.map_err(|e| e.to_string())?.info().size()
        }
        [b'8', b'B', b'P', b'S', ..] => crate::psd::size(bytes).ok_or("psd: no header")?,
        _ => {
            let format = crate::hdr::file_format(bytes).unwrap_or_else(|| common_format(bytes));
            let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
            reader.into_dimensions().map_err(|e| e.to_string())?
        }
    };
    while width.max(height) > s.max_size.max(1) && width > 1 && height > 1 {
        (width, height) = (width / 2, height / 2);
    }
    Ok((width, height))
}

/// Applies import settings that change texel values: color dilation under transparent pixels,
/// the size limit (box-filtered halving, as a stand-in for Unity's resampler) and the layout
/// of normal maps.
pub fn apply_import(mut img: Image, s: &ImportSettings) -> Image {
    if s.alpha_is_transparency && !s.normal_map {
        dilate_transparent(&mut img);
    }
    while img.width.max(img.height) > s.max_size.max(1) && img.width > 1 && img.height > 1 {
        img = half(&img);
    }
    if s.normal_map {
        // Unity's DXT5nm ("AG") layout, which its BC7 and DXT5 normal maps use on PC:
        // (1, y, y, x). Measured from Unity 2022.3's imported texels; `UnpackNormal` reads
        // x as `r · a`, so shaders see the same normal as from (x, y, ·, 1).
        for p in img.rgba.as_chunks_mut::<4>().0 {
            let (x, y) = (p[0], p[1]);
            p.copy_from_slice(&[255, y, y, x]);
        }
    }
    img
}

/// The first (largest) jump of [`dilate_transparent`]'s flood (`AlphaDilateConfig`'s 16):
/// color reaches at most 31 texels along each axis.
pub const DILATE_FIRST_STEP: i32 = 16;

/// `alphaIsTransparency`: Unity's importer fills the color of fully transparent texels from
/// opaque ones so filtering doesn't pull in the hidden color. This is its
/// `AlphaDilateImageWithConfig<UInt32>` (2022.3 editor), a jump flood over the image as stored
/// (rows bottom to top):
///
/// - Init: a texel with alpha ≠ 0 is its own seed; the others have none.
/// - Passes with step k = min(16, max(w, h) / 2), halved down to 1, each reading the previous
///   pass: a texel that is its own seed keeps it; otherwise it takes the seed of (x−k, y),
///   (x+k, y), (x, y−k), (x, y+k), in that order, whose Manhattan distance to it is strictly
///   less than its current seed's.
/// - Finish: a transparent texel with a seed gets the seed texel's RGB (alpha 0).
pub fn dilate_transparent(img: &mut Image) {
    const NONE: u32 = u32::MAX;
    let (w, h) = (img.width as i32, img.height as i32);
    if w >= 0xffff || h >= 0xffff {
        return;
    }
    let opaque: Vec<bool> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3] != 0)
        .collect();
    let mut seeds: Vec<u32> = (0..(w * h) as usize)
        .map(|i| {
            let (x, y) = (i as i32 % w, i as i32 / w);
            if opaque[i] {
                x as u32 | (y as u32) << 16
            } else {
                NONE
            }
        })
        .collect();
    if seeds.iter().all(|&s| s != NONE) {
        return;
    }
    let dist = |s: u32, x: i32, y: i32| {
        let (sx, sy) = ((s & 0xffff) as i32, (s >> 16) as i32);
        (sx - x).abs() + (sy - y).abs()
    };
    let mut next = vec![NONE; seeds.len()];
    let mut k = DILATE_FIRST_STEP.min(w.max(h) / 2);
    while k > 0 {
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let mut best = seeds[i];
                if best != (x as u32 | (y as u32) << 16) {
                    let mut d = if best & 0xffff == 0xffff {
                        i32::MAX
                    } else {
                        dist(best, x, y)
                    };
                    for (nx, ny) in [(x - k, y), (x + k, y), (x, y - k), (x, y + k)] {
                        if nx < 0 || nx >= w || ny < 0 || ny >= h {
                            continue;
                        }
                        let s = seeds[(ny * w + nx) as usize];
                        if s & 0xffff == 0xffff {
                            continue;
                        }
                        let dd = dist(s, x, y);
                        if dd < d {
                            (best, d) = (s, dd);
                        }
                    }
                }
                next[i] = best;
            }
        }
        std::mem::swap(&mut seeds, &mut next);
        k /= 2;
    }
    for (i, &s) in seeds.iter().enumerate() {
        if s & 0xffff == 0xffff || opaque[i] {
            continue;
        }
        let from = ((s >> 16) as i32 * w + (s & 0xffff) as i32) as usize;
        img.rgba.copy_within(from * 4..from * 4 + 3, i * 4);
        img.rgba[i * 4 + 3] = 0;
    }
}

/// Cubemap faces (+X, −X, +Y, −Y, +Z, −Z) of an image, its layout picked by shape as Unity's
/// automatic mapping does: six square faces in a strip, a cross, or a latitude/longitude
/// panorama. Rows stay top to bottom (Unity's cubemap faces are not flipped).
///
/// [uncertain] Crosses and panoramas are resampled from the usual conventions (the panorama as
/// `Skybox/Panoramic` reads one), not checked against Unity's importer.
pub fn cube_faces(img: &Image) -> Result<Vec<Image>, String> {
    let blend = |[a, b, c, d]: [[u8; 4]; 4], fx: f32, fy: f32| {
        [0, 1, 2, 3].map(|i| {
            let [a, b, c, d] = [a, b, c, d].map(|t| f32::from(t[i]));
            let top = a + (b - a) * fx;
            let bottom = c + (d - c) * fx;
            (top + (bottom - top) * fy + 0.5) as u8
        })
    };
    let (w, h) = (img.width as usize, img.height as usize);
    let (size, faces) = cube_face_pixels(w, h, img.rgba.as_chunks::<4>().0, blend)?;
    let face = |pixels: Vec<[u8; 4]>| Image {
        width: size as u32,
        height: size as u32,
        rgba: pixels.into_flattened(),
    };
    Ok(faces.into_iter().map(face).collect())
}

/// [`cube_faces`] for any kind of pixel: the size of a face and each one's pixels. `blend`
/// mixes the pixels around a point (top left, top right, bottom left, bottom right) by its
/// distance from the first.
pub fn cube_face_pixels<P: Copy>(
    w: usize,
    h: usize,
    pixels: &[P],
    blend: impl Fn([P; 4], f32, f32) -> P,
) -> Result<(usize, Vec<Vec<P>>), String> {
    // Top-left of each face in faces; a vertical cross has the last one upside down.
    let (size, at, turned): (usize, [(usize, usize); 6], bool) = if h == 6 * w {
        (w, [(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5)], false)
    } else if w == 6 * h {
        (h, [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0)], false)
    } else if w * 3 == h * 4 && w.is_multiple_of(4) {
        let at = [(2, 1), (0, 1), (1, 0), (1, 2), (1, 1), (3, 1)];
        (w / 4, at, false)
    } else if w * 4 == h * 3 && w.is_multiple_of(3) {
        let at = [(2, 1), (0, 1), (1, 0), (1, 2), (1, 1), (1, 3)];
        (w / 3, at, true)
    } else if w == 2 * h && w >= 4 {
        return Ok(panorama_faces(w, h, pixels, blend));
    } else {
        return Err(format!(
            "cubemap layout {w}x{h} is not a strip, a cross or a panorama"
        ));
    };
    let face = |(f, &(fx, fy)): (usize, &(usize, usize))| {
        let mut out = Vec::with_capacity(size * size);
        for y in 0..size {
            let i = (fy * size + y) * w + fx * size;
            out.extend_from_slice(&pixels[i..i + size]);
        }
        if turned && f == 5 {
            out.reverse();
        }
        out
    };
    Ok((size, at.iter().enumerate().map(face).collect()))
}

/// Cubemap faces of a latitude/longitude panorama, a quarter of its width each.
fn panorama_faces<P: Copy>(
    w: usize,
    h: usize,
    pixels: &[P],
    blend: impl Fn([P; 4], f32, f32) -> P,
) -> (usize, Vec<Vec<P>>) {
    use std::f32::consts::PI;
    let size = (w / 4).next_power_of_two();
    let (w, h) = (w as i32, h as i32);
    let texel = |x: i32, y: i32| pixels[(y.clamp(0, h - 1) * w + x.rem_euclid(w)) as usize];
    let at = |d: [f32; 3]| {
        let len = d.iter().map(|x| x * x).sum::<f32>().sqrt();
        let u = 0.5 - d[2].atan2(d[0]) / (2.0 * PI);
        let v = (d[1] / len).acos() / PI;
        let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let around = [
            texel(x, y),
            texel(x + 1, y),
            texel(x, y + 1),
            texel(x + 1, y + 1),
        ];
        blend(around, fx, fy)
    };
    let face = |f: usize| {
        let mut out = Vec::with_capacity(size * size);
        for y in 0..size {
            for x in 0..size {
                let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                out.push(at(match f {
                    0 => [1.0, -v, -u],
                    1 => [-1.0, -v, u],
                    2 => [u, 1.0, v],
                    3 => [u, -1.0, -v],
                    4 => [u, -v, 1.0],
                    _ => [-u, -v, -1.0],
                }));
            }
        }
        out
    };
    (size, (0..6).map(face).collect())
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

/// Full mip chain, level 0 first, as Unity 2022.3's importer builds it (`ComputeNextMipLevel`,
/// Box filter): each level is the 2×2 average of the previous one kept in float (never
/// re-quantized between levels), and every level is quantized to 8 bits on its own. sRGB
/// color channels are averaged in linear space (a Linear color space project, as VRChat
/// uses); alpha and non-sRGB channels as stored.
///
/// [uncertain] Where the importer linearizes and its exact sRGB curve and rounding: fitted
/// to Unity's imported BC7 mips (the per-level bias of re-quantizing chains, and of averaging
/// sRGB values, is gone; what is left is at the level of the BC7 encoding error).
pub fn mip_chain(base: Image, srgb: bool) -> Vec<Image> {
    let to_float: Vec<f32> = (0..256)
        .map(|i| {
            let c = i as f32 / 255.0;
            if !srgb {
                c
            } else if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let encode = |l: f32| {
        let c = if !srgb {
            l
        } else if l <= 0.0031308 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    };
    let alpha = |a: f32| (a * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    let (mut w, mut h) = (base.width, base.height);
    let mut cur: Vec<f32> = base
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            [
                to_float[p[0] as usize],
                to_float[p[1] as usize],
                to_float[p[2] as usize],
                f32::from(p[3]) / 255.0,
            ]
        })
        .collect();
    let mut chain = vec![base];
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0f32; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |dx: u32, dy: u32| {
                        let sx = (2 * x + dx).min(w - 1);
                        let sy = (2 * y + dy).min(h - 1);
                        cur[((sy * w + sx) * 4 + c) as usize]
                    };
                    next[((y * nw + x) * 4 + c) as usize] =
                        (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) * 0.25;
                }
            }
        }
        let rgba = next
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [encode(p[0]), encode(p[1]), encode(p[2]), alpha(p[3])])
            .collect();
        chain.push(Image {
            width: nw,
            height: nh,
            rgba,
        });
        (cur, w, h) = (next, nw, nh);
    }
    chain
}

/// Unity `TextureFormat` IDs the PC importer writes.
pub mod format {
    /// 24-bit RGB.
    pub const RGB24: i32 = 3;
    /// Half-float RGBA.
    pub const RGBA_HALF: i32 = 17;
    /// Half-float RGB in blocks.
    pub const BC6H: i32 = 24;
    /// 32-bit RGBA.
    pub const RGBA32: i32 = 4;
    /// BC1.
    pub const DXT1: i32 = 10;
    /// BC3.
    pub const DXT5: i32 = 12;
    /// BC7.
    pub const BC7: i32 = 25;
}

/// A 2D texture or cubemap as Unity's importer stores it for PC (Standalone).
#[derive(Debug, Clone)]
pub struct Imported2D {
    /// The importer settings it was made with.
    pub settings: ImportSettings,
    /// Unity `TextureFormat` ([`format`]).
    pub format: i32,
    /// Mip 0 width.
    pub width: u32,
    /// Mip 0 height.
    pub height: u32,
    /// Mip levels, largest first, rows bottom to top, each tightly packed in `format`; a
    /// cubemap has every level of a face (rows top to bottom), then the next face's.
    pub levels: Vec<Vec<u8>>,
}

/// Rows in the opposite order: Unity stores 2D textures bottom to top (v = 0 is an image file's
/// last row).
pub fn rows_flipped(img: Image) -> Image {
    let row = img.width as usize * 4;
    let rgba = img
        .rgba
        .chunks_exact(row)
        .rev()
        .flatten()
        .copied()
        .collect();
    Image { rgba, ..img }
}

/// Decodes a texture file ([`decode`]) and applies the importer's texel steps (rows flipped to Unity's bottom-to-top
/// order, [`apply_import`], [`mip_chain`]): one mip chain per layer (six cubemap faces +X, −X,
/// +Y, −Y, +Z, −Z, or one 2D layer).
pub fn import_layers(file: &[u8], settings: &ImportSettings) -> Result<Vec<Vec<Image>>, String> {
    let img = decode(file)?;
    let faces = if settings.cubemap {
        cube_faces(&img)?
    } else {
        vec![rows_flipped(img)]
    };
    Ok(faces
        .into_iter()
        .map(|f| {
            let f = apply_import(f, settings);
            if settings.mipmaps {
                mip_chain(f, settings.srgb)
            } else {
                vec![f]
            }
        })
        .collect())
}

/// The format Unity's importer picks on PC for automatic format selection: BC7 for high
/// quality; DXT5 for normal maps and textures using alpha, DXT1 otherwise, at normal and low
/// quality; RGBA32/RGB24 uncompressed and when a side isn't a multiple of 4.
///
/// [uncertain] Whether "uses alpha" is any texel below 255 (what this does) or the source
/// having an alpha channel. An explicit format counts when it is one we write.
pub fn pc_format(settings: &ImportSettings, base: &Image) -> i32 {
    const BLOCKS: [i32; 3] = [format::DXT1, format::DXT5, format::BC7];
    let has_blocks = base.width.is_multiple_of(4) && base.height.is_multiple_of(4);
    let is_written = match settings.format {
        format::RGB24 | format::RGBA32 => true,
        f => has_blocks && BLOCKS.contains(&f),
    };
    if is_written {
        return settings.format;
    }
    let alpha = settings.normal_map || base.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    if settings.compression == 0 || !has_blocks {
        return if alpha { format::RGBA32 } else { format::RGB24 };
    }
    match (settings.compression, alpha) {
        (2, _) => format::BC7,
        (_, true) => format::DXT5,
        (_, false) => format::DXT1,
    }
}

/// The texels of `m` in `format`, one of [`format`].
pub fn encode(m: &Image, format: i32) -> Result<Vec<u8>, String> {
    Ok(match format {
        format::BC7 => on_threads(m, |rows| {
            bc7::compress_rows(&m.rgba, m.width, m.height, rows)
        }),
        format::DXT5 | format::DXT1 => {
            let alpha = format == format::DXT5;
            on_threads(m, |rows| {
                bc::compress_rows(&m.rgba, m.width, m.height, alpha, rows)
            })
        }
        format::RGB24 => m
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
        format::RGBA32 => m.rgba.clone(),
        other => return Err(format!("writing texture format {other} isn't supported")),
    })
}

/// Rows of 4×4 blocks a thread compresses at a time.
const BLOCK_ROWS: usize = 16;

fn on_threads(m: &Image, compress: impl Fn(Range<u32>) -> Vec<u8> + Sync) -> Vec<u8> {
    let end = m.height.div_ceil(4);
    let starts: Vec<u32> = (0..end).step_by(BLOCK_ROWS).collect();
    let rows = |&at: &u32| compress(at..end.min(at + BLOCK_ROWS as u32));
    work::map(&starts, rows).concat()
}

/// Imports a texture file for PC: [`import_layers`], [`pc_format`], then encodes each level.
/// Files with colors beyond 0-1 go through [`crate::hdr`] instead.
pub fn import_2d_pc(file: &[u8], settings: &ImportSettings) -> Result<Imported2D, String> {
    if crate::hdr::is_hdr(file) {
        return work::in_turn(|| crate::hdr::import_pc(file, settings));
    }
    let layers = work::in_turn(|| import_layers(file, settings))?;
    let base = &layers.first().ok_or("no image layers")?[0];
    // One format for all faces: the one of a face using alpha, if any does.
    let fmt = (layers.iter().map(|l| pc_format(settings, &l[0])))
        .find(|&f| matches!(f, format::DXT5 | format::RGBA32))
        .unwrap_or_else(|| pc_format(settings, base));
    let (width, height) = (base.width, base.height);
    let levels = layers
        .iter()
        .flatten()
        .map(|m| encode(m, fmt))
        .collect::<Result<_, _>>()?;
    Ok(Imported2D {
        settings: settings.clone(),
        format: fmt,
        width,
        height,
        levels,
    })
}

/// Bump when [`import_2d_pc`]'s output changes (decoder, import steps, BC encoders) or the
/// record format does.
const PC_CACHE_VERSION: &[u8] = b"pc-texture-cache-2";

/// [`import_2d_pc`] through an on-disk cache in `cache_dir` (`None`: no cache), keyed by the
/// file's bytes and every import setting: BC7 encoding a large texture takes seconds.
pub fn import_2d_pc_cached(
    file: &[u8],
    settings: &ImportSettings,
    cache_dir: Option<&std::path::Path>,
) -> Result<Imported2D, String> {
    let Some(dir) = cache_dir else {
        return import_2d_pc(file, settings);
    };
    let mut h = unity_assets::typehash::Md4::new();
    for part in [PC_CACHE_VERSION, file, format!("{settings:?}").as_bytes()] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    let name: String = h.finish().iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{name}.bin"));
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(t) = decode_pc_record(&bytes, settings)
    {
        return Ok(t);
    }
    let t = import_2d_pc(file, settings)?;
    // A failed cache write only costs a re-encode next time; written under a unique name and
    // renamed, so concurrent writers never leave a partial record.
    let tmp = path.with_extension(format!(
        "{}-{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    ));
    if std::fs::create_dir_all(dir).is_ok()
        && builder::files::write(&tmp, &encode_pc_record(&t)).is_ok()
        && std::fs::rename(&tmp, &path).is_err()
    {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(t)
}

/// Record: version, format, width, height, level count, then each level (u32 length + bytes).
fn encode_pc_record(t: &Imported2D) -> Vec<u8> {
    let mut out = PC_CACHE_VERSION.to_vec();
    for v in [t.format as u32, t.width, t.height, t.levels.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for l in &t.levels {
        out.extend_from_slice(&(l.len() as u32).to_le_bytes());
        out.extend_from_slice(l);
    }
    out
}

fn decode_pc_record(b: &[u8], settings: &ImportSettings) -> Option<Imported2D> {
    let mut b = b.strip_prefix(PC_CACHE_VERSION)?;
    let u32_at = |b: &mut &[u8]| -> Option<u32> {
        let v = u32::from_le_bytes(b.get(..4)?.try_into().ok()?);
        *b = &b[4..];
        Some(v)
    };
    let format = u32_at(&mut b)? as i32;
    let (width, height, n) = (u32_at(&mut b)?, u32_at(&mut b)?, u32_at(&mut b)?);
    let mut levels = Vec::new();
    for _ in 0..n {
        let len = u32_at(&mut b)? as usize;
        levels.push(b.get(..len)?.to_vec());
        b = &b[len..];
    }
    let is_linear = matches!(format, self::format::BC6H | self::format::RGBA_HALF);
    b.is_empty().then(|| Imported2D {
        settings: ImportSettings {
            srgb: settings.srgb && !is_linear,
            ..settings.clone()
        },
        format,
        width,
        height,
        levels,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_imported_size_is_that_of_the_imported_picture() {
        let picture = image::RgbaImage::from_pixel(300, 70, image::Rgba([9, 8, 7, 255]));
        let picture = image::DynamicImage::from(picture);
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 300, 70);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().expect("written");
        writer
            .write_image_data(picture.as_bytes())
            .expect("written");
        writer.finish().expect("written");
        let saved = |format| {
            let mut file = std::io::Cursor::new(Vec::new());
            picture.write_to(&mut file, format).expect("written");
            file.into_inner()
        };
        let tga = saved(image::ImageFormat::Tga);
        let bmp = saved(image::ImageFormat::Bmp);
        for (kind, file) in [("png", &png), ("tga", &tga), ("bmp", &bmp)] {
            for max_size in [2048, 128, 32] {
                let settings = super::ImportSettings {
                    max_size,
                    ..Default::default()
                };
                let decoded = super::decode(file).expect("decodes");
                let imported = super::apply_import(decoded, &settings);
                assert_eq!(
                    super::imported_size(file, &settings),
                    Ok((imported.width, imported.height)),
                    "{kind} at most {max_size}"
                );
            }
        }
    }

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
        assert_eq!(px(32), [0, 0, 0, 0], "jumps 16 + 8 + 4 + 2 + 1 reach 31");

        // Ties go to x−1 before x+1: texel 1 sits between red (0) and green (2).
        let mut img = super::Image {
            width: 3,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 255],
        };
        super::dilate_transparent(&mut img);
        assert_eq!(&img.rgba[4..8], [255, 0, 0, 0]);

        // A jump flood, not a flood fill: in 5×5 with one opaque texel at (0, 0), the steps
        // are 2 then 1, and (1, 1) is never reached (its cross neighbours had no seed yet).
        let mut rgba = vec![0u8; 25 * 4];
        rgba[..4].copy_from_slice(&[0, 0, 255, 255]);
        let mut img = super::Image {
            width: 5,
            height: 5,
            rgba,
        };
        super::dilate_transparent(&mut img);
        let px = |x: usize, y: usize| img.rgba[(y * 5 + x) * 4..(y * 5 + x) * 4 + 4].to_vec();
        assert_eq!(px(1, 0), [0, 0, 255, 0]);
        assert_eq!(px(2, 0), [0, 0, 255, 0]);
        assert_eq!(px(0, 1), [0, 0, 255, 0]);
        assert_eq!(px(1, 1), [0, 0, 0, 0]);
        assert_eq!(px(2, 2), [0, 0, 0, 0]);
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

    #[test]
    fn mips_average_in_float_without_requantizing() {
        // 8×1 non-sRGB texels 3, 0, 2, 0, 0, …: level 1 is 1.5, 1, 0, 0 (stored 2, 1, 0, 0);
        // level 2 averages the unrounded 1.5 and 1 to 1.25 → 1, where re-quantized 2 and 1
        // would give 1.5 → 2.
        let img = Image {
            width: 8,
            height: 1,
            rgba: [3u8, 0, 2, 0, 0, 0, 0, 0]
                .iter()
                .flat_map(|&v| [v, v, v, v])
                .collect(),
        };
        let chain = mip_chain(img, false);
        assert_eq!(chain[1].rgba[..8], [2, 2, 2, 2, 1, 1, 1, 1]);
        assert_eq!(chain[2].rgba[..4], [1; 4]);
    }

    #[test]
    fn pc_cache_returns_what_it_encoded() {
        let (w, h) = (8u32, 8u32);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 256) as u8).collect();
        let mut png = Vec::new();
        let mut enc = png::Encoder::new(&mut png, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
        let dir = std::env::temp_dir().join(format!("unbound-tex-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let settings = ImportSettings {
            compression: 2,
            ..ImportSettings::default()
        };
        let fresh = import_2d_pc(&png, &settings).unwrap();
        let first = import_2d_pc_cached(&png, &settings, Some(&dir)).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let hit = import_2d_pc_cached(&png, &settings, Some(&dir)).unwrap();
        for t in [&first, &hit] {
            assert_eq!(
                (t.format, t.width, t.height, &t.levels),
                (fresh.format, fresh.width, fresh.height, &fresh.levels)
            );
        }
        // Other settings: another record.
        let dxt = ImportSettings::default();
        let other = import_2d_pc_cached(&png, &dxt, Some(&dir)).unwrap();
        // The test image has varying alpha: DXT5.
        assert_eq!(other.format, format::DXT5);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
