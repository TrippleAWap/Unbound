//! Makes textures and meshes pack smaller without a visible change. A bundle is packed by
//! replacing what repeats, so texels and coordinates are changed a little, less than can be seen,
//! to repeat more often.

mod blocks;
mod mesh;
mod texture;
mod units;

use unity_assets::reader::{Endian, Reader};
use unity_assets::value::{ReadLimits, Value, read_object};
use unity_assets::write::write_value;

use crate::assetbundle::class;
use crate::texture::{CUBEMAP, TEXTURE_2D};
use crate::typetrees::TypeTrees;
use crate::work;

/// `data`, an object of class `class_id` as it is in a bundle, changed to pack smaller. `None`
/// when it stays as it is.
pub(crate) fn shrunk(
    trees: &TypeTrees,
    class_id: i32,
    data: &[u8],
) -> Result<Option<Vec<u8>>, String> {
    let change: fn(&mut Value) -> Result<bool, String> = match class_id {
        TEXTURE_2D | CUBEMAP => texture::shrink,
        class::MESH => |mesh| work::in_turn(|| mesh::shrink(mesh)),
        _ => return Ok(None),
    };
    let tree = trees.class(class_id).ok_or("no type tree")?;
    let mut reader = Reader::new(data, Endian::Little);
    let mut value =
        read_object(tree, &mut reader, &ReadLimits::default()).map_err(|e| e.to_string())?;
    if !change(&mut value)? {
        return Ok(None);
    }
    write_value(tree, &value)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// What a texture or mesh is apart from its name, which is the first thing in its `data`. `None`
/// for other classes, whose names can matter.
pub(crate) fn contents(class_id: i32, data: &[u8]) -> Option<&[u8]> {
    if !matches!(class_id, TEXTURE_2D | CUBEMAP | class::MESH) {
        return None;
    }
    let (len, _) = data.split_first_chunk::<4>()?;
    let end = 4 + u32::from_le_bytes(*len) as usize;
    data.get(end.next_multiple_of(4)..)
}
