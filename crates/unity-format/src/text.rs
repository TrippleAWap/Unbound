//! TextMeshPro text, read by field name: font assets (`TMP_FontAsset`, in the TextCore layout of
//! TMP 2 and later and the legacy layout of TMP 1), the 3D `TextMeshPro` and UI
//! `TextMeshProUGUI` components, the `RectTransform` rect each lays its text out in, and the
//! `Canvas` UI text is drawn on (faded by the alpha of its `CanvasGroup`s).
//!
//! Font assets and text components are MonoBehaviours, recognized by the fields their type trees
//! carry; MonoBehaviours without a type tree are never decoded. Missing fields take TMP's
//! defaults.

use std::collections::HashMap;

use crate::classes::{floats, opt_bool, opt_pptr, vec2, PPtr, RendererBase};
use crate::colliders::active_in_hierarchy;
use crate::error::{Error, Result};
use crate::loader::{LoadedBundle, ObjectRef};
use crate::scene::Scene;
use crate::serialized::class_id;
use crate::typetree::TypeTree;
use crate::ui::{Canvases, UiCanvas};
use crate::value::Value;

/// `MeshRenderer` class ID: the renderer of 3D text.
const CLASS_MESH_RENDERER: i32 = 23;

/// Most characters of a text that are read; the rest are dropped.
pub const MAX_TEXT_CHARS: usize = 32_768;
/// Most glyphs, characters and kerning pairs of a font asset that are read.
pub const MAX_FONT_GLYPHS: usize = 1 << 16;

/// `FontStyles` bits of [`TmpText::style`].
pub mod font_style {
    /// Bold.
    pub const BOLD: u32 = 1;
    /// Italic.
    pub const ITALIC: u32 = 2;
    /// Underline.
    pub const UNDERLINE: u32 = 4;
    /// Lower case.
    pub const LOWERCASE: u32 = 8;
    /// Upper case.
    pub const UPPERCASE: u32 = 16;
    /// Small capitals.
    pub const SMALLCAPS: u32 = 32;
    /// Strikethrough.
    pub const STRIKETHROUGH: u32 = 64;
    /// Superscript.
    pub const SUPERSCRIPT: u32 = 128;
    /// Subscript.
    pub const SUBSCRIPT: u32 = 256;
}

/// `HorizontalAlignmentOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HorizontalAlignment {
    /// 1.
    #[default]
    Left,
    /// 2: the line's advance centered.
    Center,
    /// 4.
    Right,
    /// 8: lines stretched to the width, except the last of each paragraph.
    Justified,
    /// 16: every line stretched to the width.
    Flush,
    /// 32: the line's glyphs centered.
    Geometry,
}

impl HorizontalAlignment {
    /// From a `HorizontalAlignmentOptions` value (or the low byte of a
    /// `TextAlignmentOptions`).
    pub fn from_unity(v: i64) -> Option<Self> {
        Some(match v {
            1 => Self::Left,
            2 => Self::Center,
            4 => Self::Right,
            8 => Self::Justified,
            16 => Self::Flush,
            32 => Self::Geometry,
            _ => return None,
        })
    }
}

/// `VerticalAlignmentOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAlignment {
    /// 256: the first line's ascender at the top.
    #[default]
    Top,
    /// 512: the text's ascender-to-descender span centered.
    Middle,
    /// 1024: the last line's descender at the bottom.
    Bottom,
    /// 2048: the first baseline at the middle.
    Baseline,
    /// 4096 (`Geometry`): the glyphs centered.
    Midline,
    /// 8192: the first line's cap height centered.
    Capline,
}

impl VerticalAlignment {
    /// From a `VerticalAlignmentOptions` value (or the high byte of a `TextAlignmentOptions`).
    pub fn from_unity(v: i64) -> Option<Self> {
        Some(match v {
            256 => Self::Top,
            512 => Self::Middle,
            1024 => Self::Bottom,
            2048 => Self::Baseline,
            4096 => Self::Midline,
            8192 => Self::Capline,
            _ => return None,
        })
    }
}

/// `TextOverflowModes`: what happens to text that does not fit its rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow {
    /// 0: drawn past the rect.
    #[default]
    Overflow,
    /// 1: cut at the last line that fits, ending in an ellipsis.
    Ellipsis,
    /// 2: clipped by the rect.
    Masking,
    /// 3: cut at the last line that fits.
    Truncate,
    /// 4: drawn past the rect (scrolled by a ScrollRect).
    ScrollRect,
    /// 5: split into pages of lines that fit, one shown.
    Page,
    /// 6: continued in another text component.
    Linked,
}

impl Overflow {
    fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Ellipsis,
            2 => Self::Masking,
            3 => Self::Truncate,
            4 => Self::ScrollRect,
            5 => Self::Page,
            6 => Self::Linked,
            _ => Self::Overflow,
        }
    }
}

/// A font's face metrics (TextCore `FaceInfo`), in atlas pixels at its sampling point size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceInfo {
    /// `m_PointSize`: the size the atlas was rendered at.
    pub point_size: f32,
    /// `m_Scale`.
    pub scale: f32,
    /// `m_LineHeight`: baseline to baseline.
    pub line_height: f32,
    /// `m_AscentLine`, above the baseline.
    pub ascent_line: f32,
    /// `m_CapLine`.
    pub cap_line: f32,
    /// `m_MeanLine`.
    pub mean_line: f32,
    /// `m_Baseline`.
    pub baseline: f32,
    /// `m_DescentLine` (negative: below the baseline).
    pub descent_line: f32,
    /// `m_SuperscriptOffset`.
    pub superscript_offset: f32,
    /// `m_SuperscriptSize`: the size of superscript relative to the text.
    pub superscript_size: f32,
    /// `m_SubscriptOffset`.
    pub subscript_offset: f32,
    /// `m_SubscriptSize`.
    pub subscript_size: f32,
    /// `m_UnderlineOffset`.
    pub underline_offset: f32,
    /// `m_UnderlineThickness`.
    pub underline_thickness: f32,
    /// `m_StrikethroughOffset`.
    pub strikethrough_offset: f32,
    /// `m_TabWidth`.
    pub tab_width: f32,
}

