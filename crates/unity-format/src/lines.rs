//! `LineRenderer` (class 120): a strip drawn through a list of points with the renderer's
//! first material, its width and color following curves along it.
//!
//! Read: the points, world or local space, looping, the width (`widthMultiplier` times
//! `widthCurve`), the `colorGradient`, the alignment, the texture mode and scale, and the
//! active color space flag. The corner and cap vertex counts are kept for reference.

use crate::classes::{opt_bool, vec2, vec3, PPtr, RendererBase};
use crate::colliders::active_in_hierarchy;
use crate::error::Result;
use crate::loader::{LoadedBundle, ObjectRef};
use crate::particles::{AnimationCurve, Gradient};
use crate::scene::Scene;
use crate::value::{Object, Value};

/// `LineRenderer` class ID.
pub const CLASS_LINE_RENDERER: i32 = 120;

/// Most points a line keeps; the rest are dropped.
pub const MAX_LINE_POSITIONS: usize = 1 << 16;

/// `LineAlignment`: what a line's strip faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineAlignment {
    /// 0: the camera.
    #[default]
    View,
    /// 1: its Transform's Z axis.
    TransformZ,
}

/// `LineTextureMode`: how the texture's U runs along a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineTextureMode {
    /// 0: once over the whole line.
    #[default]
    Stretch,
    /// 1: once per world unit (times `textureScale`).
    Tile,
    /// 2: once over the whole line, as if its points were evenly spaced.
    DistributePerSegment,
    /// 3: once per segment.
    RepeatPerSegment,
    /// 4 (Unity 2022.2+): like [`Self::Tile`], but fixed to the points rather than the line's
    /// start.
    Static,
}

/// A `LineRenderer` component.
#[derive(Debug, Clone, PartialEq)]
pub struct LineRenderer {
    /// The renderer fields (`m_Materials[0]` draws the line).
    pub base: RendererBase,
    /// `m_Positions`: world space with [`Self::use_world_space`], else the Transform's space.
    pub positions: Vec<[f32; 3]>,
    /// `m_UseWorldSpace`.
    pub use_world_space: bool,
    /// `m_Loop`: the last point joins the first.
    pub looped: bool,
    /// `m_Parameters.widthMultiplier`, world units.
    pub width_multiplier: f32,
    /// `m_Parameters.widthCurve`: the width along the line (0 at its start, 1 at its end).
    pub width_curve: AnimationCurve,
    /// `m_Parameters.colorGradient`: the color along the line, as authored.
    pub color_gradient: Gradient,
    /// `m_Parameters.numCornerVertices`: extra vertices rounding each corner.
    pub corner_vertices: u32,
    /// `m_Parameters.numCapVertices`: extra vertices rounding each end.
    pub cap_vertices: u32,
    /// `m_Parameters.alignment`.
    pub alignment: LineAlignment,
    /// `m_Parameters.textureMode`.
    pub texture_mode: LineTextureMode,
    /// `m_Parameters.textureScale` (Unity 2022.2+; `[1, 1]` before).
    pub texture_scale: [f32; 2],
    /// `m_ApplyActiveColorSpace`: the gradient's colors are converted to linear in a
    /// linear-space project (absent before Unity 2022.1: passed through as authored).
    pub apply_active_color_space: bool,
}

impl Default for LineRenderer {
    /// A new line on a null GameObject, without points: world space, width 1, opaque white,
    /// facing the camera, its gradient converted to the active color space.
    fn default() -> Self {
        let null = Value::Object(Object {
            type_name: "PPtr<GameObject>".into(),
            fields: vec![
                ("m_FileID".into(), Value::Int(0)),
                ("m_PathID".into(), Value::Int(0)),
            ],
        });
        let v = Value::Object(Object {
            type_name: "LineRenderer".into(),
            fields: vec![
                ("m_GameObject".into(), null),
                ("m_Enabled".into(), Value::Bool(true)),
                ("m_Materials".into(), Value::Array(Vec::new())),
                ("m_ApplyActiveColorSpace".into(), Value::Bool(true)),
            ],
        });
        // A constant, well-formed value: `from_value` only fails on a missing or malformed
        // `m_GameObject` / `m_Materials`, which this value has.
        Self::from_value(&v).unwrap_or_else(|_| unreachable!("constant line value decodes"))
    }
}

