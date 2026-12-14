//! Texture2D (class 28) and Cubemap (class 89) extraction, mip addressing, and decoding to RGBA8 or
//! float RGBA (spec §6.8).
//!
//! Rows stay in Unity order everywhere: the first row of every decoded image is the bottom of the
//! image (UV v = 0), so Unity UVs apply without flipping.

use std::ops::Range;
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::bc6h;
use crate::classes::{opt_bool, opt_i64, opt_string, req_i64, PPtr, StreamingInfo};
use crate::error::{Error, Result};
use crate::mesh::f16_to_f32;
use crate::value::Value;
use crate::version::UnityVersion;

/// Unity `TextureFormat` value (spec §6.8 table). Kept as a raw integer so unknown values survive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureFormat(pub i32);

#[allow(missing_docs)]
impl TextureFormat {
    pub const ALPHA8: Self = Self(1);
    pub const ARGB4444: Self = Self(2);
    pub const RGB24: Self = Self(3);
    pub const RGBA32: Self = Self(4);
    pub const ARGB32: Self = Self(5);
    pub const RGB565: Self = Self(7);
    pub const R16: Self = Self(9);
    pub const DXT1: Self = Self(10);
    pub const DXT3: Self = Self(11);
    pub const DXT5: Self = Self(12);
    pub const RGBA4444: Self = Self(13);
    pub const BGRA32: Self = Self(14);
    pub const RHALF: Self = Self(15);
    pub const RGHALF: Self = Self(16);
    pub const RGBAHALF: Self = Self(17);
    pub const RFLOAT: Self = Self(18);
    pub const RGFLOAT: Self = Self(19);
    pub const RGBAFLOAT: Self = Self(20);
    pub const RGB9E5_FLOAT: Self = Self(22);
    pub const BC6H: Self = Self(24);
    pub const BC7: Self = Self(25);
    pub const BC4: Self = Self(26);
    pub const BC5: Self = Self(27);
    pub const DXT1_CRUNCHED: Self = Self(28);
    pub const DXT5_CRUNCHED: Self = Self(29);
    pub const ETC_RGB4: Self = Self(34);
    pub const EAC_R: Self = Self(41);
    pub const EAC_R_SIGNED: Self = Self(42);
    pub const EAC_RG: Self = Self(43);
    pub const EAC_RG_SIGNED: Self = Self(44);
    pub const ETC2_RGB: Self = Self(45);
    pub const ETC2_RGBA1: Self = Self(46);
    pub const ETC2_RGBA8: Self = Self(47);
    pub const RG16: Self = Self(62);
    pub const R8: Self = Self(63);
    pub const ETC_RGB4_CRUNCHED: Self = Self(64);
    pub const ETC2_RGBA8_CRUNCHED: Self = Self(65);
    pub const RG32: Self = Self(72);
    pub const RGB48: Self = Self(73);
    pub const RGBA64: Self = Self(74);

    /// ASTC block footprint for formats 48..=59 and 66..=71.
    pub fn astc_block(self) -> Option<usize> {
        const SIZES: [usize; 6] = [4, 5, 6, 8, 10, 12];
        match self.0 {
            48..=53 => Some(SIZES[(self.0 - 48) as usize]),
            54..=59 => Some(SIZES[(self.0 - 54) as usize]),
            66..=71 => Some(SIZES[(self.0 - 66) as usize]),
            _ => None,
        }
    }

    /// Whether this is a crunch-compressed format.
    pub fn is_crunched(self) -> bool {
        matches!(self.0, 28 | 29 | 64 | 65)
    }

    /// Whether GPUs have an sRGB variant of this format. None exists in D3D, Vulkan or Metal for
    /// the float formats, Alpha8, ARGB4444, RGB565, R16, RGBA4444, BC4, BC5, EAC R11/RG11
    /// (unsigned and signed), ASTC HDR (66..=71), RG32, RGB48, RGBA64 and the signed formats
    /// (75..=82).
    fn has_srgb_variant(self) -> bool {
        !(is_hdr_format(self) || matches!(self.0, 1 | 2 | 7 | 9 | 13 | 26 | 27 | 41..=44 | 66..=82))
    }

    /// Bytes per 4x4 block of the BCn, ETC and EAC formats.
    fn block_bytes(self) -> Option<usize> {
        match self {
            Self::DXT1
            | Self::BC4
            | Self::ETC_RGB4
            | Self::ETC2_RGB
            | Self::ETC2_RGBA1
            | Self::EAC_R
            | Self::EAC_R_SIGNED => Some(8),
            Self::DXT3
            | Self::DXT5
            | Self::BC5
            | Self::BC6H
            | Self::BC7
            | Self::ETC2_RGBA8
            | Self::EAC_RG
            | Self::EAC_RG_SIGNED => Some(16),
            _ => None,
        }
    }

    /// Bytes per texel of the uncompressed formats.
    fn texel_bytes(self) -> Option<usize> {
        Some(match self {
            Self::ALPHA8 | Self::R8 => 1,
            Self::ARGB4444
            | Self::RGB565
            | Self::R16
            | Self::RGBA4444
            | Self::RHALF
            | Self::RG16 => 2,
            Self::RGB24 => 3,
            Self::RGBA32
            | Self::ARGB32
            | Self::BGRA32
            | Self::RGHALF
            | Self::RFLOAT
            | Self::RGB9E5_FLOAT
            | Self::RG32 => 4,
            Self::RGB48 => 6,
            Self::RGBAHALF | Self::RGFLOAT | Self::RGBA64 => 8,
            Self::RGBAFLOAT => 16,
            _ => return None,
        })
    }

    /// Byte size of one `w` x `h` mip level in this format: 4x4 blocks of 8 or 16 bytes for BCn
    /// (BC1..BC7, DXT1/3/5), ETC and EAC, ASTC blocks of 16 bytes by footprint, and bytes per texel
    /// for the raw formats. Partial blocks count as whole ones, so every level of a block format
    /// takes at least one block. `None` for crunched formats (one crunched blob holds every level,
    /// so only level 0 can be decoded), for formats without a known layout, and on overflow.
    pub fn mip_bytes(self, w: u32, h: u32) -> Option<usize> {
        let (w, h) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
        let blocks = |dim: usize, bytes: usize| {
            w.div_ceil(dim)
                .checked_mul(h.div_ceil(dim))?
                .checked_mul(bytes)
        };
        if let Some(bytes) = self.block_bytes() {
            return blocks(4, bytes);
        }
        if let Some(dim) = self.astc_block() {
            return blocks(dim, 16);
        }
        w.checked_mul(h)?.checked_mul(self.texel_bytes()?)
    }
}

/// Whether `f` stores float texels: RHalf..RGBAFloat (15..=20), RGB9e5Float (22) and BC6H (24).
/// [`decode_texture_hdr`] keeps their values above 1 and below 0.
pub fn is_hdr_format(f: TextureFormat) -> bool {
    matches!(f.0, 15..=20 | 22 | 24)
}

/// A decoded image: RGBA8, `width * height * 4` bytes. Rows are in Unity order (first row is
/// the bottom of the image), matching Unity UV conventions without flipping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixel data.
    pub rgba: Vec<u8>,
}

/// A decoded float image: `width * height` RGBA texels with the values as stored (no color-space
/// conversion), rows in Unity order (first row is the bottom) like [`RgbaImage`]. Every value is
/// finite and within the half-float range `-65504.0..=65504.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct HdrImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Texels.
    pub rgba: Vec<[f32; 4]>,
}

/// Texture2D metadata and pixel source (spec §6.8, 2022.2+ layout via type tree).
#[derive(Debug, Clone, PartialEq)]
pub struct Texture2D {
    /// Name.
    pub name: String,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// `m_CompleteImageSize`: declared byte size of one image (one cubemap face) with all its mips.
    /// See [`Texture2D::image_bytes`] for the size actually used.
    pub complete_image_size: u32,
    /// Format.
    pub format: TextureFormat,
    /// Mip count as stored; [`Texture2D::mip_levels`] is the sanitized count.
    pub mip_count: u32,
    /// Readable flag.
    pub is_readable: bool,
    /// Image count: 1, or 6 for cubemap faces. Each image holds a full mip chain.
    pub image_count: u32,
    /// Texture dimension.
    pub dimension: i32,
    /// Filter mode.
    pub filter_mode: i32,
    /// Anisotropy.
    pub aniso: i32,
    /// Mip bias.
    pub mip_bias: f32,
    /// Wrap U/V/W.
    pub wrap: [i32; 3],
    /// Lightmap format.
    pub lightmap_format: i32,
    /// `m_ColorSpace` as stored: 1 = sRGB-encoded color data, which the GPU samples through an
    /// sRGB format when the texture format has one; 0 = linear data (normal maps, masks, HDR). See
    /// [`Texture2D::is_srgb`].
    pub color_space: i32,
    /// Inline pixel data (`image data`); empty when streamed.
    pub image_data: Vec<u8>,
    /// Streamed pixel data reference.
    pub stream_data: Option<StreamingInfo>,
}

