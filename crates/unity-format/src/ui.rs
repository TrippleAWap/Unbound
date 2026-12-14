//! Unity UI (uGUI), read by field name: the canvases UI is drawn on (`Canvas`, faded by the
//! alpha of its `CanvasGroup`s, its reference pixels per unit set by the root canvas's
//! `CanvasScaler`), the `Image` and `RawImage` graphics drawn on them, and the `Sprite`s images
//! draw, with their place in a packed `SpriteAtlas`. TextMeshPro text on canvases is read by
//! [`crate::text`].
//!
//! UI components are MonoBehaviours, recognized by the fields their type trees carry;
//! MonoBehaviours without a type tree are never decoded. Missing fields take uGUI's defaults.

use std::collections::HashMap;

use crate::classes::{floats, opt_bool, opt_pptr, vec2, PPtr};
use crate::colliders::active_in_hierarchy;
use crate::error::{Error, Result};
use crate::loader::{LoadedBundle, ObjectRef};
use crate::scene::Scene;
use crate::serialized::class_id;
use crate::text::Rects;
use crate::typetree::TypeTree;
use crate::value::Value;

/// `Canvas` class ID.
pub const CLASS_CANVAS: i32 = 223;
/// `CanvasGroup` class ID.
pub const CLASS_CANVAS_GROUP: i32 = 225;
/// `Sprite` class ID.
pub const CLASS_SPRITE: i32 = 213;
/// `SpriteAtlas` class ID.
pub const CLASS_SPRITE_ATLAS: i32 = 687_078_895;
/// `Canvas.m_RenderMode` of world-space canvases (0 and 1 draw on the screen).
pub const RENDER_MODE_WORLD_SPACE: i64 = 2;
/// `Canvas.referencePixelsPerUnit` without a `CanvasScaler`.
pub const DEFAULT_REFERENCE_PIXELS_PER_UNIT: f32 = 100.0;

/// The canvas a UI element is drawn on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiCanvas {
    /// The root canvas's node (the topmost `Canvas` above the element).
    pub root: usize,
    /// The root canvas's `m_RenderMode` ([`RENDER_MODE_WORLD_SPACE`] draws in the world).
    pub render_mode: i64,
    /// Every canvas from the element up to the root is enabled.
    pub enabled: bool,
    /// The alpha of the enabled `CanvasGroup`s above the element (up to one ignoring its
    /// parents).
    pub alpha: f32,
    /// The root canvas's `m_SortingOrder`.
    pub sorting_order: i32,
    /// `referencePixelsPerUnit`: the root canvas's `CanvasScaler`'s, else
    /// [`DEFAULT_REFERENCE_PIXELS_PER_UNIT`].
    pub reference_pixels_per_unit: f32,
}

impl UiCanvas {
    /// Whether its elements are drawn in the world: every canvas enabled, in world space.
    pub fn in_world(&self) -> bool {
        self.enabled && self.render_mode == RENDER_MODE_WORLD_SPACE
    }
}

/// Per node: the components of `class` on its GameObject, decoded.
pub(crate) fn components_by_node(
    bundle: &LoadedBundle,
    scene: &Scene,
    class: i32,
) -> HashMap<usize, Value> {
    let mut out = HashMap::new();
    for r in bundle.objects_of_class(class) {
        let Ok(v) = bundle.read_value(r) else {
            continue;
        };
        if let Some(node) = node_of(bundle, scene, r, &v) {
            out.entry(node).or_insert(v);
        }
    }
    out
}

/// The scene node of the GameObject a component `v` (object `r`) is on.
fn node_of(bundle: &LoadedBundle, scene: &Scene, r: ObjectRef, v: &Value) -> Option<usize> {
    opt_pptr(v, "m_GameObject")
        .and_then(|go| bundle.resolve(r.file, go))
        .and_then(|g| scene.node_for_game_object(g))
}

