//! A synthetic TextMeshPro world in Unity 2022.3 / TMP 3.0 layouts: two TMP font assets over
//! one procedural distance-field atlas, a 3D text and a world-space canvas of UI texts, to test
//! that TMP text is read, laid out and drawn. The `TMP_FontAsset`, `TextMeshPro`,
//! `TextMeshProUGUI`, `RectTransform`, `Canvas` and `CanvasGroup` trees hold the fields these
//! objects set, with TMP's names and types; the reader takes everything else from the
//! defaults.
//!
//! - Font "Strokes SDF": letters (lower case drawn as capitals) and `. , ! ? - : '` as strokes
//!   on a 4 x 6 grid ([`TEXT_FONT_POINT_SIZE`] point glyphs, 6 atlas pixels a grid step),
//!   kerned between A and V; its fallback "Strokes Digits SDF" has the digits and U+25A1 (□).
//!   Both sample one 512 x 512 Alpha8 atlas with a 5 pixel spread.
//! - "Sign": a `TextMeshPro` ([`TEXT_SIGN`]) on a MeshRenderer, 3 m x 0.6 m at
//!   [`TEXT_SIGN_POSITION`], centered, size 2.5, yellow at the top fading to orange at the
//!   bottom (a vertex gradient).
//! - "Canvas": a world-space canvas, 300 x 200 units of 1 cm, centered at
//!   [`TEXT_CANVAS_POSITION`], holding "Title" ([`TEXT_TITLE`], bold, size 30, top centered,
//!   with an outlined and shadowed material and a color tag), "Body" ([`TEXT_BODY`], size 16,
//!   wrapped in a 280 x 110 rect stretched from the canvas, with digits from the fallback font
//!   and one character no font has) and "Footer" ([`TEXT_FOOTER`], auto-sized between 4 and 72
//!   into 280 x 16, under a `CanvasGroup` of alpha 0.5).
//! - "Hidden": a UI text whose component is disabled; "HUD": a UI text on a screen-space
//!   canvas. Neither is drawn in the world.
//! - A floor, a realtime sun, a flat ambient probe, a spawn ([`TEXT_WORLD_SPAWN`]) facing the
//!   texts and a scene descriptor.

use super::{
    box_collider, euler, f, game_object, light_fields, lit_mesh, lit_trees, material_fields, obj,
    pptr, push_quad, renderer_fields, rgba, s, sh_uniform, standard_material, transform,
    transform_q, u, v3, LitTexture, Tree, Writer, L_BOX_COL, L_DESC, L_GO, L_LIGHT, L_MAT, L_MESH,
    L_MF, L_MR, L_RENDER_SETTINGS, L_SHADER, L_TEX, L_TR,
};
use crate::classes::RendererBase;
use crate::serialized::class_id;
use crate::typetree::{TypeTree, ALIGN_BYTES};
use crate::ui::{CLASS_CANVAS, CLASS_CANVAS_GROUP};
use crate::value::Value;

/// The spawn point of [`text_world_bundle`]: `(position, yaw degrees)`, facing the texts.
pub const TEXT_WORLD_SPAWN: ([f32; 3], f32) = ([0.0, 0.0, -4.0], 0.0);
/// The TMP text components, in file order: GameObject name and whether it is drawn.
pub const TEXT_NAMES: [(&str, bool); 6] = [
    ("Sign", true),
    ("Title", true),
    ("Body", true),
    ("Footer", true),
    ("Hidden", false),
    ("HUD", false),
];
/// Text of the "Sign".
pub const TEXT_SIGN: &str = "Hello, World!";
/// Text of the "Title".
pub const TEXT_TITLE: &str = "OpenVRC <color=#FFCC33>Text</color>";
/// Text of the "Body": 63 letters and punctuation marks, the digits from the fallback font, and
/// `&`, which no font has (drawn as □).
pub const TEXT_BODY: &str =
    "The quick brown fox jumps over the lazy dog. Pack my box with five jugs: 0123456789 & more!";
/// Text of the "Footer".
pub const TEXT_FOOTER: &str = "AUTO SIZED TO FIT";
/// Position of the "Sign".
pub const TEXT_SIGN_POSITION: [f32; 3] = [-1.6, 1.4, 1.0];
/// Position of the world-space "Canvas" (its center).
pub const TEXT_CANVAS_POSITION: [f32; 3] = [1.6, 1.5, 1.0];
/// `m_PointSize` of both fonts.
pub const TEXT_FONT_POINT_SIZE: i64 = 48;
/// The atlas's width and height.
pub const TEXT_ATLAS_SIZE: usize = 512;

/// Tree indices after those of [`lit_trees`].
const T_RECT: usize = 16;
const T_CANVAS: usize = 17;
const T_GROUP: usize = 18;
const T_FONT: usize = 19;
const T_TMP: usize = 20;
const T_UGUI: usize = 21;

/// Path ids of the fonts, their materials and the atlas.
const FONT: i64 = 1400;
const DIGITS_FONT: i64 = 1401;
const FACE_MATERIAL: i64 = 1201;
const OUTLINE_MATERIAL: i64 = 1202;
const DIGITS_MATERIAL: i64 = 1203;
const ATLAS: i64 = 1100;

/// Atlas pixels per grid step of the strokes.
const GRID: f32 = 6.0;
/// Half the stroke width, atlas pixels.
const HALF_STROKE: f32 = 2.5;
/// Pen to the grid's left edge, atlas pixels.
const SIDE_BEARING: f32 = 5.0;
/// `m_AtlasPadding`: the spread of the distance field, atlas pixels.
const PADDING: f32 = 5.0;
/// Advance of a glyph and of the space.
const ADVANCE: f32 = 4.0 * GRID + 2.0 * SIDE_BEARING;
const SPACE_ADVANCE: f32 = 16.0;

type Stroke = &'static [[f32; 2]];

const O_RING: Stroke = &[
    [1., 0.],
    [0., 1.],
    [0., 5.],
    [1., 6.],
    [3., 6.],
    [4., 5.],
    [4., 1.],
    [3., 0.],
    [1., 0.],
];
const P_BOWL: Stroke = &[
    [0., 0.],
    [0., 6.],
    [3., 6.],
    [4., 5.],
    [4., 4.],
    [3., 3.],
    [0., 3.],
];