impl Texture2D {
    /// Extracts from a decoded value. A Cubemap (class 89) value carries the same fields and is
    /// accepted too (see [`Cubemap::from_value`]).
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "Texture2D";
        let ts = v.get("m_TextureSettings");
        let tsi = |n: &str, d: i64| ts.map_or(d, |t| opt_i64(t, n, d)) as i32;
        let width = req_i64(v, C, "m_Width")?;
        let height = req_i64(v, C, "m_Height")?;
        if !(0..=65536).contains(&width) || !(0..=65536).contains(&height) {
            return Err(Error::malformed(format!("texture size {width}x{height}")));
        }
        Ok(Self {
            name: opt_string(v, "m_Name"),
            width: width as u32,
            height: height as u32,
            complete_image_size: opt_i64(v, "m_CompleteImageSize", 0) as u32,
            format: TextureFormat(req_i64(v, C, "m_TextureFormat")? as i32),
            mip_count: opt_i64(v, "m_MipCount", 1) as u32,
            is_readable: opt_bool(v, "m_IsReadable", false),
            image_count: opt_i64(v, "m_ImageCount", 1) as u32,
            dimension: opt_i64(v, "m_TextureDimension", 2) as i32,
            filter_mode: tsi("m_FilterMode", 1),
            aniso: tsi("m_Aniso", 1),
            mip_bias: ts
                .and_then(|t| t.get("m_MipBias"))
                .and_then(Value::as_f32)
                .unwrap_or(0.0),
            wrap: [tsi("m_WrapU", 0), tsi("m_WrapV", 0), tsi("m_WrapW", 0)],
            lightmap_format: opt_i64(v, "m_LightmapFormat", 0) as i32,
            color_space: opt_i64(v, "m_ColorSpace", 1) as i32,
            image_data: v
                .get("image data")
                .and_then(Value::as_bytes)
                .unwrap_or_default()
                .to_vec(),
            stream_data: StreamingInfo::from_value(v.get("m_StreamData")),
        })
    }

    /// Decodes mip 0 of `data` (the inline image data or the resolved stream bytes).
    pub fn decode_mip0(&self, data: &[u8], engine: Option<UnityVersion>) -> Result<RgbaImage> {
        decode_texture(self.format, self.width, self.height, data, engine)
    }

    /// Whether the GPU samples this texture through an sRGB format, so a renderer decodes sRGB to
    /// linear when sampling it: `m_ColorSpace == 1` (color textures) and a format that has an sRGB
    /// variant. False for linear data (normal maps, masks) and for formats without one, which are
    /// sampled as stored even when `m_ColorSpace` is 1: the float formats (see [`is_hdr_format`]),
    /// Alpha8, ARGB4444, RGB565, RGBA4444, BC4, BC5, EAC R11 and RG11, the 16-bit-per-channel
    /// formats (R16, RG32, RGB48, RGBA64), ASTC HDR and the signed formats.
    // SPEC-GAP: §6.8 that Unity gives these formats their UNorm GraphicsFormat when sRGB is
    // requested follows from GPUs lacking an sRGB variant; Unity's mapping, and whether it converts
    // the packed 16-bit formats (or R8/RG8, which only Vulkan and Metal have in sRGB) to an sRGB
    // format on upload, is not confirmed.
    pub fn is_srgb(&self) -> bool {
        self.color_space == 1 && self.format.has_srgb_variant()
    }

    /// Whether the format stores float texels (see [`is_hdr_format`]). Decode those with
    /// [`decode_mip_hdr`](Self::decode_mip_hdr) to keep values outside 0..=1.
    pub fn is_hdr(&self) -> bool {
        is_hdr_format(self.format)
    }

    /// Number of addressable mip levels: `m_MipCount` clamped to `1..=` the length of a full chain
    /// down to 1x1, so a corrupt count cannot address levels past 1x1.
    pub fn mip_levels(&self) -> u32 {
        let full = 32 - self.width.max(self.height).max(1).leading_zeros();
        self.mip_count.clamp(1, full)
    }

    /// Size of mip `level`: `max(1, size >> level)` on each axis.
    pub fn mip_dims(&self, level: u32) -> (u32, u32) {
        let dim = |size: u32| size.checked_shr(level).unwrap_or(0).max(1);
        (dim(self.width), dim(self.height))
    }

    /// Byte size of the first `levels` mips of one image, when the format has a known layout.
    fn chain_bytes(&self, levels: u32) -> Option<usize> {
        (0..levels).try_fold(0usize, |sum, level| {
            let (w, h) = self.mip_dims(level);
            sum.checked_add(self.format.mip_bytes(w, h)?)
        })
    }

    /// Byte size of one image (one cubemap face) holding its full mip chain, for pixel data of
    /// `data_len` bytes: `m_CompleteImageSize` when it is consistent (non-zero, `image_count` images
    /// of that size fit in `data_len`, and it covers the computed mip chain), else the sum of the
    /// mip sizes when `image_count` chains fit. `None` when neither fits.
    // SPEC-GAP: §6.8 m_CompleteImageSize as the per-image size, with images (faces) back to back and
    // each holding its own mip chain, is not confirmed against a real bundle. A per-texture total
    // fails the consistency test for multi-image textures and falls back to the mip-chain sum.
    pub fn image_bytes(&self, data_len: usize) -> Option<usize> {
        let images = self.image_count.max(1) as usize;
        let fits = |size: usize| {
            size.checked_mul(images)
                .is_some_and(|total| total <= data_len)
        };
        let chain = self.chain_bytes(self.mip_levels());
        let declared = self.complete_image_size as usize;
        if declared > 0 && fits(declared) && chain.is_none_or(|c| declared >= c) {
            return Some(declared);
        }
        chain.filter(|&c| c > 0 && fits(c))
    }

    /// Byte range of mip `level` of image `image` (a cubemap face) within pixel data of `data_len`
    /// bytes. Unity packs each image's levels tightly, largest first, in one
    /// [`image_bytes`](Self::image_bytes) chunk, and the images follow each other. Crunched formats
    /// and formats without a known layout keep every level in one blob, so only their level 0 is
    /// addressable. `None` when the level or image is out of range or the data is too short.
    pub fn mip_range(&self, image: u32, level: u32, data_len: usize) -> Option<Range<usize>> {
        self.locate(image, level, data_len).ok()
    }

    /// [`mip_range`](Self::mip_range) with an error that says what is wrong.
    // SPEC-GAP: §6.8 m_MipsStripped (2022.2+) is not read; when top mips were stripped at build time
    // the stored chain might start below m_Width x m_Height.
    fn locate(&self, image: u32, level: u32, data_len: usize) -> Result<Range<usize>> {
        let fail = |msg: String| Error::TextureDecode(msg);
        let levels = self.mip_levels();
        if level >= levels {
            return Err(fail(format!(
                "mip level {level} out of range ({levels} levels)"
            )));
        }
        let images = self.image_count.max(1);
        if image >= images {
            return Err(fail(format!(
                "image {image} out of range ({images} images)"
            )));
        }
        let image_start = |image: u32| -> Result<(usize, usize)> {
            let size = self.image_bytes(data_len).ok_or_else(|| {
                fail(format!(
                    "{data_len} bytes of pixel data do not hold {images} images"
                ))
            })?;
            let start = size
                .checked_mul(image as usize)
                .ok_or_else(|| fail(format!("image {image} offset overflows")))?;
            Ok((start, size))
        };
        let (start, len) = if self.format.mip_bytes(1, 1).is_some() {
            let base = if image == 0 { 0 } else { image_start(image)?.0 };
            let (w, h) = self.mip_dims(level);
            let offset = self.chain_bytes(level);
            let len = self.format.mip_bytes(w, h);
            match (offset.and_then(|o| base.checked_add(o)), len) {
                (Some(start), Some(len)) => (start, len),
                _ => return Err(fail(format!("mip {level} offset overflows"))),
            }
        } else if level > 0 {
            return Err(fail(format!(
                "format {} keeps every level in one blob; only level 0 is addressable",
                self.format.0
            )));
        } else if images == 1 {
            (0, data_len)
        } else {
            image_start(image)?
        };
        match start.checked_add(len) {
            Some(end) if end <= data_len => Ok(start..end),
            _ => Err(fail(format!(
                "mip {level} of image {image} needs {len} bytes at offset {start}, have {data_len}"
            ))),
        }
    }

    /// The bytes of mip `level` of image `image` within `data`.
    fn mip_data<'a>(&self, data: &'a [u8], image: u32, level: u32) -> Result<&'a [u8]> {
        let range = self.locate(image, level, data.len())?;
        data.get(range)
            .ok_or_else(|| Error::TextureDecode("mip range outside the pixel data".into()))
    }

    /// Decodes mip `level` of image 0 of `data` (the inline image data or the resolved stream
    /// bytes) to RGBA8; see [`decode_texture`].
    pub fn decode_mip(
        &self,
        data: &[u8],
        level: u32,
        engine: Option<UnityVersion>,
    ) -> Result<RgbaImage> {
        let (w, h) = self.mip_dims(level);
        decode_texture(self.format, w, h, self.mip_data(data, 0, level)?, engine)
    }

    /// Decodes mip `level` of image 0 of `data` to float RGBA; see [`decode_texture_hdr`].
    pub fn decode_mip_hdr(&self, data: &[u8], level: u32) -> Result<HdrImage> {
        let (w, h) = self.mip_dims(level);
        decode_texture_hdr(self.format, w, h, self.mip_data(data, 0, level)?)
    }
}

/// Cubemap (class 89): a [`Texture2D`] whose pixel data holds six faces in `CubemapFace` order
/// +X, -X, +Y, -Y, +Z, -Z, each a full mip chain of [`Texture2D::image_bytes`] bytes. Read the
/// pixel data with [`LoadedBundle::texture_data`](crate::LoadedBundle::texture_data) on
/// [`texture`](Self::texture).
///
/// Faces decode exactly as stored, rows in Unity order like every other image here. Orienting
/// them for a graphics API's cube layout is the consumer's job.
#[derive(Debug, Clone, PartialEq)]
pub struct Cubemap {
    /// Texture fields; `image_count` is the face count.
    pub texture: Texture2D,
    /// `m_SourceTextures`: the editor-side face textures, usually empty in built bundles.
    pub source_textures: Vec<PPtr>,
}

impl Cubemap {
    /// Number of faces.
    pub const FACES: u32 = 6;

    /// Extracts from a decoded value. A missing `m_ImageCount` means six faces and a missing
    /// `m_TextureDimension` means Cube (4); malformed source texture entries are skipped.
    pub fn from_value(v: &Value) -> Result<Self> {
        let mut texture = Texture2D::from_value(v)?;
        if v.get("m_ImageCount").is_none() {
            texture.image_count = Self::FACES;
        }
        if v.get("m_TextureDimension").is_none() {
            texture.dimension = 4;
        }
        let source_textures = v
            .get("m_SourceTextures")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|p| PPtr::from_value(p).ok()).collect())
            .unwrap_or_default();
        Ok(Self {
            texture,
            source_textures,
        })
    }

    /// Number of mip levels per face (see [`Texture2D::mip_levels`]).
    pub fn mip_count(&self) -> u32 {
        self.texture.mip_levels()
    }

    /// Decodes mip `level` of `face` (0..6 in `CubemapFace` order) to RGBA8.
    pub fn decode_face(
        &self,
        data: &[u8],
        face: u32,
        level: u32,
        engine: Option<UnityVersion>,
    ) -> Result<RgbaImage> {
        let (w, h) = self.texture.mip_dims(level);
        decode_texture(
            self.texture.format,
            w,
            h,
            self.face_data(data, face, level)?,
            engine,
        )
    }

    /// Decodes mip `level` of `face` (0..6 in `CubemapFace` order) to float RGBA.
    pub fn decode_face_hdr(&self, data: &[u8], face: u32, level: u32) -> Result<HdrImage> {
        let (w, h) = self.texture.mip_dims(level);
        decode_texture_hdr(
            self.texture.format,
            w,
            h,
            self.face_data(data, face, level)?,
        )
    }

    // SPEC-GAP: §6.8 crunched cubemaps are assumed to hold one crunched blob per face; a single
    // six-face blob fails to decode (the crunch decoder accepts one face only).
    fn face_data<'a>(&self, data: &'a [u8], face: u32, level: u32) -> Result<&'a [u8]> {
        if face >= Self::FACES {
            return Err(Error::TextureDecode(format!(
                "cubemap face {face} out of range"
            )));
        }
        self.texture.mip_data(data, face, level)
    }
}

