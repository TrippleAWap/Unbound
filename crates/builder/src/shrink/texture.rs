//! Texture2D and Cubemap objects that pack smaller.

use unity_assets::value::Value;

use super::blocks::repeat_more;
use super::units::{Unit, ends565};
use crate::work;

const DXT1: i64 = 10;
const DXT5: i64 = 12;
const BC7: i64 = 25;
const BC4: i64 = 26;
const BC5: i64 = 27;

/// The squared difference of a texel that is worth a bit, for colors.
const COLOR_TOLERANCE: f32 = 2.0;
/// For normals and masks, which lighting can make more visible.
const DATA_TOLERANCE: f32 = 1.0;

/// Bytes of a texture changed at a time, each on its own. Much less than a bundle is packed in.
const PIECE: usize = 1 << 20;

pub(super) fn shrink(texture: &mut Value) -> Result<bool, String> {
    let int = |v: &Value, field: &str| v.get(field).and_then(Value::as_i64).unwrap_or_default();
    let mut format = int(texture, "m_TextureFormat");
    let is_color = int(texture, "m_ColorSpace") == 1;
    let size = int(texture, "m_CompleteImageSize");
    let Some(Value::Bytes(data)) = texture.get_mut("image data") else {
        return Ok(false);
    };
    let mut texels = std::mem::take(data);
    let mut new_size = None;
    if format == DXT5
        && let Some(opaque) = without_alpha(&texels)
    {
        texels = opaque;
        format = DXT1;
        new_size = Some(size / 2);
    }
    let units: &[Unit] = match format {
        DXT1 => &[Unit::Color { always_four: false }],
        DXT5 => &[Unit::Channel, Unit::Color { always_four: true }],
        BC4 => &[Unit::Channel],
        BC5 => &[Unit::Channel, Unit::Channel],
        BC7 => &[Unit::Bc7],
        _ => &[],
    };
    if !units.is_empty() {
        let tolerance = if is_color {
            COLOR_TOLERANCE
        } else {
            DATA_TOLERANCE
        };
        let pieces: Vec<&[u8]> = texels.chunks(PIECE).collect();
        let changed = work::map(&pieces, |piece| {
            let mut piece = piece.to_vec();
            repeat_more(&mut piece, units, tolerance);
            piece
        });
        texels = changed.concat();
    }
    let mut set = |field: &str, v: Value| texture.set(field, v).map_err(|e| e.to_string());
    set("image data", Value::Bytes(texels))?;
    if let Some(size) = new_size {
        set("m_TextureFormat", Value::Int(format))?;
        set("m_CompleteImageSize", Value::UInt(size as u64))?;
    }
    Ok(!units.is_empty())
}

/// The colors of BC3 blocks as BC1 blocks, which take half and show the same. `None` if any texel
/// isn't opaque.
fn without_alpha(blocks: &[u8]) -> Option<Vec<u8>> {
    let mut colors = Vec::with_capacity(blocks.len() / 2);
    for block in blocks.as_chunks::<16>().0 {
        let (alpha, color) = block.split_at(8);
        let is_opaque = alpha[..2] == [255, 255] && alpha[2..].iter().all(|b| *b == 0)
            || Unit::Channel
                .decode(alpha)
                .as_chunks::<4>()
                .0
                .iter()
                .all(|t| t[0] == 255);
        if !is_opaque {
            return None;
        }
        colors.extend(as_bc1(color));
    }
    Some(colors)
}

/// BC1 mixes two colors in place of one when its first end isn't the larger, BC3 never does.
fn as_bc1(color: &[u8]) -> [u8; 8] {
    let mut made: [u8; 8] = std::array::from_fn(|i| color[i]);
    let [first, second] = ends565(color);
    if first == second {
        // Four times the same color.
        made[4..].fill(0);
    } else if first < second {
        made[..2].copy_from_slice(&color[2..4]);
        made[2..4].copy_from_slice(&color[..2]);
        // The steps 0 and 1 change places, and so do 2 and 3.
        made[4..].iter_mut().for_each(|b| *b ^= 0b0101_0101);
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPAQUE: [u8; 8] = [255, 255, 0, 0, 0, 0, 0, 0];

    #[test]
    fn opaque_bc3_shows_the_same_as_bc1() {
        // The first end larger, smaller and the same.
        let ends: [[u8; 4]; 3] = [[9, 200, 7, 20], [7, 20, 9, 200], [7, 20, 7, 20]];
        for ends in ends {
            let color = [&ends[..], &[0b1110_0100, 0x1B, 0xFF, 0x42]].concat();
            let made = without_alpha(&[&OPAQUE[..], &color].concat()).unwrap();
            let shown = Unit::Color { always_four: false }.decode(&made);
            assert_eq!(shown, Unit::Color { always_four: true }.decode(&color));
        }
    }

    #[test]
    fn keeps_alpha_that_is_used() {
        let mut block = [OPAQUE, [0; 8]].concat();
        block[1] = 254;
        block[2] = 1;
        assert_eq!(without_alpha(&block), None);
    }
}