/// A glyph of a font asset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// Width of its outline's box, atlas pixels.
    pub width: f32,
    /// Height of its outline's box.
    pub height: f32,
    /// From the pen to the box's left side.
    pub bearing_x: f32,
    /// From the baseline up to the box's top.
    pub bearing_y: f32,
    /// How far the pen moves.
    pub advance: f32,
    /// Its rect in the atlas, pixels from the bottom left: `[x, y, width, height]`.
    pub rect: [f32; 4],
    /// `m_Scale`.
    pub scale: f32,
    /// `m_AtlasIndex`: which of [`FontAsset::atlas_textures`].
    pub atlas: usize,
}

/// A character of a font asset: the glyph it shows, at its own scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontCharacter {
    /// Glyph index.
    pub glyph: u32,
    /// `m_Scale`.
    pub scale: f32,
}

/// `GlyphValueRecord`: how kerning moves a glyph and its advance, atlas pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GlyphAdjustment {
    /// Horizontal placement.
    pub x_placement: f32,
    /// Vertical placement.
    pub y_placement: f32,
    /// Advance change.
    pub x_advance: f32,
}

/// `GlyphPairAdjustmentRecord`: kerning between two glyphs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PairAdjustment {
    /// Applied to the first glyph.
    pub first: GlyphAdjustment,
    /// Applied to the second glyph.
    pub second: GlyphAdjustment,
    /// `FontFeatureLookupFlags.IgnoreSpacingAdjustments`: the text's character spacing is not
    /// added between the pair.
    pub ignore_spacing: bool,
}

/// A `TMP_FontAsset`.
#[derive(Debug, Clone, PartialEq)]
pub struct FontAsset {
    /// `m_Name`.
    pub name: String,
    /// Face metrics.
    pub face: FaceInfo,
    /// Glyphs by index.
    pub glyphs: HashMap<u32, Glyph>,
    /// Characters by code point.
    pub characters: HashMap<u32, FontCharacter>,
    /// Kerning by `(first, second)` glyph index.
    pub kerning: HashMap<(u32, u32), PairAdjustment>,
    /// `m_AtlasTextures` (the legacy `atlas`).
    pub atlas_textures: Vec<PPtr>,
    /// Atlas width and height, pixels.
    pub atlas_size: [f32; 2],
    /// `m_AtlasPadding`: the distance field's spread around each glyph, pixels.
    pub atlas_padding: f32,
    /// `material`: the font's default material.
    pub material: PPtr,
    /// `m_FallbackFontAssetTable` (the legacy `fallbackFontAssets`): searched in order for
    /// characters this font lacks.
    pub fallbacks: Vec<PPtr>,
    /// `normalStyle`: the regular weight's extra padding, in quarters of the gradient scale.
    pub normal_style: f32,
    /// `normalSpacingOffset`: spacing added after every character, in hundredths of an em.
    pub normal_spacing_offset: f32,
    /// `boldStyle`: the bold weight's extra padding, in quarters of the gradient scale.
    pub bold_style: f32,
    /// `boldSpacing`: spacing added after bold characters, in hundredths of an em.
    pub bold_spacing: f32,
    /// `italicStyle`: the italic slant, in hundredths.
    pub italic_style: f32,
    /// `tabSize`: tab stops every this many tab widths.
    pub tab_size: f32,
    /// `m_AtlasPopulationMode` is dynamic: its glyphs are rendered on demand at runtime, so the
    /// tables may lack what the text needs.
    pub dynamic: bool,
}

/// Whether a MonoBehaviour type tree is a TMP font asset's.
pub fn is_font_asset_tree(tree: &TypeTree) -> bool {
    let has = |name: &str| tree.nodes().iter().any(|n| n.level == 1 && n.name == name);
    let current = has("m_GlyphTable") && has("m_CharacterTable") && has("m_FaceInfo");
    current || (has("m_glyphInfoList") && has("m_fontInfo"))
}

/// Whether a MonoBehaviour type tree is a TMP text component's.
pub fn is_text_tree(tree: &TypeTree) -> bool {
    let has = |name: &str| tree.nodes().iter().any(|n| n.level == 1 && n.name == name);
    has("m_text") && has("m_fontAsset") && has("m_fontSize")
}

fn f32_of(v: &Value, name: &str) -> Option<f32> {
    v.get(name)
        .and_then(Value::as_f32)
        .filter(|x| x.is_finite())
}

impl FontAsset {
    /// Extracts from a decoded `TMP_FontAsset`, current or legacy.
    pub fn from_value(v: &Value) -> Result<Self> {
        if v.get("m_FaceInfo").is_some() && v.get("m_GlyphTable").is_some() {
            Self::current(v)
        } else if v.get("m_fontInfo").is_some() && v.get("m_glyphInfoList").is_some() {
            Self::legacy(v)
        } else {
            Err(Error::missing("TMP_FontAsset", "m_FaceInfo"))
        }
    }