impl LineRenderer {
    /// Extracts from a decoded value. Only `m_GameObject` is required; missing fields take
    /// Unity's defaults (world space, width 1, opaque white).
    pub fn from_value(v: &Value) -> Result<Self> {
        let base = RendererBase::from_value(v, "LineRenderer")?;
        let positions = v
            .get("m_Positions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(vec3)
                    .filter(|p| p.iter().all(|x| x.is_finite()))
                    .take(MAX_LINE_POSITIONS)
                    .collect()
            })
            .unwrap_or_default();
        let params = v.get("m_Parameters");
        let p = |name: &str| params.and_then(|p| p.get(name));
        let int = |name: &str| p(name).and_then(Value::as_i64).unwrap_or(0);
        Ok(Self {
            base,
            positions,
            use_world_space: opt_bool(v, "m_UseWorldSpace", true),
            looped: opt_bool(v, "m_Loop", false),
            width_multiplier: p("widthMultiplier")
                .and_then(Value::as_f32)
                .filter(|x| x.is_finite())
                .unwrap_or(1.0),
            width_curve: p("widthCurve")
                .map_or_else(|| AnimationCurve::constant(1.0), AnimationCurve::from_value),
            color_gradient: p("colorGradient").map_or_else(Gradient::default, Gradient::from_value),
            corner_vertices: int("numCornerVertices").clamp(0, 90) as u32,
            cap_vertices: int("numCapVertices").clamp(0, 90) as u32,
            alignment: match int("alignment") {
                1 => LineAlignment::TransformZ,
                _ => LineAlignment::View,
            },
            texture_mode: match int("textureMode") {
                1 => LineTextureMode::Tile,
                2 => LineTextureMode::DistributePerSegment,
                3 => LineTextureMode::RepeatPerSegment,
                4 => LineTextureMode::Static,
                _ => LineTextureMode::Stretch,
            },
            texture_scale: p("textureScale")
                .and_then(vec2)
                .filter(|s| s.iter().all(|x| x.is_finite()))
                .unwrap_or([1.0; 2]),
            apply_active_color_space: opt_bool(v, "m_ApplyActiveColorSpace", false),
        })
    }
}

/// One `LineRenderer` resolved to its scene node.
#[derive(Debug, Clone, PartialEq)]
pub struct LineRendererInfo {
    /// The component.
    pub object: ObjectRef,
    /// Scene node of its GameObject (index into [`Scene::nodes`]); its world matrix is the
    /// line's Transform.
    pub node: usize,
    /// The line.
    pub line: LineRenderer,
    /// The GameObject and all its ancestors are active.
    pub active_in_hierarchy: bool,
}