/// The MonoBehaviours whose type trees `matches`.
pub(crate) fn mono_behaviours<'a>(
    bundle: &'a LoadedBundle,
    matches: impl Fn(&TypeTree) -> bool + 'a,
) -> impl Iterator<Item = ObjectRef> + 'a {
    bundle
        .objects_of_class(class_id::MONO_BEHAVIOUR)
        .filter(move |r| {
            let file = &bundle.files()[r.file].file;
            file.object(r.path_id)
                .and_then(|info| file.type_tree(info))
                .is_some_and(&matches)
        })
}

/// Whether a type tree has all of `names` as top-level fields.
pub(crate) fn has_fields(tree: &TypeTree, names: &[&str]) -> bool {
    names
        .iter()
        .all(|name| tree.nodes().iter().any(|n| n.level == 1 && n.name == *name))
}

/// Whether a MonoBehaviour type tree is a `CanvasScaler`'s.
pub fn is_canvas_scaler_tree(tree: &TypeTree) -> bool {
    has_fields(tree, &["m_UiScaleMode", "m_ReferencePixelsPerUnit"])
}

fn f32_of(v: &Value, name: &str) -> Option<f32> {
    v.get(name)
        .and_then(Value::as_f32)
        .filter(|x| x.is_finite())
}

/// The canvases, canvas groups and canvas scalers of a scene.
pub struct Canvases {
    canvases: HashMap<usize, Value>,
    groups: HashMap<usize, Value>,
    /// `m_ReferencePixelsPerUnit` of the canvas scalers, by node.
    scalers: HashMap<usize, f32>,
}

impl Canvases {
    /// Reads every canvas, canvas group and canvas scaler of `scene`.
    pub fn read(bundle: &LoadedBundle, scene: &Scene) -> Self {
        let mut scalers = HashMap::new();
        for r in mono_behaviours(bundle, is_canvas_scaler_tree) {
            let Ok(v) = bundle.read_value(r) else {
                continue;
            };
            let ppu = f32_of(&v, "m_ReferencePixelsPerUnit").filter(|p| *p > 0.0);
            if let (Some(node), Some(ppu)) = (node_of(bundle, scene, r, &v), ppu) {
                scalers.entry(node).or_insert(ppu);
            }
        }
        Self {
            canvases: components_by_node(bundle, scene, CLASS_CANVAS),
            groups: components_by_node(bundle, scene, CLASS_CANVAS_GROUP),
            scalers,
        }
    }

    /// Whether `node` holds a canvas.
    pub fn is_canvas(&self, node: usize) -> bool {
        self.canvases.contains_key(&node)
    }

    /// The canvas an element on `node` is drawn on: the canvases from it up, the root last.
    /// `None` when no canvas is above it.
    pub fn canvas_of(&self, scene: &Scene, node: usize) -> Option<UiCanvas> {
        let mut found: Option<UiCanvas> = None;
        let mut alpha = 1.0f32;
        let mut groups_done = false;
        let mut cur = Some(node);
        for _ in 0..256 {
            let Some(n) = cur else { break };
            if let Some(g) = self.groups.get(&n).filter(|_| !groups_done) {
                if opt_bool(g, "m_Enabled", true) {
                    alpha *= f32_of(g, "m_Alpha").unwrap_or(1.0).clamp(0.0, 1.0);
                    groups_done = opt_bool(g, "m_IgnoreParentGroups", false);
                }
            }
            if let Some(c) = self.canvases.get(&n) {
                let enabled = opt_bool(c, "m_Enabled", true) && found.is_none_or(|f| f.enabled);
                found = Some(UiCanvas {
                    root: n,
                    render_mode: c.get("m_RenderMode").and_then(Value::as_i64).unwrap_or(0),
                    enabled,
                    alpha: 1.0,
                    sorting_order: c.get("m_SortingOrder").and_then(Value::as_i64).unwrap_or(0)
                        as i32,
                    reference_pixels_per_unit: DEFAULT_REFERENCE_PIXELS_PER_UNIT,
                });
            }
            cur = scene.nodes.get(n).and_then(|n| n.parent);
        }
        found.map(|c| UiCanvas {
            alpha,
            reference_pixels_per_unit: self
                .scalers
                .get(&c.root)
                .copied()
                .unwrap_or(DEFAULT_REFERENCE_PIXELS_PER_UNIT),
            ..c
        })
    }
}

