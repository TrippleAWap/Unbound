//! A synthetic particle world in Unity 2022.3 layouts: a floor, six particle systems and four
//! line renderers, to test that particle systems and lines are read, simulated and drawn. The
//! `ParticleSystem`, `ParticleSystemRenderer` and `LineRenderer` trees hold the fields these
//! components set, with the names, types and order of Unity 2022.3; the reader takes
//! everything else from Unity's defaults.
//!
//! - "Floor": a 12 m x 12 m quad on y = 0 (Standard, dark grey), not lightmapped.
//! - "Fountain" at [`PARTICLE_FOUNTAIN_POSITION`], turned to emit up: a 15° cone of radius 0.1
//!   emitting 60 particles a second at 4-5 m/s under full gravity, living 1.5 s, 0.15 m, light
//!   blue fading out; alpha-blended "Particles/Standard Unlit" with a soft dot texture, sorted
//!   by distance.
//! - "Fire" at [`PARTICLE_FIRE_POSITION`]: a 0.25 m sphere emitting 30 a second at 0.5 m/s with
//!   gravity -0.3 (rising), living 0.9-1.3 s, 0.5-0.7 m shrinking to a fifth, any roll, yellow
//!   to red and fading in then out, a 2x2 texture sheet over the life; additive
//!   "Legacy Shaders/Particles/Additive".
//! - "Cubes" at [`PARTICLE_CUBES_POSITION`], turned to emit up: a 20° cone bursting 8 particles
//!   every half second at 2.5-3.5 m/s under full gravity, living 1.4 s, 0.25 m, drawn as meshes
//!   (the unit cube) with an opaque orange Standard material.
//! - "Rockets" at [`PARTICLE_ROCKETS_POSITION`], turned to emit up: 1.5 a second at 6.5-7.5
//!   m/s under full gravity, living 0.7 s, magenta or cyan; additive soft dots. Its
//!   `SubModule` fires "Sparks" when a rocket dies (inheriting its color) and "Trail" over
//!   each rocket's life.
//! - "Sparks" (a sub-emitter, though it plays on awake): a 0.05 m sphere bursting 40 at 2-3
//!   m/s, gravity 0.4, living 0.8-1.3 s, white turning orange and fading; additive soft dots.
//!   Each spark leaves a trail (`TrailModule`) of points lasting a quarter of its life, as wide
//!   as the spark at its head, thinning and fading out to its end, drawn additively with a soft
//!   line texture (the renderer's second material).
//! - "Trail" (a sub-emitter): 12 particles per metre its parent moves, at rest, living 0.5 s,
//!   warm white fading out; alpha-blended like the fountain.
//! - "Laser" (`LineRenderer`): an arc of 9 world-space points from x = -3.5 to 3.5 at z = 2.5,
//!   rising from 0.3 m to 2.5 m in the middle, 0.06 m wide thinning to half at its end, green to
//!   cyan; facing the camera, drawn additively with the soft line texture.
//! - "Ring" (`LineRenderer`): a looped circle of 24 points, radius 1 m in its Transform's XY
//!   plane, its Transform at [`LINE_RING_POSITION`] turned 90° about X so the ring lies on the
//!   floor around the rockets, facing up (TransformZ alignment); 0.12 m wide, orange to yellow
//!   and back, alpha-blended "Particles/Standard Unlit" with the soft line texture, tiled.
//! - "Wire" (`LineRenderer`): a sagging wire of 9 world-space points from x = -4 to 4 at z = 5.5,
//!   3 m high at its ends and 2.4 m in the middle, 0.03 m wide, dark grey, drawn with a built-in
//!   material (Unity's "Default-Line").
//! - "Hidden" (`LineRenderer`): a line whose renderer is disabled.
//! - A realtime directional light (the `m_Sun` of RenderSettings) and a flat ambient probe.
//!
//! All six systems simulate in world space with fixed seeds, so their particles are
//! reproducible. A
//! scene descriptor has one spawn ([`PARTICLE_WORLD_SPAWN`]), and the floor has a collider.

use std::f32::consts::TAU;

use super::{
    box_collider, euler, f, game_object, light_fields, lit_mesh, lit_trees, material_fields, obj,
    pptr, push_quad, renderer_fields, rgba, s, sh_uniform, standard_material, transform,
    transform_q, u, v3, vec4, LitTexture, Tree, Writer, L_BOX_COL, L_DESC, L_GO, L_LIGHT, L_MAT,
    L_MESH, L_MF, L_MR, L_RENDER_SETTINGS, L_SHADER, L_TEX, L_TR,
};
use crate::classes::RendererBase;
use crate::lines::CLASS_LINE_RENDERER;
use crate::particles::{CLASS_PARTICLE_SYSTEM, CLASS_PARTICLE_SYSTEM_RENDERER};
use crate::typetree::{TypeTree, ALIGN_BYTES};
use crate::value::{Object, Value};

/// The spawn point of [`particle_world_bundle`]: `(position, yaw degrees)`, facing the systems.
pub const PARTICLE_WORLD_SPAWN: ([f32; 3], f32) = ([0.0, 0.0, -4.0], 0.0);
/// Position of the "Fountain" particle system.
pub const PARTICLE_FOUNTAIN_POSITION: [f32; 3] = [-2.5, 0.0, 1.0];
/// Position of the "Fire" particle system.
pub const PARTICLE_FIRE_POSITION: [f32; 3] = [0.0, 0.25, 1.0];
/// Position of the "Cubes" particle system.
pub const PARTICLE_CUBES_POSITION: [f32; 3] = [2.5, 0.0, 1.0];
/// Position of the "Rockets" particle system and of its sub-emitters "Sparks" and "Trail".
pub const PARTICLE_ROCKETS_POSITION: [f32; 3] = [0.0, 0.0, 4.0];
/// GameObject names of the six particle systems, in file order.
pub const PARTICLE_SYSTEM_NAMES: [&str; 6] =
    ["Fountain", "Fire", "Cubes", "Rockets", "Sparks", "Trail"];
/// `maxNumParticles` of the six systems, in file order.
pub const PARTICLE_MAX_PARTICLES: [i64; 6] = [200, 100, 64, 4, 240, 120];
/// GameObject names of the four line renderers, in file order.
pub const LINE_RENDERER_NAMES: [&str; 4] = ["Laser", "Ring", "Wire", "Hidden"];
/// Position of the "Ring" line's Transform.
pub const LINE_RING_POSITION: [f32; 3] = [0.0, 0.02, 4.0];

/// Tree indices after those of [`lit_trees`].
const P_SYSTEM: usize = 16;
const P_RENDERER: usize = 17;
const P_LINE: usize = 18;