/// Every `LineRenderer` whose GameObject is in `scene`, in object order. Lines that fail to
/// decode, or whose GameObject has no node, are logged and skipped.
pub fn read_line_renderers(bundle: &LoadedBundle, scene: &Scene) -> Vec<LineRendererInfo> {
    let active = active_in_hierarchy(scene);
    let node_of = |file: usize, go: PPtr| {
        bundle
            .resolve(file, go)
            .and_then(|g| scene.node_for_game_object(g))
    };
    let mut out: Vec<LineRendererInfo> = bundle
        .objects_of_class(CLASS_LINE_RENDERER)
        .filter_map(|r| {
            let line = bundle
                .line_renderer(r)
                .map_err(|e| tracing::warn!(?r, error = %e, "skipping LineRenderer"));
            let line = line.ok()?;
            let Some(node) = node_of(r.file, line.base.game_object) else {
                tracing::debug!(?r, "LineRenderer without a scene GameObject");
                return None;
            };
            Some(LineRendererInfo {
                object: r,
                node,
                line,
                active_in_hierarchy: active.get(node) == Some(&true),
            })
        })
        .collect();
    out.sort_by_key(|l| l.object);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::test_values::{obj, pptr, v3};
    use crate::particles::{GradientAlphaKey, GradientColorKey};

    fn key(time: f32, value: f32) -> Value {
        obj(
            "Keyframe",
            vec![
                ("time", Value::Float(time)),
                ("value", Value::Float(value)),
                ("inSlope", Value::Float(0.0)),
                ("outSlope", Value::Float(0.0)),
                ("weightedMode", Value::Int(0)),
                ("inWeight", Value::Float(0.0)),
                ("outWeight", Value::Float(0.0)),
            ],
        )
    }

    #[test]
    fn line_renderers_read_their_points_and_parameters() {
        let curve = obj(
            "AnimationCurve",
            vec![
                ("m_Curve", Value::Array(vec![key(0.0, 1.0), key(1.0, 1.0)])),
                ("m_PreInfinity", Value::Int(2)),
                ("m_PostInfinity", Value::Int(2)),
                ("m_RotationOrder", Value::Int(4)),
            ],
        );
        let params = obj(
            "LineParameters",
            vec![
                ("widthMultiplier", Value::Float(0.25)),
                ("widthCurve", curve),
                ("numCornerVertices", Value::Int(4)),
                ("numCapVertices", Value::Int(-2)),
                ("alignment", Value::Int(1)),
                ("textureMode", Value::Int(1)),
                (
                    "textureScale",
                    obj(
                        "Vector2f",
                        vec![("x", Value::Float(2.0)), ("y", Value::Float(1.0))],
                    ),
                ),
            ],
        );
        let v = obj(
            "LineRenderer",
            vec![
                ("m_GameObject", pptr(0, 5)),
                ("m_Enabled", Value::Bool(true)),
                ("m_Materials", Value::Array(vec![pptr(0, 9)])),
                (
                    "m_Positions",
                    Value::Array(vec![
                        v3(0.0, 0.0, 0.0),
                        v3(1.0, f32::NAN, 0.0),
                        v3(1.0, 2.0, 3.0),
                    ]),
                ),
                ("m_Parameters", params),
                ("m_UseWorldSpace", Value::Bool(false)),
                ("m_Loop", Value::Bool(true)),
                ("m_ApplyActiveColorSpace", Value::Bool(true)),
            ],
        );
        let l = LineRenderer::from_value(&v).unwrap();
        assert_eq!(
            l.positions,
            [[0.0; 3], [1.0, 2.0, 3.0]],
            "non-finite points are dropped"
        );
        assert_eq!(
            (l.use_world_space, l.looped, l.apply_active_color_space),
            (false, true, true)
        );
        assert_eq!(
            (l.width_multiplier, l.width_curve.evaluate(0.5)),
            (0.25, 1.0)
        );
        assert_eq!((l.corner_vertices, l.cap_vertices), (4, 0));
        assert_eq!(
            (l.alignment, l.texture_mode),
            (LineAlignment::TransformZ, LineTextureMode::Tile)
        );
        assert_eq!(l.texture_scale, [2.0, 1.0]);
        assert_eq!(l.base.materials.len(), 1);

        // Unity's defaults for what is missing.
        let bare =
            LineRenderer::from_value(&obj("LineRenderer", vec![("m_GameObject", pptr(0, 5))]))
                .unwrap();
        assert!(bare.positions.is_empty() && bare.use_world_space && !bare.looped);
        assert_eq!(
            (bare.width_multiplier, bare.width_curve.evaluate(0.3)),
            (1.0, 1.0)
        );
        let white = Gradient {
            color_keys: vec![GradientColorKey {
                time: 0.0,
                color: [1.0; 3],
            }],
            alpha_keys: vec![GradientAlphaKey {
                time: 0.0,
                alpha: 1.0,
            }],
            ..Gradient::default()
        };
        assert_eq!(bare.color_gradient.evaluate(0.7), white.evaluate(0.7));
        assert_eq!(
            (bare.alignment, bare.texture_mode),
            (LineAlignment::View, LineTextureMode::Stretch)
        );
        assert!(
            LineRenderer::from_value(&obj("LineRenderer", vec![])).is_err(),
            "m_GameObject is required"
        );
        let mut d = LineRenderer::default();
        assert!(d.base.game_object.is_null() && d.base.enabled && d.apply_active_color_space);
        (d.base.game_object, d.apply_active_color_space) = (bare.base.game_object, false);
        assert_eq!(d, bare);
    }
}