    /// Fields both layouts share.
    fn common(v: &Value, face: FaceInfo) -> Self {
        let style = |name: &str, default: f32| f32_of(v, name).unwrap_or(default);
        let pptrs = |name: &str| -> Vec<PPtr> {
            v.get(name)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|p| PPtr::from_value(p).ok())
                        .filter(|p| !p.is_null())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut fallbacks = pptrs("m_FallbackFontAssetTable");
        if fallbacks.is_empty() {
            fallbacks = pptrs("fallbackFontAssets");
        }
        let mut atlas_textures = pptrs("m_AtlasTextures");
        if atlas_textures.is_empty() {
            atlas_textures.extend(opt_pptr(v, "atlas").filter(|p| !p.is_null()));
        }
        Self {
            name: v
                .get("m_Name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            face,
            glyphs: HashMap::new(),
            characters: HashMap::new(),
            kerning: HashMap::new(),
            atlas_textures,
            atlas_size: [0.0; 2],
            atlas_padding: 0.0,
            material: opt_pptr(v, "material").unwrap_or_default(),
            fallbacks,
            normal_style: style("normalStyle", 0.0),
            normal_spacing_offset: style("normalSpacingOffset", 0.0),
            bold_style: style("boldStyle", 0.75),
            bold_spacing: style("boldSpacing", 7.0),
            italic_style: style("italicStyle", 35.0),
            tab_size: style("tabSize", 10.0),
            dynamic: v
                .get("m_AtlasPopulationMode")
                .and_then(Value::as_i64)
                .is_some_and(|m| m != 0),
        }
    }

    fn current(v: &Value) -> Result<Self> {
        let fi = v
            .get("m_FaceInfo")
            .ok_or_else(|| Error::missing("TMP_FontAsset", "m_FaceInfo"))?;
        let f = |name: &str, default: f32| f32_of(fi, name).unwrap_or(default);
        let face = FaceInfo {
            point_size: f("m_PointSize", 0.0),
            scale: f("m_Scale", 1.0),
            line_height: f("m_LineHeight", 0.0),
            ascent_line: f("m_AscentLine", 0.0),
            cap_line: f("m_CapLine", 0.0),
            mean_line: f("m_MeanLine", 0.0),
            baseline: f("m_Baseline", 0.0),
            descent_line: f("m_DescentLine", 0.0),
            superscript_offset: f("m_SuperscriptOffset", 0.0),
            superscript_size: f("m_SuperscriptSize", 0.5),
            subscript_offset: f("m_SubscriptOffset", 0.0),
            subscript_size: f("m_SubscriptSize", 0.5),
            underline_offset: f("m_UnderlineOffset", 0.0),
            underline_thickness: f("m_UnderlineThickness", 0.0),
            strikethrough_offset: f("m_StrikethroughOffset", 0.0),
            tab_width: f("m_TabWidth", 0.0),
        };
        let mut font = Self::common(v, face);
        font.atlas_size = [
            f32_of(v, "m_AtlasWidth").unwrap_or(0.0),
            f32_of(v, "m_AtlasHeight").unwrap_or(0.0),
        ];
        font.atlas_padding = f32_of(v, "m_AtlasPadding").unwrap_or(0.0);
        let items = |name: &str| {
            v.get(name)
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .take(MAX_FONT_GLYPHS)
        };
        for g in items("m_GlyphTable") {
            let Some(index) = g.get("m_Index").and_then(Value::as_u64) else {
                continue;
            };
            let m = g.get("m_Metrics");
            let metric = |name: &str| m.and_then(|m| f32_of(m, name)).unwrap_or(0.0);
            let r = g.get("m_GlyphRect");
            let rect = |name: &str| r.and_then(|r| f32_of(r, name)).unwrap_or(0.0);
            let glyph = Glyph {
                width: metric("m_Width"),
                height: metric("m_Height"),
                bearing_x: metric("m_HorizontalBearingX"),
                bearing_y: metric("m_HorizontalBearingY"),
                advance: metric("m_HorizontalAdvance"),
                rect: [rect("m_X"), rect("m_Y"), rect("m_Width"), rect("m_Height")],
                scale: f32_of(g, "m_Scale").unwrap_or(1.0),
                atlas: g.get("m_AtlasIndex").and_then(Value::as_u64).unwrap_or(0) as usize,
            };
            font.glyphs.insert(index as u32, glyph);
        }
        for c in items("m_CharacterTable") {
            let (Some(unicode), Some(glyph)) = (
                c.get("m_Unicode").and_then(Value::as_u64),
                c.get("m_GlyphIndex").and_then(Value::as_u64),
            ) else {
                continue;
            };
            let scale = f32_of(c, "m_Scale").unwrap_or(1.0);
            font.characters.insert(
                unicode as u32,
                FontCharacter {
                    glyph: glyph as u32,
                    scale,
                },
            );
        }
        let pairs = v
            .path("m_FontFeatureTable.m_GlyphPairAdjustmentRecords")
            .and_then(Value::as_array);
        for p in pairs.unwrap_or_default().iter().take(MAX_FONT_GLYPHS) {
            let record = |name: &str| -> Option<(u32, GlyphAdjustment)> {
                let r = p.get(name)?;
                let index = r.get("m_GlyphIndex")?.as_u64()? as u32;
                let value = r.get("m_GlyphValueRecord");
                let x = |n: &str| value.and_then(|v| f32_of(v, n)).unwrap_or(0.0);
                Some((
                    index,
                    GlyphAdjustment {
                        x_placement: x("m_XPlacement"),
                        y_placement: x("m_YPlacement"),
                        x_advance: x("m_XAdvance"),
                    },
                ))
            };
            let (Some((a, first)), Some((b, second))) = (
                record("m_FirstAdjustmentRecord"),
                record("m_SecondAdjustmentRecord"),
            ) else {
                continue;
            };
            // `FontFeatureLookupFlags.IgnoreSpacingAdjustments` is 0x100.
            let flags = p
                .get("m_FeatureLookupFlags")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            font.kerning.insert(
                (a, b),
                PairAdjustment {
                    first,
                    second,
                    ignore_spacing: flags & 0x100 != 0,
                },
            );
        }
        Ok(font)
    }

    fn legacy(v: &Value) -> Result<Self> {
        let fi = v
            .get("m_fontInfo")
            .ok_or_else(|| Error::missing("TMP_FontAsset", "m_fontInfo"))?;
        let f = |name: &str, default: f32| f32_of(fi, name).unwrap_or(default);
        let sub = f("SubSize", 0.5);
        let face = FaceInfo {
            point_size: f("PointSize", 0.0),
            scale: f("Scale", 1.0),
            line_height: f("LineHeight", 0.0),
            ascent_line: f("Ascender", 0.0),
            cap_line: f("CapHeight", 0.0),
            mean_line: f("CenterLine", 0.0),
            baseline: f("Baseline", 0.0),
            descent_line: f("Descender", 0.0),
            superscript_offset: f("SuperscriptOffset", 0.0),
            superscript_size: sub,
            subscript_offset: f("SubscriptOffset", 0.0),
            subscript_size: sub,
            underline_offset: f("Underline", 0.0),
            underline_thickness: f("UnderlineThickness", 0.0),
            strikethrough_offset: f("strikethrough", 0.0),
            tab_width: f("TabWidth", 0.0),
        };
        let mut font = Self::common(v, face);
        let atlas_height = f("AtlasHeight", 0.0);
        font.atlas_size = [f("AtlasWidth", 0.0), atlas_height];
        font.atlas_padding = f("Padding", 0.0);
        let glyphs = v
            .get("m_glyphInfoList")
            .and_then(Value::as_array)
            .unwrap_or_default();
        for g in glyphs.iter().take(MAX_FONT_GLYPHS) {
            let Some(id) = g
                .get("id")
                .and_then(Value::as_i64)
                .and_then(|i| u32::try_from(i).ok())
            else {
                continue;
            };
            let x = |name: &str| f32_of(g, name).unwrap_or(0.0);
            // Legacy rects run from the atlas's top (TMP_FontAsset.UpgradeFontAsset).
            let rect = [
                x("x"),
                atlas_height - (x("y") + x("height") + 0.5).floor(),
                x("width"),
                x("height"),
            ];
            let glyph = Glyph {
                width: x("width"),
                height: x("height"),
                bearing_x: x("xOffset"),
                bearing_y: x("yOffset"),
                advance: x("xAdvance"),
                rect,
                scale: f32_of(g, "scale").filter(|s| *s > 0.0).unwrap_or(1.0),
                atlas: 0,
            };
            font.glyphs.insert(id, glyph);
            font.characters.insert(
                id,
                FontCharacter {
                    glyph: id,
                    scale: 1.0,
                },
            );
        }
        Ok(font)
    }

    /// The character for a code point and its glyph, when the font has both.
    pub fn character(&self, unicode: u32) -> Option<(FontCharacter, &Glyph)> {
        let c = *self.characters.get(&unicode)?;
        Some((c, self.glyphs.get(&c.glyph)?))
    }
}

/// A `TextMeshPro` (3D, drawn by its MeshRenderer) or `TextMeshProUGUI` (on a canvas)
/// component.
#[derive(Debug, Clone, PartialEq)]
pub struct TmpText {
    /// Owning GameObject.
    pub game_object: PPtr,
    /// `m_Enabled`.
    pub enabled: bool,
    /// A `TextMeshProUGUI` (it has the UI `Graphic` fields).
    pub ui: bool,
    /// `m_text`, as authored (rich text tags and escapes not yet parsed).
    pub text: String,
    /// `m_fontAsset`.
    pub font: PPtr,
    /// `m_sharedMaterial`: the material of the font's characters.
    pub material: PPtr,
    /// `m_fontColor32` (or `m_fontColor`): the vertex color.
    pub color: [u8; 4],
    /// `m_fontColorGradient` when `m_enableVertexGradient`: the top-left, top-right, bottom-left
    /// and bottom-right colors multiplying each glyph's corners.
    pub gradient: Option<[[f32; 4]; 4]>,
    /// `m_fontColorGradientPreset`: a `TMP_ColorGradient` asset replacing the gradient.
    pub gradient_preset: PPtr,
    /// `m_overrideHtmlColors`: the gradient applies to text colored by tags too.
    pub override_html_colors: bool,
    /// `m_fontSize`.
    pub font_size: f32,
    /// `m_fontSizeMin` and `m_fontSizeMax` when `m_enableAutoSizing`: the largest size the
    /// text fits its rect at is used.
    pub auto_size: Option<[f32; 2]>,
    /// `m_fontStyle` ([`font_style`] bits).
    pub style: u32,
    /// `m_HorizontalAlignment` (or `m_textAlignment`).
    pub horizontal: HorizontalAlignment,
    /// `m_VerticalAlignment` (or `m_textAlignment`).
    pub vertical: VerticalAlignment,
    /// `m_characterSpacing`, hundredths of an em.
    pub character_spacing: f32,
    /// `m_wordSpacing`, hundredths of an em.
    pub word_spacing: f32,
    /// `m_lineSpacing`, hundredths of an em.
    pub line_spacing: f32,
    /// `m_paragraphSpacing`, hundredths of an em.
    pub paragraph_spacing: f32,
    /// `m_enableWordWrapping` (or `m_TextWrappingMode` 1 and 2).
    pub wrap: bool,
    /// `m_wordWrappingRatios`: how justification splits the extra width between characters
    /// (this share) and spaces.
    pub word_wrapping_ratios: f32,
    /// `m_overflowMode`.
    pub overflow: Overflow,
    /// `m_pageToDisplay` (from 1).
    pub page: usize,
    /// `m_margin`: left, top, right, bottom.
    pub margin: [f32; 4],
    /// `m_isRichText`: tags are parsed.
    pub rich_text: bool,
    /// `m_parseCtrlCharacters`: `\n`, `\t` and `\u` escapes are parsed.
    pub parse_escapes: bool,
    /// `m_isOrthographic`: one unit per point (UI text always is); otherwise a tenth.
    pub orthographic: bool,
    /// `m_enableKerning`.
    pub kerning: bool,
    /// `m_enableExtraPadding`.
    pub extra_padding: bool,
    /// `m_isRightToLeft`.
    pub right_to_left: bool,
    /// `m_firstVisibleCharacter`.
    pub first_visible_character: usize,
    /// `m_maxVisibleCharacters`.
    pub max_visible_characters: usize,
    /// `m_maxVisibleLines`.
    pub max_visible_lines: usize,
}

/// A `Color32` (`rgba` packed little-endian, or four integer fields).
fn color32(v: &Value) -> Option<[u8; 4]> {
    if let Some(rgba) = v.get("rgba").and_then(Value::as_u64) {
        return Some((rgba as u32).to_le_bytes());
    }
    let c = |n: &str| {
        v.get(n)
            .and_then(Value::as_i64)
            .map(|x| x.clamp(0, 255) as u8)
    };
    Some([c("r")?, c("g")?, c("b")?, c("a")?])
}

/// A `Color` (four floats).
fn color(v: &Value) -> Option<[f32; 4]> {
    floats(v, ["r", "g", "b", "a"]).filter(|c| c.iter().all(|x| x.is_finite()))
}

/// The four corners of a `VertexGradient` or `TMP_ColorGradient`.
fn gradient_corners(v: &Value) -> Option<[[f32; 4]; 4]> {
    let corner = |n: &str| v.get(n).and_then(color);
    Some([
        corner("topLeft")?,
        corner("topRight")?,
        corner("bottomLeft")?,
        corner("bottomRight")?,
    ])
}

impl TmpText {
    /// Extracts from a decoded text component. Only `m_GameObject` is required.
    pub fn from_value(v: &Value) -> Result<Self> {
        let game_object = opt_pptr(v, "m_GameObject")
            .ok_or_else(|| Error::missing("TMP_Text", "m_GameObject"))?;
        let f = |name: &str, default: f32| f32_of(v, name).unwrap_or(default);
        let int = |name: &str| v.get(name).and_then(Value::as_i64);
        let ui = v.get("m_RaycastTarget").is_some() || v.get("m_Maskable").is_some();
        let color = v
            .get("m_fontColor32")
            .and_then(color32)
            .or_else(|| {
                let color = v.get("m_fontColor").and_then(color)?;
                Some(color.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8))
            })
            .unwrap_or([255; 4]);
        let gradient = opt_bool(v, "m_enableVertexGradient", false)
            .then(|| v.get("m_fontColorGradient").and_then(gradient_corners))
            .flatten();
        // TMP 2.1 and later keep the two alignments apart (the old field reads 65535); earlier
        // versions combine them in m_textAlignment.
        let combined = int("m_textAlignment").filter(|a| *a != 65535);
        let horizontal = int("m_HorizontalAlignment")
            .filter(|_| combined.is_none())
            .or(combined.map(|a| a & 0xFF))
            .and_then(HorizontalAlignment::from_unity)
            .unwrap_or_default();
        let vertical = int("m_VerticalAlignment")
            .filter(|_| combined.is_none())
            .or(combined.map(|a| a & 0xFF00))
            .and_then(VerticalAlignment::from_unity)
            .unwrap_or_default();
        let wrap = match int("m_TextWrappingMode") {
            Some(mode) => mode == 1 || mode == 2,
            None => opt_bool(v, "m_enableWordWrapping", true),
        };
        let count = |name: &str, default: i64| {
            int(name).unwrap_or(default).clamp(0, i64::from(u32::MAX)) as usize
        };
        let margin = v
            .get("m_margin")
            .and_then(|m| floats(m, ["x", "y", "z", "w"]))
            .filter(|m| m.iter().all(|x| x.is_finite()))
            .unwrap_or([0.0; 4]);
        let mut text: String = v
            .get("m_text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if let Some((cut, _)) = text.char_indices().nth(MAX_TEXT_CHARS) {
            text.truncate(cut);
        }
        Ok(Self {
            game_object,
            enabled: opt_bool(v, "m_Enabled", true),
            ui,
            text,
            font: opt_pptr(v, "m_fontAsset").unwrap_or_default(),
            material: opt_pptr(v, "m_sharedMaterial").unwrap_or_default(),
            color,
            gradient,
            gradient_preset: opt_pptr(v, "m_fontColorGradientPreset").unwrap_or_default(),
            override_html_colors: opt_bool(v, "m_overrideHtmlColors", false),
            font_size: f("m_fontSize", 36.0),
            auto_size: opt_bool(v, "m_enableAutoSizing", false)
                .then(|| [f("m_fontSizeMin", 18.0), f("m_fontSizeMax", 72.0)]),
            style: int("m_fontStyle").unwrap_or(0).clamp(0, 0xFFFF) as u32,
            horizontal,
            vertical,
            character_spacing: f("m_characterSpacing", 0.0),
            word_spacing: f("m_wordSpacing", 0.0),
            line_spacing: f("m_lineSpacing", 0.0),
            paragraph_spacing: f("m_paragraphSpacing", 0.0),
            wrap,
            word_wrapping_ratios: f("m_wordWrappingRatios", 0.4).clamp(0.0, 1.0),
            overflow: Overflow::from_unity(int("m_overflowMode").unwrap_or(0)),
            page: count("m_pageToDisplay", 1).max(1),
            margin,
            rich_text: opt_bool(v, "m_isRichText", true),
            parse_escapes: opt_bool(v, "m_parseCtrlCharacters", true),
            orthographic: ui || opt_bool(v, "m_isOrthographic", false),
            kerning: opt_bool(v, "m_enableKerning", true),
            extra_padding: opt_bool(v, "m_enableExtraPadding", false),
            right_to_left: opt_bool(v, "m_isRightToLeft", false),
            first_visible_character: count("m_firstVisibleCharacter", 0),
            max_visible_characters: count("m_maxVisibleCharacters", 99_999),
            max_visible_lines: count("m_maxVisibleLines", 99_999),
        })
    }
}