/// Builders for the particle-system structures of Unity 2022.3.
impl Tree {
    /// `AnimationCurve`.
    fn anim_curve(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "AnimationCurve", name, -1, 0)
            .vector(l + 1, "m_Curve")
            .n(l + 3, "Keyframe", "data", 28, 0)
            .n(l + 4, "float", "time", 4, 0)
            .n(l + 4, "float", "value", 4, 0)
            .n(l + 4, "float", "inSlope", 4, 0)
            .n(l + 4, "float", "outSlope", 4, 0)
            .n(l + 4, "int", "weightedMode", 4, 0)
            .n(l + 4, "float", "inWeight", 4, 0)
            .n(l + 4, "float", "outWeight", 4, 0)
            .n(l + 1, "int", "m_PreInfinity", 4, 0)
            .n(l + 1, "int", "m_PostInfinity", 4, 0)
            .n(l + 1, "int", "m_RotationOrder", 4, 0)
    }
    /// `MinMaxCurve`.
    fn min_max_curve(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "MinMaxCurve", name, -1, 0)
            .n(l + 1, "UInt16", "minMaxState", 2, ALIGN_BYTES)
            .n(l + 1, "float", "scalar", 4, 0)
            .n(l + 1, "float", "minScalar", 4, 0)
            .anim_curve(l + 1, "maxCurve")
            .anim_curve(l + 1, "minCurve")
    }
    /// `Gradient`: eight keys and their color and alpha times.
    fn gradient(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "Gradient", name, 164, 0);
        for i in 0..8 {
            self.color(l + 1, &format!("key{i}"));
        }
        for prefix in ["ctime", "atime"] {
            for i in 0..8 {
                self.n(l + 1, "UInt16", &format!("{prefix}{i}"), 2, 0);
            }
        }
        self.n(l + 1, "UInt8", "m_Mode", 1, 0)
            .n(l + 1, "SInt8", "m_ColorSpace", 1, 0)
            .n(l + 1, "UInt8", "m_NumColorKeys", 1, 0)
            .n(l + 1, "UInt8", "m_NumAlphaKeys", 1, ALIGN_BYTES)
    }
    /// `MinMaxGradient`.
    fn min_max_gradient(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "MinMaxGradient", name, -1, 0)
            .n(l + 1, "UInt16", "minMaxState", 2, ALIGN_BYTES)
            .color(l + 1, "minColor")
            .color(l + 1, "maxColor")
            .gradient(l + 1, "maxGradient")
            .gradient(l + 1, "minGradient")
    }
    /// The `Renderer` fields (Unity 2022.3 order) under a `type_name` root.
    fn renderer_base(&mut self, type_name: &str) -> &mut Self {
        self.n(0, type_name, "Base", -1, 0)
            .pptr(1, "m_GameObject")
            .n(1, "bool", "m_Enabled", 1, 0)
            .n(1, "UInt8", "m_CastShadows", 1, 0)
            .n(1, "UInt8", "m_ReceiveShadows", 1, 0)
            .n(1, "UInt8", "m_DynamicOccludee", 1, 0)
            .n(1, "UInt8", "m_StaticShadowCaster", 1, 0)
            .n(1, "UInt8", "m_MotionVectors", 1, 0)
            .n(1, "UInt8", "m_LightProbeUsage", 1, 0)
            .n(1, "UInt8", "m_ReflectionProbeUsage", 1, 0)
            .n(1, "UInt8", "m_RayTracingMode", 1, 0)
            .n(1, "UInt8", "m_RayTraceProcedural", 1, ALIGN_BYTES)
            .n(1, "unsigned int", "m_RenderingLayerMask", 4, 0)
            .n(1, "int", "m_RendererPriority", 4, 0)
            .n(1, "UInt16", "m_LightmapIndex", 2, 0)
            .n(1, "UInt16", "m_LightmapIndexDynamic", 2, 0)
            .vec4f(1, "m_LightmapTilingOffset")
            .vec4f(1, "m_LightmapTilingOffsetDynamic")
            .vector(1, "m_Materials")
            .pptr(3, "data")
            .n(1, "StaticBatchInfo", "m_StaticBatchInfo", 4, 0)
            .n(2, "UInt16", "firstSubMesh", 2, 0)
            .n(2, "UInt16", "subMeshCount", 2, 0)
            .pptr(1, "m_StaticBatchRoot")
            .pptr(1, "m_ProbeAnchor")
            .pptr(1, "m_LightProbeVolumeOverride")
            .n(1, "int", "m_SortingLayerID", 4, 0)
            .n(1, "SInt16", "m_SortingLayer", 2, 0)
            .n(1, "SInt16", "m_SortingOrder", 2, ALIGN_BYTES)
    }
    /// `MultiModeParameter` (shape `radius` and `arc`).
    fn multi_mode(&mut self, l: u8, name: &str) -> &mut Self {
        self.n(l, "MultiModeParameter", name, -1, 0)
            .n(l + 1, "float", "value", 4, 0)
            .n(l + 1, "int", "mode", 4, 0)
            .n(l + 1, "float", "spread", 4, 0)
            .min_max_curve(l + 1, "speed")
    }
}

