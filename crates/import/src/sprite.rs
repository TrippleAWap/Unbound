//! Sprites of a texture's `.meta` (`spriteMode` single or multiple), as Unity 2022.3's importer
//! makes them. Checked against sprites built by Unity: every field but a tight sprite's outline
//! (written as the box around it, which is all particle systems use) and its physics shape
//! (left empty: only 2D colliders read it).

use builder::typetrees::TypeTrees;
use unity_assets::value::{Object, Value};
use unity_assets::write::default_value;

use crate::texture::{Image, ImportSettings, apply_import, decode, rows_flipped};
use crate::yaml::{self, Node};

/// Class ID of Sprite.
pub const SPRITE: i32 = 213;

/// File ID of the sprite of a texture in single mode.
const SINGLE_FILE_ID: i64 = 21_300_000;

/// Sprites with a shorter side are drawn whole, even when their mesh type is tight.
const MIN_TIGHT_SIZE: f32 = 32.0;

/// Texels between the opaque part of a tight sprite and its mesh.
const TIGHT_MARGIN: u32 = 2;

/// How far inside its mesh a tight sprite's texture rect lies, in texels.
const TIGHT_INSET: f32 = 0.076_12;

/// `settingsRaw` of a tight sprite; a full rect one has 0.
const TIGHT_SETTINGS: u64 = 64;

/// A sprite as the `.meta` describes it, in pixels of the source image.
#[derive(Debug, Clone, PartialEq)]
struct Slice {
    name: String,
    /// x, y, width, height from the bottom left; `None`: the whole texture.
    rect: Option<[f32; 4]>,
    pivot: [f32; 2],
    /// Left, bottom, right, top.
    border: [f32; 4],
}

/// The sprite `file_id` of the texture `file` (its GUID is `guid`), or `None` when the texture
/// has no such sprite. `name` is the texture's; `texture` refers to it.
pub fn sprite(
    trees: &TypeTrees,
    (file, meta): (&[u8], &[u8]),
    (guid, file_id): (&str, i64),
    name: &str,
    texture: Value,
) -> Result<Option<Value>, String> {
    let text = std::str::from_utf8(meta).map_err(|e| format!(".meta: {e}"))?;
    let root = yaml::parse_mapping(text).map_err(|e| format!(".meta: {e}"))?;
    let Some(importer) = root.get("TextureImporter") else {
        return Ok(None);
    };
    let Some(slice) = slice(importer, file_id, name) else {
        return Ok(None);
    };
    let settings = ImportSettings {
        alpha_is_transparency: false,
        ..ImportSettings::from_meta(meta)?
    };
    let source = decode(file)?;
    let source_size = [source.width as f32, source.height as f32];
    let image = apply_import(rows_flipped(source), &settings);
    let pixels_per_unit = float(importer, "spritePixelsToUnits").unwrap_or(100.0);
    let is_tight = int(importer, "spriteMeshType") != Some(0);
    let placed = Placed::new(&slice, source_size, pixels_per_unit, &image, is_tight);
    placed
        .value(trees, &slice.name, (guid, file_id), texture)
        .map(Some)
}

fn int(n: &Node, key: &str) -> Option<i64> {
    n.get(key).and_then(Node::as_i64)
}

fn float(n: &Node, key: &str) -> Option<f32> {
    n.get(key)?.as_str()?.parse().ok()
}

fn floats<const N: usize>(n: &Node, keys: [&str; N]) -> [f32; N] {
    keys.map(|k| float(n, k).unwrap_or(0.0))
}

fn slice(importer: &Node, file_id: i64, texture_name: &str) -> Option<Slice> {
    let border = |n: Option<&Node>| n.map_or([0.0; 4], |b| floats(b, ["x", "y", "z", "w"]));
    match int(importer, "spriteMode")? {
        1 if file_id == SINGLE_FILE_ID => Some(Slice {
            name: texture_name.to_owned(),
            rect: None,
            pivot: pivot(importer, "spritePivot"),
            border: border(importer.get("spriteBorder")),
        }),
        2 => {
            let sprites = importer.get("spriteSheet")?.get("sprites")?.items();
            let by_id = |s: &&Node| int(s, "internalID") == Some(file_id);
            let named = |name: &str| {
                sprites
                    .iter()
                    .find(|s| s.get("name").and_then(Node::as_str) == Some(name))
            };
            let s = sprites
                .iter()
                .find(by_id)
                .or_else(|| named(&listed_name(importer, file_id)?))?;
            Some(Slice {
                name: s.get("name").and_then(Node::as_str)?.to_owned(),
                rect: Some(floats(s.get("rect")?, ["x", "y", "width", "height"])),
                pivot: pivot(s, "pivot"),
                border: border(s.get("border")),
            })
        }
        _ => None,
    }
}