/// The letter and punctuation glyphs: polylines on a 4 x 6 grid, y up from the baseline.
const LETTERS: &[(char, &[Stroke])] = &[
    (
        'A',
        &[
            &[[0., 0.], [0., 4.], [2., 6.], [4., 4.], [4., 0.]],
            &[[0., 3.], [4., 3.]],
        ],
    ),
    (
        'B',
        &[P_BOWL, &[[3., 3.], [4., 2.], [4., 1.], [3., 0.], [0., 0.]]],
    ),
    (
        'C',
        &[&[
            [4., 5.],
            [3., 6.],
            [1., 6.],
            [0., 5.],
            [0., 1.],
            [1., 0.],
            [3., 0.],
            [4., 1.],
        ]],
    ),
    (
        'D',
        &[&[
            [0., 0.],
            [0., 6.],
            [2., 6.],
            [4., 4.],
            [4., 2.],
            [2., 0.],
            [0., 0.],
        ]],
    ),
    (
        'E',
        &[
            &[[4., 6.], [0., 6.], [0., 0.], [4., 0.]],
            &[[0., 3.], [3., 3.]],
        ],
    ),
    (
        'F',
        &[&[[4., 6.], [0., 6.], [0., 0.]], &[[0., 3.], [3., 3.]]],
    ),
    (
        'G',
        &[&[
            [4., 5.],
            [3., 6.],
            [1., 6.],
            [0., 5.],
            [0., 1.],
            [1., 0.],
            [3., 0.],
            [4., 1.],
            [4., 3.],
            [2., 3.],
        ]],
    ),
    (
        'H',
        &[
            &[[0., 0.], [0., 6.]],
            &[[4., 0.], [4., 6.]],
            &[[0., 3.], [4., 3.]],
        ],
    ),
    (
        'I',
        &[
            &[[1., 6.], [3., 6.]],
            &[[2., 6.], [2., 0.]],
            &[[1., 0.], [3., 0.]],
        ],
    ),
    ('J', &[&[[4., 6.], [4., 1.], [3., 0.], [1., 0.], [0., 1.]]]),
    (
        'K',
        &[
            &[[0., 0.], [0., 6.]],
            &[[4., 6.], [0., 2.]],
            &[[1., 3.], [4., 0.]],
        ],
    ),
    ('L', &[&[[0., 6.], [0., 0.], [4., 0.]]]),
    ('M', &[&[[0., 0.], [0., 6.], [2., 3.], [4., 6.], [4., 0.]]]),
    ('N', &[&[[0., 0.], [0., 6.], [4., 0.], [4., 6.]]]),
    ('O', &[O_RING]),
    ('P', &[P_BOWL]),
    ('Q', &[O_RING, &[[2., 2.], [4., 0.]]]),
    ('R', &[P_BOWL, &[[2., 3.], [4., 0.]]]),
    (
        'S',
        &[
            &[
                [4., 5.],
                [3., 6.],
                [1., 6.],
                [0., 5.],
                [0., 4.],
                [1., 3.],
                [3., 3.],
            ],
            &[[3., 3.], [4., 2.], [4., 1.], [3., 0.], [1., 0.], [0., 1.]],
        ],
    ),
    ('T', &[&[[0., 6.], [4., 6.]], &[[2., 6.], [2., 0.]]]),
    (
        'U',
        &[&[[0., 6.], [0., 1.], [1., 0.], [3., 0.], [4., 1.], [4., 6.]]],
    ),
    ('V', &[&[[0., 6.], [2., 0.], [4., 6.]]]),
    ('W', &[&[[0., 6.], [1., 0.], [2., 3.], [3., 0.], [4., 6.]]]),
    ('X', &[&[[0., 0.], [4., 6.]], &[[0., 6.], [4., 0.]]]),
    (
        'Y',
        &[&[[0., 6.], [2., 3.], [4., 6.]], &[[2., 3.], [2., 0.]]],
    ),
    ('Z', &[&[[0., 6.], [4., 6.], [0., 0.], [4., 0.]]]),
    ('.', &[&[[2., 0.], [2., 0.]]]),
    (',', &[&[[2., 0.5], [1.5, -1.]]]),
    ('!', &[&[[2., 6.], [2., 2.]], &[[2., 0.], [2., 0.]]]),
    (
        '?',
        &[
            &[
                [0., 5.],
                [1., 6.],
                [3., 6.],
                [4., 5.],
                [4., 4.],
                [2., 3.],
                [2., 2.],
            ],
            &[[2., 0.], [2., 0.]],
        ],
    ),
    ('-', &[&[[1., 3.], [3., 3.]]]),
    (':', &[&[[2., 4.], [2., 4.]], &[[2., 1.], [2., 1.]]]),
    ('\'', &[&[[2., 6.], [2., 4.5]]]),
];

/// The fallback font's glyphs.
const DIGITS: &[(char, &[Stroke])] = &[
    ('0', &[O_RING, &[[1., 1.], [3., 5.]]]),
    (
        '1',
        &[&[[1., 5.], [2., 6.], [2., 0.]], &[[1., 0.], [3., 0.]]],
    ),
    (
        '2',
        &[&[
            [0., 5.],
            [1., 6.],
            [3., 6.],
            [4., 5.],
            [4., 4.],
            [0., 0.],
            [4., 0.],
        ]],
    ),
    (
        '3',
        &[
            &[[0., 5.], [1., 6.], [3., 6.], [4., 5.], [4., 4.], [3., 3.]],
            &[[3., 3.], [4., 2.], [4., 1.], [3., 0.], [1., 0.], [0., 1.]],
            &[[1., 3.], [3., 3.]],
        ],
    ),
    ('4', &[&[[3., 0.], [3., 6.], [0., 2.], [4., 2.]]]),
    (
        '5',
        &[&[
            [4., 6.],
            [0., 6.],
            [0., 3.],
            [3., 3.],
            [4., 2.],
            [4., 1.],
            [3., 0.],
            [0., 0.],
        ]],
    ),
    (
        '6',
        &[
            &[[4., 5.], [3., 6.], [1., 6.], [0., 5.], [0., 1.], [1., 0.]],
            &[[1., 0.], [3., 0.], [4., 1.], [4., 2.], [3., 3.], [0., 3.]],
        ],
    ),
    ('7', &[&[[0., 6.], [4., 6.], [1., 0.]]]),
    (
        '8',
        &[
            &[
                [1., 3.],
                [0., 4.],
                [0., 5.],
                [1., 6.],
                [3., 6.],
                [4., 5.],
                [4., 4.],
                [3., 3.],
                [1., 3.],
            ],
            &[
                [1., 3.],
                [0., 2.],
                [0., 1.],
                [1., 0.],
                [3., 0.],
                [4., 1.],
                [4., 2.],
                [3., 3.],
            ],
        ],
    ),
    (
        '9',
        &[
            &[[4., 3.], [1., 3.], [0., 4.], [0., 5.], [1., 6.], [3., 6.]],
            &[[3., 6.], [4., 5.], [4., 1.], [3., 0.], [1., 0.], [0., 1.]],
        ],
    ),
    (
        '\u{25A1}',
        &[&[[0., 0.], [0., 6.], [4., 6.], [4., 0.], [0., 0.]]],
    ),
];

/// One glyph of the atlas: its `Glyph` fields.
struct AtlasGlyph {
    index: u32,
    unicode: char,
    /// `m_Width`, `m_Height`, `m_HorizontalBearingX`, `m_HorizontalBearingY`.
    metrics: [f32; 4],
    /// `m_GlyphRect`: x, y (rows from the atlas's first), width, height.
    rect: [i64; 4],
}

/// Distance from `p` to the segment `a`-`b`.
fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (ab, ap) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = [ap[0] - ab[0] * t, ap[1] - ab[1] * t];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