/// `Image.Type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageType {
    /// The sprite stretched over the rect.
    #[default]
    Simple,
    /// Nine-sliced: the borders keep their size, the middle stretches.
    Sliced,
    /// The middle repeated (inside the borders, which keep their size).
    Tiled,
    /// Partly drawn, by [`FillMethod`] and the fill amount.
    Filled,
}

impl ImageType {
    fn from_unity(v: i64) -> Self {
        match v {
            1 => Self::Sliced,
            2 => Self::Tiled,
            3 => Self::Filled,
            _ => Self::Simple,
        }
    }
}

/// `Image.FillMethod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillMethod {
    /// Left to right (origin 0) or right to left.
    Horizontal,
    /// Bottom to top (origin 0) or top to bottom.
    Vertical,
    /// A quarter turn around a corner.
    Radial90,
    /// A half turn around an edge's middle.
    Radial180,
    /// A full turn around the center.
    #[default]
    Radial360,
}

impl FillMethod {
    fn from_unity(v: i64) -> Self {
        match v {
            0 => Self::Horizontal,
            1 => Self::Vertical,
            2 => Self::Radial90,
            3 => Self::Radial180,
            _ => Self::Radial360,
        }
    }
}

/// An `Image`'s own fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageSettings {
    /// `m_Sprite` (null: a plain rect).
    pub sprite: PPtr,
    /// `m_Type`.
    pub kind: ImageType,
    /// `m_PreserveAspect`: Simple and Filled images keep the sprite's aspect.
    pub preserve_aspect: bool,
    /// `m_FillCenter`: Sliced and Tiled images draw their middle.
    pub fill_center: bool,
    /// `m_FillMethod`.
    pub fill_method: FillMethod,
    /// `m_FillAmount`, 0 to 1.
    pub fill_amount: f32,
    /// `m_FillClockwise`.
    pub fill_clockwise: bool,
    /// `m_FillOrigin`: the edge or corner the fill starts from.
    pub fill_origin: i32,
    /// `m_UseSpriteMesh`: Simple images draw the sprite's own mesh.
    pub use_sprite_mesh: bool,
    /// `m_PixelsPerUnitMultiplier`: scales the sprite's pixels per unit (Sliced and Tiled).
    pub pixels_per_unit_multiplier: f32,
}

/// What a graphic draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GraphicKind {
    /// `Image`: a sprite, or a plain rect without one.
    Image(ImageSettings),
    /// `RawImage`: a texture (`m_Texture`; null: white) over the rect, `uv_rect` (`m_UVRect`:
    /// x, y, width, height in UV units) of it.
    RawImage {
        /// `m_Texture`.
        texture: PPtr,
        /// `m_UVRect`.
        uv_rect: [f32; 4],
    },
}

/// A uGUI `Image` or `RawImage` component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiGraphic {
    /// `m_GameObject`.
    pub game_object: PPtr,
    /// `m_Enabled`.
    pub enabled: bool,
    /// `m_Material` (null: `UI/Default`).
    pub material: PPtr,
    /// `m_Color` (gamma space, like every UI color).
    pub color: [f32; 4],
    /// What it draws.
    pub kind: GraphicKind,
}

/// Whether a MonoBehaviour type tree is an `Image`'s.
pub fn is_image_tree(tree: &TypeTree) -> bool {
    has_fields(tree, &["m_Color", "m_Sprite", "m_Type", "m_FillAmount"])
}

/// Whether a MonoBehaviour type tree is a `RawImage`'s.
pub fn is_raw_image_tree(tree: &TypeTree) -> bool {
    has_fields(tree, &["m_Color", "m_Texture", "m_UVRect"])
}