/// The name of object `file_id` in the tables `.meta` files keep of their imported objects
/// (`fileIDToRecycleName` before Unity 2019.3).
fn listed_name(importer: &Node, file_id: i64) -> Option<String> {
    let table = importer.get("internalIDToNameTable").map(Node::items);
    let current = table.unwrap_or(&[]).iter().find_map(|e| {
        let id = int(e.get("first")?, "213")?;
        (id == file_id).then(|| e.get("second").and_then(Node::as_str))?
    });
    current
        .or_else(|| {
            importer
                .get("fileIDToRecycleName")?
                .get(&file_id.to_string())?
                .as_str()
        })
        .map(str::to_owned)
}

/// The pivot `n.alignment` names, as fractions of the rect; `custom` holds a custom one.
fn pivot(n: &Node, custom: &str) -> [f32; 2] {
    match int(n, "alignment").unwrap_or(0) {
        1 => [0.0, 1.0],
        2 => [0.5, 1.0],
        3 => [1.0, 1.0],
        4 => [0.0, 0.5],
        5 => [1.0, 0.5],
        6 => [0.0, 0.0],
        7 => [0.5, 0.0],
        8 => [1.0, 0.0],
        9 => n.get(custom).map_or([0.5, 0.5], |p| floats(p, ["x", "y"])),
        _ => [0.5, 0.5],
    }
}

/// A [`Slice`] on the imported texture, in its pixels.
struct Placed {
    /// x, y, width, height.
    rect: [f32; 4],
    pivot: [f32; 2],
    border: [f32; 4],
    pixels_per_unit: f32,
    /// The mesh's box: x min, y min, x max, y max.
    mesh: [f32; 4],
    texture_rect: [f32; 4],
    is_tight: bool,
}

impl Placed {
    fn new(
        slice: &Slice,
        [source_width, source_height]: [f32; 2],
        pixels_per_unit: f32,
        image: &Image,
        is_tight: bool,
    ) -> Self {
        let (sx, sy) = (
            image.width as f32 / source_width,
            image.height as f32 / source_height,
        );
        let scale = sx.min(sy);
        let [x, y, w, h] = slice
            .rect
            .unwrap_or([0.0, 0.0, source_width, source_height]);
        let rect = [x * sx, y * sy, w * sx, h * sy];
        let whole = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
        let can_be_tight = is_tight && rect[2] >= MIN_TIGHT_SIZE && rect[3] >= MIN_TIGHT_SIZE;
        let mesh = can_be_tight
            .then(|| opaque_box(image, whole))
            .flatten()
            .map_or(whole, |[x0, y0, x1, y1]| {
                [
                    (x0.saturating_sub(TIGHT_MARGIN) as f32).max(whole[0]),
                    (y0.saturating_sub(TIGHT_MARGIN) as f32).max(whole[1]),
                    ((x1 + TIGHT_MARGIN) as f32).min(whole[2]),
                    ((y1 + TIGHT_MARGIN) as f32).min(whole[3]),
                ]
            });
        let inset = |i: usize| {
            if mesh[i] == whole[i] {
                0.0
            } else {
                TIGHT_INSET
            }
        };
        let (left, bottom) = (mesh[0] + inset(0), mesh[1] + inset(1));
        Self {
            rect,
            pivot: slice.pivot,
            border: slice.border.map(|b| b * scale),
            pixels_per_unit: pixels_per_unit * scale,
            mesh,
            texture_rect: [
                left,
                bottom,
                mesh[2] - inset(2) - left,
                mesh[3] - inset(3) - bottom,
            ],
            is_tight,
        }
    }