/// The atlas (Alpha8 rows from the first, TMP's distance field: 0.5 on the stroke's edge,
/// falling by 0.5 over [`PADDING`] pixels outwards) and its glyphs: the letters (indices from
/// 1), then the digits.
fn atlas() -> (Vec<u8>, Vec<AtlasGlyph>) {
    let size = TEXT_ATLAS_SIZE;
    let mut data = vec![0u8; size * size];
    let mut glyphs = Vec::new();
    let (mut cell_x, mut cell_y, mut row_height) = (0usize, 0usize, 0usize);
    for (k, &(unicode, strokes)) in LETTERS.iter().chain(DIGITS).enumerate() {
        let points = strokes.iter().flat_map(|s| s.iter());
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in points {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        // The inked box, in pixels from the pen on the baseline.
        let x0 = SIDE_BEARING + lo[0] * GRID - HALF_STROKE;
        let y0 = lo[1] * GRID - HALF_STROKE;
        let (w, h) = (
            (hi[0] - lo[0]) * GRID + 2.0 * HALF_STROKE,
            (hi[1] - lo[1]) * GRID + 2.0 * HALF_STROKE,
        );
        let pad = PADDING as usize;
        let (cell_w, cell_h) = (w.ceil() as usize + 2 * pad, h.ceil() as usize + 2 * pad);
        if cell_x + cell_w > size {
            (cell_x, cell_y, row_height) = (0, cell_y + row_height, 0);
        }
        let rect = [
            cell_x + pad,
            cell_y + pad,
            w.ceil() as usize,
            h.ceil() as usize,
        ];
        for ty in cell_y..cell_y + cell_h {
            for tx in cell_x..cell_x + cell_w {
                let p = [
                    x0 + (tx as f32 - rect[0] as f32) + 0.5,
                    y0 + (ty as f32 - rect[1] as f32) + 0.5,
                ];
                let d = strokes
                    .iter()
                    .flat_map(|s| {
                        s.windows(2)
                            .map(|w| (w[0], w[1]))
                            .chain(s.first().map(|&a| (a, a)))
                    })
                    .map(|(a, b)| {
                        let at = |q: [f32; 2]| [SIDE_BEARING + q[0] * GRID, q[1] * GRID];
                        segment_distance(p, at(a), at(b))
                    })
                    .fold(f32::INFINITY, f32::min);
                let alpha = (0.5 - (d - HALF_STROKE) / (2.0 * PADDING)).clamp(0.0, 1.0);
                data[ty * size + tx] = (alpha * 255.0).round() as u8;
            }
        }
        glyphs.push(AtlasGlyph {
            index: k as u32 + 1,
            unicode,
            metrics: [w, h, x0, y0 + h],
            rect: rect.map(|x| x as i64),
        });
        cell_x += cell_w;
        row_height = row_height.max(cell_h);
    }
    (data, glyphs)
}

/// `TMP_FontAsset` (a MonoBehaviour): the fields the reader takes, in TMP 3.0's order.
fn font_tree() -> TypeTree {
    let mut t = Tree::default();
    t.n(0, "MonoBehaviour", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_Script")
        .string(1, "m_Name")
        .n(1, "int", "hashCode", 4, 0)
        .pptr(1, "material")
        .n(1, "int", "materialHashCode", 4, 0)
        .string(1, "m_Version")
        .n(1, "int", "m_AtlasPopulationMode", 4, 0)
        .n(1, "FaceInfo", "m_FaceInfo", -1, 0)
        .n(2, "int", "m_FaceIndex", 4, 0)
        .string(2, "m_FamilyName")
        .string(2, "m_StyleName")
        .n(2, "int", "m_PointSize", 4, 0)
        .n(2, "float", "m_Scale", 4, 0)
        .n(2, "int", "m_UnitsPerEM", 4, 0);
    for name in [
        "m_LineHeight",
        "m_AscentLine",
        "m_CapLine",
        "m_MeanLine",
        "m_Baseline",
        "m_DescentLine",
        "m_SuperscriptOffset",
        "m_SuperscriptSize",
        "m_SubscriptOffset",
        "m_SubscriptSize",
        "m_UnderlineOffset",
        "m_UnderlineThickness",
        "m_StrikethroughOffset",
        "m_StrikethroughThickness",
        "m_TabWidth",
    ] {
        t.n(2, "float", name, 4, 0);
    }
    t.vector(1, "m_GlyphTable")
        .n(3, "Glyph", "data", 52, 0)
        .n(4, "unsigned int", "m_Index", 4, 0)
        .n(4, "GlyphMetrics", "m_Metrics", 20, 0)
        .n(5, "float", "m_Width", 4, 0)
        .n(5, "float", "m_Height", 4, 0)
        .n(5, "float", "m_HorizontalBearingX", 4, 0)
        .n(5, "float", "m_HorizontalBearingY", 4, 0)
        .n(5, "float", "m_HorizontalAdvance", 4, 0)
        .n(4, "GlyphRect", "m_GlyphRect", 16, 0)
        .n(5, "int", "m_X", 4, 0)
        .n(5, "int", "m_Y", 4, 0)
        .n(5, "int", "m_Width", 4, 0)
        .n(5, "int", "m_Height", 4, 0)
        .n(4, "float", "m_Scale", 4, 0)
        .n(4, "int", "m_AtlasIndex", 4, 0)
        .n(4, "int", "m_ClassDefinitionType", 4, 0)
        .vector(1, "m_CharacterTable")
        .n(3, "TMP_Character", "data", 16, 0)
        .n(4, "int", "m_ElementType", 4, 0)
        .n(4, "unsigned int", "m_Unicode", 4, 0)
        .n(4, "unsigned int", "m_GlyphIndex", 4, 0)
        .n(4, "float", "m_Scale", 4, 0)
        .vector(1, "m_AtlasTextures")
        .pptr(3, "data")
        .n(1, "int", "m_AtlasTextureIndex", 4, 0)
        .n(1, "int", "m_AtlasWidth", 4, 0)
        .n(1, "int", "m_AtlasHeight", 4, 0)
        .n(1, "int", "m_AtlasPadding", 4, 0)
        .n(1, "int", "m_AtlasRenderMode", 4, 0)
        .n(1, "TMP_FontFeatureTable", "m_FontFeatureTable", -1, 0)
        .vector(2, "m_GlyphPairAdjustmentRecords")
        .n(4, "TMP_GlyphPairAdjustmentRecord", "data", 44, 0);
    for record in ["m_FirstAdjustmentRecord", "m_SecondAdjustmentRecord"] {
        t.n(5, "TMP_GlyphAdjustmentRecord", record, 20, 0)
            .n(6, "unsigned int", "m_GlyphIndex", 4, 0)
            .n(6, "TMP_GlyphValueRecord", "m_GlyphValueRecord", 16, 0)
            .n(7, "float", "m_XPlacement", 4, 0)
            .n(7, "float", "m_YPlacement", 4, 0)
            .n(7, "float", "m_XAdvance", 4, 0)
            .n(7, "float", "m_YAdvance", 4, 0);
    }
    t.n(5, "int", "m_FeatureLookupFlags", 4, 0)
        .vector(1, "m_FallbackFontAssetTable")
        .pptr(3, "data")
        .n(1, "float", "normalStyle", 4, 0)
        .n(1, "float", "normalSpacingOffset", 4, 0)
        .n(1, "float", "boldStyle", 4, 0)
        .n(1, "float", "boldSpacing", 4, 0)
        .n(1, "UInt8", "italicStyle", 1, 0)
        .n(1, "UInt8", "tabSize", 1, ALIGN_BYTES);
    t.tree()
}

/// `TextMeshPro` (3D) or `TextMeshProUGUI` (`ui`): the fields the reader takes, in TMP 3.0's
/// order.
fn text_tree(ui: bool) -> TypeTree {
    let mut t = Tree::default();
    t.n(0, "MonoBehaviour", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .pptr(1, "m_Script")
        .string(1, "m_Name");
    if ui {
        t.pptr(1, "m_Material")
            .color(1, "m_Color")
            .n(1, "bool", "m_RaycastTarget", 1, ALIGN_BYTES)
            .vec4f(1, "m_RaycastPadding")
            .n(1, "bool", "m_Maskable", 1, ALIGN_BYTES);
    }
    t.string(1, "m_text")
        .n(1, "bool", "m_isRightToLeft", 1, ALIGN_BYTES)
        .pptr(1, "m_fontAsset")
        .pptr(1, "m_sharedMaterial")
        .n(1, "ColorRGBA", "m_fontColor32", 4, 0)
        .n(2, "unsigned int", "rgba", 4, 0)
        .color(1, "m_fontColor")
        .n(1, "bool", "m_enableVertexGradient", 1, ALIGN_BYTES)
        .n(1, "int", "m_colorMode", 4, 0)
        .n(1, "VertexGradient", "m_fontColorGradient", 64, 0)
        .color(2, "topLeft")
        .color(2, "topRight")
        .color(2, "bottomLeft")
        .color(2, "bottomRight")
        .pptr(1, "m_fontColorGradientPreset")
        .n(1, "bool", "m_overrideHtmlColors", 1, ALIGN_BYTES)
        .n(1, "float", "m_fontSize", 4, 0)
        .n(1, "float", "m_fontSizeBase", 4, 0)
        .n(1, "int", "m_fontWeight", 4, 0)
        .n(1, "bool", "m_enableAutoSizing", 1, ALIGN_BYTES)
        .n(1, "float", "m_fontSizeMin", 4, 0)
        .n(1, "float", "m_fontSizeMax", 4, 0)
        .n(1, "int", "m_fontStyle", 4, 0)
        .n(1, "int", "m_HorizontalAlignment", 4, 0)
        .n(1, "int", "m_VerticalAlignment", 4, 0)
        .n(1, "int", "m_textAlignment", 4, 0)
        .n(1, "float", "m_characterSpacing", 4, 0)
        .n(1, "float", "m_wordSpacing", 4, 0)
        .n(1, "float", "m_lineSpacing", 4, 0)
        .n(1, "float", "m_lineSpacingMax", 4, 0)
        .n(1, "float", "m_paragraphSpacing", 4, 0)
        .n(1, "float", "m_charWidthMaxAdj", 4, 0)
        .n(1, "bool", "m_enableWordWrapping", 1, ALIGN_BYTES)
        .n(1, "float", "m_wordWrappingRatios", 4, 0)
        .n(1, "int", "m_overflowMode", 4, 0)
        .n(1, "bool", "m_enableKerning", 1, 0)
        .n(1, "bool", "m_enableExtraPadding", 1, 0)
        .n(1, "bool", "checkPaddingRequired", 1, 0)
        .n(1, "bool", "m_isRichText", 1, 0)
        .n(1, "bool", "m_parseCtrlCharacters", 1, 0)
        .n(1, "bool", "m_isOrthographic", 1, ALIGN_BYTES)
        .n(1, "int", "m_pageToDisplay", 4, 0)
        .vec4f(1, "m_margin")
        .n(1, "int", "m_firstVisibleCharacter", 4, 0)
        .n(1, "int", "m_maxVisibleCharacters", 4, 0)
        .n(1, "int", "m_maxVisibleLines", 4, 0);
    t.tree()
}

/// `RectTransform`, `Canvas` and `CanvasGroup` in Unity 2022.3's order.
fn ui_trees() -> [TypeTree; 3] {
    let mut rect = Tree::default();
    rect.n(0, "RectTransform", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .floats(1, "Quaternionf", "m_LocalRotation", &["x", "y", "z", "w"])
        .vec3f(1, "m_LocalPosition")
        .vec3f(1, "m_LocalScale")
        .vector(1, "m_Children")
        .pptr(3, "data")
        .pptr(1, "m_Father");
    for name in [
        "m_AnchorMin",
        "m_AnchorMax",
        "m_AnchoredPosition",
        "m_SizeDelta",
        "m_Pivot",
    ] {
        rect.floats(1, "Vector2f", name, &["x", "y"]);
    }
    let mut canvas = Tree::default();
    canvas
        .n(0, "Canvas", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .n(1, "int", "m_RenderMode", 4, 0)
        .pptr(1, "m_Camera")
        .n(1, "float", "m_PlaneDistance", 4, 0)
        .n(1, "bool", "m_PixelPerfect", 1, 0)
        .n(1, "bool", "m_ReceivesEvents", 1, 0)
        .n(1, "bool", "m_OverrideSorting", 1, 0)
        .n(1, "bool", "m_OverridePixelPerfect", 1, ALIGN_BYTES)
        .n(1, "float", "m_SortingBucketNormalizedSize", 4, 0)
        .n(1, "bool", "m_VertexColorAlwaysGammaSpace", 1, ALIGN_BYTES)
        .n(1, "int", "m_AdditionalShaderChannelsFlag", 4, 0)
        .n(
            1,
            "bool",
            "m_UpdateRectTransformForStandalone",
            1,
            ALIGN_BYTES,
        )
        .n(1, "int", "m_SortingLayerID", 4, 0)
        .n(1, "SInt16", "m_SortingOrder", 2, 0)
        .n(1, "SInt8", "m_TargetDisplay", 1, ALIGN_BYTES);
    let mut group = Tree::default();
    group
        .n(0, "CanvasGroup", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "UInt8", "m_Enabled", 1, ALIGN_BYTES)
        .n(1, "float", "m_Alpha", 4, 0)
        .n(1, "bool", "m_Interactable", 1, 0)
        .n(1, "bool", "m_BlocksRaycasts", 1, 0)
        .n(1, "bool", "m_IgnoreParentGroups", 1, ALIGN_BYTES);
    [rect.tree(), canvas.tree(), group.tree()]
}

fn vec2(x: f32, y: f32) -> Value {
    super::obj("Vector2f", vec![("x", f(x)), ("y", f(y))])
}

/// A RectTransform's layout in its parent's rect.
struct RectLayout {
    /// `m_AnchorMin` and `m_AnchorMax`: x min, y min, x max, y max.
    anchors: [f32; 4],
    size_delta: [f32; 2],
    pivot: [f32; 2],
}

/// The canvas's size.
const CANVAS_SIZE: [f32; 2] = [300.0, 200.0];

/// A RectTransform on `go` at `position` (its pivot, in the parent's space), scaled evenly by
/// `scale`, laid out by `layout` in a parent of `parent_size` (with its pivot centered; zero
/// for a root).
fn rect_fields(
    go: i64,
    position: [f32; 3],
    scale: f32,
    layout: RectLayout,
    parent_size: [f32; 2],
    children: &[i64],
    father: i64,
) -> Vec<(&'static str, Value)> {
    let RectLayout {
        anchors,
        size_delta,
        pivot,
    } = layout;
    // The anchored position is the pivot's offset from the anchors' reference point.
    let reference = |axis: usize| {
        let (lo, hi) = (anchors[axis], anchors[axis + 2]);
        (lo + (hi - lo) * pivot[axis] - 0.5) * parent_size[axis]
    };
    let anchored = [position[0] - reference(0), position[1] - reference(1)];
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_LocalRotation", super::yaw(0.0)),
        ("m_LocalPosition", v3(position)),
        ("m_LocalScale", v3([scale; 3])),
        (
            "m_Children",
            Value::Array(children.iter().map(|c| pptr(0, *c)).collect()),
        ),
        ("m_Father", pptr(0, father)),
        ("m_AnchorMin", vec2(anchors[0], anchors[1])),
        ("m_AnchorMax", vec2(anchors[2], anchors[3])),
        ("m_AnchoredPosition", vec2(anchored[0], anchored[1])),
        ("m_SizeDelta", vec2(size_delta[0], size_delta[1])),
        ("m_Pivot", vec2(pivot[0], pivot[1])),
    ]
}

/// `HorizontalAlignmentOptions` and `VerticalAlignmentOptions` values.
const LEFT: i64 = 1;
const CENTER: i64 = 2;
const TOP: i64 = 256;
const MIDDLE: i64 = 512;

/// A TMP text on `go` with `text`, drawn with `material` at `size`, aligned `horizontal` and
/// `vertical`; white, wrapping, kerned, rich text, every character and line visible.
fn text_fields(
    go: i64,
    text: &str,
    material: i64,
    size: f32,
    horizontal: i64,
    vertical: i64,
) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", u(1)),
        ("m_text", s(text)),
        ("m_fontAsset", pptr(0, FONT)),
        ("m_sharedMaterial", pptr(0, material)),
        ("m_fontColor32.rgba", u(u64::from(u32::MAX))),
        ("m_fontColor", rgba([1.0; 4])),
        ("m_fontSize", f(size)),
        ("m_fontSizeBase", f(size)),
        ("m_fontWeight", Value::Int(400)),
        ("m_fontSizeMin", f(18.0)),
        ("m_fontSizeMax", f(72.0)),
        ("m_HorizontalAlignment", Value::Int(horizontal)),
        ("m_VerticalAlignment", Value::Int(vertical)),
        ("m_textAlignment", Value::Int(65535)),
        ("m_enableWordWrapping", Value::Bool(true)),
        ("m_wordWrappingRatios", f(0.4)),
        ("m_enableKerning", Value::Bool(true)),
        ("m_isRichText", Value::Bool(true)),
        ("m_parseCtrlCharacters", Value::Bool(true)),
        ("m_pageToDisplay", Value::Int(1)),
        ("m_maxVisibleCharacters", Value::Int(99_999)),
        ("m_maxVisibleLines", Value::Int(99_999)),
    ]
}

/// [`text_fields`] of a `TextMeshProUGUI`.
fn ui_text_fields(
    go: i64,
    text: &str,
    material: i64,
    size: f32,
    horizontal: i64,
    vertical: i64,
) -> Vec<(&'static str, Value)> {
    let mut fields = text_fields(go, text, material, size, horizontal, vertical);
    let raycast = [
        ("m_RaycastTarget", Value::Bool(true)),
        ("m_Maskable", Value::Bool(true)),
    ];
    fields.push(("m_Color", rgba([1.0; 4])));
    fields.extend(raycast);
    fields
}

/// A canvas on `go` in `render_mode` (0: screen-space overlay, 2: world space).
fn canvas_fields(go: i64, render_mode: i64) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", u(1)),
        ("m_RenderMode", Value::Int(render_mode)),
    ]
}