/// A `Color` (four floats).
fn color(v: &Value) -> Option<[f32; 4]> {
    floats(v, ["r", "g", "b", "a"]).filter(|c| c.iter().all(|x| x.is_finite()))
}

/// A `Rectf` as x, y, width, height.
fn rect(v: &Value) -> Option<[f32; 4]> {
    floats(v, ["x", "y", "width", "height"]).filter(|r| r.iter().all(|x| x.is_finite()))
}

impl UiGraphic {
    /// Extracts from a decoded `Image` or `RawImage`: an `Image` when it has `m_Sprite`, else a
    /// `RawImage` when it has `m_UVRect` or `m_Texture`.
    pub fn from_value(v: &Value) -> Result<Self> {
        let game_object =
            opt_pptr(v, "m_GameObject").ok_or_else(|| Error::missing("Graphic", "m_GameObject"))?;
        let f = |name: &str, default: f32| f32_of(v, name).unwrap_or(default);
        let int = |name: &str, default: i64| v.get(name).and_then(Value::as_i64).unwrap_or(default);
        let kind = if let Some(sprite) = opt_pptr(v, "m_Sprite") {
            GraphicKind::Image(ImageSettings {
                sprite,
                kind: ImageType::from_unity(int("m_Type", 0)),
                preserve_aspect: opt_bool(v, "m_PreserveAspect", false),
                fill_center: opt_bool(v, "m_FillCenter", true),
                fill_method: FillMethod::from_unity(int("m_FillMethod", 4)),
                fill_amount: f("m_FillAmount", 1.0).clamp(0.0, 1.0),
                fill_clockwise: opt_bool(v, "m_FillClockwise", true),
                fill_origin: int("m_FillOrigin", 0).clamp(0, 3) as i32,
                use_sprite_mesh: opt_bool(v, "m_UseSpriteMesh", false),
                pixels_per_unit_multiplier: f("m_PixelsPerUnitMultiplier", 1.0).max(0.01),
            })
        } else if v.get("m_UVRect").is_some() || v.get("m_Texture").is_some() {
            GraphicKind::RawImage {
                texture: opt_pptr(v, "m_Texture").unwrap_or_default(),
                uv_rect: v
                    .get("m_UVRect")
                    .and_then(rect)
                    .unwrap_or([0.0, 0.0, 1.0, 1.0]),
            }
        } else {
            return Err(Error::missing("Image", "m_Sprite"));
        };
        Ok(Self {
            game_object,
            enabled: opt_bool(v, "m_Enabled", true),
            material: opt_pptr(v, "m_Material").unwrap_or_default(),
            color: v.get("m_Color").and_then(color).unwrap_or([1.0; 4]),
            kind,
        })
    }
}

/// One graphic resolved to its scene node.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicInfo {
    /// The component.
    pub object: ObjectRef,
    /// Scene node of its GameObject; its world matrix places the graphic.
    pub node: usize,
    /// The component.
    pub graphic: UiGraphic,
    /// Its RectTransform's rect, `[x min, y min, width, height]` in the node's space (zero size
    /// without a RectTransform).
    pub rect: [f32; 4],
    /// The GameObject and all its ancestors are active.
    pub active_in_hierarchy: bool,
    /// The canvas above it (`None`: no canvas, so it is not drawn).
    pub canvas: Option<UiCanvas>,
}

impl GraphicInfo {
    /// Whether Unity draws it in the world (ignoring GameObject activity): an enabled component
    /// on an enabled world-space canvas.
    pub fn drawn(&self) -> bool {
        self.graphic.enabled && self.canvas.is_some_and(|c| c.in_world())
    }
}