fn bgra_to_rgba(px: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 4);
    for p in px {
        let [b, g, r, a] = p.to_le_bytes();
        out.extend_from_slice(&[r, g, b, a]);
    }
    out
}

type BlockFn = fn(&[u8], usize, usize, &mut [u32]) -> std::result::Result<(), &'static str>;

fn run_decoder(
    f: impl FnOnce(&mut [u32]) -> std::result::Result<(), &'static str>,
    w: usize,
    h: usize,
) -> Result<Vec<u8>> {
    let mut px = vec![0u32; w * h];
    // The third-party decoders are not audited for panic-freedom on malformed input.
    match catch_unwind(AssertUnwindSafe(|| f(&mut px))) {
        Ok(Ok(())) => Ok(bgra_to_rgba(&px)),
        Ok(Err(e)) => Err(Error::TextureDecode(e.to_owned())),
        Err(_) => Err(Error::TextureDecode(
            "decoder panicked on malformed data".into(),
        )),
    }
}

/// Checks that `data` holds every block of mip 0 before the output image is allocated, so the
/// declared dimensions alone cannot force a large allocation.
fn check_block_data(
    data: &[u8],
    w: usize,
    h: usize,
    block_dim: usize,
    block_bytes: usize,
) -> Result<()> {
    let need = w.div_ceil(block_dim) * h.div_ceil(block_dim) * block_bytes;
    if data.len() < need {
        return Err(Error::TextureDecode(format!(
            "need {need} bytes for {w}x{h}, have {}",
            data.len()
        )));
    }
    Ok(())
}

/// Level-0 facts from the header of crunched data: crnlib's `crn_header`, big-endian fields at
/// fixed offsets, read the way texture2ddecoder reads it.
struct CrunchHeader {
    width: usize,
    height: usize,
    faces: usize,
    /// Byte length of the compressed level-0 stream.
    level0_len: usize,
}

impl CrunchHeader {
    /// Size of a header that lists one level.
    const MIN_SIZE: usize = 74;

    /// Parses the header at the start of `data`. `None` when the signature is not "Hx", the
    /// declared header size is below 74 bytes, the declared data size exceeds `data`, there are no
    /// levels, or the level-0 stream is empty or runs past `data`. texture2ddecoder fails on all
    /// of these too.
    fn parse(data: &[u8]) -> Option<Self> {
        let be = |at: usize, len: usize| {
            let bytes = data.get(at..at + len)?;
            Some(bytes.iter().fold(0usize, |v, &b| v << 8 | usize::from(b)))
        };
        if be(0, 2)? != 0x4878 || be(2, 2)? < Self::MIN_SIZE || be(6, 4)? > data.len() {
            return None;
        }
        // Level 0 runs from level_ofs[0] to level_ofs[1], or to the end of the data.
        let levels = be(16, 1)?;
        let start = be(70, 4)?;
        let end = if levels > 1 { be(74, 4)? } else { data.len() };
        if levels == 0 || start >= end || end > data.len() {
            return None;
        }
        Some(Self {
            width: be(12, 2)?,
            height: be(14, 2)?,
            faces: be(17, 1)?,
            level0_len: end - start,
        })
    }
}

/// Checks crunched `data` before the output image is allocated, so the declared dimensions alone
/// cannot force a large allocation. The header must describe one face on the same 4x4 block grid
/// as `w` x `h`: the decoders unpack level 0 on the header's grid and decode it at the requested
/// size, which is only right when the grids match. The level-0 stream must also hold at least one
/// bit per block, since every block costs at least one Huffman-coded selector of at least one bit.
/// texture2ddecoder's bit reader repeats the last byte instead of failing at the end of a stream,
/// so without this check a few bytes could decode at any size.
// SPEC-GAP: §6.8 that m_Width and m_Height match the crunch header's size (here: to the block) is
// not confirmed against real bundles; texture2ddecoder relies on it too.
fn check_crunch(data: &[u8], w: usize, h: usize) -> Result<()> {
    let fail = |msg: String| -> Result<()> { Err(Error::TextureDecode(msg)) };
    let Some(header) = CrunchHeader::parse(data) else {
        return fail("crunched data has no valid crunch header".into());
    };
    let grid = |w: usize, h: usize| (w.div_ceil(4), h.div_ceil(4));
    if grid(header.width, header.height) != grid(w, h) {
        return fail(format!(
            "crunch header is {}x{}, texture is {w}x{h}",
            header.width, header.height
        ));
    }
    if header.faces != 1 {
        return fail(format!(
            "crunched data holds {} faces, expected 1",
            header.faces
        ));
    }
    let blocks = w.div_ceil(4) * h.div_ceil(4);
    if header.level0_len.saturating_mul(8) < blocks {
        return fail(format!(
            "{} bytes of crunched level 0 cannot hold {blocks} blocks of {w}x{h}",
            header.level0_len
        ));
    }
    Ok(())
}

/// Largest width or height the decoders accept.
const MAX_DIM: usize = 16384;

fn check_dims(width: u32, height: u32) -> Result<(usize, usize)> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return Err(Error::TextureDecode(format!("invalid dimensions {w}x{h}")));
    }
    Ok((w, h))
}

/// Byte count of a `w` x `h` raw image of `bpp` bytes per texel, checked against `data`.
fn raw_len(data: &[u8], w: usize, h: usize, bpp: usize) -> Result<usize> {
    match w.checked_mul(h).and_then(|n| n.checked_mul(bpp)) {
        Some(need) if data.len() >= need => Ok(need),
        need => Err(Error::TextureDecode(format!(
            "need {} bytes for {w}x{h}, have {}",
            need.map_or_else(|| "more than usize::MAX".to_owned(), |n| n.to_string()),
            data.len()
        ))),
    }
}

fn raw<const BPP: usize>(
    data: &[u8],
    w: usize,
    h: usize,
    f: impl Fn(&[u8]) -> [u8; 4],
) -> Result<Vec<u8>> {
    let need = raw_len(data, w, h, BPP)?;
    Ok(data[..need]
        .as_chunks::<BPP>()
        .0
        .iter()
        .flat_map(|p| f(p))
        .collect())
}

/// Largest finite half-float.
const HALF_MAX: f32 = 65504.0;

/// Maps NaN and infinities to 0 and clamps to the half-float range.
fn sanitize(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-HALF_MAX, HALF_MAX)
    } else {
        0.0
    }
}

fn raw_hdr<const BPP: usize>(
    data: &[u8],
    w: usize,
    h: usize,
    f: impl Fn(&[u8]) -> [f32; 4],
) -> Result<Vec<[f32; 4]>> {
    let need = raw_len(data, w, h, BPP)?;
    Ok(data[..need]
        .as_chunks::<BPP>()
        .0
        .iter()
        .map(|p| f(p).map(sanitize))
        .collect())
}