    fn value(
        &self,
        trees: &TypeTrees,
        name: &str,
        (guid, file_id): (&str, i64),
        texture: Value,
    ) -> Result<Value, String> {
        let [x, y, w, h] = self.rect;
        let origin = [x + self.pivot[0] * w, y + self.pivot[1] * h];
        let ppu = self.pixels_per_unit;
        let [x0, y0, x1, y1] = self.mesh;
        let corners = [[x0, y1], [x1, y1], [x0, y0], [x1, y0]];
        let positions = corners.map(|[cx, cy]| [(cx - origin[0]) / ppu, (cy - origin[1]) / ppu]);
        let [tx, ty, ..] = self.texture_rect;
        let settings = if self.is_tight { TIGHT_SETTINGS } else { 0 };

        let mut v = default_value(trees.class(SPRITE).ok_or("no Sprite type tree")?);
        let fields = [
            ("m_Name", Value::String(name.to_owned())),
            ("m_Rect", rect(self.rect)),
            (
                "m_Offset",
                vector([(self.pivot[0] - 0.5) * w, (self.pivot[1] - 0.5) * h]),
            ),
            ("m_Border", vector(self.border)),
            ("m_PixelsToUnits", Value::Float(ppu)),
            ("m_Pivot", vector(self.pivot)),
            ("m_Extrude", Value::UInt(1)),
            ("m_RenderDataKey.first", guid_value(guid)?),
            ("m_RenderDataKey.second", Value::Int(file_id)),
            ("m_RD.texture", texture),
            ("m_RD.m_SubMeshes", Value::Array(vec![quad_submesh()])),
            (
                "m_RD.m_IndexBuffer",
                Value::Bytes(
                    [0u16, 1, 2, 2, 1, 3]
                        .iter()
                        .flat_map(|i| i.to_le_bytes())
                        .collect(),
                ),
            ),
            ("m_RD.m_VertexData.m_VertexCount", Value::UInt(4)),
            ("m_RD.m_VertexData.m_Channels", channels()),
            ("m_RD.m_VertexData.m_DataSize", vertices(&positions)),
            ("m_RD.textureRect", rect(self.texture_rect)),
            ("m_RD.textureRectOffset", vector([tx - x, ty - y])),
            ("m_RD.atlasRectOffset", vector([-1.0, -1.0])),
            ("m_RD.settingsRaw", Value::UInt(settings)),
            ("m_RD.uvTransform", vector([ppu, origin[0], ppu, origin[1]])),
            ("m_RD.downscaleMultiplier", Value::Float(1.0)),
        ];
        for (path, field) in fields {
            v.set(path, field)
                .map_err(|e| format!("Sprite {path}: {e}"))?;
        }
        Ok(v)
    }
}

/// The box around the texels of `image` that aren't fully transparent, within `area`.
fn opaque_box(image: &Image, area: [f32; 4]) -> Option<[u32; 4]> {
    let [x0, y0, x1, y1] = area.map(|a| a.round().max(0.0) as u32);
    let (x1, y1) = (x1.min(image.width), y1.min(image.height));
    let mut found: Option<[u32; 4]> = None;
    for y in y0..y1 {
        let texel = |x: u32| ((y * image.width + x) * 4 + 3) as usize;
        let is_opaque = |x: &u32| image.rgba[texel(*x)] != 0;
        let Some(first) = (x0..x1).find(is_opaque) else {
            continue;
        };
        let last = (x0..x1).rev().find(is_opaque).unwrap_or(first);
        let b = found.get_or_insert([first, y, last + 1, y + 1]);
        *b = [b[0].min(first), b[1], b[2].max(last + 1), y + 1];
    }
    found
}

fn object(type_name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Object(Object {
        type_name: type_name.into(),
        fields: fields.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    })
}

fn vector<const N: usize>(v: [f32; N]) -> Value {
    let fields = ["x", "y", "z", "w"].into_iter().zip(v.map(Value::Float));
    object(&format!("Vector{N}f"), fields.collect())
}

fn rect(r: [f32; 4]) -> Value {
    let names = ["x", "y", "width", "height"];
    object(
        "Rectf",
        names.into_iter().zip(r.map(Value::Float)).collect(),
    )
}

/// A GUID as Unity stores one: four integers, each digit pair of the text swapped.
fn guid_value(guid: &str) -> Result<Value, String> {
    let part = |i: usize| {
        let digits = guid.get(i * 8..i * 8 + 8)?;
        let swapped: String = digits.chars().rev().collect();
        u64::from_str_radix(&swapped, 16).ok().map(Value::UInt)
    };
    let names = ["data[0]", "data[1]", "data[2]", "data[3]"];
    let fields = names.into_iter().enumerate();
    let fields: Option<Vec<_>> = fields.map(|(i, n)| Some((n, part(i)?))).collect();
    Ok(object(
        "GUID",
        fields.ok_or_else(|| format!("bad GUID {guid}"))?,
    ))
}

fn quad_submesh() -> Value {
    let bounds = vec![
        ("m_Center", vector([0.0; 3])),
        ("m_Extent", vector([0.0; 3])),
    ];
    object(
        "SubMesh",
        vec![
            ("firstByte", Value::UInt(0)),
            ("indexCount", Value::UInt(6)),
            ("topology", Value::Int(0)),
            ("baseVertex", Value::UInt(0)),
            ("firstVertex", Value::UInt(0)),
            ("vertexCount", Value::UInt(4)),
            ("localAABB", object("AABB", bounds)),
        ],
    )
}

/// Positions in stream 0 and UVs in stream 1 (zero: Unity computes them from `uvTransform`).
fn channels() -> Value {
    const COUNT: usize = 14;
    const POSITION: usize = 0;
    const UV0: usize = 4;
    let channel = |i| {
        let (stream, dimension) = match i {
            POSITION => (0, 3),
            UV0 => (1, 2),
            _ => (0, 0),
        };
        object(
            "ChannelInfo",
            vec![
                ("stream", Value::UInt(stream)),
                ("offset", Value::UInt(0)),
                ("format", Value::UInt(0)),
                ("dimension", Value::UInt(dimension)),
            ],
        )
    };
    Value::Array((0..COUNT).map(channel).collect())
}