/// Every `Image` and `RawImage` whose GameObject is in `scene`, in object order. Components
/// that fail to decode, or whose GameObject has no node, are logged and skipped.
pub fn read_graphics(bundle: &LoadedBundle, scene: &Scene) -> Vec<GraphicInfo> {
    let mut found = Vec::new();
    for r in mono_behaviours(bundle, |t| is_image_tree(t) || is_raw_image_tree(t)) {
        let graphic = bundle.read_value(r).and_then(|v| UiGraphic::from_value(&v));
        let Ok(graphic) =
            graphic.map_err(|e| tracing::warn!(?r, error = %e, "skipping UI graphic"))
        else {
            continue;
        };
        let Some(node) = bundle
            .resolve(r.file, graphic.game_object)
            .and_then(|g| scene.node_for_game_object(g))
        else {
            tracing::debug!(?r, "UI graphic without a scene GameObject");
            continue;
        };
        found.push((r, node, graphic));
    }
    if found.is_empty() {
        return Vec::new();
    }
    let active = active_in_hierarchy(scene);
    let canvases = Canvases::read(bundle, scene);
    let mut rects = Rects::new(bundle, scene);
    let mut out: Vec<GraphicInfo> = found
        .into_iter()
        .map(|(object, node, graphic)| GraphicInfo {
            object,
            node,
            graphic,
            rect: rects.rect(node).unwrap_or([0.0; 4]),
            active_in_hierarchy: active.get(node) == Some(&true),
            canvas: canvases.canvas_of(scene, node),
        })
        .collect();
    out.sort_by_key(|g| g.object);
    out
}

/// A sprite's place in the texture it is drawn from.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteInfo {
    /// `m_Name`.
    pub name: String,
    /// The texture drawn from: the packed atlas texture of its `SpriteAtlas`, else its own
    /// (`None`: none resolves).
    pub texture: Option<ObjectRef>,
    /// `m_Rect`: the sprite in its source texture, x, y, width, height in pixels.
    pub rect: [f32; 4],
    /// `textureRect`: the part of `texture` drawn (the rect less trimmed transparent edges),
    /// pixels.
    pub texture_rect: [f32; 4],
    /// `textureRectOffset`: where `texture_rect` starts within `rect`.
    pub texture_rect_offset: [f32; 2],
    /// `m_Border`: left, bottom, right, top, pixels.
    pub border: [f32; 4],
    /// `m_PixelsToUnits`.
    pub pixels_per_unit: f32,
    /// `m_Pivot`, fractions of the rect.
    pub pivot: [f32; 2],
    /// Packed into an atlas (`settingsRaw` bit 0).
    pub packed: bool,
}

impl SpriteInfo {
    /// `DataUtility.GetOuterUV`: the drawn part in UVs of a texture of `size` pixels:
    /// x min, y min, x max, y max.
    pub fn outer_uv(&self, size: [f32; 2]) -> [f32; 4] {
        let [x, y, w, h] = self.texture_rect;
        uv_box([x, y, x + w, y + h], size)
    }

    /// `DataUtility.GetInnerUV`: the outer UVs less the borders.
    pub fn inner_uv(&self, size: [f32; 2]) -> [f32; 4] {
        let [x, y, w, h] = self.texture_rect;
        let [ox, oy] = self.texture_rect_offset;
        let [left, bottom, right, top] = self.border;
        // The sprite's rect in the texture, where its borders are measured from.
        let (x0, y0) = (x - ox, y - oy);
        let inner = [
            (x0 + left).clamp(x, x + w),
            (y0 + bottom).clamp(y, y + h),
            (x0 + self.rect[2] - right).clamp(x, x + w),
            (y0 + self.rect[3] - top).clamp(y, y + h),
        ];
        uv_box(inner, size)
    }

    /// `DataUtility.GetPadding`: the transparent edges trimmed off the rect, left, bottom,
    /// right, top, pixels.
    pub fn padding(&self) -> [f32; 4] {
        let [ox, oy] = self.texture_rect_offset;
        let [_, _, w, h] = self.rect;
        [
            ox,
            oy,
            w - self.texture_rect[2] - ox,
            h - self.texture_rect[3] - oy,
        ]
        .map(|p| p.max(0.0))
    }

    /// Whether any border is set (`Sprite.border != 0`).
    pub fn has_border(&self) -> bool {
        self.border.iter().any(|b| *b != 0.0)
    }
}