/// A font asset `name` drawn with `material` over the atlas: `glyphs` and their characters
/// (letters also for their lower case), the space, `kerning` pairs (by character) and
/// `fallbacks`.
fn font_fields(
    name: &str,
    material: i64,
    glyphs: &[&AtlasGlyph],
    kerning: &[(char, char, f32)],
    fallbacks: &[i64],
) -> Vec<(&'static str, Value)> {
    let space = 1000;
    let glyph = |index: u32, metrics: [f32; 4], advance: f32, rect: [i64; 4]| {
        let m = [
            "m_Width",
            "m_Height",
            "m_HorizontalBearingX",
            "m_HorizontalBearingY",
        ];
        let mut metric_fields: Vec<(&str, Value)> =
            m.iter().zip(metrics).map(|(n, x)| (*n, f(x))).collect();
        metric_fields.push(("m_HorizontalAdvance", f(advance)));
        let r = ["m_X", "m_Y", "m_Width", "m_Height"];
        obj(
            "Glyph",
            vec![
                ("m_Index", u(index.into())),
                ("m_Metrics", obj("GlyphMetrics", metric_fields)),
                (
                    "m_GlyphRect",
                    obj(
                        "GlyphRect",
                        r.iter()
                            .zip(rect)
                            .map(|(n, x)| (*n, Value::Int(x)))
                            .collect(),
                    ),
                ),
                ("m_Scale", f(1.0)),
                ("m_AtlasIndex", Value::Int(0)),
                ("m_ClassDefinitionType", Value::Int(0)),
            ],
        )
    };
    let character = |unicode: char, index: u32| {
        obj(
            "TMP_Character",
            vec![
                ("m_ElementType", Value::Int(1)),
                ("m_Unicode", u(u64::from(u32::from(unicode)))),
                ("m_GlyphIndex", u(index.into())),
                ("m_Scale", f(1.0)),
            ],
        )
    };
    let mut glyph_table: Vec<Value> = glyphs
        .iter()
        .map(|g| glyph(g.index, g.metrics, ADVANCE, g.rect))
        .collect();
    glyph_table.push(glyph(space, [0.0; 4], SPACE_ADVANCE, [0; 4]));
    let mut characters = vec![character(' ', space)];
    for g in glyphs {
        characters.push(character(g.unicode, g.index));
        if g.unicode.is_ascii_uppercase() {
            characters.push(character(g.unicode.to_ascii_lowercase(), g.index));
        }
    }
    let index_of = |c: char| {
        glyphs
            .iter()
            .find(|g| g.unicode == c)
            .map_or(0, |g| g.index)
    };
    let record = |index: u32, advance: f32| {
        let values = ["m_XPlacement", "m_YPlacement", "m_XAdvance", "m_YAdvance"];
        let fields = values
            .iter()
            .map(|n| (*n, f(if *n == "m_XAdvance" { advance } else { 0.0 })));
        let value = obj("TMP_GlyphValueRecord", fields.collect());
        obj(
            "TMP_GlyphAdjustmentRecord",
            vec![
                ("m_GlyphIndex", u(index.into())),
                ("m_GlyphValueRecord", value),
            ],
        )
    };
    let pairs = kerning
        .iter()
        .map(|&(a, b, advance)| {
            obj(
                "TMP_GlyphPairAdjustmentRecord",
                vec![
                    ("m_FirstAdjustmentRecord", record(index_of(a), advance)),
                    ("m_SecondAdjustmentRecord", record(index_of(b), 0.0)),
                    ("m_FeatureLookupFlags", Value::Int(0)),
                ],
            )
        })
        .collect();
    let size = TEXT_ATLAS_SIZE as i64;
    vec![
        ("m_Enabled", u(1)),
        ("m_Name", s(name)),
        ("material", pptr(0, material)),
        ("m_Version", s("1.1.0")),
        ("m_FaceInfo.m_FamilyName", s("Strokes")),
        ("m_FaceInfo.m_StyleName", s("Regular")),
        ("m_FaceInfo.m_PointSize", Value::Int(TEXT_FONT_POINT_SIZE)),
        ("m_FaceInfo.m_Scale", f(1.0)),
        ("m_FaceInfo.m_UnitsPerEM", Value::Int(1000)),
        ("m_FaceInfo.m_LineHeight", f(58.0)),
        ("m_FaceInfo.m_AscentLine", f(44.0)),
        ("m_FaceInfo.m_CapLine", f(36.0)),
        ("m_FaceInfo.m_MeanLine", f(24.0)),
        ("m_FaceInfo.m_DescentLine", f(-12.0)),
        ("m_FaceInfo.m_SuperscriptOffset", f(24.0)),
        ("m_FaceInfo.m_SuperscriptSize", f(0.5)),
        ("m_FaceInfo.m_SubscriptOffset", f(-6.0)),
        ("m_FaceInfo.m_SubscriptSize", f(0.5)),
        ("m_FaceInfo.m_UnderlineOffset", f(-6.0)),
        ("m_FaceInfo.m_UnderlineThickness", f(3.0)),
        ("m_FaceInfo.m_StrikethroughOffset", f(12.0)),
        ("m_FaceInfo.m_StrikethroughThickness", f(3.0)),
        ("m_FaceInfo.m_TabWidth", f(SPACE_ADVANCE)),
        ("m_GlyphTable", Value::Array(glyph_table)),
        ("m_CharacterTable", Value::Array(characters)),
        ("m_AtlasTextures", Value::Array(vec![pptr(0, ATLAS)])),
        ("m_AtlasWidth", Value::Int(size)),
        ("m_AtlasHeight", Value::Int(size)),
        ("m_AtlasPadding", Value::Int(PADDING as i64)),
        ("m_AtlasRenderMode", Value::Int(4165)),
        (
            "m_FontFeatureTable.m_GlyphPairAdjustmentRecords",
            Value::Array(pairs),
        ),
        (
            "m_FallbackFontAssetTable",
            Value::Array(fallbacks.iter().map(|p| pptr(0, *p)).collect()),
        ),
        ("normalStyle", f(0.0)),
        ("normalSpacingOffset", f(0.0)),
        ("boldStyle", f(0.75)),
        ("boldSpacing", f(7.0)),
        ("italicStyle", u(35)),
        ("tabSize", u(10)),
    ]
}

