//! Texture2D and Cubemap objects from imported texel data (`import::texture::Imported2D` makes it).

use unity_assets::value::Value;
use unity_assets::write::default_value;

use crate::typetrees::TypeTrees;

/// ClassID of Texture2D.
pub const TEXTURE_2D: i32 = 28;

/// ClassID of Cubemap.
pub const CUBEMAP: i32 = 89;

/// What a Texture2D or Cubemap object is made from.
#[derive(Debug, Clone)]
pub struct Texture2DDesc<'a> {
    /// `m_Name` (the source file name without extension).
    pub name: &'a str,
    /// Mip 0 size.
    pub width: u32,
    /// Mip 0 size.
    pub height: u32,
    /// Unity `TextureFormat`.
    pub format: i32,
    /// A Cubemap: `levels` has each face's mips in turn (+X, −X, +Y, −Y, +Z, −Z).
    pub cube: bool,
    /// Mip levels, largest first, each tightly packed in `format`.
    pub levels: &'a [Vec<u8>],
    /// Color data (sampled as sRGB).
    pub srgb: bool,
    /// Filter mode: 0 point, 1 bilinear, 2 trilinear.
    pub filter: i32,
    /// Anisotropic level.
    pub aniso: i32,
    /// Mip bias.
    pub mip_bias: f32,
    /// Wrap U and V: 0 repeat, 1 clamp, 2 mirror, 3 mirror once.
    pub wrap: [i32; 2],
}

/// The Texture2D ([`TEXTURE_2D`]) or Cubemap ([`CUBEMAP`]) value, with the texels inline in `image data`.
pub fn texture_2d(trees: &TypeTrees, d: &Texture2DDesc<'_>) -> Result<Value, String> {
    let class = if d.cube { CUBEMAP } else { TEXTURE_2D };
    let tree = trees.class(class).ok_or("no texture type tree")?;
    let images = if d.cube { 6 } else { 1 };
    let mut v = default_value(tree);
    let data: Vec<u8> = d.levels.concat();
    let int = |x: i64| Value::Int(x);
    let fields = [
        ("m_Name", Value::String(d.name.to_owned())),
        ("m_ForcedFallbackFormat", int(4)),
        ("m_Width", int(i64::from(d.width))),
        ("m_Height", int(i64::from(d.height))),
        (
            "m_CompleteImageSize",
            Value::UInt((data.len() / images) as u64),
        ),
        ("m_TextureFormat", int(i64::from(d.format))),
        ("m_MipCount", int((d.levels.len() / images) as i64)),
        ("m_ImageCount", int(images as i64)),
        // Cube or 2D.
        ("m_TextureDimension", int(if d.cube { 4 } else { 2 })),
        ("m_TextureSettings.m_FilterMode", int(i64::from(d.filter))),
        ("m_TextureSettings.m_Aniso", int(i64::from(d.aniso))),
        ("m_TextureSettings.m_MipBias", Value::Float(d.mip_bias)),
        ("m_TextureSettings.m_WrapU", int(i64::from(d.wrap[0]))),
        ("m_TextureSettings.m_WrapV", int(i64::from(d.wrap[1]))),
        // Unity writes 0 for 2D textures (Manuka reference bundle).
        ("m_TextureSettings.m_WrapW", int(0)),
        ("m_ColorSpace", int(i64::from(d.srgb))),
        ("image data", Value::Bytes(data)),
    ];
    for (k, x) in fields {
        v.set(k, x).map_err(|e| format!("Texture2D {k}: {e}"))?;
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::write::write_value;

    #[test]
    fn writes_and_reads_back() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let levels = vec![vec![7u8; 16], vec![9u8; 16]];
        let v = texture_2d(
            &trees,
            &Texture2DDesc {
                name: "Body",
                width: 4,
                height: 4,
                format: 25,
                cube: false,
                levels: &levels,
                srgb: true,
                filter: 2,
                aniso: 1,
                mip_bias: 0.0,
                wrap: [0, 1],
            },
        )
        .unwrap();
        let tree = trees.class(TEXTURE_2D).unwrap();
        let bytes = write_value(tree, &v).unwrap();
        let mut r = unity_assets::reader::Reader::new(&bytes, unity_assets::reader::Endian::Little);
        let back = unity_assets::value::read_object(tree, &mut r, &Default::default()).unwrap();
        assert_eq!(back.get("m_MipCount").unwrap().as_i64(), Some(2));
        assert_eq!(
            back.get("image data").unwrap().as_bytes().unwrap().len(),
            32
        );
        assert_eq!(
            back.path("m_TextureSettings.m_WrapV").unwrap().as_i64(),
            Some(1)
        );
    }
}