fn vertices(positions: &[[f32; 2]; 4]) -> Value {
    const UV_BYTES: usize = 4 * 8;
    let mut bytes: Vec<u8> = positions
        .iter()
        .flat_map(|&[x, y]| [x, y, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    bytes.resize(bytes.len() + UV_BYTES, 0);
    Value::Bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUID: &str = "dda8ac6097f8762489ec46f0a73a0e1b";

    /// 64 x 32: a circle in the left half and a box in the right one.
    fn shapes() -> Vec<u8> {
        let mut rgba = Vec::new();
        for y in (0..32).rev() {
            for x in 0..64 {
                let center = if x < 32 { 16.0 } else { 48.0 };
                let (dx, dy) = (x as f32 + 0.5 - center, y as f32 + 0.5 - 16.0);
                let is_on = if x < 32 {
                    dx * dx + dy * dy < 100.0
                } else {
                    dx.abs() < 6.0 && dy > -8.0 && dy < 12.0
                };
                rgba.extend([255, 255, 255, if is_on { 255 } else { 0 }]);
            }
        }
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 64, 32);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgba).unwrap();
        writer.finish().unwrap();
        out
    }

    fn load(settings: &str, file_id: i64) -> Option<Value> {
        let meta = format!("fileFormatVersion: 2\nguid: {GUID}\nTextureImporter:\n{settings}");
        let texture = object(
            "PPtr<Texture2D>",
            vec![("m_FileID", Value::Int(1)), ("m_PathID", Value::Int(28))],
        );
        sprite(
            &TypeTrees::unity_2022_3_22f1(),
            (&shapes(), meta.as_bytes()),
            (GUID, file_id),
            "shapes",
            texture,
        )
        .unwrap()
    }

    fn numbers(v: &Value, path: &str) -> Vec<f32> {
        let Some(Value::Object(o)) = v.path(path) else {
            panic!("no {path}")
        };
        let number = |v: &Value| match v {
            Value::Float(f) => *f,
            other => other.as_i64().unwrap() as f32,
        };
        o.fields.iter().map(|(_, v)| number(v)).collect()
    }

    #[test]
    fn a_whole_texture_is_one_sprite() {
        let v = load(
            "  spriteMode: 1\n  spriteMeshType: 0\n  alignment: 9\n  spritePivot: {x: 0.25, y: 0.75}\n  spritePixelsToUnits: 100\n  spriteBorder: {x: 1, y: 2, z: 3, w: 4}\n",
            21_300_000,
        )
        .unwrap();
        assert_eq!(v.get("m_Name").unwrap().as_str(), Some("shapes"));
        assert_eq!(numbers(&v, "m_Offset"), [-16.0, 8.0]);
        assert_eq!(numbers(&v, "m_Border"), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(numbers(&v, "m_RD.textureRect"), [0.0, 0.0, 64.0, 32.0]);
        assert_eq!(numbers(&v, "m_RD.uvTransform"), [100.0, 16.0, 100.0, 24.0]);
        let first = v.path("m_RenderDataKey.first.data[0]").unwrap();
        assert_eq!(first.as_i64(), Some(113_937_117));
        let trees = TypeTrees::unity_2022_3_22f1();
        let tree = trees.class(SPRITE).unwrap();
        unity_assets::write::write_value(tree, &v).unwrap();
    }

    #[test]
    fn sprites_of_a_sheet_are_cut_from_it() {
        let sheet = "  spriteMode: 2\n  spriteMeshType: 1\n  spritePixelsToUnits: 100\n  spriteSheet:\n    sprites:\n    - name: left\n      rect: {x: 0, y: 0, width: 32, height: 32}\n      alignment: 0\n      internalID: 585603522642596668\n    - name: right\n      rect: {x: 32, y: 4, width: 30, height: 28}\n      alignment: 7\n      internalID: 7\n  internalIDToNameTable:\n  - first:\n      213: 21300002\n    second: right\n";
        let left = load(sheet, 585_603_522_642_596_668).unwrap();
        let expected = [4.026_751, 4.026_751, 23.946_499, 23.946_499];
        for (ours, unity) in numbers(&left, "m_RD.textureRect").iter().zip(expected) {
            assert!((ours - unity).abs() < 0.11, "{ours} {unity}");
        }
        let right = load(sheet, 21_300_002).unwrap();
        assert_eq!(numbers(&right, "m_RD.textureRect"), [32.0, 4.0, 30.0, 28.0]);
        assert_eq!(
            numbers(&right, "m_RD.uvTransform"),
            [100.0, 47.0, 100.0, 4.0]
        );
        assert_eq!(load(sheet, 21_300_000), None);
    }
}