/// A `TextMeshPro/Distance Field` material over the atlas with `keywords`: TMP's defaults (a
/// white face) with `floats` and `colors` in place of theirs.
fn text_material(
    name: &str,
    keywords: &[&str],
    floats: &[(&str, f32)],
    colors: &[(&str, [f32; 4])],
) -> Vec<(&'static str, Value)> {
    let mut all_floats: Vec<(&str, f32)> = vec![
        ("_GradientScale", PADDING + 1.0),
        ("_TextureWidth", TEXT_ATLAS_SIZE as f32),
        ("_TextureHeight", TEXT_ATLAS_SIZE as f32),
        ("_WeightNormal", 0.0),
        ("_WeightBold", 0.5),
        ("_FaceDilate", 0.0),
        ("_OutlineWidth", 0.0),
        ("_OutlineSoftness", 0.0),
        ("_UnderlayOffsetX", 0.0),
        ("_UnderlayOffsetY", 0.0),
        ("_UnderlayDilate", 0.0),
        ("_UnderlaySoftness", 0.0),
        ("_ScaleRatioA", 0.833_333_3),
        ("_ScaleRatioB", 0.729_166_7),
        ("_ScaleRatioC", 0.729_166_7),
        ("_Sharpness", 0.0),
        ("_PerspectiveFilter", 0.875),
        ("_ScaleX", 1.0),
        ("_ScaleY", 1.0),
        ("_CullMode", 0.0),
    ];
    for &(n, x) in floats {
        match all_floats.iter_mut().find(|(k, _)| *k == n) {
            Some(slot) => slot.1 = x,
            None => all_floats.push((n, x)),
        }
    }
    let mut all_colors: Vec<(&str, [f32; 4])> = vec![
        ("_FaceColor", [1.0; 4]),
        ("_OutlineColor", [0.0, 0.0, 0.0, 1.0]),
        ("_UnderlayColor", [0.0, 0.0, 0.0, 0.5]),
    ];
    for &(n, c) in colors {
        if let Some(slot) = all_colors.iter_mut().find(|(k, _)| *k == n) {
            slot.1 = c;
        }
    }
    material_fields(
        name,
        1001,
        keywords,
        4,
        &[("_MainTex", ATLAS)],
        &all_floats,
        &all_colors,
    )
}