/// A `RectTransform`'s layout fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectGeometry {
    /// `m_AnchorMin`, fractions of the parent's rect.
    pub anchor_min: [f32; 2],
    /// `m_AnchorMax`.
    pub anchor_max: [f32; 2],
    /// `m_SizeDelta`: the size beyond the anchors' span.
    pub size_delta: [f32; 2],
    /// `m_Pivot`, fractions of its own rect.
    pub pivot: [f32; 2],
}

impl RectGeometry {
    /// Reads a decoded `RectTransform`; `None` for a plain Transform.
    pub fn from_value(v: &Value) -> Option<Self> {
        let get = |name: &str| {
            v.get(name)
                .and_then(vec2)
                .filter(|p| p.iter().all(|x| x.is_finite()))
        };
        Some(Self {
            anchor_min: get("m_AnchorMin").unwrap_or([0.5; 2]),
            anchor_max: get("m_AnchorMax").unwrap_or([0.5; 2]),
            size_delta: get("m_SizeDelta")?,
            pivot: get("m_Pivot").unwrap_or([0.5; 2]),
        })
    }
}

/// The `RectTransform` rects of a scene, in each node's local space.
pub struct Rects<'a> {
    bundle: &'a LoadedBundle,
    scene: &'a Scene,
    cache: HashMap<usize, Option<[f32; 4]>>,
}