fn unorm(f: f32) -> u8 {
    (f.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn le_f32(b: &[u8]) -> f32 {
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Unpacks RGB9e5 (`RGB9e5Float`): 9-bit mantissas for R (bits 0..9), G (9..18) and B (18..27)
/// sharing the 5-bit exponent in bits 27..32; value = mantissa * 2^(exponent - 15 - 9).
fn rgb9e5(v: u32) -> [f32; 3] {
    // 2^(exponent - 24) is a normal f32 for every exponent, so building it from bits is exact.
    let scale = f32::from_bits(((v >> 27) + 127 - 24) << 23);
    [v, v >> 9, v >> 18].map(|m| (m & 0x1FF) as f32 * scale)
}

/// Decodes BC6H (unsigned) to half-float RGB texels after checking `data` holds every block.
fn bc6h_texels(data: &[u8], w: usize, h: usize) -> Result<Vec<[u16; 3]>> {
    check_block_data(data, w, h, 4, 16)?;
    bc6h::decode_image(data, w, h)
        .ok_or_else(|| Error::TextureDecode(format!("BC6H data too short for {w}x{h}")))
}

/// 8-bit BC6H channel: the half value times 255, clamped and truncated (texture2ddecoder's rule,
/// so 8-bit output matches what the crate produced before it decoded BC6H itself).
fn bc6h_unorm(h: u16) -> u8 {
    (f16_to_f32(h) * 255.0).clamp(0.0, 255.0) as u8
}

/// Rewrites decoded texels of one- and two-channel formats the way GPUs sample them: the first
/// `channels` color channels kept, the other color channels 0 and alpha 255.
fn gpu_channels(rgba: &mut [u8], channels: usize) {
    for px in rgba.as_chunks_mut::<4>().0 {
        for c in px.iter_mut().take(3).skip(channels) {
            *c = 0;
        }
        px[3] = 255;
    }
}

/// Decodes mip 0 of a texture to RGBA8. Pixel data is little-endian (PC/Android).
///
/// Channels a format does not store come out the way GPUs sample them: BC4 and EAC R11 as
/// (r, 0, 0, 255), BC5 and EAC RG11 as (r, g, 0, 255), BC6H with alpha 255. Float formats
/// (including BC6H and RGB9e5Float) are clamped to 0..=1.
///
/// Every format's data is checked against the requested size before the output is allocated.
/// Crunched data must start with a crunch header for one face of the same size (to the 4x4 block),
/// and its level-0 stream must hold at least one bit per block.
pub fn decode_texture(
    format: TextureFormat,
    width: u32,
    height: u32,
    data: &[u8],
    engine: Option<UnityVersion>,
) -> Result<RgbaImage> {
    let (w, h) = check_dims(width, height)?;
    use texture2ddecoder as t;
    let block: Option<BlockFn> = match format {
        TextureFormat::DXT1 => Some(t::decode_bc1),
        TextureFormat::DXT3 => Some(t::decode_bc2),
        TextureFormat::DXT5 => Some(t::decode_bc3),
        TextureFormat::BC4 => Some(t::decode_bc4),
        TextureFormat::BC5 => Some(t::decode_bc5),
        TextureFormat::BC7 => Some(t::decode_bc7),
        TextureFormat::ETC_RGB4 => Some(t::decode_etc1),
        TextureFormat::ETC2_RGB => Some(t::decode_etc2_rgb),
        TextureFormat::ETC2_RGBA1 => Some(t::decode_etc2_rgba1),
        TextureFormat::ETC2_RGBA8 => Some(t::decode_etc2_rgba8),
        TextureFormat::EAC_R => Some(t::decode_eacr),
        TextureFormat::EAC_R_SIGNED => Some(t::decode_eacr_signed),
        TextureFormat::EAC_RG => Some(t::decode_eacrg),
        TextureFormat::EAC_RG_SIGNED => Some(t::decode_eacrg_signed),
        _ => None,
    };
    let rgba = if format == TextureFormat::BC6H {
        bc6h_texels(data, w, h)?
            .into_iter()
            .flat_map(|[r, g, b]| [bc6h_unorm(r), bc6h_unorm(g), bc6h_unorm(b), 255])
            .collect()
    } else if let Some(f) = block {
        let block_bytes = format
            .block_bytes()
            .ok_or(Error::UnsupportedTextureFormat(format.0))?;
        check_block_data(data, w, h, 4, block_bytes)?;
        let mut rgba = run_decoder(|px| f(data, w, h, px), w, h)?;
        match format {
            TextureFormat::BC4 | TextureFormat::EAC_R | TextureFormat::EAC_R_SIGNED => {
                gpu_channels(&mut rgba, 1)
            }
            TextureFormat::BC5 | TextureFormat::EAC_RG | TextureFormat::EAC_RG_SIGNED => {
                gpu_channels(&mut rgba, 2)
            }
            _ => {}
        }
        rgba
    } else if let Some(b) = format.astc_block() {
        check_block_data(data, w, h, b, 16)?;
        run_decoder(|px| t::decode_astc(data, w, h, b, b, px), w, h)?
    } else if format.is_crunched() {
        check_crunch(data, w, h)?;
        // §6.8: Unity's crunch fork for engine >= 2017.3 and always for the ETC crunched formats.
        let unity = matches!(format.0, 64 | 65)
            || engine.is_none_or(|v| v >= UnityVersion::new(2017, 3, 0));
        if unity {
            run_decoder(|px| t::decode_unity_crunch(data, w, h, px), w, h)?
        } else {
            run_decoder(|px| t::decode_crunch(data, w, h, px), w, h)?
        }
    } else {
        match format {
            TextureFormat::ALPHA8 => raw::<1>(data, w, h, |p| [255, 255, 255, p[0]])?,
            TextureFormat::R8 => raw::<1>(data, w, h, |p| [p[0], 0, 0, 255])?,
            TextureFormat::RG16 => raw::<2>(data, w, h, |p| [p[0], p[1], 0, 255])?,
            TextureFormat::R16 => raw::<2>(data, w, h, |p| [(le16(p) >> 8) as u8, 0, 0, 255])?,
            TextureFormat::RGB24 => raw::<3>(data, w, h, |p| [p[0], p[1], p[2], 255])?,
            TextureFormat::RGBA32 => raw::<4>(data, w, h, |p| [p[0], p[1], p[2], p[3]])?,
            TextureFormat::ARGB32 => raw::<4>(data, w, h, |p| [p[1], p[2], p[3], p[0]])?,
            TextureFormat::BGRA32 => raw::<4>(data, w, h, |p| [p[2], p[1], p[0], p[3]])?,
            TextureFormat::RGB565 => raw::<2>(data, w, h, |p| {
                let v = le16(p);
                let r = ((v >> 11) & 0x1F) as u8;
                let g = ((v >> 5) & 0x3F) as u8;
                let b = (v & 0x1F) as u8;
                [
                    (r << 3) | (r >> 2),
                    (g << 2) | (g >> 4),
                    (b << 3) | (b >> 2),
                    255,
                ]
            })?,
            TextureFormat::ARGB4444 => raw::<2>(data, w, h, |p| {
                let v = le16(p);
                let n = |s: u16| (((v >> s) & 0xF) as u8) * 17;
                [n(8), n(4), n(0), n(12)]
            })?,
            TextureFormat::RGBA4444 => raw::<2>(data, w, h, |p| {
                let v = le16(p);
                let n = |s: u16| (((v >> s) & 0xF) as u8) * 17;
                [n(12), n(8), n(4), n(0)]
            })?,
            TextureFormat::RHALF => {
                raw::<2>(data, w, h, |p| [unorm(f16_to_f32(le16(p))), 0, 0, 255])?
            }
            TextureFormat::RGHALF => raw::<4>(data, w, h, |p| {
                [
                    unorm(f16_to_f32(le16(p))),
                    unorm(f16_to_f32(le16(&p[2..]))),
                    0,
                    255,
                ]
            })?,
            TextureFormat::RGBAHALF => raw::<8>(data, w, h, |p| {
                let c = |i: usize| unorm(f16_to_f32(le16(&p[i * 2..])));
                [c(0), c(1), c(2), c(3)]
            })?,
            TextureFormat::RFLOAT => raw::<4>(data, w, h, |p| [unorm(le_f32(p)), 0, 0, 255])?,
            TextureFormat::RGFLOAT => raw::<8>(data, w, h, |p| {
                [unorm(le_f32(p)), unorm(le_f32(&p[4..])), 0, 255]
            })?,
            TextureFormat::RGBAFLOAT => raw::<16>(data, w, h, |p| {
                let c = |i: usize| unorm(le_f32(&p[i * 4..]));
                [c(0), c(1), c(2), c(3)]
            })?,
            TextureFormat::RGB9E5_FLOAT => raw::<4>(data, w, h, |p| {
                let [r, g, b] = rgb9e5(le_u32(p));
                [unorm(r), unorm(g), unorm(b), 255]
            })?,
            TextureFormat::RG32 => raw::<4>(data, w, h, |p| [p[1], p[3], 0, 255])?,
            TextureFormat::RGB48 => raw::<6>(data, w, h, |p| [p[1], p[3], p[5], 255])?,
            TextureFormat::RGBA64 => raw::<8>(data, w, h, |p| [p[1], p[3], p[5], p[7]])?,
            // SPEC-GAP: §6.8 PVRTC and ATC are not decoded (not expected on PC/Quest).
            other => return Err(Error::UnsupportedTextureFormat(other.0)),
        }
    };
    Ok(RgbaImage {
        width,
        height,
        rgba,
    })
}

/// Decodes mip 0 of a texture to float RGBA.
///
/// Float formats (see [`is_hdr_format`]) keep their exact values: RHalf as (r, 0, 0, 1), RGHalf as
/// (r, g, 0, 1), RGBAHalf, RFloat as (r, 0, 0, 1), RGFloat as (r, g, 0, 1), RGBAFloat,
/// RGB9e5Float as (r, g, b, 1) and BC6H (Unity's format 24 is the unsigned BC6H_UF16 variant) as
/// (r, g, b, 1). Every other format goes through [`decode_texture`] and comes out as byte / 255 with
/// no color-space conversion; that path has no engine version, so crunched data uses Unity's crunch
/// fork. NaN and infinities become 0, and values are clamped to ±65504.
pub fn decode_texture_hdr(
    format: TextureFormat,
    width: u32,
    height: u32,
    data: &[u8],
) -> Result<HdrImage> {
    let (w, h) = check_dims(width, height)?;
    let half = |p: &[u8], i: usize| f16_to_f32(le16(&p[i * 2..]));
    let float = |p: &[u8], i: usize| le_f32(&p[i * 4..]);
    let rgba = match format {
        TextureFormat::RHALF => raw_hdr::<2>(data, w, h, |p| [half(p, 0), 0.0, 0.0, 1.0])?,
        TextureFormat::RGHALF => raw_hdr::<4>(data, w, h, |p| [half(p, 0), half(p, 1), 0.0, 1.0])?,
        TextureFormat::RGBAHALF => raw_hdr::<8>(data, w, h, |p| {
            [half(p, 0), half(p, 1), half(p, 2), half(p, 3)]
        })?,
        TextureFormat::RFLOAT => raw_hdr::<4>(data, w, h, |p| [float(p, 0), 0.0, 0.0, 1.0])?,
        TextureFormat::RGFLOAT => {
            raw_hdr::<8>(data, w, h, |p| [float(p, 0), float(p, 1), 0.0, 1.0])?
        }
        TextureFormat::RGBAFLOAT => raw_hdr::<16>(data, w, h, |p| {
            [float(p, 0), float(p, 1), float(p, 2), float(p, 3)]
        })?,
        TextureFormat::RGB9E5_FLOAT => raw_hdr::<4>(data, w, h, |p| {
            let [r, g, b] = rgb9e5(le_u32(p));
            [r, g, b, 1.0]
        })?,
        TextureFormat::BC6H => bc6h_texels(data, w, h)?
            .into_iter()
            .map(|[r, g, b]| {
                [
                    sanitize(f16_to_f32(r)),
                    sanitize(f16_to_f32(g)),
                    sanitize(f16_to_f32(b)),
                    1.0,
                ]
            })
            .collect(),
        _ => decode_texture(format, width, height, data, None)?
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p.map(|c| f32::from(c) / 255.0))
            .collect(),
    };
    Ok(HdrImage {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bc6h::test_blocks::solid;
    use crate::classes::test_values::{obj, pptr, s};

    fn dec(f: TextureFormat, w: u32, h: u32, d: &[u8]) -> Vec<u8> {
        decode_texture(f, w, h, d, None).unwrap().rgba
    }

    fn hdr(f: TextureFormat, w: u32, h: u32, d: &[u8]) -> Vec<[f32; 4]> {
        decode_texture_hdr(f, w, h, d).unwrap().rgba
    }

    fn halves(bits: &[u16]) -> Vec<u8> {
        bits.iter().flat_map(|b| b.to_le_bytes()).collect()
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// Half-float bits of `v`, which must be zero or an exactly representable normal value.
    fn half_bits(v: f32) -> u16 {
        if v == 0.0 {
            return 0;
        }
        let b = v.to_bits();
        let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
        assert!(
            (1..31).contains(&exp) && b & 0x1FFF == 0,
            "{v} is not exact in f16"
        );
        ((b >> 16) & 0x8000) as u16 | ((exp as u16) << 10) | ((b >> 13) & 0x3FF) as u16
    }

    fn rgb9e5_bits(r: u32, g: u32, b: u32, e: u32) -> [u8; 4] {
        (r | (g << 9) | (b << 18) | (e << 27)).to_le_bytes()
    }

    fn tex(format: TextureFormat, w: u32, h: u32, mips: u32, data: &[u8]) -> Texture2D {
        Texture2D {
            name: "T".into(),
            width: w,
            height: h,
            complete_image_size: data.len() as u32,
            format,
            mip_count: mips,
            is_readable: false,
            image_count: 1,
            dimension: 2,
            filter_mode: 1,
            aniso: 1,
            mip_bias: 0.0,
            wrap: [0; 3],
            lightmap_format: 0,
            color_space: 1,
            image_data: data.to_vec(),
            stream_data: None,
        }
    }

    /// A solid DXT1 block of an RGB565 color.
    fn dxt1(c: u16) -> [u8; 8] {
        let [lo, hi] = c.to_le_bytes();
        [lo, hi, lo, hi, 0, 0, 0, 0]
    }

    #[test]
    fn raw_formats() {
        assert_eq!(
            dec(TextureFormat::RGBA32, 1, 1, &[1, 2, 3, 4]),
            [1, 2, 3, 4]
        );
        assert_eq!(
            dec(TextureFormat::ARGB32, 1, 1, &[4, 1, 2, 3]),
            [1, 2, 3, 4]
        );
        assert_eq!(
            dec(TextureFormat::BGRA32, 1, 1, &[3, 2, 1, 4]),
            [1, 2, 3, 4]
        );
        assert_eq!(
            dec(TextureFormat::RGB24, 2, 1, &[1, 2, 3, 4, 5, 6]),
            [1, 2, 3, 255, 4, 5, 6, 255]
        );
        assert_eq!(dec(TextureFormat::ALPHA8, 1, 1, &[9]), [255, 255, 255, 9]);
        assert_eq!(
            dec(TextureFormat::RGB565, 1, 1, &0xF800u16.to_le_bytes()),
            [255, 0, 0, 255]
        );
        assert_eq!(
            dec(TextureFormat::RGBA4444, 1, 1, &0xF00Fu16.to_le_bytes()),
            [255, 0, 0, 255]
        );
        assert_eq!(
            dec(TextureFormat::RHALF, 1, 1, &0x3C00u16.to_le_bytes()),
            [255, 0, 0, 255]
        );
        assert!(decode_texture(TextureFormat::RGBA32, 2, 2, &[0; 15], None).is_err());
        assert!(decode_texture(TextureFormat::RGBA32, 0, 2, &[], None).is_err());
        assert!(matches!(
            decode_texture(TextureFormat(30), 4, 4, &[0; 64], None),
            Err(Error::UnsupportedTextureFormat(30))
        ));
    }

    #[test]
    fn dxt1_solid_red_block() {
        // color0 = color1 = 0xF800 (pure red in RGB565), all indices 0.
        let block = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
        let out = dec(TextureFormat::DXT1, 4, 4, &block);
        assert_eq!(out.len(), 64);
        for px in out.chunks(4) {
            assert_eq!(px, [255, 0, 0, 255]);
        }
        // Non-multiple-of-4 sizes decode from one block.
        assert_eq!(dec(TextureFormat::DXT1, 2, 3, &block).len(), 24);
        assert!(decode_texture(TextureFormat::DXT1, 8, 8, &block, None).is_err());
        // Declared dimensions far beyond the data are rejected up front.
        assert!(decode_texture(TextureFormat::DXT1, 16384, 16384, &block, None).is_err());
        assert!(decode_texture(TextureFormat(54), 16384, 16384, &[0; 16], None).is_err());
    }

    #[test]
    fn dxt5_alpha_and_color() {
        // alpha0 = alpha1 = 128, alpha indices 0; color block solid blue (0x001F).
        let block = [
            128, 128, 0, 0, 0, 0, 0, 0, 0x1F, 0x00, 0x1F, 0x00, 0, 0, 0, 0,
        ];
        let out = dec(TextureFormat::DXT5, 4, 4, &block);
        for px in out.chunks(4) {
            assert_eq!(px, [0, 0, 255, 128]);
        }
    }

    #[test]
    fn bc7_mode6_block() {
        // Mode 6 (bit 6 set): all endpoints zero except alpha bits -> opaque/transparent black.
        let mut block = [0u8; 16];
        block[0] = 0x40;
        let out = dec(TextureFormat::BC7, 4, 4, &block);
        assert_eq!(out.len(), 64);
        assert!(out.chunks(4).all(|p| p[..3] == [0, 0, 0]));
        // Reserved mode (all zero bits) must not panic.
        let _ = decode_texture(TextureFormat::BC7, 4, 4, &[0u8; 16], None);
    }

    #[test]
    fn etc2_and_astc_sizes_and_errors() {
        assert_eq!(dec(TextureFormat::ETC2_RGB, 4, 4, &[0u8; 8]).len(), 64);
        assert_eq!(dec(TextureFormat::ETC2_RGBA8, 4, 4, &[0u8; 16]).len(), 64);
        assert!(decode_texture(TextureFormat::ETC2_RGBA8, 4, 4, &[0u8; 8], None).is_err());
        // ASTC 6x6: one 16-byte block covers 6x6; void-extent block with a constant color.
        let mut astc = [0u8; 16];
        astc[0] = 0xFC;
        astc[1] = 0xFD;
        astc[2..8].fill(0xFF);
        // RGBA16 = (0xFFFF, 0, 0, 0xFFFF) -> red.
        astc[8] = 0xFF;
        astc[9] = 0xFF;
        astc[14] = 0xFF;
        astc[15] = 0xFF;
        let out = dec(TextureFormat(50), 6, 6, &astc);
        assert_eq!(&out[..4], &[255, 0, 0, 255]);
        assert!(decode_texture(TextureFormat(50), 12, 12, &astc, None).is_err());
    }

    #[test]
    fn crunched_garbage_errors_without_panic() {
        for f in [28, 29, 64, 65] {
            assert!(decode_texture(TextureFormat(f), 4, 4, &[0xAB; 40], None).is_err());
        }
    }

    /// MSB-first bit writer for synthetic crunch streams.
    #[derive(Default)]
    struct Bits {
        bytes: Vec<u8>,
        len: usize,
    }

    impl Bits {
        fn put(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                if self.len.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let last = self.bytes.len() - 1;
                self.bytes[last] |= (((v >> i) & 1) as u8) << (7 - self.len % 8);
                self.len += 1;
            }
        }
    }

    /// Writes a crunch static Huffman model whose only symbol is `sym` (0, or 11..=138 after one
    /// run of zero code sizes), so that symbol is coded as a single 0 bit.
    fn crunch_model(b: &mut Bits, sym: u32) {
        assert!(sym == 0 || (11..=138).contains(&sym));
        b.put(sym + 1, 14); // used symbols
        b.put(19, 5); // code-length code sizes sent, in most-probable order:
        for code in [
            17, 18, 19, 20, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1,
        ] {
            // code 1 (code size 1), and code 18 (a long zero run) when `sym` > 0, each one bit.
            b.put(u32::from(code == 1 || (code == 18 && sym > 0)), 3);
        }
        if sym > 0 {
            b.put(1, 1); // code 18: `sym` zero code sizes
            b.put(sym - 11, 7);
        }
        b.put(0, 1); // code 1: code size 1 for `sym`
    }

    /// Crunched DXT1 data (Unity's crunch fork) for one `w` x `h` magenta level: one endpoint
    /// pair (RGB565 0xF81F twice), one all-zero selector and `level_len` zero bytes of level-0
    /// stream. Every level-0 symbol is a single 0 bit (a reference code per 2x2 blocks, then an
    /// endpoint delta and a selector delta per block), so a full stream takes 9 bits per 2x2
    /// blocks. texture2ddecoder repeats the last byte when a stream runs out.
    fn crunch_dxt1(w: u16, h: u16, level_len: usize) -> Vec<u8> {
        let stream = |models: &[u32], zero_bits: u32| {
            let mut b = Bits::default();
            for &m in models {
                crunch_model(&mut b, m);
            }
            b.put(0, zero_bits);
            b.bytes
        };
        // Reference-encoding, endpoint-delta and selector-delta models.
        let tables = stream(&[0, 0, 0], 0);
        // Endpoint deltas from the 5-bit model (31: R, B) and the 6-bit one (0: G), six symbols.
        let endpoints = stream(&[31, 0], 6);
        // Eight 4-bit selector symbols.
        let selectors = stream(&[0], 8);
        let n = CrunchHeader::MIN_SIZE;
        let ep = n + tables.len();
        let sel = ep + endpoints.len();
        let level = sel + selectors.len();
        let mut out = vec![0u8; n];
        let mut put = |at: usize, len: usize, v: usize| {
            out[at..at + len].copy_from_slice(&(v as u64).to_be_bytes()[8 - len..]);
        };
        put(0, 2, 0x4878); // "Hx"
        put(2, 2, n); // header size
        put(6, 4, level + level_len); // data size
        put(12, 2, w.into());
        put(14, 2, h.into());
        put(16, 1, 1); // levels
        put(17, 1, 1); // faces; format 0 is DXT1
        put(33, 3, ep); // color endpoints: offset, size, count
        put(36, 3, endpoints.len());
        put(39, 2, 1);
        put(41, 3, sel); // color selectors: offset, size, count
        put(44, 3, selectors.len());
        put(47, 2, 1);
        put(65, 2, tables.len()); // tables: size, offset
        put(67, 3, n);
        put(70, 4, level); // level_ofs[0]
        out.extend(tables);
        out.extend(endpoints);
        out.extend(selectors);
        out.resize(level + level_len, 0);
        out
    }

    #[test]
    fn crunched_dxt1_decodes_within_its_level_data_bound() {
        let magenta = [255, 0, 255, 255];
        let crn = crunch_dxt1(8, 8, 2);
        let img = dec(TextureFormat::DXT1_CRUNCHED, 8, 8, &crn);
        assert_eq!(img.len(), 256);
        assert!(img.chunks(4).all(|p| p == magenta));
        let t = tex(TextureFormat::DXT1_CRUNCHED, 8, 8, 4, &crn);
        assert_eq!(t.decode_mip(&crn, 0, None).unwrap().rgba, img);
        assert!(t
            .decode_mip_hdr(&crn, 0)
            .unwrap()
            .rgba
            .iter()
            .all(|p| *p == [1.0, 0.0, 1.0, 1.0]));
        // Any size on the header's 2x2-block grid decodes.
        let img = dec(TextureFormat::DXT1_CRUNCHED, 7, 5, &crn);
        assert_eq!(img.len(), 7 * 5 * 4);
        assert!(img.chunks(4).all(|p| p == magenta));
        // 64x64 is 256 blocks: the full stream takes 72 bytes; the check asks for 32.
        for len in [72, 32] {
            let img = dec(
                TextureFormat::DXT1_CRUNCHED,
                64,
                64,
                &crunch_dxt1(64, 64, len),
            );
            assert!(img.chunks(4).all(|p| p == magenta), "{len} bytes");
        }
        // texture2ddecoder alone decodes a stream that is too short, repeating its last byte; the
        // check rejects it before the output is allocated.
        let short = crunch_dxt1(64, 64, 31);
        let mut px = vec![0u32; 64 * 64];
        assert!(texture2ddecoder::decode_unity_crunch(&short, 64, 64, &mut px).is_ok());
        assert!(matches!(
            decode_texture(TextureFormat::DXT1_CRUNCHED, 64, 64, &short, None),
            Err(Error::TextureDecode(m)) if m.contains("cannot hold 256 blocks")
        ));
    }

    #[test]
    fn crunch_headers_are_checked_before_decoding() {
        let crn = crunch_dxt1(8, 8, 2);
        let rejects = |data: &[u8], w: u32, h: u32, what: &str| {
            for engine in [None, Some(UnityVersion::new(2017, 1, 0))] {
                match decode_texture(TextureFormat::DXT1_CRUNCHED, w, h, data, engine) {
                    Err(Error::TextureDecode(m)) => assert!(m.contains(what), "{m}"),
                    other => panic!("expected {what:?}, got {other:?}"),
                }
            }
            assert!(decode_texture_hdr(TextureFormat::DXT1_CRUNCHED, w, h, data).is_err());
        };
        // A declared size off the header's block grid fails before anything is allocated.
        rejects(
            &crn,
            16384,
            16384,
            "crunch header is 8x8, texture is 16384x16384",
        );
        rejects(&crn, 8, 4, "crunch header is 8x8");
        rejects(&crn, 9, 8, "crunch header is 8x8");
        let mut six = crn.clone();
        six[17] = 6;
        rejects(&six, 8, 8, "6 faces");
        let invalid = "no valid crunch header";
        // Signature, header size below 74, no levels.
        for (at, v) in [(0, b'h'), (3, 73), (16, 0)] {
            let mut bad = crn.clone();
            bad[at] = v;
            rejects(&bad, 8, 8, invalid);
        }
        let set32 = |at: usize, v: usize| {
            let mut bad = crn.clone();
            bad[at..at + 4].copy_from_slice(&(v as u32).to_be_bytes());
            bad
        };
        // Declared data size past the end, level 0 starting at the end.
        rejects(&set32(6, crn.len() + 1), 8, 8, invalid);
        rejects(&set32(70, crn.len()), 8, 8, invalid);
        // Two levels with an empty level 0.
        let mut empty = set32(74, crn.len() - 2);
        empty[16] = 2;
        rejects(&empty, 8, 8, invalid);
        rejects(&crn[..73], 8, 8, invalid);
        rejects(&[], 8, 8, invalid);
    }

    #[test]
    fn srgb_only_for_formats_with_an_srgb_variant() {
        let mut t = tex(TextureFormat::RGBA32, 4, 4, 1, &[]);
        for f in [
            3, 4, 5, 10, 11, 12, 14, 25, 28, 29, 34, 45, 46, 47, 48, 59, 62, 63, 64, 65,
        ] {
            t.format = TextureFormat(f);
            t.color_space = 1;
            assert!(t.is_srgb(), "{f}");
            t.color_space = 0;
            assert!(!t.is_srgb(), "{f} with linear data");
        }
        t.color_space = 1;
        let without = [
            1, 2, 7, 9, 13, 15, 16, 17, 18, 19, 20, 22, 24, 26, 27, 41, 42, 43, 44, 66, 71, 72, 73,
            74, 75, 82,
        ];
        for f in without {
            t.format = TextureFormat(f);
            assert!(!t.is_srgb(), "{f}");
        }
    }

    /// Indices for one BC4 / BC3-alpha block: texel `i` uses palette entry `i % 8`.
    fn bc4_block(a0: u8, a1: u8) -> [u8; 8] {
        let idx = (0..16u64).fold(0u64, |acc, i| acc | ((i % 8) << (3 * i)));
        let mut b = [0u8; 8];
        b[0] = a0;
        b[1] = a1;
        b[2..].copy_from_slice(&idx.to_le_bytes()[..6]);
        b
    }

    #[test]
    fn bc4_bc5_sample_like_gpus() {
        // 8-value palette (a0 > a1) and 6-value palette with 0 and 255 (a0 <= a1).
        let red = [200, 100, 185, 171, 157, 142, 128, 114];
        let green = [10, 60, 20, 30, 40, 50, 0, 255];
        let out = dec(TextureFormat::BC4, 4, 4, &bc4_block(200, 100));
        for (i, px) in out.chunks(4).enumerate() {
            assert_eq!(px, [red[i % 8], 0, 0, 255], "BC4 texel {i}");
        }
        let mut bc5 = bc4_block(200, 100).to_vec();
        bc5.extend(bc4_block(10, 60));
        let out = dec(TextureFormat::BC5, 4, 4, &bc5);
        for (i, px) in out.chunks(4).enumerate() {
            assert_eq!(px, [red[i % 8], green[i % 8], 0, 255], "BC5 texel {i}");
        }
        // Partial blocks and multi-block images keep the same channel layout.
        let mut two = bc4_block(200, 100).to_vec();
        two.extend(bc4_block(10, 60));
        let out = dec(TextureFormat::BC4, 7, 3, &two);
        assert!(out.chunks(4).all(|p| p[1] == 0 && p[2] == 0 && p[3] == 255));
        assert_eq!(&out[4 * 4..4 * 4 + 4], &[10, 0, 0, 255]);
        // EAC R11 / RG11 follow the same rule.
        assert!(dec(TextureFormat::EAC_R, 4, 4, &[0x80; 8])
            .chunks(4)
            .all(|p| p[1..] == [0, 0, 255]));
        assert!(dec(TextureFormat::EAC_RG, 4, 4, &[0x80; 16])
            .chunks(4)
            .all(|p| p[2..] == [0, 255]));
    }

    #[test]
    fn hdr_format_classification() {
        for f in [15, 16, 17, 18, 19, 20, 22, 24] {
            assert!(is_hdr_format(TextureFormat(f)), "{f}");
        }
        for f in [1, 4, 10, 12, 14, 21, 23, 25, 26, 27, 28, 66, 74] {
            assert!(!is_hdr_format(TextureFormat(f)), "{f}");
        }
    }

    #[test]
    fn hdr_half_and_float_formats_are_exact() {
        let tiny = f32::from_bits(0x3380_0000); // 2^-24, the smallest half subnormal
        let data = halves(&[
            0x3C00, 0x4000, 0xC000, 0x7BFF, 0x7C00, 0x7E00, 0x0001, 0xFC00,
        ]);
        assert_eq!(
            hdr(TextureFormat::RHALF, 4, 2, &data),
            [1.0, 2.0, -2.0, 65504.0, 0.0, 0.0, tiny, 0.0].map(|r| [r, 0.0, 0.0, 1.0])
        );
        assert_eq!(
            hdr(TextureFormat::RGHALF, 1, 1, &halves(&[0x3555, 0x5640])),
            [[1365.0 / 4096.0, 100.0, 0.0, 1.0]]
        );
        assert_eq!(
            hdr(
                TextureFormat::RGBAHALF,
                1,
                1,
                &halves(&[0x3800, 0xB800, 0x5640, 0x3C00])
            ),
            [[0.5, -0.5, 100.0, 1.0]]
        );
        let data = floats(&[
            1.5,
            1e9,
            -1e9,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.1,
            -0.0,
        ]);
        assert_eq!(
            hdr(TextureFormat::RFLOAT, 8, 1, &data),
            [1.5, 65504.0, -65504.0, 0.0, 0.0, 0.0, 0.1, -0.0].map(|r| [r, 0.0, 0.0, 1.0])
        );
        assert_eq!(
            hdr(TextureFormat::RGFLOAT, 1, 1, &floats(&[0.1, 7.25])),
            [[0.1, 7.25, 0.0, 1.0]]
        );
        assert_eq!(
            hdr(
                TextureFormat::RGBAFLOAT,
                1,
                1,
                &floats(&[0.1, 7.25, -3.0, 2.0])
            ),
            [[0.1, 7.25, -3.0, 2.0]]
        );
        // Truncated data and bad sizes are errors.
        assert!(decode_texture_hdr(TextureFormat::RGBAHALF, 2, 1, &[0; 15]).is_err());
        assert!(decode_texture_hdr(TextureFormat::RFLOAT, 0, 1, &[]).is_err());
        assert!(decode_texture_hdr(TextureFormat::RFLOAT, 16385, 1, &vec![0; 1 << 17]).is_err());
        assert!(decode_texture_hdr(TextureFormat(30), 4, 4, &[0; 64]).is_err());
    }

    #[test]
    fn rgb9e5_float_decodes_exactly_and_clamps_in_8_bit() {
        let mut data = Vec::new();
        data.extend(rgb9e5_bits(256, 1, 511, 16)); // 1.0, 2^-8, 511/256
        data.extend(rgb9e5_bits(1, 0, 0, 0)); // 2^-24
        data.extend(rgb9e5_bits(511, 511, 511, 31)); // 511 * 2^7 = 65408
        let img = hdr(TextureFormat::RGB9E5_FLOAT, 3, 1, &data);
        assert_eq!(img[0], [1.0, 1.0 / 256.0, 511.0 / 256.0, 1.0]);
        assert_eq!(img[1], [f32::from_bits(0x3380_0000), 0.0, 0.0, 1.0]);
        assert_eq!(img[2], [65408.0, 65408.0, 65408.0, 1.0]);
        assert_eq!(
            dec(TextureFormat::RGB9E5_FLOAT, 3, 1, &data),
            [255, 1, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255]
        );
        assert!(decode_texture(TextureFormat::RGB9E5_FLOAT, 2, 2, &data, None).is_err());
    }

    #[test]
    fn ldr_formats_decode_to_unit_floats() {
        assert_eq!(
            hdr(TextureFormat::RGBA32, 1, 1, &[0, 51, 255, 128]),
            [[0.0, 0.2, 1.0, 128.0 / 255.0]]
        );
        let bc4 = hdr(TextureFormat::BC4, 4, 4, &bc4_block(200, 100));
        assert_eq!(bc4[0], [200.0 / 255.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn bc6h_decodes_to_halves_and_to_clamped_bytes() {
        // Four solid blocks over a 6x5 image: block (bx, by) covers x in 4bx.., y in 4by...
        let colors = [[1023, 0, 0], [0, 512, 0], [0, 0, 256], [100, 200, 300]];
        let data: Vec<u8> = colors.iter().flat_map(|&c| solid(c)).collect();
        let expect: Vec<[f32; 4]> = colors
            .iter()
            .map(|&c| {
                let [r, g, b] = bc6h::decode_block(&solid(c))[0].map(f16_to_f32);
                [r, g, b, 1.0]
            })
            .collect();
        assert_eq!(expect[0], [65504.0, 0.0, 0.0, 1.0]);
        let img = decode_texture_hdr(TextureFormat::BC6H, 6, 5, &data).unwrap();
        assert_eq!((img.width, img.height, img.rgba.len()), (6, 5, 30));
        for y in 0..5 {
            for x in 0..6 {
                assert_eq!(
                    img.rgba[y * 6 + x],
                    expect[(y / 4) * 2 + x / 4],
                    "texel {x},{y}"
                );
            }
        }
        let bytes = dec(TextureFormat::BC6H, 6, 5, &data);
        for (px, t) in bytes.chunks(4).zip(&img.rgba) {
            assert_eq!(px, t.map(|c| (c * 255.0).clamp(0.0, 255.0) as u8));
        }
        // Reserved modes are black but opaque, like the GPU's alpha for an RGB format.
        let mut reserved = [0u8; 16];
        reserved[0] = 0x13;
        assert!(dec(TextureFormat::BC6H, 4, 4, &reserved)
            .chunks(4)
            .all(|p| p == [0, 0, 0, 255]));
        assert!(decode_texture_hdr(TextureFormat::BC6H, 8, 8, &data[..63]).is_err());
        assert!(decode_texture(TextureFormat::BC6H, 16384, 16384, &data, None).is_err());
    }

    #[test]
    fn mip_bytes_per_format() {
        let f = TextureFormat;
        assert_eq!(TextureFormat::RGBA32.mip_bytes(4, 4), Some(64));
        assert_eq!(TextureFormat::RGB24.mip_bytes(3, 1), Some(9));
        assert_eq!(TextureFormat::RGBAHALF.mip_bytes(2, 2), Some(32));
        assert_eq!(TextureFormat::RGBAFLOAT.mip_bytes(1, 1), Some(16));
        assert_eq!(TextureFormat::RGB9E5_FLOAT.mip_bytes(2, 1), Some(8));
        assert_eq!(TextureFormat::RGB48.mip_bytes(1, 1), Some(6));
        for (fmt, block) in [
            (f(10), 8),
            (f(11), 16),
            (f(12), 16),
            (f(24), 16),
            (f(25), 16),
            (f(26), 8),
            (f(27), 16),
        ] {
            assert_eq!(fmt.mip_bytes(4, 4), Some(block), "{fmt:?}");
            assert_eq!(fmt.mip_bytes(1, 1), Some(block), "{fmt:?} below one block");
            assert_eq!(
                fmt.mip_bytes(5, 9),
                Some(6 * block),
                "{fmt:?} partial blocks"
            );
        }
        for (fmt, block) in [
            (f(34), 8),
            (f(45), 8),
            (f(46), 8),
            (f(47), 16),
            (f(41), 8),
            (f(43), 16),
        ] {
            assert_eq!(fmt.mip_bytes(8, 4), Some(2 * block), "{fmt:?}");
        }
        assert_eq!(f(50).mip_bytes(7, 7), Some(64)); // ASTC 6x6: 2x2 blocks
        assert_eq!(f(59).mip_bytes(1, 1), Some(16)); // ASTC 12x12
        assert_eq!(f(66).mip_bytes(8, 8), Some(64)); // ASTC HDR 4x4
        for fmt in [28, 29, 64, 65, 30, 21, 35, 999, -1] {
            assert_eq!(f(fmt).mip_bytes(4, 4), None, "{fmt}");
        }
        assert_eq!(TextureFormat::RGBAFLOAT.mip_bytes(u32::MAX, u32::MAX), None);
    }

    #[test]
    fn rgba32_mip_chain_offsets_and_values() {
        let data: Vec<u8> = (0..84u8).collect();
        let t = tex(TextureFormat::RGBA32, 4, 4, 3, &data);
        assert_eq!(t.mip_levels(), 3);
        assert_eq!(t.image_bytes(data.len()), Some(84));
        let cases = [(0, 0..64, (4, 4)), (1, 64..80, (2, 2)), (2, 80..84, (1, 1))];
        for (level, range, dims) in cases {
            assert_eq!(t.mip_range(0, level, data.len()), Some(range.clone()));
            assert_eq!(t.mip_dims(level), dims);
            let img = t.decode_mip(&data, level, None).unwrap();
            assert_eq!((img.width, img.height), dims);
            assert_eq!(img.rgba, data[range.clone()]);
            let f = t.decode_mip_hdr(&data, level).unwrap();
            assert_eq!(f.rgba.len(), range.len() / 4);
            assert_eq!(f.rgba[0][0], f32::from(data[range.start]) / 255.0);
        }
        assert_eq!(
            t.decode_mip0(&data, None).unwrap(),
            t.decode_mip(&data, 0, None).unwrap()
        );
        // Out-of-range levels and images, and truncated data, are errors.
        assert_eq!(t.mip_range(0, 3, data.len()), None);
        assert_eq!(t.mip_range(1, 0, data.len()), None);
        assert!(t.decode_mip(&data, 3, None).is_err());
        assert!(t.decode_mip(&data, u32::MAX, None).is_err());
        assert!(t.decode_mip(&data[..83], 2, None).is_err());
        assert!(t.decode_mip_hdr(&data[..83], 2).is_err());
        assert_eq!(
            t.decode_mip(&data[..83], 1, None).unwrap().rgba,
            data[64..80]
        );
        assert!(t.decode_mip(&[], 0, None).is_err());
    }

    #[test]
    fn dxt1_mip_chain_with_levels_below_one_block() {
        // 8x8 -> 4x4 -> 2x2 -> 1x1: 32 + 8 + 8 + 8 bytes; each level a different solid color.
        let mut data = Vec::new();
        for _ in 0..4 {
            data.extend(dxt1(0xF800));
        }
        for c in [0x07E0, 0x001F, 0xFFFF] {
            data.extend(dxt1(c));
        }
        let t = tex(TextureFormat::DXT1, 8, 8, 4, &data);
        assert_eq!(t.image_bytes(data.len()), Some(56));
        let cases = [
            ([255, 0, 0, 255], (8, 8), 0..32),
            ([0, 255, 0, 255], (4, 4), 32..40),
            ([0, 0, 255, 255], (2, 2), 40..48),
            ([255, 255, 255, 255], (1, 1), 48..56),
        ];
        for (level, (color, dims, range)) in (0u32..).zip(cases) {
            assert_eq!(t.mip_range(0, level, data.len()), Some(range));
            let img = t.decode_mip(&data, level, None).unwrap();
            assert_eq!((img.width, img.height), dims);
            assert!(img.rgba.chunks(4).all(|p| p == color), "level {level}");
        }
        assert!(t.decode_mip(&data[..55], 3, None).is_err());
        assert!(t.decode_mip(&data, 4, None).is_err());
    }

    #[test]
    fn rgbahalf_mip_chain_decodes_exact_floats() {
        let level0: Vec<u16> = [1.0, 2.0, 3.0, 4.0]
            .iter()
            .flat_map(|&v| [v, -v, 0.5, 1.0].map(half_bits))
            .collect();
        let level1 = [100.0, 0.25, -8.0, 0.5].map(half_bits);
        let mut data = halves(&level0);
        data.extend(halves(&level1));
        let t = tex(TextureFormat::RGBAHALF, 2, 2, 2, &data);
        assert!(t.is_hdr() && !t.is_srgb());
        assert_eq!(t.mip_range(0, 1, data.len()), Some(32..40));
        let l0 = t.decode_mip_hdr(&data, 0).unwrap();
        assert_eq!((l0.width, l0.height), (2, 2));
        assert_eq!(l0.rgba, [1.0f32, 2.0, 3.0, 4.0].map(|v| [v, -v, 0.5, 1.0]));
        let l1 = t.decode_mip_hdr(&data, 1).unwrap();
        assert_eq!(
            (l1.width, l1.height, l1.rgba.as_slice()),
            (1, 1, &[[100.0, 0.25, -8.0, 0.5]][..])
        );
        assert_eq!(
            t.decode_mip(&data, 1, None).unwrap().rgba,
            [255, 64, 0, 128]
        );
        assert!(t.decode_mip_hdr(&data, 2).is_err());
        assert!(t.decode_mip_hdr(&data[..39], 1).is_err());
    }

    #[test]
    fn image_stride_uses_consistent_complete_image_size_or_the_chain() {
        // Two 2x2 RGBA32 images without mips: 16 bytes each.
        let data: Vec<u8> = (0..40u8).collect();
        let mut t = tex(TextureFormat::RGBA32, 2, 2, 1, &data[..32]);
        t.image_count = 2;
        for declared in [16, 0, 32, 7] {
            // Exact, missing, a whole-texture total and too small: all fall back to 16.
            t.complete_image_size = declared;
            assert_eq!(t.image_bytes(32), Some(16), "declared {declared}");
            assert_eq!(t.mip_range(1, 0, 32), Some(16..32), "declared {declared}");
        }
        // A consistent larger size (padding) is the stride.
        t.complete_image_size = 20;
        assert_eq!(t.image_bytes(40), Some(20));
        assert_eq!(t.mip_range(1, 0, 40), Some(20..36));
        // Too little data for both images: image 0 stays addressable, image 1 is not.
        assert_eq!(t.image_bytes(31), None);
        assert_eq!(t.mip_range(0, 0, 31), Some(0..16));
        assert_eq!(t.mip_range(1, 0, 31), None);
        assert_eq!(t.mip_range(2, 0, 40), None);
    }

    #[test]
    fn crunched_formats_address_level_zero_only() {
        let mut t = tex(TextureFormat::DXT1_CRUNCHED, 64, 64, 7, &[0xAB; 40]);
        assert_eq!(t.mip_levels(), 7);
        assert_eq!(t.mip_range(0, 0, 40), Some(0..40));
        assert_eq!(t.mip_range(0, 1, 40), None);
        t.complete_image_size = 0;
        assert_eq!(t.mip_range(0, 0, 40), Some(0..40));
        assert!(t.decode_mip(&[0xAB; 40], 0, None).is_err());
        assert!(t.decode_mip(&[0xAB; 40], 1, None).is_err());
        // Six crunched faces of 30 bytes each.
        t.image_count = 6;
        t.complete_image_size = 30;
        assert_eq!(t.mip_range(5, 0, 180), Some(150..180));
        assert_eq!(t.mip_range(5, 0, 179), None);
    }

    #[test]
    fn mip_metadata_is_sanitized() {
        let mut t = tex(TextureFormat::RGBA32, 256, 16, 0, &[]);
        assert_eq!(t.mip_levels(), 1);
        t.mip_count = u32::MAX;
        assert_eq!(t.mip_levels(), 9);
        assert_eq!(t.mip_dims(4), (16, 1));
        assert_eq!(t.mip_dims(8), (1, 1));
        assert_eq!(t.mip_dims(40), (1, 1));
        let chain: usize = (0..9usize)
            .map(|l| (256usize >> l).max(1) * (16usize >> l).max(1) * 4)
            .sum();
        assert_eq!(t.chain_bytes(9), Some(chain));
        t.color_space = 0;
        assert!(!t.is_srgb() && !t.is_hdr());
        t.color_space = 1;
        assert!(t.is_srgb());
    }

    #[test]
    fn corrupt_metadata_never_panics() {
        let data = vec![0x5Au8; 300];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let formats = [
            1, 3, 4, 10, 12, 15, 17, 20, 22, 24, 25, 26, 27, 34, 41, 43, 47, 48, 53, 59, 62, 74,
            30, 999,
        ];
        for _ in 0..3000 {
            let format = TextureFormat(formats[next() as usize % formats.len()]);
            let mut t = tex(
                format,
                (next() % 300) as u32,
                (next() % 300) as u32,
                next() as u32 % 40,
                &[],
            );
            t.image_count = next() as u32 % 9;
            t.complete_image_size = next() as u32 % 400;
            let len = next() as usize % 301;
            for level in [0, 1, 2, 5, 31, 32, u32::MAX] {
                for image in [0, 1, 5, 6, u32::MAX] {
                    if let Some(r) = t.mip_range(image, level, len) {
                        assert!(r.start <= r.end && r.end <= len);
                    }
                }
                let _ = t.decode_mip(&data[..len], level, None);
                let _ = t.decode_mip_hdr(&data[..len], level);
            }
            let _ = t.image_bytes(len);
        }
    }

    /// Color of `face` at mip `level` in the synthetic cubemaps: exact in f16.
    fn face_color(face: u32, level: u32) -> [f32; 4] {
        let (f, l) = (face as f32, level as f32);
        [f + 0.5, 0.25 * (l + 1.0), 100.0 * f - 50.0, 1.0 - 0.5 * l]
    }

    /// Six 2x2 RGBAHALF faces with two mips each (32 + 8 bytes per face).
    fn cube_pixels() -> Vec<u8> {
        let mut data = Vec::new();
        for face in 0..6 {
            for (level, texels) in [(0, 4), (1, 1)] {
                let c = face_color(face, level).map(half_bits);
                for _ in 0..texels {
                    data.extend(halves(&c));
                }
            }
        }
        data
    }

    fn cubemap_value(data: Vec<u8>, stream: (u64, u64, &str)) -> Value {
        let i = |v: i64| Value::Int(v);
        obj(
            "Cubemap",
            vec![
                ("m_Name", s("Sky")),
                ("m_Width", i(2)),
                ("m_Height", i(2)),
                ("m_CompleteImageSize", Value::UInt(40)),
                ("m_TextureFormat", i(17)),
                ("m_MipCount", i(2)),
                ("m_ImageCount", i(6)),
                ("m_TextureDimension", i(4)),
                ("m_ColorSpace", i(0)),
                ("image data", Value::Bytes(data)),
                (
                    "m_StreamData",
                    obj(
                        "StreamingInfo",
                        vec![
                            ("offset", Value::UInt(stream.0)),
                            ("size", Value::UInt(stream.1)),
                            ("path", s(stream.2)),
                        ],
                    ),
                ),
                ("m_SourceTextures", Value::Array(vec![pptr(0, 7)])),
            ],
        )
    }

    fn check_cube_faces(cube: &Cubemap, data: &[u8]) {
        assert_eq!(cube.mip_count(), 2);
        for face in 0..6 {
            for level in 0..2 {
                let img = cube.decode_face_hdr(data, face, level).unwrap();
                let dims = (2 >> level, 2 >> level);
                assert_eq!((img.width, img.height), dims);
                assert!(
                    img.rgba.iter().all(|t| *t == face_color(face, level)),
                    "face {face} level {level}"
                );
                let bytes = cube.decode_face(data, face, level, None).unwrap();
                let expect = face_color(face, level).map(unorm);
                assert!(
                    bytes.rgba.chunks(4).all(|p| p == expect),
                    "face {face} level {level} (8-bit)"
                );
            }
        }
        assert!(cube.decode_face(data, 6, 0, None).is_err());
        assert!(cube.decode_face_hdr(data, 0, 2).is_err());
        assert!(cube.decode_face_hdr(data, u32::MAX, 0).is_err());
        // Without room for all six faces the face stride is unknown; face 0 still decodes.
        let short = &data[..data.len() - 1];
        assert!(cube.decode_face_hdr(short, 5, 1).is_err());
        assert!(cube.decode_face_hdr(short, 1, 0).is_err());
        assert_eq!(
            cube.decode_face_hdr(short, 0, 1).unwrap().rgba,
            [face_color(0, 1)]
        );
    }

    #[test]
    fn cubemap_faces_and_mips_decode_to_their_colors() {
        let data = cube_pixels();
        assert_eq!(data.len(), 240);
        let v = cubemap_value(data.clone(), (0, 0, ""));
        let cube = Cubemap::from_value(&v).unwrap();
        assert_eq!(cube.texture.image_count, 6);
        assert_eq!(cube.texture.dimension, 4);
        assert_eq!(cube.texture.image_data, data);
        assert_eq!(cube.texture.stream_data, None);
        assert_eq!(
            cube.source_textures,
            vec![PPtr {
                file_id: 0,
                path_id: 7
            }]
        );
        assert!(cube.texture.is_hdr() && !cube.texture.is_srgb());
        assert_eq!(cube.texture.image_bytes(data.len()), Some(40));
        assert_eq!(cube.texture.mip_range(3, 1, data.len()), Some(152..160));
        check_cube_faces(&cube, &data);
        // Texture2D accepts the class-89 value; it sees all six images too.
        let t = Texture2D::from_value(&v).unwrap();
        assert_eq!(
            (t.width, t.image_count, t.format),
            (2, 6, TextureFormat::RGBAHALF)
        );
        assert_eq!(t, cube.texture);
    }

    #[test]
    fn cubemap_defaults_when_fields_are_missing() {
        let v = obj(
            "Cubemap",
            vec![
                ("m_Width", Value::Int(4)),
                ("m_Height", Value::Int(4)),
                ("m_TextureFormat", Value::Int(4)),
                (
                    "m_SourceTextures",
                    Value::Array(vec![pptr(0, 3), s("junk")]),
                ),
            ],
        );
        let cube = Cubemap::from_value(&v).unwrap();
        assert_eq!((cube.texture.image_count, cube.texture.dimension), (6, 4));
        assert_eq!(cube.mip_count(), 1);
        assert_eq!(
            cube.source_textures,
            vec![PPtr {
                file_id: 0,
                path_id: 3
            }]
        );
        let data: Vec<u8> = (0..6 * 64).map(|i| (i / 64) as u8).collect();
        for face in 0..6 {
            let img = cube.decode_face(&data, face, 0, None).unwrap();
            assert!(img.rgba.iter().all(|&b| b == face as u8));
        }
        assert!(Cubemap::from_value(&obj("Cubemap", vec![])).is_err());
    }

    #[test]
    fn loaded_bundle_reads_inline_and_streamed_cubemaps() {
        use crate::bundle::test_build::{build as build_bundle, Comp};
        use crate::serialized::test_build::{build as build_file, TypeSpec};
        use crate::typetree::{test_build::nodes, TypeTree, ALIGN_BYTES};
        use crate::value::test_write::write_object;
        use crate::{LoadOptions, LoadedBundle, ObjectRef};

        let tree = TypeTree::from_nodes(nodes(&[
            (0, "Cubemap", "Base", -1, 0),
            (1, "string", "m_Name", -1, ALIGN_BYTES),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "char", "data", 1, 0),
            (1, "int", "m_Width", 4, 0),
            (1, "int", "m_Height", 4, 0),
            (1, "unsigned int", "m_CompleteImageSize", 4, 0),
            (1, "int", "m_TextureFormat", 4, 0),
            (1, "int", "m_MipCount", 4, 0),
            (1, "int", "m_ImageCount", 4, 0),
            (1, "int", "m_TextureDimension", 4, 0),
            (1, "int", "m_ColorSpace", 4, 0),
            (1, "TypelessData", "image data", -1, ALIGN_BYTES),
            (2, "int", "size", 4, 0),
            (2, "UInt8", "data", 1, 0),
            (1, "StreamingInfo", "m_StreamData", -1, 0),
            (2, "UInt64", "offset", 8, 0),
            (2, "unsigned int", "size", 4, 0),
            (2, "string", "path", -1, ALIGN_BYTES),
            (3, "Array", "Array", -1, ALIGN_BYTES),
            (4, "int", "size", 4, 0),
            (4, "char", "data", 1, 0),
            (1, "vector", "m_SourceTextures", -1, 0),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "PPtr<Texture2D>", "data", 12, 0),
            (4, "int", "m_FileID", 4, 0),
            (4, "SInt64", "m_PathID", 8, 0),
        ]))
        .unwrap();
        let pixels = cube_pixels();
        let inline = write_object(&tree, &cubemap_value(pixels.clone(), (0, 0, "")));
        let streamed = write_object(
            &tree,
            &cubemap_value(
                Vec::new(),
                (16, pixels.len() as u64, "archive:/CAB-cube/CAB-cube.resS"),
            ),
        );
        let specs = [TypeSpec {
            class_id: 89,
            tree: &tree,
        }];
        let cab = build_file(&specs, &[(1, 0, inline), (2, 0, streamed)], &[]);
        let mut ress = vec![0xEEu8; 16];
        ress.extend_from_slice(&pixels);
        let bytes = build_bundle(
            &[("CAB-cube", 4, &cab), ("CAB-cube.resS", 0, &ress)],
            Comp::Lz4,
            256,
            false,
            false,
        );
        let b = LoadedBundle::from_bytes(bytes, &LoadOptions::default()).unwrap();
        for path_id in [1, 2] {
            let r = ObjectRef { file: 0, path_id };
            let cube = b.cubemap(r).unwrap();
            assert_eq!(cube.texture.name, "Sky");
            let data = b.texture_data(&cube.texture).unwrap();
            assert_eq!(data, pixels.as_slice(), "object {path_id}");
            check_cube_faces(&cube, data);
            // The Texture2D accessor stays strict about the class.
            assert!(matches!(
                b.texture2d(r),
                Err(Error::WrongClass {
                    expected: 28,
                    actual: 89
                })
            ));
        }
        assert!(b
            .cubemap(ObjectRef {
                file: 0,
                path_id: 3
            })
            .is_err());
    }
}