/// A world of TextMeshPro texts (see the module docs).
pub fn text_world_bundle() -> Vec<u8> {
    let mut trees = lit_trees();
    let [rect, canvas, group] = ui_trees();
    trees.extend([
        (class_id::RECT_TRANSFORM, rect),
        (CLASS_CANVAS, canvas),
        (CLASS_CANVAS_GROUP, group),
        (class_id::MONO_BEHAVIOUR, font_tree()),
        (class_id::MONO_BEHAVIOUR, text_tree(false)),
        (class_id::MONO_BEHAVIOUR, text_tree(true)),
    ]);
    let mut w = Writer {
        trees,
        objects: Vec::new(),
    };

    // The floor (base, +1 Transform, +2 MeshFilter, +3 MeshRenderer, +4 BoxCollider).
    w.put(10, L_GO, &game_object("Floor", &[11, 12, 13, 14]));
    w.put(11, L_TR, &transform(10, [0.0; 3], 0.0, [1.0; 3], &[], 0));
    w.put(
        12,
        L_MF,
        &obj(
            "MeshFilter",
            vec![("m_GameObject", pptr(0, 10)), ("m_Mesh", pptr(0, 1300))],
        ),
    );
    w.put_fields(
        13,
        L_MR,
        renderer_fields(10, 1200, RendererBase::LIGHTMAP_NONE, [1.0, 1.0, 0.0, 0.0]),
    );
    w.put(
        14,
        L_BOX_COL,
        &box_collider(10, true, [12.0, 0.1, 12.0], [0.0, -0.05, 0.0]),
    );
    let (mut verts, mut idx) = (Vec::new(), Vec::new());
    let corners = [
        [-6.0, 0.0, -6.0],
        [-6.0, 0.0, 6.0],
        [6.0, 0.0, 6.0],
        [6.0, 0.0, -6.0],
    ];
    push_quad([0.0, 1.0, 0.0], corners, &mut verts, &mut idx);
    w.put(1300, L_MESH, &lit_mesh("Floor", &verts, &idx, true));

    // Shaders, the atlas, materials and fonts.
    for (id, name) in [(1000, "Standard"), (1001, "TextMeshPro/Distance Field")] {
        w.put_fields(id, L_SHADER, vec![("m_ParsedForm.m_Name", s(name))]);
    }
    let floor = [("_Glossiness", 0.2), ("_Metallic", 0.0)];
    let floor = standard_material(
        "Floor",
        &[],
        4,
        &[],
        &floor,
        [0.3, 0.3, 0.33, 1.0],
        [0.0, 0.0, 0.0, 1.0],
    );
    w.put_fields(1200, L_MAT, floor);
    let (data, glyphs) = atlas();
    let size = TEXT_ATLAS_SIZE as i64;
    // Alpha8, linear, clamped, one mip.
    let texture = LitTexture {
        name: "Strokes SDF Atlas",
        size,
        format: 1,
        mips: 1,
        images: 1,
        color_space: 0,
        wrap: 1,
        data,
    };
    w.put_fields(ATLAS, L_TEX, texture.fields());
    w.put_fields(
        FACE_MATERIAL,
        L_MAT,
        text_material("Strokes SDF Material", &[], &[], &[]),
    );
    let outline = text_material(
        "Strokes SDF - Outline",
        &["OUTLINE_ON", "UNDERLAY_ON"],
        &[
            ("_FaceDilate", 0.1),
            ("_OutlineWidth", 0.2),
            ("_UnderlayOffsetX", 0.6),
            ("_UnderlayOffsetY", -0.6),
            ("_UnderlaySoftness", 0.3),
            ("_ScaleRatioC", 0.645_833_3),
        ],
        &[
            ("_OutlineColor", [0.15, 0.05, 0.35, 1.0]),
            ("_UnderlayColor", [0.0, 0.0, 0.0, 0.6]),
        ],
    );
    w.put_fields(OUTLINE_MATERIAL, L_MAT, outline);
    w.put_fields(
        DIGITS_MATERIAL,
        L_MAT,
        text_material("Strokes Digits SDF Material", &[], &[], &[]),
    );
    let in_fallback = |g: &&AtlasGlyph| DIGITS.iter().any(|(c, _)| *c == g.unicode);
    let letters: Vec<&AtlasGlyph> = glyphs.iter().filter(|g| !in_fallback(g)).collect();
    let digits: Vec<&AtlasGlyph> = glyphs.iter().filter(in_fallback).collect();
    let kerning = [('A', 'V', -4.0), ('V', 'A', -4.0)];
    w.put_fields(
        FONT,
        T_FONT,
        font_fields(
            "Strokes SDF",
            FACE_MATERIAL,
            &letters,
            &kerning,
            &[DIGITS_FONT],
        ),
    );
    w.put_fields(
        DIGITS_FONT,
        T_FONT,
        font_fields("Strokes Digits SDF", DIGITS_MATERIAL, &digits, &[], &[]),
    );

    // The sign: a 3D text (base, +1 RectTransform, +2 MeshFilter without a mesh, +3
    // MeshRenderer, +4 TextMeshPro).
    w.put(20, L_GO, &game_object("Sign", &[21, 22, 23, 24]));
    let layout = RectLayout {
        anchors: [0.5; 4],
        size_delta: [3.0, 0.6],
        pivot: [0.5; 2],
    };
    w.put_fields(
        21,
        T_RECT,
        rect_fields(20, TEXT_SIGN_POSITION, 1.0, layout, [0.0; 2], &[], 0),
    );
    w.put(
        22,
        L_MF,
        &obj(
            "MeshFilter",
            vec![("m_GameObject", pptr(0, 20)), ("m_Mesh", pptr(0, 0))],
        ),
    );
    w.put_fields(
        23,
        L_MR,
        renderer_fields(
            20,
            FACE_MATERIAL,
            RendererBase::LIGHTMAP_NONE,
            [1.0, 1.0, 0.0, 0.0],
        ),
    );
    let mut sign = text_fields(20, TEXT_SIGN, FACE_MATERIAL, 2.5, CENTER, MIDDLE);
    let (yellow, orange) = ([1.0, 0.9, 0.2, 1.0], [1.0, 0.45, 0.1, 1.0]);
    sign.extend([
        ("m_enableVertexGradient", Value::Bool(true)),
        ("m_fontColorGradient.topLeft", rgba(yellow)),
        ("m_fontColorGradient.topRight", rgba(yellow)),
        ("m_fontColorGradient.bottomLeft", rgba(orange)),
        ("m_fontColorGradient.bottomRight", rgba(orange)),
    ]);
    w.put_fields(24, T_TMP, sign);

    // The world-space canvas (base, +1 RectTransform, +2 Canvas): 300 x 200 units of 1 cm.
    w.put(30, L_GO, &game_object("Canvas", &[31, 32]));
    let children = [41, 45, 49, 53];
    let layout = RectLayout {
        anchors: [0.0; 4],
        size_delta: CANVAS_SIZE,
        pivot: [0.5; 2],
    };
    w.put_fields(
        31,
        T_RECT,
        rect_fields(
            30,
            TEXT_CANVAS_POSITION,
            0.01,
            layout,
            [0.0; 2],
            &children,
            0,
        ),
    );
    w.put_fields(32, T_CANVAS, canvas_fields(30, 2));
    // Title: top centered, 280 x 60 hanging 10 below the canvas's top edge.
    w.put(40, L_GO, &game_object("Title", &[41, 42]));
    let layout = RectLayout {
        anchors: [0.5, 1.0, 0.5, 1.0],
        size_delta: [280.0, 60.0],
        pivot: [0.5, 1.0],
    };
    w.put_fields(
        41,
        T_RECT,
        rect_fields(40, [0.0, 90.0, 0.0], 1.0, layout, CANVAS_SIZE, &[], 31),
    );
    let mut title = ui_text_fields(40, TEXT_TITLE, OUTLINE_MATERIAL, 30.0, CENTER, TOP);
    title.push(("m_fontStyle", Value::Int(1)));
    w.put_fields(42, T_UGUI, title);
    // Body: stretched over the canvas less 20 x 90, its center 25 below the canvas's.
    w.put(44, L_GO, &game_object("Body", &[45, 46]));
    let layout = RectLayout {
        anchors: [0.0, 0.0, 1.0, 1.0],
        size_delta: [-20.0, -90.0],
        pivot: [0.5; 2],
    };
    w.put_fields(
        45,
        T_RECT,
        rect_fields(44, [0.0, -25.0, 0.0], 1.0, layout, CANVAS_SIZE, &[], 31),
    );
    w.put_fields(
        46,
        T_UGUI,
        ui_text_fields(44, TEXT_BODY, FACE_MATERIAL, 16.0, LEFT, TOP),
    );
    // Footer: auto-sized into 280 x 16 at the bottom, faded by a canvas group.
    w.put(48, L_GO, &game_object("Footer", &[49, 50, 51]));
    let layout = RectLayout {
        anchors: [0.5, 0.0, 0.5, 0.0],
        size_delta: [280.0, 16.0],
        pivot: [0.5, 0.0],
    };
    w.put_fields(
        49,
        T_RECT,
        rect_fields(48, [0.0, -94.0, 0.0], 1.0, layout, CANVAS_SIZE, &[], 31),
    );
    let mut footer = ui_text_fields(48, TEXT_FOOTER, FACE_MATERIAL, 36.0, CENTER, MIDDLE);
    footer.extend([
        ("m_enableAutoSizing", Value::Bool(true)),
        ("m_fontSizeMin", f(4.0)),
    ]);
    w.put_fields(50, T_UGUI, footer);
    w.put_fields(
        51,
        T_GROUP,
        vec![
            ("m_GameObject", pptr(0, 48)),
            ("m_Enabled", u(1)),
            ("m_Alpha", f(0.5)),
        ],
    );
    // Hidden: its component disabled.
    w.put(52, L_GO, &game_object("Hidden", &[53, 54]));
    let layout = RectLayout {
        anchors: [0.5; 4],
        size_delta: [100.0, 30.0],
        pivot: [0.5; 2],
    };
    w.put_fields(
        53,
        T_RECT,
        rect_fields(52, [0.0; 3], 1.0, layout, CANVAS_SIZE, &[], 31),
    );
    let mut hidden = ui_text_fields(52, "HIDDEN", FACE_MATERIAL, 24.0, CENTER, MIDDLE);
    hidden[1].1 = u(0);
    w.put_fields(54, T_UGUI, hidden);
    // HUD: on a screen-space overlay canvas.
    w.put(56, L_GO, &game_object("HUD", &[57, 58, 59]));
    let layout = RectLayout {
        anchors: [0.0; 4],
        size_delta: [1920.0, 1080.0],
        pivot: [0.5; 2],
    };
    w.put_fields(
        57,
        T_RECT,
        rect_fields(56, [0.0; 3], 1.0, layout, [0.0; 2], &[], 0),
    );
    w.put_fields(58, T_CANVAS, canvas_fields(56, 0));
    w.put_fields(
        59,
        T_UGUI,
        ui_text_fields(56, "HUD", FACE_MATERIAL, 36.0, LEFT, TOP),
    );

    // A realtime sun (base, +1 Transform, +2 Light) and a flat ambient probe.
    w.put(60, L_GO, &game_object("Directional Light", &[61, 62]));
    w.put(
        61,
        L_TR,
        &transform_q(60, [0.0, 3.0, 0.0], euler([50.0, -30.0, 0.0])),
    );
    w.put_fields(
        62,
        L_LIGHT,
        light_fields(60, 1, [1.0, 0.95, 0.9], 1.0, 10.0, 4),
    );
    w.put_fields(
        2001,
        L_RENDER_SETTINGS,
        vec![
            ("m_AmbientSkyColor", rgba([0.4, 0.45, 0.5, 1.0])),
            ("m_AmbientEquatorColor", rgba([0.3, 0.3, 0.3, 1.0])),
            ("m_AmbientGroundColor", rgba([0.2, 0.2, 0.2, 1.0])),
            ("m_AmbientIntensity", f(1.0)),
            ("m_ReflectionIntensity", f(1.0)),
            ("m_AmbientProbe", sh_uniform([0.25, 0.28, 0.32])),
            ("m_Sun", pptr(0, 62)),
        ],
    );

    // Spawn and scene descriptor.
    let (spawn, spawn_yaw) = TEXT_WORLD_SPAWN;
    w.put(80, L_GO, &game_object("Spawn", &[81]));
    w.put(81, L_TR, &transform(80, spawn, spawn_yaw, [1.0; 3], &[], 0));
    w.put(90, L_GO, &game_object("VRCWorld", &[91, 92]));
    w.put(91, L_TR, &transform(90, [0.0; 3], 0.0, [1.0; 3], &[], 0));
    let m = crate::LayerCollisionMatrix::vrchat_fallback();
    let layers = (0..32 * 32)
        .map(|i| Value::Bool(m.collides(i / 32, i % 32)))
        .collect();
    w.put_fields(
        92,
        L_DESC,
        vec![
            ("m_GameObject", pptr(0, 90)),
            ("m_Enabled", u(1)),
            ("spawns", Value::Array(vec![pptr(0, 81)])),
            ("RespawnHeightY", f(-100.0)),
            ("gravity", v3([0.0, -9.81, 0.0])),
            ("layerCollisionArr", Value::Array(layers)),
        ],
    );
    w.finish("CAB-synthetic-text-world")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;
    use crate::text::{read_font_asset, read_texts, HorizontalAlignment, VerticalAlignment};
    use crate::{LoadOptions, LoadedBundle};

    #[test]
    fn text_world_fonts_and_texts_read_back() {
        let b = LoadedBundle::from_bytes(text_world_bundle(), &LoadOptions::default()).unwrap();
        let scene = Scene::build(&b).unwrap();
        let texts = read_texts(&b, &scene);
        let names: Vec<(&str, bool)> = texts
            .iter()
            .map(|t| (scene.nodes[t.node].name.as_str(), t.drawn()))
            .collect();
        assert_eq!(names, TEXT_NAMES);
        let [sign, title, body, footer] = [0, 1, 2, 3].map(|k| &texts[k]);
        assert_eq!(
            (
                sign.text.text.as_str(),
                sign.text.ui,
                sign.text.orthographic
            ),
            (TEXT_SIGN, false, false)
        );
        assert!(sign.renderer.as_ref().is_some_and(|r| r.enabled) && sign.canvas.is_none());
        assert_eq!(sign.rect, [-1.5, -0.3, 3.0, 0.6]);
        assert_eq!(sign.text.gradient.map(|g| g[0]), Some([1.0, 0.9, 0.2, 1.0]));
        let alignment = (title.text.horizontal, title.text.vertical);
        assert_eq!(
            (title.text.style, alignment),
            (1, (HorizontalAlignment::Center, VerticalAlignment::Top))
        );
        assert_eq!(title.rect, [-140.0, -60.0, 280.0, 60.0]);
        assert_eq!(
            body.rect,
            [-140.0, -55.0, 280.0, 110.0],
            "stretched over the canvas"
        );
        assert_eq!(
            (body.text.ui, body.text.orthographic, body.text.color),
            (true, true, [255; 4])
        );
        let canvas = body.canvas.expect("on the canvas");
        assert_eq!(
            (canvas.render_mode, canvas.enabled, canvas.alpha),
            (2, true, 1.0)
        );
        assert_eq!(
            (footer.text.auto_size, footer.canvas.map(|c| c.alpha)),
            (Some([4.0, 72.0]), Some(0.5))
        );
        assert!(!texts[4].text.enabled && texts[5].canvas.is_some_and(|c| c.render_mode == 0));

        let font =
            read_font_asset(&b, b.resolve(sign.object.file, sign.text.font).unwrap()).unwrap();
        assert_eq!(
            (font.name.as_str(), font.face.point_size, font.atlas_size),
            ("Strokes SDF", 48.0, [512.0; 2])
        );
        assert_eq!(font.fallbacks.len(), 1);
        let (a, glyph) = font
            .character(u32::from('a'))
            .expect("lower case maps to the capital");
        assert_eq!(
            Some(a.glyph),
            font.character(u32::from('A')).map(|c| c.0.glyph)
        );
        // 'A' spans the whole grid: 4 x 6 steps of 6 pixels and the stroke.
        assert_eq!(
            (glyph.width, glyph.height, glyph.bearing_x, glyph.bearing_y),
            (29.0, 41.0, 2.5, 38.5)
        );
        assert_eq!(glyph.advance, ADVANCE);
        let v = font.character(u32::from('V')).unwrap().0.glyph;
        assert_eq!(
            font.kerning.get(&(a.glyph, v)).map(|k| k.first.x_advance),
            Some(-4.0)
        );
        assert!(
            font.character(u32::from('5')).is_none() && font.character(u32::from(' ')).is_some()
        );
        let digits = read_font_asset(&b, b.resolve(0, font.fallbacks[0]).unwrap()).unwrap();
        assert!(digits.character(u32::from('5')).is_some() && digits.character(0x25A1).is_some());
    }

    #[test]
    fn the_atlas_holds_a_distance_field_of_each_glyph() {
        let (data, glyphs) = atlas();
        let at = |x: i64, y: i64| data[y as usize * TEXT_ATLAS_SIZE + x as usize];
        let i = glyphs.iter().find(|g| g.unicode == 'I').unwrap();
        // 'I' has a stem in the middle of its rect: 0.75 on its center line, 0.5 on its edge
        // (2.5 pixels out), falling by 0.1 a pixel to 0 at 7.5 pixels.
        let [x, y, w, h] = i.rect;
        assert_eq!(
            [0, 2, 5, 8].map(|dx| at(x + w / 2 + dx, y + h / 2)),
            [191, 140, 64, 0]
        );
        assert!(glyphs
            .iter()
            .all(|g| g.rect[0] + g.rect[2] + 5 <= 512 && g.rect[1] + g.rect[3] + 5 <= 512));
    }
}