impl<'a> Rects<'a> {
    /// Rects of `scene`'s nodes, read on demand.
    pub fn new(bundle: &'a LoadedBundle, scene: &'a Scene) -> Self {
        Self {
            bundle,
            scene,
            cache: HashMap::new(),
        }
    }

    /// The rect of `node`'s RectTransform as `[x min, y min, width, height]` in its local space
    /// (`RectTransform.rect`): its anchors' span of the parent's rect plus its size delta, around
    /// its pivot. A parent without a RectTransform spans nothing. `None` for a plain Transform.
    pub fn rect(&mut self, node: usize) -> Option<[f32; 4]> {
        self.rect_at(node, 0)
    }

    fn rect_at(&mut self, node: usize, depth: usize) -> Option<[f32; 4]> {
        if let Some(r) = self.cache.get(&node) {
            return *r;
        }
        let n = self.scene.nodes.get(node)?;
        let geometry = (self.bundle.class_id(n.transform) == Some(class_id::RECT_TRANSFORM))
            .then(|| self.bundle.read_value(n.transform).ok())
            .flatten()
            .and_then(|v| RectGeometry::from_value(&v));
        let rect = geometry.map(|g| {
            // A hierarchy is shallow; the depth cap only guards against malformed cycles.
            let parent = n
                .parent
                .filter(|_| depth < 64)
                .and_then(|p| self.rect_at(p, depth + 1));
            let span = parent.map_or([0.0; 2], |p| [p[2], p[3]]);
            let size: [f32; 2] = std::array::from_fn(|i| {
                span[i] * (g.anchor_max[i] - g.anchor_min[i]) + g.size_delta[i]
            });
            [
                -g.pivot[0] * size[0],
                -g.pivot[1] * size[1],
                size[0],
                size[1],
            ]
        });
        self.cache.insert(node, rect);
        rect
    }
}