/// A box in pixels as UVs of a texture of `size`.
fn uv_box(b: [f32; 4], size: [f32; 2]) -> [f32; 4] {
    let (sx, sy) = (
        if size[0] > 0.0 { 1.0 / size[0] } else { 0.0 },
        if size[1] > 0.0 { 1.0 / size[1] } else { 0.0 },
    );
    [b[0] * sx, b[1] * sy, b[2] * sx, b[3] * sy]
}

/// The numbers of a `SpriteAtlas` render-data key (`pair<GUID, SInt64>`), in order.
fn render_key(v: &Value) -> Vec<i64> {
    fn leaves(v: &Value, out: &mut Vec<i64>) {
        match v {
            Value::Object(o) => o.fields.iter().for_each(|(_, f)| leaves(f, out)),
            Value::Array(a) => a.iter().for_each(|f| leaves(f, out)),
            other => out.extend(other.as_i64()),
        }
    }
    let mut out = Vec::new();
    leaves(v, &mut out);
    out
}

/// Reads the sprite `r`, with its texture and rects from its `SpriteAtlas`'s render data when
/// it is packed into one.
pub fn read_sprite(bundle: &LoadedBundle, r: ObjectRef) -> Result<SpriteInfo> {
    if bundle.class_id(r) != Some(CLASS_SPRITE) {
        return Err(Error::malformed("not a Sprite"));
    }
    let v = bundle.read_value(r)?;
    let rd = v
        .get("m_RD")
        .ok_or_else(|| Error::missing("Sprite", "m_RD"))?;
    // The atlas's render data for this sprite, when it is in one that holds it.
    let key = v.get("m_RenderDataKey").map(render_key);
    let atlas_data = opt_pptr(&v, "m_SpriteAtlas")
        .and_then(|p| bundle.resolve(r.file, p))
        .filter(|a| bundle.class_id(*a) == Some(CLASS_SPRITE_ATLAS))
        .and_then(|a| Some((a, bundle.read_value(a).ok()?)))
        .and_then(|(a, atlas)| {
            let key = key.as_ref()?;
            let pairs = atlas.get("m_RenderDataMap")?.as_pairs()?;
            let data = pairs
                .into_iter()
                .find(|(k, _)| render_key(k) == *key)
                .map(|(_, d)| d.clone())?;
            Some((a.file, data))
        });
    let (file, data) = match &atlas_data {
        Some((file, data)) => (*file, data),
        None => (r.file, rd),
    };
    let texture = opt_pptr(data, "texture").and_then(|t| bundle.resolve(file, t));
    let sprite_rect = v.get("m_Rect").and_then(rect).unwrap_or([0.0; 4]);
    Ok(SpriteInfo {
        name: v
            .get("m_Name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        texture,
        rect: sprite_rect,
        texture_rect: data
            .get("textureRect")
            .and_then(rect)
            .unwrap_or(sprite_rect),
        texture_rect_offset: data
            .get("textureRectOffset")
            .and_then(vec2)
            .unwrap_or([0.0; 2]),
        border: v
            .get("m_Border")
            .and_then(|b| floats(b, ["x", "y", "z", "w"]))
            .filter(|b| b.iter().all(|x| x.is_finite()))
            .unwrap_or([0.0; 4])
            .map(|x| x.max(0.0)),
        pixels_per_unit: f32_of(&v, "m_PixelsToUnits")
            .filter(|p| *p > 0.0)
            .unwrap_or(100.0),
        pivot: v.get("m_Pivot").and_then(vec2).unwrap_or([0.5; 2]),
        packed: data
            .get("settingsRaw")
            .and_then(Value::as_i64)
            .is_some_and(|s| s & 1 != 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Object;

    fn obj(fields: Vec<(&str, Value)>) -> Value {
        Value::Object(Object {
            type_name: String::new(),
            fields: fields.into_iter().map(|(n, v)| (n.into(), v)).collect(),
        })
    }
    fn fl(x: f32) -> Value {
        Value::Float(x)
    }
    fn pptr(path_id: i64) -> Value {
        obj(vec![
            ("m_FileID", Value::Int(0)),
            ("m_PathID", Value::Int(path_id)),
        ])
    }

    #[test]
    fn graphics_read_their_settings() {
        let image = obj(vec![
            ("m_GameObject", pptr(5)),
            ("m_Enabled", Value::UInt(1)),
            ("m_Material", pptr(0)),
            (
                "m_Color",
                obj(vec![
                    ("r", fl(1.0)),
                    ("g", fl(0.5)),
                    ("b", fl(0.25)),
                    ("a", fl(0.75)),
                ]),
            ),
            ("m_Sprite", pptr(9)),
            ("m_Type", Value::Int(3)),
            ("m_FillMethod", Value::Int(3)),
            ("m_FillAmount", fl(1.5)),
            ("m_FillOrigin", Value::Int(2)),
            ("m_FillClockwise", Value::Bool(false)),
        ]);
        let g = UiGraphic::from_value(&image).unwrap();
        assert_eq!(
            (g.enabled, g.material.is_null(), g.color),
            (true, true, [1.0, 0.5, 0.25, 0.75])
        );
        let GraphicKind::Image(i) = g.kind else {
            panic!("an Image")
        };
        assert_eq!(
            (i.sprite.path_id, i.kind, i.fill_method),
            (9, ImageType::Filled, FillMethod::Radial180)
        );
        assert_eq!(
            (
                i.fill_amount,
                i.fill_origin,
                i.fill_clockwise,
                i.fill_center
            ),
            (1.0, 2, false, true)
        );
        assert_eq!(i.pixels_per_unit_multiplier, 1.0);

        let raw = obj(vec![("m_GameObject", pptr(5)), ("m_Texture", pptr(7))]);
        let g = UiGraphic::from_value(&raw).unwrap();
        assert_eq!(g.color, [1.0; 4]);
        assert_eq!(
            g.kind,
            GraphicKind::RawImage {
                texture: PPtr {
                    file_id: 0,
                    path_id: 7
                },
                uv_rect: [0.0, 0.0, 1.0, 1.0]
            }
        );
        assert!(UiGraphic::from_value(&obj(vec![("m_GameObject", pptr(5))])).is_err());
    }

    #[test]
    fn sprite_uvs_follow_its_texture_rect_and_borders() {
        let sprite = SpriteInfo {
            name: "panel".into(),
            texture: None,
            rect: [0.0, 0.0, 64.0, 64.0],
            // Trimmed by 4 pixels on the left and bottom, packed at (100, 200).
            texture_rect: [100.0, 200.0, 60.0, 60.0],
            texture_rect_offset: [4.0, 4.0],
            border: [16.0, 8.0, 16.0, 8.0],
            pixels_per_unit: 100.0,
            pivot: [0.5; 2],
            packed: true,
        };
        let pixels = |uv: [f32; 4]| uv.map(|x| (x * 1000.0).round());
        assert_eq!(
            pixels(sprite.outer_uv([1000.0; 2])),
            [100.0, 200.0, 160.0, 260.0]
        );
        // The borders are measured from the untrimmed rect, at (96, 196).
        assert_eq!(
            pixels(sprite.inner_uv([1000.0; 2])),
            [112.0, 204.0, 144.0, 252.0]
        );
        assert_eq!(sprite.padding(), [4.0, 4.0, 0.0, 0.0]);
        assert!(sprite.has_border());
    }

    #[test]
    fn render_keys_compare_by_their_numbers() {
        let guid = obj(vec![
            ("data[0]", Value::UInt(1)),
            ("data[1]", Value::UInt(2)),
            ("data[2]", Value::UInt(3)),
            ("data[3]", Value::UInt(4)),
        ]);
        let key = obj(vec![("first", guid), ("second", Value::Int(21300000))]);
        assert_eq!(render_key(&key), [1, 2, 3, 4, 21300000]);
    }
}