/// The `ParticleSystem` tree: the fields [`particle_world_bundle`] sets.
fn system_tree() -> TypeTree {
    let mut t = Tree::default();
    t.n(0, "ParticleSystem", "Base", -1, 0)
        .pptr(1, "m_GameObject")
        .n(1, "float", "lengthInSec", 4, 0)
        .n(1, "float", "simulationSpeed", 4, 0)
        .n(1, "bool", "looping", 1, 0)
        .n(1, "bool", "prewarm", 1, 0)
        .n(1, "bool", "playOnAwake", 1, 0)
        .n(1, "bool", "useUnscaledTime", 1, 0)
        .n(1, "bool", "autoRandomSeed", 1, ALIGN_BYTES)
        .min_max_curve(1, "startDelay")
        .n(1, "int", "moveWithTransform", 4, ALIGN_BYTES)
        .pptr(1, "moveWithCustomTransform")
        .n(1, "int", "scalingMode", 4, 0)
        .n(1, "int", "randomSeed", 4, 0)
        .n(1, "InitialModule", "InitialModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .min_max_curve(2, "startLifetime")
        .min_max_curve(2, "startSpeed")
        .min_max_gradient(2, "startColor")
        .min_max_curve(2, "startSize")
        .min_max_curve(2, "startRotation")
        .n(2, "float", "randomizeRotationDirection", 4, 0)
        .n(2, "int", "maxNumParticles", 4, 0)
        .n(2, "bool", "size3D", 1, 0)
        .n(2, "bool", "rotation3D", 1, ALIGN_BYTES)
        .min_max_curve(2, "gravityModifier")
        .n(1, "ShapeModule", "ShapeModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .n(2, "int", "type", 4, 0)
        .n(2, "float", "angle", 4, 0)
        .n(2, "float", "length", 4, 0)
        .vec3f(2, "boxThickness")
        .n(2, "float", "radiusThickness", 4, 0)
        .n(2, "float", "donutRadius", 4, 0)
        .vec3f(2, "m_Position")
        .vec3f(2, "m_Rotation")
        .vec3f(2, "m_Scale")
        .n(2, "bool", "alignToDirection", 1, ALIGN_BYTES)
        .n(2, "float", "randomDirectionAmount", 4, 0)
        .n(2, "float", "sphericalDirectionAmount", 4, 0)
        .n(2, "float", "randomPositionAmount", 4, 0)
        .multi_mode(2, "radius")
        .multi_mode(2, "arc")
        .n(1, "EmissionModule", "EmissionModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .min_max_curve(2, "rateOverTime")
        .min_max_curve(2, "rateOverDistance")
        .n(2, "int", "m_BurstCount", 4, ALIGN_BYTES)
        .vector(2, "m_Bursts")
        .n(4, "ParticleSystemEmissionBurst", "data", -1, 0)
        .n(5, "float", "time", 4, 0)
        .min_max_curve(5, "countCurve")
        .n(5, "int", "cycleCount", 4, 0)
        .n(5, "float", "repeatInterval", 4, 0)
        .n(5, "float", "probability", 4, 0)
        .n(1, "SizeModule", "SizeModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .min_max_curve(2, "curve")
        .n(1, "ColorModule", "ColorModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .min_max_gradient(2, "gradient")
        .n(1, "UVModule", "UVModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .n(2, "int", "mode", 4, 0)
        .n(2, "int", "timeMode", 4, 0)
        .n(2, "float", "fps", 4, 0)
        .min_max_curve(2, "frameOverTime")
        .min_max_curve(2, "startFrame")
        .n(2, "int", "tilesX", 4, 0)
        .n(2, "int", "tilesY", 4, 0)
        .n(2, "int", "animationType", 4, 0)
        .n(2, "int", "rowIndex", 4, 0)
        .n(2, "float", "cycles", 4, 0)
        .n(2, "int", "rowMode", 4, 0)
        .n(1, "SubModule", "SubModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .vector(2, "subEmitters")
        .n(4, "SubEmitterData", "data", -1, 0)
        .pptr(5, "emitter")
        .n(5, "int", "type", 4, 0)
        .n(5, "int", "properties", 4, 0)
        .n(5, "float", "emitProbability", 4, 0)
        .n(1, "TrailModule", "TrailModule", -1, 0)
        .n(2, "bool", "enabled", 1, ALIGN_BYTES)
        .n(2, "int", "mode", 4, 0)
        .n(2, "float", "ratio", 4, 0)
        .min_max_curve(2, "lifetime")
        .n(2, "float", "minVertexDistance", 4, 0)
        .n(2, "int", "textureMode", 4, 0)
        .n(2, "int", "ribbonCount", 4, 0)
        .n(2, "float", "shadowBias", 4, 0)
        .n(2, "bool", "worldSpace", 1, 0)
        .n(2, "bool", "dieWithParticles", 1, 0)
        .n(2, "bool", "sizeAffectsWidth", 1, 0)
        .n(2, "bool", "sizeAffectsLifetime", 1, 0)
        .n(2, "bool", "inheritParticleColor", 1, 0)
        .n(2, "bool", "generateLightingData", 1, 0)
        .n(2, "bool", "splitSubEmitterRibbons", 1, 0)
        .n(2, "bool", "attachRibbonsToTransform", 1, ALIGN_BYTES)
        .min_max_gradient(2, "colorOverLifetime")
        .min_max_curve(2, "widthOverTrail")
        .min_max_gradient(2, "colorOverTrail");
    t.tree()
}

/// The `ParticleSystemRenderer` tree: the renderer base, then the particle fields up to the
/// meshes.
fn renderer_tree() -> TypeTree {
    let mut t = Tree::default();
    t.renderer_base("ParticleSystemRenderer")
        .n(1, "UInt16", "m_RenderMode", 2, 0)
        .n(1, "UInt8", "m_MeshDistribution", 1, 0)
        .n(1, "UInt8", "m_SortMode", 1, 0)
        .n(1, "float", "m_MinParticleSize", 4, 0)
        .n(1, "float", "m_MaxParticleSize", 4, 0)
        .n(1, "float", "m_CameraVelocityScale", 4, 0)
        .n(1, "float", "m_VelocityScale", 4, 0)
        .n(1, "float", "m_LengthScale", 4, 0)
        .n(1, "float", "m_SortingFudge", 4, 0)
        .n(1, "float", "m_NormalDirection", 4, 0)
        .n(1, "float", "m_ShadowBias", 4, 0)
        .n(1, "int", "m_RenderAlignment", 4, 0)
        .vec3f(1, "m_Pivot")
        .vec3f(1, "m_Flip")
        .n(1, "bool", "m_EnableGPUInstancing", 1, 0)
        .n(1, "bool", "m_ApplyActiveColorSpace", 1, 0)
        .n(1, "bool", "m_AllowRoll", 1, 0)
        .n(1, "bool", "m_FreeformStretching", 1, 0)
        .n(1, "bool", "m_RotateWithStretchDirection", 1, ALIGN_BYTES)
        .pptr(1, "m_Mesh")
        .pptr(1, "m_Mesh1")
        .pptr(1, "m_Mesh2")
        .pptr(1, "m_Mesh3");
    t.tree()
}

/// The `LineRenderer` tree: the renderer fields, then the line's own, as Unity 2022.3 orders
/// them.
fn line_tree() -> TypeTree {
    let mut t = Tree::default();
    t.renderer_base("LineRenderer")
        .vector(1, "m_Positions")
        .vec3f(3, "data")
        .n(1, "LineParameters", "m_Parameters", -1, 0)
        .n(2, "float", "widthMultiplier", 4, 0)
        .anim_curve(2, "widthCurve")
        .gradient(2, "colorGradient")
        .n(2, "int", "numCornerVertices", 4, 0)
        .n(2, "int", "numCapVertices", 4, 0)
        .n(2, "int", "alignment", 4, 0)
        .n(2, "int", "textureMode", 4, 0)
        .floats(2, "Vector2f", "textureScale", &["x", "y"])
        .n(2, "float", "shadowBias", 4, 0)
        .n(2, "bool", "generateLightingData", 1, ALIGN_BYTES)
        .n(1, "int", "m_MaskInteraction", 4, 0)
        .n(1, "bool", "m_UseWorldSpace", 1, 0)
        .n(1, "bool", "m_Loop", 1, 0)
        .n(1, "bool", "m_ApplyActiveColorSpace", 1, ALIGN_BYTES);
    t.tree()
}

/// The fields of a line on GameObject `go` drawn with `material` through `points`:
/// `(widthMultiplier, widthCurve points)`, the color gradient, `(alignment, textureMode,
/// textureScale)`, and `(useWorldSpace, loop)`.
fn line_fields(
    go: i64,
    material: Value,
    points: &[[f32; 3]],
    width: (f32, &[(f32, f32)]),
    colors: Value,
    (alignment, texture_mode, texture_scale): (i64, i64, [f32; 2]),
    (world, looped): (bool, bool),
) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", Value::Bool(true)),
        ("m_CastShadows", u(1)),
        ("m_ReceiveShadows", u(1)),
        ("m_LightProbeUsage", u(0)),
        ("m_RenderingLayerMask", u(1)),
        ("m_LightmapIndex", u(RendererBase::LIGHTMAP_NONE.into())),
        (
            "m_LightmapIndexDynamic",
            u(RendererBase::LIGHTMAP_NONE.into()),
        ),
        ("m_LightmapTilingOffset", vec4([1.0, 1.0, 0.0, 0.0])),
        ("m_LightmapTilingOffsetDynamic", vec4([1.0, 1.0, 0.0, 0.0])),
        ("m_Materials", Value::Array(vec![material])),
        (
            "m_Positions",
            Value::Array(points.iter().map(|&p| v3(p)).collect()),
        ),
        ("m_Parameters.widthMultiplier", f(width.0)),
        ("m_Parameters.widthCurve", keys(width.1)),
        ("m_Parameters.colorGradient", colors),
        ("m_Parameters.alignment", Value::Int(alignment)),
        ("m_Parameters.textureMode", Value::Int(texture_mode)),
        (
            "m_Parameters.textureScale",
            obj(
                "Vector2f",
                vec![("x", f(texture_scale[0])), ("y", f(texture_scale[1]))],
            ),
        ),
        ("m_Parameters.shadowBias", f(0.5)),
        ("m_UseWorldSpace", Value::Bool(world)),
        ("m_Loop", Value::Bool(looped)),
        ("m_ApplyActiveColorSpace", Value::Bool(true)),
    ]
}

/// An `AnimationCurve` through `points` (time, value), straight between them.
fn keys(points: &[(f32, f32)]) -> Value {
    let slope = |a: (f32, f32), b: (f32, f32)| (b.1 - a.1) / (b.0 - a.0);
    let keys = (0..points.len())
        .map(|i| {
            let in_slope = if i > 0 {
                slope(points[i - 1], points[i])
            } else {
                0.0
            };
            let out_slope = points
                .get(i + 1)
                .map_or(0.0, |&next| slope(points[i], next));
            obj(
                "Keyframe",
                vec![
                    ("time", f(points[i].0)),
                    ("value", f(points[i].1)),
                    ("inSlope", f(in_slope)),
                    ("outSlope", f(out_slope)),
                    ("weightedMode", Value::Int(0)),
                    ("inWeight", f(1.0 / 3.0)),
                    ("outWeight", f(1.0 / 3.0)),
                ],
            )
        })
        .collect();
    obj(
        "AnimationCurve",
        vec![
            ("m_Curve", Value::Array(keys)),
            ("m_PreInfinity", Value::Int(2)),
            ("m_PostInfinity", Value::Int(2)),
            ("m_RotationOrder", Value::Int(4)),
        ],
    )
}

/// A `MinMaxCurve` in mode `state` (0 constant, 1 curve, 3 two constants).
fn curve(state: u64, scalar: f32, min_scalar: f32, points: &[(f32, f32)]) -> Value {
    obj(
        "MinMaxCurve",
        vec![
            ("minMaxState", u(state)),
            ("scalar", f(scalar)),
            ("minScalar", f(min_scalar)),
            ("maxCurve", keys(points)),
            ("minCurve", keys(points)),
        ],
    )
}

fn constant(x: f32) -> Value {
    curve(0, x, x, &[(0.0, 1.0), (1.0, 1.0)])
}

fn between(lo: f32, hi: f32) -> Value {
    curve(3, hi, lo, &[(0.0, 1.0), (1.0, 1.0)])
}

fn over_life(scalar: f32, points: &[(f32, f32)]) -> Value {
    curve(1, scalar, scalar, points)
}

/// A `Gradient` of `colors` (time, rgb) and `alphas` (time, alpha), at most eight each.
fn gradient(colors: &[(f32, [f32; 3])], alphas: &[(f32, f32)]) -> Value {
    let time = |t: f32| u((t.clamp(0.0, 1.0) * 65535.0).round() as u64);
    let mut fields: Vec<(String, Value)> = (0..8)
        .map(|i| {
            let [r, g, b] = colors.get(i).map_or([0.0; 3], |c| c.1);
            (
                format!("key{i}"),
                rgba([r, g, b, alphas.get(i).map_or(0.0, |a| a.1)]),
            )
        })
        .collect();
    fields.extend((0..8).map(|i| {
        (
            format!("ctime{i}"),
            colors.get(i).map_or(u(0), |c| time(c.0)),
        )
    }));
    fields.extend((0..8).map(|i| {
        (
            format!("atime{i}"),
            alphas.get(i).map_or(u(0), |a| time(a.0)),
        )
    }));
    fields.extend([
        ("m_Mode".to_owned(), u(0)),
        ("m_ColorSpace".to_owned(), Value::Int(0)),
        ("m_NumColorKeys".to_owned(), u(colors.len() as u64)),
        ("m_NumAlphaKeys".to_owned(), u(alphas.len() as u64)),
    ]);
    Value::Object(Object {
        type_name: "Gradient".into(),
        fields,
    })
}

/// A `MinMaxGradient` that is `c` everywhere.
fn color(c: [f32; 4]) -> Value {
    let rgb = [c[0], c[1], c[2]];
    let g = gradient(&[(0.0, rgb), (1.0, rgb)], &[(0.0, c[3]), (1.0, c[3])]);
    obj(
        "MinMaxGradient",
        vec![
            ("minMaxState", u(0)),
            ("minColor", rgba(c)),
            ("maxColor", rgba(c)),
            ("maxGradient", g.clone()),
            ("minGradient", g),
        ],
    )
}

/// A `MinMaxGradient` picking `a` or `b` (or a blend) per particle.
fn two_colors(a: [f32; 4], b: [f32; 4]) -> Value {
    let g = gradient(&[(0.0, [1.0; 3])], &[(0.0, 1.0)]);
    obj(
        "MinMaxGradient",
        vec![
            ("minMaxState", u(2)),
            ("minColor", rgba(a)),
            ("maxColor", rgba(b)),
            ("maxGradient", g.clone()),
            ("minGradient", g),
        ],
    )
}

/// A `SubEmitterData` firing the `ParticleSystem` `emitter` on `kind` (0 birth, 2 death),
/// inheriting `properties`.
fn sub_emitter(emitter: i64, kind: i64, properties: i64) -> Value {
    obj(
        "SubEmitterData",
        vec![
            ("emitter", pptr(0, emitter)),
            ("type", Value::Int(kind)),
            ("properties", Value::Int(properties)),
            ("emitProbability", f(1.0)),
        ],
    )
}

/// A burst of `count` at `time` once per cycle of `interval` (forever when `cycles` is 0).
fn burst(time: f32, count: f32, cycles: i64, interval: f32) -> Value {
    obj(
        "ParticleSystemEmissionBurst",
        vec![
            ("time", f(time)),
            ("countCurve", constant(count)),
            ("cycleCount", Value::Int(cycles)),
            ("repeatInterval", f(interval)),
            ("probability", f(1.0)),
        ],
    )
}

/// A `MinMaxGradient` following `g` over the particle's life.
fn over_life_color(g: Value) -> Value {
    obj(
        "MinMaxGradient",
        vec![
            ("minMaxState", u(1)),
            ("minColor", rgba([1.0; 4])),
            ("maxColor", rgba([1.0; 4])),
            ("maxGradient", g.clone()),
            ("minGradient", g),
        ],
    )
}

fn multi_mode(value: f32) -> Value {
    obj(
        "MultiModeParameter",
        vec![
            ("value", f(value)),
            ("mode", Value::Int(0)),
            ("spread", f(0.0)),
            ("speed", constant(1.0)),
        ],
    )
}

/// The fields every system shares: looping for `duration` seconds from load, world space,
/// local scaling, the fixed `seed`, `max` particles, and a `shape` (type, radius and cone angle)
/// at unit scale.
fn system_fields(
    go: i64,
    duration: f32,
    seed: i64,
    max: i64,
    shape: (i64, f32, f32),
) -> Vec<(&'static str, Value)> {
    let (shape_type, radius, angle) = shape;
    vec![
        ("m_GameObject", pptr(0, go)),
        ("lengthInSec", f(duration)),
        ("simulationSpeed", f(1.0)),
        ("looping", Value::Bool(true)),
        ("playOnAwake", Value::Bool(true)),
        ("autoRandomSeed", Value::Bool(false)),
        ("startDelay", constant(0.0)),
        ("moveWithTransform", Value::Int(1)),
        ("scalingMode", Value::Int(1)),
        ("randomSeed", Value::Int(seed)),
        ("InitialModule.enabled", Value::Bool(true)),
        ("InitialModule.startRotation", constant(0.0)),
        ("InitialModule.maxNumParticles", Value::Int(max)),
        ("ShapeModule.enabled", Value::Bool(true)),
        ("ShapeModule.type", Value::Int(shape_type)),
        ("ShapeModule.angle", f(angle)),
        ("ShapeModule.length", f(5.0)),
        ("ShapeModule.radiusThickness", f(1.0)),
        ("ShapeModule.m_Scale", v3([1.0; 3])),
        ("ShapeModule.radius", multi_mode(radius)),
        ("ShapeModule.arc", multi_mode(360.0)),
        ("EmissionModule.enabled", Value::Bool(true)),
        ("EmissionModule.rateOverDistance", constant(0.0)),
    ]
}

/// Renderer fields: material `material`, `m_RenderMode` `mode`, `m_SortMode` `sort`, mesh
/// `mesh` (0 for none); no lightmap, probes off (Unity's defaults for a particle renderer).
fn particle_renderer(
    go: i64,
    material: i64,
    mode: u64,
    sort: u64,
    mesh: i64,
) -> Vec<(&'static str, Value)> {
    vec![
        ("m_GameObject", pptr(0, go)),
        ("m_Enabled", Value::Bool(true)),
        ("m_RenderingLayerMask", u(1)),
        ("m_LightmapIndex", u(RendererBase::LIGHTMAP_NONE.into())),
        (
            "m_LightmapIndexDynamic",
            u(RendererBase::LIGHTMAP_NONE.into()),
        ),
        ("m_LightmapTilingOffset", vec4([1.0, 1.0, 0.0, 0.0])),
        ("m_LightmapTilingOffsetDynamic", vec4([1.0, 1.0, 0.0, 0.0])),
        ("m_Materials", Value::Array(vec![pptr(0, material)])),
        ("m_RenderMode", u(mode)),
        ("m_SortMode", u(sort)),
        ("m_MaxParticleSize", f(0.5)),
        ("m_LengthScale", f(2.0)),
        ("m_ApplyActiveColorSpace", Value::Bool(true)),
        ("m_AllowRoll", Value::Bool(true)),
        ("m_Mesh", pptr(0, mesh)),
    ]
}

/// A `size` x `size` RGBA32 image whose texel `(x, y)` (rows bottom up, as Unity stores them)
/// is `texel(u, v)` at its centre.
fn image(size: usize, texel: impl Fn(f32, f32) -> [u8; 4]) -> Vec<u8> {
    (0..size * size)
        .flat_map(|k| {
            texel(
                ((k % size) as f32 + 0.5) / size as f32,
                ((k / size) as f32 + 0.5) / size as f32,
            )
        })
        .collect()
}

/// Brightness of a soft round dot of `radius` (UV units) around (0.5, 0.5).
fn dot(u: f32, v: f32, radius: f32) -> f32 {
    let r = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt() / radius;
    (1.0 - r).clamp(0.0, 1.0).powi(2)
}

/// The unit cube's mesh (normals out, UV0 per face).
fn cube_mesh() -> Value {
    let (mut verts, mut idx) = (Vec::new(), Vec::new());
    let ([x0, y0, z0], [x1, y1, z1]) = ([-0.5; 3], [0.5; 3]);
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1.0, 0.0, 0.0],
            [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [x0, y0, z0]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
        ),
        (
            [0.0, 0.0, 1.0],
            [[x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [x0, y0, z1]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
        ),
    ];
    for (n, c) in faces {
        push_quad(n, c, &mut verts, &mut idx);
    }
    lit_mesh("Cube", &verts, &idx, false)
}

/// The particle world described in the module documentation.
pub fn particle_world_bundle() -> Vec<u8> {
    let mut trees = lit_trees();
    trees.extend([
        (CLASS_PARTICLE_SYSTEM, system_tree()),
        (CLASS_PARTICLE_SYSTEM_RENDERER, renderer_tree()),
        (CLASS_LINE_RENDERER, line_tree()),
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
    w.put(1301, L_MESH, &cube_mesh());

    // Shaders, materials and textures.
    let shaders = [
        (1000, "Standard"),
        (1001, "Particles/Standard Unlit"),
        (1002, "Legacy Shaders/Particles/Additive"),
    ];
    for (id, name) in shaders {
        w.put_fields(id, L_SHADER, vec![("m_ParsedForm.m_Name", s(name))]);
    }
    let plain = |name, rgb: [f32; 3]| {
        let floats = [("_Glossiness", 0.3), ("_Metallic", 0.0)];
        standard_material(
            name,
            &[],
            4,
            &[],
            &floats,
            [rgb[0], rgb[1], rgb[2], 1.0],
            [0.0, 0.0, 0.0, 1.0],
        )
    };
    w.put_fields(1200, L_MAT, plain("Floor", [0.3, 0.3, 0.33]));
    // Particles/Standard Unlit in Fade mode: SrcAlpha / OneMinusSrcAlpha, no depth writes.
    let water_floats = [
        ("_Mode", 2.0),
        ("_SrcBlend", 5.0),
        ("_DstBlend", 10.0),
        ("_ZWrite", 0.0),
        ("_Cull", 0.0),
    ];
    let water_colors = [("_Color", [1.0; 4])];
    let water = material_fields(
        "Water",
        1001,
        &[],
        4,
        &[("_MainTex", 1101)],
        &water_floats,
        &water_colors,
    );
    w.put_fields(1201, L_MAT, water);
    let fire_colors = [("_TintColor", [0.5, 0.5, 0.5, 0.5])];
    let fire = material_fields(
        "Fire",
        1002,
        &[],
        4,
        &[("_MainTex", 1102)],
        &[("_InvFade", 1.0)],
        &fire_colors,
    );
    w.put_fields(1202, L_MAT, fire);
    w.put_fields(1203, L_MAT, plain("Crate", [1.0, 0.55, 0.15]));
    let spark_colors = [("_TintColor", [0.5; 4])];
    let spark = material_fields(
        "Spark",
        1002,
        &[],
        4,
        &[("_MainTex", 1101)],
        &[("_InvFade", 1.0)],
        &spark_colors,
    );
    w.put_fields(1204, L_MAT, spark);
    let streak = material_fields(
        "Streak",
        1002,
        &[],
        4,
        &[("_MainTex", 1103)],
        &[("_InvFade", 1.0)],
        &spark_colors,
    );
    w.put_fields(1205, L_MAT, streak);
    let glow = material_fields(
        "Glow",
        1001,
        &[],
        4,
        &[("_MainTex", 1103)],
        &water_floats,
        &water_colors,
    );
    w.put_fields(1206, L_MAT, glow);
    let tex = |name, size, data| LitTexture {
        name,
        size,
        format: 4,
        mips: 1,
        images: 1,
        color_space: 1,
        wrap: 1,
        data,
    };
    // A soft white dot, faded out by alpha.
    let soft = image(32, |x, y| {
        [255, 255, 255, (dot(x, y, 0.5) * 255.0).round() as u8]
    });
    w.put_fields(1101, L_TEX, tex("SoftDot", 32, soft).fields());
    // A 2x2 sheet of flame frames shrinking from the top-left tile (frame 0) to the bottom-right.
    let flames = image(64, |x, y| {
        let (col, row_from_top) = ((x * 2.0) as usize, 1 - (y * 2.0) as usize);
        let frame = row_from_top * 2 + col;
        let b = dot(
            (x * 2.0).fract(),
            (y * 2.0).fract(),
            0.5 - 0.08 * frame as f32,
        );
        let level = (b * 255.0).round() as u8;
        [level, level, level, level]
    });
    w.put_fields(1102, L_TEX, tex("FlameSheet", 64, flames).fields());
    // A soft white line along U, faded out across it by alpha.
    let line = image(32, |_, y| {
        [
            255,
            255,
            255,
            ((1.0 - (2.0 * y - 1.0).abs()).powi(2) * 255.0).round() as u8,
        ]
    });
    w.put_fields(1103, L_TEX, tex("SoftLine", 32, line).fields());

    // The particle systems, each on its own GameObject (base, +1 Transform, +2 ParticleSystem,
    // +3 ParticleSystemRenderer).
    let mut system = |base: i64, name: &str, pos: [f32; 3], up: bool, fields, renderer| {
        w.put(
            base,
            L_GO,
            &game_object(name, &[base + 1, base + 2, base + 3]),
        );
        // Particle systems emit along their local +Z; turned -90° about X, that is up.
        let rotation = if up {
            euler([-90.0, 0.0, 0.0])
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        w.put(base + 1, L_TR, &transform_q(base, pos, rotation));
        w.put_fields(base + 2, P_SYSTEM, fields);
        w.put_fields(base + 3, P_RENDERER, renderer);
    };
    let [fountain_max, fire_max, cubes_max, rockets_max, sparks_max, trail_max] =
        PARTICLE_MAX_PARTICLES;
    let mut fountain = system_fields(20, 5.0, 1234, fountain_max, (4, 0.1, 15.0));
    fountain.extend([
        ("InitialModule.startLifetime", constant(1.5)),
        ("InitialModule.startSpeed", between(4.0, 5.0)),
        ("InitialModule.startColor", color([0.55, 0.8, 1.0, 1.0])),
        ("InitialModule.startSize", constant(0.15)),
        ("InitialModule.gravityModifier", constant(1.0)),
        ("EmissionModule.rateOverTime", constant(60.0)),
        ("ColorModule.enabled", Value::Bool(true)),
        (
            "ColorModule.gradient",
            over_life_color(gradient(
                &[(0.0, [1.0; 3]), (1.0, [1.0; 3])],
                &[(0.0, 1.0), (0.6, 0.8), (1.0, 0.0)],
            )),
        ),
    ]);
    let renderer = particle_renderer(20, 1201, 0, 1, 0);
    system(
        20,
        PARTICLE_SYSTEM_NAMES[0],
        PARTICLE_FOUNTAIN_POSITION,
        true,
        fountain,
        renderer,
    );

    let mut fire = system_fields(30, 5.0, 77, fire_max, (0, 0.25, 0.0));
    fire.extend([
        ("InitialModule.startLifetime", between(0.9, 1.3)),
        ("InitialModule.startSpeed", constant(0.5)),
        ("InitialModule.startColor", color([1.0; 4])),
        ("InitialModule.startSize", between(0.5, 0.7)),
        ("InitialModule.startRotation", between(0.0, TAU)),
        ("InitialModule.gravityModifier", constant(-0.3)),
        ("EmissionModule.rateOverTime", constant(30.0)),
        ("SizeModule.enabled", Value::Bool(true)),
        (
            "SizeModule.curve",
            over_life(1.0, &[(0.0, 1.0), (1.0, 0.2)]),
        ),
        ("ColorModule.enabled", Value::Bool(true)),
        (
            "ColorModule.gradient",
            over_life_color(gradient(
                &[
                    (0.0, [1.0, 0.9, 0.4]),
                    (0.5, [1.0, 0.5, 0.1]),
                    (1.0, [0.8, 0.15, 0.05]),
                ],
                &[(0.0, 0.0), (0.15, 1.0), (1.0, 0.0)],
            )),
        ),
        ("UVModule.enabled", Value::Bool(true)),
        ("UVModule.fps", f(30.0)),
        (
            "UVModule.frameOverTime",
            over_life(0.9999, &[(0.0, 0.0), (1.0, 1.0)]),
        ),
        ("UVModule.startFrame", constant(0.0)),
        ("UVModule.tilesX", Value::Int(2)),
        ("UVModule.tilesY", Value::Int(2)),
        ("UVModule.cycles", f(1.0)),
    ]);
    system(
        30,
        PARTICLE_SYSTEM_NAMES[1],
        PARTICLE_FIRE_POSITION,
        false,
        fire,
        particle_renderer(30, 1202, 0, 0, 0),
    );

    let mut cubes = system_fields(40, 3.0, 5, cubes_max, (4, 0.2, 20.0));
    cubes.extend([
        ("InitialModule.startLifetime", constant(1.4)),
        ("InitialModule.startSpeed", between(2.5, 3.5)),
        ("InitialModule.startColor", color([1.0; 4])),
        ("InitialModule.startSize", constant(0.25)),
        ("InitialModule.startRotation", between(0.0, TAU)),
        ("InitialModule.gravityModifier", constant(1.0)),
        ("EmissionModule.rateOverTime", constant(0.0)),
        ("EmissionModule.m_BurstCount", Value::Int(1)),
        (
            "EmissionModule.m_Bursts",
            Value::Array(vec![burst(0.0, 8.0, 0, 0.5)]),
        ),
    ]);
    system(
        40,
        PARTICLE_SYSTEM_NAMES[2],
        PARTICLE_CUBES_POSITION,
        true,
        cubes,
        particle_renderer(40, 1203, 4, 0, 1301),
    );

    // Fireworks: rockets that leave a trail and burst into sparks of their color.
    let mut rockets = system_fields(60, 2.0, 99, rockets_max, (4, 0.05, 5.0));
    rockets.extend([
        ("InitialModule.startLifetime", constant(0.7)),
        ("InitialModule.startSpeed", between(6.5, 7.5)),
        (
            "InitialModule.startColor",
            two_colors([1.0, 0.3, 0.8, 1.0], [0.3, 0.8, 1.0, 1.0]),
        ),
        ("InitialModule.startSize", constant(0.12)),
        ("InitialModule.gravityModifier", constant(1.0)),
        ("EmissionModule.rateOverTime", constant(1.5)),
        ("SubModule.enabled", Value::Bool(true)),
        (
            "SubModule.subEmitters",
            Value::Array(vec![sub_emitter(66, 2, 1), sub_emitter(70, 0, 0)]),
        ),
    ]);
    let renderer = particle_renderer(60, 1204, 0, 0, 0);
    system(
        60,
        PARTICLE_SYSTEM_NAMES[3],
        PARTICLE_ROCKETS_POSITION,
        true,
        rockets,
        renderer,
    );
    let mut sparks = system_fields(64, 1.0, 7, sparks_max, (0, 0.05, 0.0));
    sparks.extend([
        ("InitialModule.startLifetime", between(0.8, 1.3)),
        ("InitialModule.startSpeed", between(2.0, 3.0)),
        ("InitialModule.startColor", color([1.0; 4])),
        ("InitialModule.startSize", constant(0.08)),
        ("InitialModule.gravityModifier", constant(0.4)),
        ("EmissionModule.rateOverTime", constant(0.0)),
        ("EmissionModule.m_BurstCount", Value::Int(1)),
        (
            "EmissionModule.m_Bursts",
            Value::Array(vec![burst(0.0, 40.0, 1, 0.01)]),
        ),
        ("ColorModule.enabled", Value::Bool(true)),
        (
            "ColorModule.gradient",
            over_life_color(gradient(
                &[(0.0, [1.0; 3]), (1.0, [1.0, 0.6, 0.3])],
                &[(0.0, 1.0), (0.7, 0.8), (1.0, 0.0)],
            )),
        ),
    ]);
    sparks.extend([
        ("TrailModule.enabled", Value::Bool(true)),
        ("TrailModule.ratio", f(1.0)),
        ("TrailModule.lifetime", constant(0.25)),
        ("TrailModule.minVertexDistance", f(0.05)),
        ("TrailModule.ribbonCount", Value::Int(1)),
        ("TrailModule.dieWithParticles", Value::Bool(true)),
        ("TrailModule.sizeAffectsWidth", Value::Bool(true)),
        ("TrailModule.inheritParticleColor", Value::Bool(true)),
        ("TrailModule.colorOverLifetime", color([1.0; 4])),
        (
            "TrailModule.widthOverTrail",
            over_life(1.0, &[(0.0, 1.0), (1.0, 0.2)]),
        ),
        (
            "TrailModule.colorOverTrail",
            over_life_color(gradient(&[(0.0, [1.0; 3])], &[(0.0, 1.0), (1.0, 0.0)])),
        ),
    ]);
    let mut renderer = particle_renderer(64, 1204, 0, 0, 0);
    for (name, value) in &mut renderer {
        if *name == "m_Materials" {
            *value = Value::Array(vec![pptr(0, 1204), pptr(0, 1205)]);
        }
    }
    system(
        64,
        PARTICLE_SYSTEM_NAMES[4],
        PARTICLE_ROCKETS_POSITION,
        false,
        sparks,
        renderer,
    );
    let mut trail = system_fields(68, 1.0, 11, trail_max, (0, 0.02, 0.0));
    trail.extend([
        ("InitialModule.startLifetime", constant(0.5)),
        ("InitialModule.startSpeed", constant(0.0)),
        ("InitialModule.startColor", color([1.0, 0.85, 0.6, 1.0])),
        ("InitialModule.startSize", constant(0.06)),
        ("EmissionModule.rateOverTime", constant(0.0)),
        ("EmissionModule.rateOverDistance", constant(12.0)),
        ("ColorModule.enabled", Value::Bool(true)),
        (
            "ColorModule.gradient",
            over_life_color(gradient(&[(0.0, [1.0; 3])], &[(0.0, 0.8), (1.0, 0.0)])),
        ),
    ]);
    system(
        68,
        PARTICLE_SYSTEM_NAMES[5],
        PARTICLE_ROCKETS_POSITION,
        false,
        trail,
        particle_renderer(68, 1201, 0, 1, 0),
    );

    // The lines, each on its own GameObject (base, +1 Transform, +2 LineRenderer).
    let mut line = |base: i64, name: &str, (pos, rotation): ([f32; 3], [f32; 4]), fields| {
        w.put(base, L_GO, &game_object(name, &[base + 1, base + 2]));
        w.put(base + 1, L_TR, &transform_q(base, pos, rotation));
        w.put_fields(base + 2, P_LINE, fields);
    };
    let still = ([0.0; 3], [0.0, 0.0, 0.0, 1.0]);
    let arc = |half: f32, (low, high): (f32, f32), z: f32| -> Vec<[f32; 3]> {
        (0..9)
            .map(|i| {
                let x = half * (i as f32 / 4.0 - 1.0);
                [x, low + (high - low) * (1.0 - (x / half).powi(2)), z]
            })
            .collect()
    };
    let laser = line_fields(
        100,
        pptr(0, 1205),
        &arc(3.5, (0.3, 2.5), 2.5),
        (0.06, &[(0.0, 1.0), (1.0, 0.5)]),
        gradient(
            &[(0.0, [0.3, 1.0, 0.4]), (1.0, [0.3, 0.8, 1.0])],
            &[(0.0, 1.0)],
        ),
        (0, 0, [1.0; 2]),
        (true, false),
    );
    line(100, LINE_RENDERER_NAMES[0], still, laser);
    let circle: Vec<[f32; 3]> = (0..24)
        .map(|i| i as f32 / 24.0 * TAU)
        .map(|a| [a.cos(), a.sin(), 0.0])
        .collect();
    let ring = line_fields(
        103,
        pptr(0, 1206),
        &circle,
        (0.12, &[(0.0, 1.0), (1.0, 1.0)]),
        gradient(
            &[
                (0.0, [1.0, 0.5, 0.1]),
                (0.5, [1.0, 0.9, 0.2]),
                (1.0, [1.0, 0.5, 0.1]),
            ],
            &[(0.0, 1.0)],
        ),
        (1, 1, [2.0, 1.0]),
        (false, true),
    );
    line(
        103,
        LINE_RENDERER_NAMES[1],
        (LINE_RING_POSITION, euler([90.0, 0.0, 0.0])),
        ring,
    );
    // Any object in the first external file (Unity's default resources) stands for the
    // built-in "Default-Line" material.
    let grey = [0.15, 0.15, 0.18];
    let wire = line_fields(
        106,
        pptr(1, 10_306),
        &arc(4.0, (3.0, 2.4), 5.5),
        (0.03, &[(0.0, 1.0), (1.0, 1.0)]),
        gradient(&[(0.0, grey), (1.0, grey)], &[(0.0, 1.0)]),
        (0, 0, [1.0; 2]),
        (true, false),
    );
    line(106, LINE_RENDERER_NAMES[2], still, wire);
    let mut hidden = line_fields(
        109,
        pptr(0, 1206),
        &[[-1.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
        (0.1, &[(0.0, 1.0), (1.0, 1.0)]),
        gradient(&[(0.0, [1.0; 3])], &[(0.0, 1.0)]),
        (0, 0, [1.0; 2]),
        (true, false),
    );
    hidden[1].1 = Value::Bool(false);
    line(109, LINE_RENDERER_NAMES[3], still, hidden);

    // A realtime sun (base, +1 Transform, +2 Light) and a flat grey-blue ambient probe.
    w.put(50, L_GO, &game_object("Directional Light", &[51, 52]));
    w.put(
        51,
        L_TR,
        &transform_q(50, [0.0, 3.0, 0.0], euler([50.0, -30.0, 0.0])),
    );
    w.put_fields(
        52,
        L_LIGHT,
        light_fields(50, 1, [1.0, 0.95, 0.9], 1.0, 10.0, 4),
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
            ("m_Sun", pptr(0, 52)),
        ],
    );

    // Spawn and scene descriptor.
    let (spawn, spawn_yaw) = PARTICLE_WORLD_SPAWN;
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
    w.finish("CAB-synthetic-particle-world")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::PPtr;
    use crate::lines::{read_line_renderers, LineAlignment, LineTextureMode};
    use crate::particles::{
        read_particle_systems, MinMaxCurveMode, ParticleRenderMode, ParticleSortMode, ShapeType,
        SimulationSpace, SubEmitter, SubEmitterType, TrailMode,
    };
    use crate::scene::Scene;
    use crate::{LoadOptions, LoadedBundle};

    #[test]
    fn particle_world_line_renderers() {
        let b = LoadedBundle::from_bytes(particle_world_bundle(), &LoadOptions::default()).unwrap();
        let scene = Scene::build(&b).unwrap();
        let lines = read_line_renderers(&b, &scene);
        let names: Vec<&str> = lines
            .iter()
            .map(|l| scene.nodes[l.node].name.as_str())
            .collect();
        assert_eq!(names, LINE_RENDERER_NAMES);
        assert!(lines.iter().all(|l| l.active_in_hierarchy));
        let [laser, ring, wire, hidden] = [0, 1, 2, 3].map(|k| &lines[k].line);
        let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);

        assert_eq!((laser.positions.len(), laser.width_multiplier), (9, 0.06));
        assert!(
            close(&laser.positions[4], &[0.0, 2.5, 2.5])
                && close(&laser.positions[8], &[3.5, 0.3, 2.5])
        );
        assert!(close(
            &[
                laser.width_curve.evaluate(0.0),
                laser.width_curve.evaluate(1.0)
            ],
            &[1.0, 0.5]
        ));
        assert_eq!(
            (laser.alignment, laser.texture_mode),
            (LineAlignment::View, LineTextureMode::Stretch)
        );
        assert!(laser.use_world_space && !laser.looped && laser.apply_active_color_space);
        assert!(close(
            &laser.color_gradient.evaluate(1.0),
            &[0.3, 0.8, 1.0, 1.0]
        ));
        assert_eq!(
            laser.base.materials,
            [PPtr {
                file_id: 0,
                path_id: 1205
            }]
        );

        assert_eq!(
            (ring.positions.len(), ring.alignment),
            (24, LineAlignment::TransformZ)
        );
        assert_eq!(
            (ring.texture_mode, ring.texture_scale),
            (LineTextureMode::Tile, [2.0, 1.0])
        );
        assert!(!ring.use_world_space && ring.looped);
        assert!(close(&ring.positions[6], &[0.0, 1.0, 0.0]));
        assert!(close(
            &ring.color_gradient.evaluate(0.5),
            &[1.0, 0.9, 0.2, 1.0]
        ));
        let world = scene.world_matrices();
        assert!(close(&world[lines[1].node][12..15], &LINE_RING_POSITION));
        // Turned 90 degrees about X: the ring's Transform Z points down.
        assert!(close(&world[lines[1].node][8..11], &[0.0, -1.0, 0.0]));

        assert_eq!(
            wire.base.materials,
            [PPtr {
                file_id: 1,
                path_id: 10_306
            }]
        );
        assert!(wire.base.enabled && !hidden.base.enabled);
    }

    #[test]
    fn particle_world_systems_and_renderers() {
        let b = LoadedBundle::from_bytes(particle_world_bundle(), &LoadOptions::default()).unwrap();
        let scene = Scene::build(&b).unwrap();
        let systems = read_particle_systems(&b, &scene);
        let names: Vec<&str> = systems
            .iter()
            .map(|p| scene.nodes[p.node].name.as_str())
            .collect();
        assert_eq!(names, PARTICLE_SYSTEM_NAMES);
        assert!(systems
            .iter()
            .all(|p| p.active_in_hierarchy && p.renderer.is_some()));
        for (p, max) in systems.iter().zip(PARTICLE_MAX_PARTICLES) {
            let s = &p.system;
            assert_eq!(s.initial.max_num_particles, max);
            assert_eq!(
                (
                    s.duration > 0.0,
                    s.simulation_speed,
                    s.looping,
                    s.play_on_awake
                ),
                (true, 1.0, true, true)
            );
            assert_eq!(
                (s.simulation_space, s.auto_random_seed),
                (SimulationSpace::World, false)
            );
            assert_eq!(s.shape.scale, [1.0; 3]);
        }

        let fountain = &systems[0].system;
        assert_eq!(fountain.random_seed, 1234);
        let shape = &fountain.shape;
        assert_eq!(
            (shape.shape_type, shape.angle, shape.radius),
            (ShapeType::Cone, 15.0, 0.1)
        );
        assert_eq!(
            fountain.initial.start_speed.mode,
            MinMaxCurveMode::TwoConstants
        );
        assert_eq!(
            (
                fountain.initial.start_speed.min_scalar,
                fountain.initial.start_speed.scalar
            ),
            (4.0, 5.0)
        );
        assert_eq!(fountain.emission.rate_over_time.evaluate(0.5, 0.0), 60.0);
        assert_eq!(fountain.initial.gravity_modifier.evaluate(0.0, 0.0), 1.0);
        assert!(fountain.color.enabled);
        let faded = fountain.color.gradient.evaluate(1.0, 0.0);
        assert!(faded[3].abs() < 1e-4, "{faded:?}");
        let (_, renderer) = systems[0].renderer.as_ref().unwrap();
        assert_eq!(renderer.render_mode, ParticleRenderMode::Billboard);
        assert_eq!(renderer.sort_mode, ParticleSortMode::Distance);
        assert_eq!(
            (
                renderer.max_particle_size,
                renderer.apply_active_color_space
            ),
            (0.5, true)
        );
        assert_eq!(renderer.base.materials.len(), 1);

        let fire = &systems[1].system;
        assert_eq!(
            (fire.uv.enabled, fire.uv.tiles_x, fire.uv.tiles_y),
            (true, 2, 2)
        );
        assert!(fire.size.enabled && (fire.size.curve.evaluate(1.0, 0.0) - 0.2).abs() < 1e-5);
        assert_eq!(fire.shape.shape_type, ShapeType::Sphere);
        assert_eq!(fire.initial.gravity_modifier.evaluate(0.0, 0.0), -0.3);

        let cubes = &systems[2].system;
        assert_eq!(cubes.emission.bursts.len(), 1);
        let burst = &cubes.emission.bursts[0];
        assert_eq!(
            (
                burst.cycle_count,
                burst.repeat_interval,
                burst.count.evaluate(0.0, 0.0)
            ),
            (0, 0.5, 8.0)
        );
        let (_, renderer) = systems[2].renderer.as_ref().unwrap();
        assert_eq!(renderer.render_mode, ParticleRenderMode::Mesh);
        assert!(!renderer.mesh.is_null());
        let mesh = b
            .mesh(b.resolve(systems[2].object.file, renderer.mesh).unwrap())
            .unwrap();
        assert_eq!(mesh.name, "Cube");

        // The rockets fire the sparks when they die (in their color) and the trail as they fly.
        let rockets = &systems[3];
        let fired: Vec<(&str, SubEmitterType, u32)> = rockets
            .system
            .sub_emitters
            .sub_emitters
            .iter()
            .map(|e| {
                let r = b.resolve(rockets.object.file, e.emitter).unwrap();
                let child = systems.iter().find(|p| p.object == r).unwrap();
                (scene.nodes[child.node].name.as_str(), e.kind, e.properties)
            })
            .collect();
        let death = ("Sparks", SubEmitterType::Death, SubEmitter::INHERIT_COLOR);
        assert_eq!(fired, [death, ("Trail", SubEmitterType::Birth, 0)]);
        assert!(systems
            .iter()
            .enumerate()
            .all(|(k, p)| p.system.sub_emitters.enabled == (k == 3)));
        assert_eq!(
            systems[3].system.initial.start_color.mode,
            crate::particles::MinMaxGradientMode::TwoColors
        );

        // The sparks leave fading trails drawn with the renderer's second material.
        assert!(systems
            .iter()
            .enumerate()
            .all(|(k, p)| p.system.trails.enabled == (k == 4)));
        let trails = &systems[4].system.trails;
        assert_eq!(
            (trails.mode, trails.ratio, trails.min_vertex_distance),
            (TrailMode::PerParticle, 1.0, 0.05)
        );
        assert!(
            trails.die_with_particles && trails.size_affects_width && trails.inherit_particle_color
        );
        assert_eq!(trails.lifetime.evaluate(0.5, 0.0), 0.25);
        assert!((trails.width_over_trail.evaluate(1.0, 0.0) - 0.2).abs() < 1e-5);
        assert!(trails.color_over_trail.evaluate(1.0, 0.0)[3].abs() < 1e-4);
        let (_, renderer) = systems[4].renderer.as_ref().unwrap();
        let streak = b
            .resolve(systems[4].object.file, renderer.base.materials[1])
            .unwrap();
        assert_eq!(b.material(streak).unwrap().name, "Streak");
    }
}