/// One text component resolved to its scene node.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInfo {
    /// The component.
    pub object: ObjectRef,
    /// Scene node of its GameObject; its world matrix places the text.
    pub node: usize,
    /// The component, with a gradient preset applied.
    pub text: TmpText,
    /// Its rect, `[x min, y min, width, height]` in the node's space (zero size without a
    /// RectTransform).
    pub rect: [f32; 4],
    /// The GameObject and all its ancestors are active.
    pub active_in_hierarchy: bool,
    /// 3D text: the MeshRenderer on its GameObject.
    pub renderer: Option<RendererBase>,
    /// UI text: the canvas above it (`None`: no canvas, so it is not drawn).
    pub canvas: Option<UiCanvas>,
}

impl TextInfo {
    /// Whether Unity draws it in the world (ignoring GameObject activity): an enabled component
    /// with text, and an enabled MeshRenderer (3D) or an enabled world-space canvas (UI).
    pub fn drawn(&self) -> bool {
        self.text.enabled
            && !self.text.text.is_empty()
            && match (&self.canvas, &self.renderer) {
                (Some(c), _) if self.text.ui => c.in_world(),
                (_, Some(r)) if !self.text.ui => r.enabled,
                _ => false,
            }
    }
}

/// Reads the TMP font asset `r`.
pub fn read_font_asset(bundle: &LoadedBundle, r: ObjectRef) -> Result<FontAsset> {
    if bundle.class_id(r) != Some(class_id::MONO_BEHAVIOUR) {
        return Err(Error::malformed("a TMP font asset is a MonoBehaviour"));
    }
    let file = &bundle.files()[r.file].file;
    let info = file.object(r.path_id).ok_or(Error::UnresolvedPPtr {
        file_id: 0,
        path_id: r.path_id,
    })?;
    if !file.type_tree(info).is_some_and(is_font_asset_tree) {
        return Err(Error::missing("TMP_FontAsset", "m_GlyphTable"));
    }
    FontAsset::from_value(&bundle.read_value(r)?)
}

/// Every TMP text component whose GameObject is in `scene`, in object order. Components that
/// fail to decode, or whose GameObject has no node, are logged and skipped.
pub fn read_texts(bundle: &LoadedBundle, scene: &Scene) -> Vec<TextInfo> {
    let active = active_in_hierarchy(scene);
    let mut found = Vec::new();
    for r in bundle.objects_of_class(class_id::MONO_BEHAVIOUR) {
        let file = &bundle.files()[r.file].file;
        let Some(info) = file.object(r.path_id) else {
            continue;
        };
        if !file.type_tree(info).is_some_and(is_text_tree) {
            continue;
        }
        let text = bundle.read_value(r).and_then(|v| TmpText::from_value(&v));
        let Ok(text) = text.map_err(|e| tracing::warn!(?r, error = %e, "skipping TMP text")) else {
            continue;
        };
        let Some(node) = bundle
            .resolve(r.file, text.game_object)
            .and_then(|g| scene.node_for_game_object(g))
        else {
            tracing::debug!(?r, "TMP text without a scene GameObject");
            continue;
        };
        found.push((r, node, text));
    }
    if found.is_empty() {
        return Vec::new();
    }
    let canvases = Canvases::read(bundle, scene);
    let mut rects = Rects::new(bundle, scene);
    let mut out: Vec<TextInfo> = found
        .into_iter()
        .map(|(object, node, mut text)| {
            if let Some(preset) = bundle
                .resolve(object.file, text.gradient_preset)
                .and_then(|p| bundle.read_value(p).ok())
                .and_then(|v| gradient_corners(&v))
            {
                text.gradient = text.gradient.map(|_| preset);
            }
            let renderer = (!text.ui)
                .then(|| mesh_renderer(bundle, scene, node))
                .flatten();
            let canvas = text.ui.then(|| canvases.canvas_of(scene, node)).flatten();
            let rect = rects.rect(node).unwrap_or([0.0; 4]);
            let active_in_hierarchy = active.get(node) == Some(&true);
            TextInfo {
                object,
                node,
                text,
                rect,
                active_in_hierarchy,
                renderer,
                canvas,
            }
        })
        .collect();
    out.sort_by_key(|t| t.object);
    out
}

/// The MeshRenderer on `node`'s GameObject.
fn mesh_renderer(bundle: &LoadedBundle, scene: &Scene, node: usize) -> Option<RendererBase> {
    let go = scene.nodes.get(node)?.game_object?;
    let components = bundle.game_object(go).ok()?.components;
    components
        .into_iter()
        .filter_map(|c| bundle.resolve(go.file, c))
        .find(|c| bundle.class_id(*c) == Some(CLASS_MESH_RENDERER))
        .and_then(|c| bundle.mesh_renderer(c).ok())
        .map(|m| m.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::test_values::{obj, pptr, s};

    fn fl(x: f32) -> Value {
        Value::Float(x)
    }
    fn int(x: i64) -> Value {
        Value::Int(x)
    }
    fn uint(x: u64) -> Value {
        Value::UInt(x)
    }

    #[test]
    fn font_assets_read_their_faces_glyphs_and_characters() {
        let face = obj(
            "FaceInfo",
            vec![
                ("m_PointSize", int(48)),
                ("m_Scale", fl(1.0)),
                ("m_LineHeight", fl(58.0)),
                ("m_AscentLine", fl(44.0)),
                ("m_CapLine", fl(36.0)),
                ("m_DescentLine", fl(-12.0)),
                ("m_SuperscriptSize", fl(0.6)),
                ("m_TabWidth", fl(12.0)),
            ],
        );
        let glyph = |index: u64, x: f32| {
            obj(
                "Glyph",
                vec![
                    ("m_Index", uint(index)),
                    (
                        "m_Metrics",
                        obj(
                            "GlyphMetrics",
                            vec![
                                ("m_Width", fl(20.0)),
                                ("m_Height", fl(30.0)),
                                ("m_HorizontalBearingX", fl(2.0)),
                                ("m_HorizontalBearingY", fl(30.0)),
                                ("m_HorizontalAdvance", fl(24.0)),
                            ],
                        ),
                    ),
                    (
                        "m_GlyphRect",
                        obj(
                            "GlyphRect",
                            vec![
                                ("m_X", int(x as i64)),
                                ("m_Y", int(4)),
                                ("m_Width", int(20)),
                                ("m_Height", int(30)),
                            ],
                        ),
                    ),
                    ("m_Scale", fl(1.0)),
                    ("m_AtlasIndex", int(0)),
                ],
            )
        };
        let character = |unicode: u64, glyph: u64| {
            obj(
                "TMP_Character",
                vec![
                    ("m_ElementType", int(1)),
                    ("m_Unicode", uint(unicode)),
                    ("m_GlyphIndex", uint(glyph)),
                ],
            )
        };
        let adjust = |index: u64, advance: f32| {
            obj(
                "GlyphAdjustmentRecord",
                vec![
                    ("m_GlyphIndex", uint(index)),
                    (
                        "m_GlyphValueRecord",
                        obj("GlyphValueRecord", vec![("m_XAdvance", fl(advance))]),
                    ),
                ],
            )
        };
        let pair = obj(
            "TMP_GlyphPairAdjustmentRecord",
            vec![
                ("m_FirstAdjustmentRecord", adjust(1, -3.0)),
                ("m_SecondAdjustmentRecord", adjust(2, 0.0)),
                ("m_FeatureLookupFlags", int(0)),
            ],
        );
        let v = obj(
            "MonoBehaviour",
            vec![
                ("m_Name", s("Sans SDF")),
                ("material", pptr(0, 7)),
                ("m_FaceInfo", face),
                (
                    "m_GlyphTable",
                    Value::Array(vec![glyph(1, 10.0), glyph(2, 40.0)]),
                ),
                (
                    "m_CharacterTable",
                    Value::Array(vec![character(65, 1), character(66, 2), character(67, 9)]),
                ),
                ("m_AtlasTextures", Value::Array(vec![pptr(0, 8)])),
                ("m_AtlasWidth", int(256)),
                ("m_AtlasHeight", int(128)),
                ("m_AtlasPadding", int(5)),
                (
                    "m_FontFeatureTable",
                    obj(
                        "TMP_FontFeatureTable",
                        vec![("m_GlyphPairAdjustmentRecords", Value::Array(vec![pair]))],
                    ),
                ),
                (
                    "m_FallbackFontAssetTable",
                    Value::Array(vec![pptr(0, 0), pptr(0, 9)]),
                ),
                ("boldSpacing", fl(5.0)),
                ("italicStyle", uint(20)),
            ],
        );
        let f = FontAsset::from_value(&v).unwrap();
        assert_eq!(f.name, "Sans SDF");
        assert_eq!(
            (f.face.point_size, f.face.line_height, f.face.ascent_line),
            (48.0, 58.0, 44.0)
        );
        assert_eq!(
            (
                f.face.descent_line,
                f.face.superscript_size,
                f.face.subscript_size
            ),
            (-12.0, 0.6, 0.5)
        );
        assert_eq!((f.atlas_size, f.atlas_padding), ([256.0, 128.0], 5.0));
        assert_eq!(
            (
                f.material.path_id,
                f.atlas_textures.len(),
                f.fallbacks.len()
            ),
            (7, 1, 1),
            "null fallbacks drop"
        );
        let (a, g) = f.character(65).unwrap();
        assert_eq!(
            (a.glyph, g.rect, g.advance, g.bearing_y),
            (1, [10.0, 4.0, 20.0, 30.0], 24.0, 30.0)
        );
        assert!(f.character(67).is_none(), "a character without its glyph");
        assert_eq!(f.kerning[&(1, 2)].first.x_advance, -3.0);
        assert_eq!(
            (f.bold_spacing, f.italic_style, f.bold_style, f.tab_size),
            (5.0, 20.0, 0.75, 10.0)
        );

        // TMP 1 layout: rects from the atlas's top, characters are glyph ids.
        let info = obj(
            "FaceInfo_Legacy",
            vec![
                ("PointSize", fl(32.0)),
                ("LineHeight", fl(40.0)),
                ("Ascender", fl(30.0)),
                ("Descender", fl(-8.0)),
                ("AtlasWidth", fl(128.0)),
                ("AtlasHeight", fl(64.0)),
                ("Padding", fl(4.0)),
            ],
        );
        let g = obj(
            "TMP_Glyph",
            vec![
                ("id", int(97)),
                ("x", fl(8.0)),
                ("y", fl(10.0)),
                ("width", fl(12.0)),
                ("height", fl(20.0)),
                ("xOffset", fl(1.0)),
                ("yOffset", fl(18.0)),
                ("xAdvance", fl(14.0)),
                ("scale", fl(1.0)),
            ],
        );
        let legacy = obj(
            "MonoBehaviour",
            vec![
                ("m_fontInfo", info),
                ("atlas", pptr(0, 3)),
                ("m_glyphInfoList", Value::Array(vec![g])),
            ],
        );
        let f = FontAsset::from_value(&legacy).unwrap();
        let (_, g) = f.character(97).unwrap();
        assert_eq!(
            (g.rect, g.bearing_y, g.advance),
            ([8.0, 34.0, 12.0, 20.0], 18.0, 14.0)
        );
        assert_eq!(
            (f.atlas_size, f.atlas_padding, f.atlas_textures.len()),
            ([128.0, 64.0], 4.0, 1)
        );
        assert!(FontAsset::from_value(&obj("MonoBehaviour", vec![])).is_err());
    }

    #[test]
    fn text_components_read_their_settings() {
        let v = obj(
            "MonoBehaviour",
            vec![
                ("m_GameObject", pptr(0, 5)),
                ("m_Enabled", uint(1)),
                ("m_RaycastTarget", uint(1)),
                ("m_text", s("Hello")),
                ("m_fontAsset", pptr(0, 20)),
                ("m_sharedMaterial", pptr(0, 21)),
                (
                    "m_fontColor32",
                    obj("ColorRGBA", vec![("rgba", uint(0x80FF_0010))]),
                ),
                ("m_enableVertexGradient", uint(1)),
                (
                    "m_fontColorGradient",
                    obj(
                        "VertexGradient",
                        ["topLeft", "topRight", "bottomLeft", "bottomRight"]
                            .iter()
                            .map(|n| {
                                (
                                    *n,
                                    obj(
                                        "ColorRGBA",
                                        ["r", "g", "b", "a"].map(|c| (c, fl(0.5))).to_vec(),
                                    ),
                                )
                            })
                            .collect(),
                    ),
                ),
                ("m_fontSize", fl(24.0)),
                ("m_enableAutoSizing", uint(1)),
                ("m_fontSizeMin", fl(10.0)),
                ("m_fontSizeMax", fl(40.0)),
                ("m_fontStyle", int(3)),
                ("m_HorizontalAlignment", int(2)),
                ("m_VerticalAlignment", int(512)),
                ("m_textAlignment", int(65535)),
                ("m_enableWordWrapping", uint(0)),
                ("m_overflowMode", int(3)),
                (
                    "m_margin",
                    obj(
                        "Vector4f",
                        vec![
                            ("x", fl(1.0)),
                            ("y", fl(2.0)),
                            ("z", fl(3.0)),
                            ("w", fl(4.0)),
                        ],
                    ),
                ),
                ("m_isOrthographic", uint(0)),
            ],
        );
        let t = TmpText::from_value(&v).unwrap();
        assert!(
            t.ui && t.enabled && t.orthographic,
            "UI text is orthographic"
        );
        assert_eq!(
            (t.text.as_str(), t.font.path_id, t.material.path_id),
            ("Hello", 20, 21)
        );
        assert_eq!(t.color, [0x10, 0x00, 0xFF, 0x80]);
        assert_eq!(t.gradient, Some([[0.5; 4]; 4]));
        assert_eq!(
            (t.font_size, t.auto_size, t.style),
            (24.0, Some([10.0, 40.0]), 3)
        );
        assert_eq!(
            (t.horizontal, t.vertical),
            (HorizontalAlignment::Center, VerticalAlignment::Middle)
        );
        assert_eq!(
            (t.wrap, t.overflow, t.margin),
            (false, Overflow::Truncate, [1.0, 2.0, 3.0, 4.0])
        );
        assert!(t.rich_text && t.parse_escapes && t.kerning);

        // TMP 1: one combined alignment; 3D text is perspective unless set.
        let old = obj(
            "MonoBehaviour",
            vec![
                ("m_GameObject", pptr(0, 5)),
                ("m_text", s("x")),
                (
                    "m_fontColor",
                    obj(
                        "ColorRGBA",
                        vec![
                            ("r", fl(1.0)),
                            ("g", fl(0.5)),
                            ("b", fl(0.0)),
                            ("a", fl(1.0)),
                        ],
                    ),
                ),
                ("m_textAlignment", int(1028)),
            ],
        );
        let t = TmpText::from_value(&old).unwrap();
        assert!(!t.ui && !t.orthographic && t.wrap);
        assert_eq!(
            (t.horizontal, t.vertical),
            (HorizontalAlignment::Right, VerticalAlignment::Bottom)
        );
        assert_eq!((t.color, t.font_size), ([255, 128, 0, 255], 36.0));
        assert!(TmpText::from_value(&obj("MonoBehaviour", vec![])).is_err());
    }

    #[test]
    fn rect_geometry_reads_rect_transforms_only() {
        let v2 = |x: f32, y: f32| obj("Vector2f", vec![("x", fl(x)), ("y", fl(y))]);
        let rt = obj(
            "RectTransform",
            vec![
                ("m_AnchorMin", v2(0.0, 0.0)),
                ("m_AnchorMax", v2(1.0, 0.5)),
                ("m_SizeDelta", v2(-10.0, 4.0)),
                ("m_Pivot", v2(0.5, 0.0)),
            ],
        );
        let g = RectGeometry::from_value(&rt).unwrap();
        assert_eq!(
            (g.anchor_max, g.size_delta, g.pivot),
            ([1.0, 0.5], [-10.0, 4.0], [0.5, 0.0])
        );
        assert!(RectGeometry::from_value(&obj("Transform", vec![])).is_none());
    }
}
