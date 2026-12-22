//! Fills constant buffers by variable name, the way Unity binds material properties and
//! built-in shader variables.

use std::collections::HashMap;

use import::avatar::MaterialAsset;
use shader_compiler::dxbc::{ConstantBuffer, Variable};
use shaderlab::{Property, PropertyKind, Shader};

use crate::math::{self, Mat4};

/// A value for a shader variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    /// Scalars or vectors (arrays: elements back to back, `columns` floats each).
    V(Vec<f32>),
    /// A matrix, `m[row][col]`.
    M(Mat4),
}

const CLASS_MATRIX_ROWS: u16 = 2;
const CLASS_MATRIX_COLUMNS: u16 = 3;
const BASE_FLOAT: u16 = 3;
const BASE_INT: u16 = 2;
const BASE_UINT: u16 = 19;
const BASE_BOOL: u16 = 1;

/// Builds a constant buffer's bytes: each variable `look` knows is written, the rest stay 0.
pub fn fill(cb: &ConstantBuffer, look: &dyn Fn(&str) -> Option<Val>) -> Vec<u8> {
    let size = (cb.size as usize).div_ceil(16) * 16;
    let mut out = vec![0u8; size.max(16)];
    for v in &cb.variables {
        if let Some(val) = look(&v.name) {
            write(&mut out, v, &val);
        }
    }
    out
}

fn put(out: &mut [u8], at: usize, bytes: [u8; 4]) {
    if let Some(d) = out.get_mut(at..at + 4) {
        d.copy_from_slice(&bytes);
    }
}

/// Writes one variable's value into a constant buffer's bytes.
pub fn write(out: &mut [u8], v: &Variable, val: &Val) {
    let base = v.offset as usize;
    let end = base + v.size as usize;
    let t = &v.ty;
    match (t.class, val) {
        (CLASS_MATRIX_COLUMNS | CLASS_MATRIX_ROWS, Val::M(m)) => {
            for (r, row) in m.iter().enumerate().take(usize::from(t.rows.min(4))) {
                for (c, x) in row.iter().enumerate().take(usize::from(t.columns.min(4))) {
                    let at = if t.class == CLASS_MATRIX_COLUMNS {
                        base + c * 16 + r * 4
                    } else {
                        base + r * 16 + c * 4
                    };
                    if at + 4 <= end {
                        put(out, at, x.to_le_bytes());
                    }
                }
            }
        }
        (0 | 1, Val::V(f)) => {
            let cols = usize::from(t.columns.max(1));
            let elems = usize::from(t.elements.max(1));
            for e in 0..elems {
                for c in 0..cols {
                    let Some(&x) = f.get(e * cols + c) else {
                        return;
                    };
                    let at = base + e * 16 + c * 4;
                    if at + 4 > end {
                        return;
                    }
                    let bytes = match t.base {
                        BASE_FLOAT => x.to_le_bytes(),
                        BASE_INT => (x as i32).to_le_bytes(),
                        BASE_UINT => (x as u32).to_le_bytes(),
                        BASE_BOOL => u32::from(x != 0.0).to_le_bytes(),
                        _ => x.to_le_bytes(),
                    };
                    put(out, at, bytes);
                }
            }
        }
        _ => {}
    }
}

/// sRGB → linear for one channel, with Unity's plain power above 1.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else if c < 1.0 {
        ((c + 0.055) / 1.055).powf(2.4)
    } else {
        c.powf(2.2)
    }
}

/// A material's property values as the shader sees them (linear project).
#[derive(Debug, Clone, Default)]
pub struct MaterialValues {
    /// By variable name: floats, colors (linearized), vectors, `_ST`, `_TexelSize`, `_HDR`.
    pub values: HashMap<String, Vec<f32>>,
    /// How many components of a property are converted to linear (animated values need the same).
    linearized: HashMap<String, usize>,
}

/// Measured in Unity: colors are converted unless they are `[HDR]`, other numbers only when they
/// are `[Gamma]`, and alpha never.
fn linearized_components(p: &Property) -> usize {
    let has = |name: &str| p.attributes.iter().any(|a| a.eq_ignore_ascii_case(name));
    match p.kind {
        PropertyKind::Color if !has("HDR") => 3,
        PropertyKind::Vector if has("Gamma") => 3,
        PropertyKind::Float | PropertyKind::Range(..) if has("Gamma") => 1,
        _ => 0,
    }
}

impl MaterialValues {
    /// Material values over shader defaults. `texture_size` gives the size of a texture
    /// property's bound texture (for `_TexelSize`).
    pub fn new(
        shader: &Shader,
        m: &MaterialAsset,
        texture_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    ) -> Self {
        let mat = &m.material;
        let mut values: HashMap<String, Vec<f32>> = HashMap::new();
        let mut linearized = HashMap::new();
        for (n, f) in &mat.floats {
            values.insert(n.clone(), vec![*f]);
        }
        for (n, i) in &mat.ints {
            values.insert(n.clone(), vec![*i as f32]);
        }
        for (n, c) in &mat.colors {
            values.insert(n.clone(), c.to_vec());
        }
        for p in &shader.properties {
            match p.kind {
                PropertyKind::Texture(_) => {
                    let st = mat
                        .textures
                        .iter()
                        .find(|(n, _)| *n == p.name)
                        .map_or([1.0, 1.0, 0.0, 0.0], |(_, t)| {
                            [t.scale[0], t.scale[1], t.offset[0], t.offset[1]]
                        });
                    values.insert(format!("{}_ST", p.name), st.to_vec());
                    let (w, h) = texture_size(&p.name).unwrap_or((4, 4));
                    let (w, h) = (w as f32, h as f32);
                    values.insert(
                        format!("{}_TexelSize", p.name),
                        vec![1.0 / w, 1.0 / h, w, h],
                    );
                    values.insert(format!("{}_HDR", p.name), vec![1.0, 1.0, 0.0, 0.0]);
                }
                _ => {
                    let size = match p.kind {
                        PropertyKind::Color | PropertyKind::Vector => 4,
                        _ => 1,
                    };
                    let value = values
                        .entry(p.name.clone())
                        .or_insert_with(|| p.default[..size].to_vec());
                    let converted = linearized_components(p);
                    if converted > 0 && linearized.insert(p.name.clone(), converted).is_none() {
                        for x in value.iter_mut().take(converted) {
                            *x = srgb_to_linear(*x);
                        }
                    }
                }
            }
        }
        // `dynamic_branch` keywords are variables that programs read.
        for k in &mat.valid_keywords {
            values.entry(k.clone()).or_insert_with(|| vec![1.0]);
        }
        MaterialValues { values, linearized }
    }

    /// A property with animated components applied over it.
    pub fn animated(&self, name: &str, over: &[Option<f32>; 4]) -> Vec<f32> {
        let mut v = self
            .values
            .get(name)
            .cloned()
            .unwrap_or_else(|| vec![0.0; 4]);
        let linearized = self.linearized.get(name).copied().unwrap_or(0);
        for (i, o) in over.iter().enumerate() {
            if let Some(x) = o {
                if v.len() <= i {
                    v.resize(i + 1, 0.0);
                }
                v[i] = if i < linearized {
                    srgb_to_linear(*x)
                } else {
                    *x
                };
            }
        }
        v
    }

    /// A float property (render state lookups).
    pub fn float(&self, name: &str) -> Option<f32> {
        self.values.get(name).and_then(|v| v.first().copied())
    }
}

/// Camera placement.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    /// World position.
    pub position: [f32; 3],
    /// World rotation (`[x, y, z, w]`); the camera looks along its +Z.
    pub rotation: [f32; 4],
    /// Vertical field of view in degrees.
    pub fov_y: f32,
    /// Near plane.
    pub near: f32,
    /// Far plane.
    pub far: f32,
    /// Render `_CameraDepthTexture` (`Camera.depthTextureMode` Depth). Directional shadows
    /// render it too, as in Unity.
    pub depth_texture: bool,
}

/// The kind of an additional (per-pixel, ForwardAdd) light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightKind {
    /// Point light.
    Point,
    /// Spot light with its full cone angle in degrees.
    Spot {
        /// `Light.spotAngle`.
        angle: f32,
    },
}

/// An additional light drawn per pixel by `ForwardAdd` passes.
#[derive(Debug, Clone, Copy)]
pub struct PixelLight {
    /// Point or spot.
    pub kind: LightKind,
    /// World position.
    pub position: [f32; 3],
    /// Rotation (spot lights shine along +Z).
    pub rotation: [f32; 4],
    /// Linear color × intensity.
    pub color: [f32; 3],
    /// `Light.range`.
    pub range: f32,
}

/// Unity's per-object pixel light limit (Quality setting "Pixel Light Count" 4) less the main light.
pub const MAX_PIXEL_LIGHTS: usize = 4;

impl PixelLight {
    /// `unity_WorldToLight`: maps world space to the light's attenuation space, where
    /// `dot(p, p)` is (distance / range)² and, for spots, `p.xy / p.w + 0.5` is the cookie UV.
    pub fn world_to_light(&self) -> Mat4 {
        let local = math::inverse(&math::trs(self.position, self.rotation, [self.range; 3]));
        match self.kind {
            LightKind::Point => local,
            LightKind::Spot { angle } => {
                // [uncertain] Unity builds this from a perspective matrix; this matches the
                // cookie footprint (UV edge at the cone edge) and the range falloff along +Z.
                let cot = 1.0 / (angle.to_radians() * 0.5).tan();
                let mut m = local;
                for k in 0..4 {
                    m[0][k] *= 0.5 * cot;
                    m[1][k] *= 0.5 * cot;
                    m[3][k] = local[2][k];
                }
                m
            }
        }
    }

    /// Uniforms a `ForwardAdd` draw uses for this light.
    pub fn values(&self) -> HashMap<&'static str, Val> {
        let mut m = HashMap::new();
        let p = self.position;
        m.insert("_WorldSpaceLightPos0", Val::V(vec![p[0], p[1], p[2], 1.0]));
        let c = self.color;
        m.insert("_LightColor0", Val::V(vec![c[0], c[1], c[2], 1.0]));
        m.insert("unity_WorldToLight", Val::M(self.world_to_light()));
        m.insert("_LightMatrix0", Val::M(self.world_to_light()));
        m.insert(
            "_LightPositionRange",
            Val::V(vec![p[0], p[1], p[2], 1.0 / self.range]),
        );
        m
    }
}

/// Directional light shadows (Unity's screen-space shadows, one cascade, stable fit).
#[derive(Debug, Clone, Copy)]
pub struct Shadows {
    /// `Light.shadowStrength`.
    pub strength: f32,
    /// `Light.shadowBias`.
    pub bias: f32,
    /// `Light.shadowNormalBias`.
    pub normal_bias: f32,
    /// `QualitySettings.shadowDistance`.
    pub distance: f32,
    /// Shadow map size in texels.
    pub resolution: u32,
    /// Soft shadows (PCF) rather than hard.
    pub soft: bool,
}

impl Default for Shadows {
    /// A new scene's directional light at the High quality level, distance 20.
    fn default() -> Self {
        Shadows {
            strength: 1.0,
            bias: 0.05,
            normal_bias: 0.4,
            distance: 20.0,
            resolution: 2048,
            soft: true,
        }
    }
}

/// The directional light's shadow camera for one frame.
#[derive(Debug, Clone, Copy)]
pub struct ShadowView {
    /// World to light view (light looks along its +Z; right-handed view like `unity_MatrixV`).
    pub view: Mat4,
    /// Orthographic GPU projection (reversed Z, Y flipped as for a render texture).
    pub proj: Mat4,
    /// `proj · view`.
    pub vp: Mat4,
    /// `unity_LightShadowBias`.
    pub bias: [f32; 4],
    /// `unity_WorldToShadow[0]`: world to shadow map texture coordinates and depth.
    pub world_to_shadow: Mat4,
}

impl ShadowView {
    /// Unity's stable fit for one cascade: a sphere around the camera frustum from the near
    /// plane to the shadow distance, viewed orthographically from the light and snapped to
    /// whole texels so the map doesn't swim.
    pub fn new(cam: &Camera, aspect: f32, light: &Lighting, s: &Shadows) -> Self {
        let (n, f) = (cam.near, s.distance.min(cam.far));
        let ty = (cam.fov_y.to_radians() / 2.0).tan();
        let k2 = ty * ty * (1.0 + aspect * aspect);
        let z = ((f + n) * (1.0 + k2) / 2.0).min(f);
        let r = ((f - z).powi(2) + f * f * k2).sqrt();
        let cam_fwd = math::vector(
            &math::trs([0.0; 3], cam.rotation, [1.0; 3]),
            [0.0, 0.0, 1.0],
        );
        let center: [f32; 3] = std::array::from_fn(|i| cam.position[i] + cam_fwd[i] * z);
        // Light space with the center snapped to texels.
        let rot = math::trs([0.0; 3], light.rotation, [1.0; 3]);
        let to_light = math::inverse(&rot);
        let texel = 2.0 * r / s.resolution as f32;
        let c = math::point(&to_light, center).map(|v| (v / texel).floor() * texel);
        // [uncertain] Unity pulls the near plane back toward the light
        // (`QualitySettings.shadowNearPlaneOffset`, 3) so casters outside the sphere still count.
        let (zn, zf) = (c[2] - r - 3.0, c[2] + r);
        let mut view = to_light;
        for x in &mut view[2] {
            *x = -*x;
        }
        // View space is right-handed (looks down −Z): z_view = −z_light.
        let proj = [
            [1.0 / r, 0.0, 0.0, -c[0] / r],
            [0.0, 1.0 / r, 0.0, -c[1] / r],
            // Reversed Z: z_light = zn → 1, zf → 0, from z_view = −z_light.
            [0.0, 0.0, 1.0 / (zf - zn), zf / (zf - zn)],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // The shadow map is a render texture too: flipped like the camera's.
        let mut proj = proj;
        math::flip_y(&mut proj);
        let vp = math::mul(&proj, &view);
        // [uncertain] Unity scales both biases by the texel size: depth bias in clip units of
        // the light's depth range, normal bias in world units along the normal.
        let bias = [
            -s.bias * texel / (zf - zn),
            1.0,
            s.normal_bias * texel * std::f32::consts::SQRT_2,
            0.0,
        ];
        // The map is a flipped render texture: its row 0 (v = 0) is clip y = +1 here.
        let tex = [
            [0.5, 0.0, 0.0, 0.5],
            [0.0, -0.5, 0.0, 0.5],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        ShadowView {
            view,
            proj,
            vp,
            bias,
            world_to_shadow: math::mul(&tex, &vp),
        }
    }

    /// Values a `ShadowCaster` draw into the light's map overrides.
    pub fn caster_values(&self) -> HashMap<&'static str, Val> {
        let mut m = HashMap::new();
        m.insert("unity_MatrixV", Val::M(self.view));
        m.insert("unity_MatrixInvV", Val::M(math::inverse(&self.view)));
        m.insert("glstate_matrix_projection", Val::M(self.proj));
        m.insert("unity_MatrixVP", Val::M(self.vp));
        m.insert("unity_MatrixInvVP", Val::M(math::inverse(&self.vp)));
        m.insert("unity_LightShadowBias", Val::V(self.bias.to_vec()));
        m
    }
}

/// One directional light plus flat ambient and optional per-pixel lights.
#[derive(Debug, Clone)]
pub struct Lighting {
    /// Light rotation; it shines along its +Z.
    pub rotation: [f32; 4],
    /// Linear color × intensity.
    pub color: [f32; 3],
    /// Flat ambient (linear), fed through L0 spherical harmonics.
    pub ambient: [f32; 3],
    /// Additional per-pixel lights (at most [`MAX_PIXEL_LIGHTS`] are drawn).
    pub lights: Vec<PixelLight>,
    /// Directional light shadows; `None` = off.
    pub shadows: Option<Shadows>,
}

impl Default for Lighting {
    /// Unity's new-scene directional light (rotation (50, −30, 0), warm white, intensity 1)
    /// and a neutral gray ambient.
    fn default() -> Self {
        Lighting {
            rotation: euler_deg([50.0, -30.0, 0.0]),
            color: [1.0, 0.9568627, 0.8392157].map(srgb_to_linear),
            ambient: [0.25, 0.25, 0.27],
            lights: Vec::new(),
            shadows: None,
        }
    }
}

/// Unity's `Quaternion.eulerAngles` (Z, X, Y order), in degrees.
pub fn euler_from_quat(q: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let sx = (2.0 * (w * x - y * z)).clamp(-1.0, 1.0);
    let ex = sx.asin();
    let ey = (2.0 * (w * y + x * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let ez = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (x * x + z * z));
    [ex, ey, ez].map(|a| {
        let d = a.to_degrees();
        if d.abs() < 0.0005 { 0.0 } else { d }
    })
}

/// Unity's `Quaternion.Euler` (Z, then X, then Y).
pub fn euler_deg(e: [f32; 3]) -> [f32; 4] {
    let [x, y, z] = e.map(|d| d.to_radians() * 0.5);
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    [
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ]
}

/// Values every draw in a frame shares.
pub fn frame_values(
    cam: &Camera,
    light: &Lighting,
    time: f32,
    width: u32,
    height: u32,
) -> HashMap<&'static str, Val> {
    let (w, h) = (width as f32, height as f32);
    let cam_to_world = math::trs(cam.position, cam.rotation, [1.0; 3]);
    let world_to_cam = math::inverse(&cam_to_world);
    // View space is right-handed: flip Z.
    let mut view = world_to_cam;
    for x in &mut view[2] {
        *x = -*x;
    }
    let proj = math::perspective_gl(cam.fov_y, w / h, cam.near, cam.far);
    // The camera renders into a render texture (see `scene::CameraTarget`): flipped.
    let gpu = math::gpu_projection_rt(&proj);
    let vp = math::mul(&gpu, &view);
    let forward = math::vector(
        &math::trs([0.0; 3], light.rotation, [1.0; 3]),
        [0.0, 0.0, 1.0],
    );
    let (n, f) = (cam.near, cam.far);
    let zx = -1.0 + f / n;
    let a = light.ambient;
    let mut m: HashMap<&'static str, Val> = HashMap::new();
    let v = |x: &[f32]| Val::V(x.to_vec());
    m.insert("_Time", v(&[time / 20.0, time, time * 2.0, time * 3.0]));
    m.insert(
        "_SinTime",
        v(&[
            (time / 8.0).sin(),
            (time / 4.0).sin(),
            (time / 2.0).sin(),
            time.sin(),
        ]),
    );
    m.insert(
        "_CosTime",
        v(&[
            (time / 8.0).cos(),
            (time / 4.0).cos(),
            (time / 2.0).cos(),
            time.cos(),
        ]),
    );
    m.insert("unity_DeltaTime", v(&[1.0 / 60.0, 60.0, 1.0 / 60.0, 60.0]));
    m.insert("_WorldSpaceCameraPos", v(&cam.position));
    // x = −1: rendering into a flipped render texture.
    m.insert("_ProjectionParams", v(&[-1.0, n, f, 1.0 / f]));
    m.insert("_ScreenParams", v(&[w, h, 1.0 + 1.0 / w, 1.0 + 1.0 / h]));
    m.insert("_ZBufferParams", v(&[zx, 1.0, zx / f, 1.0 / f]));
    m.insert("unity_OrthoParams", v(&[0.0, 0.0, 0.0, 0.0]));
    m.insert("unity_CameraProjection", Val::M(proj));
    m.insert("unity_CameraInvProjection", Val::M(math::inverse(&proj)));
    m.insert("unity_CameraToWorld", Val::M(cam_to_world));
    m.insert("unity_WorldToCamera", Val::M(world_to_cam));
    m.insert("glstate_matrix_projection", Val::M(gpu));
    m.insert("unity_MatrixInvP", Val::M(math::inverse(&gpu)));
    m.insert("unity_MatrixV", Val::M(view));
    m.insert("unity_MatrixInvV", Val::M(math::inverse(&view)));
    m.insert("unity_MatrixVP", Val::M(vp));
    m.insert("unity_MatrixInvVP", Val::M(math::inverse(&vp)));
    m.insert(
        "_WorldSpaceLightPos0",
        v(&[-forward[0], -forward[1], -forward[2], 0.0]),
    );
    m.insert(
        "_LightColor0",
        v(&[light.color[0], light.color[1], light.color[2], 1.0]),
    );
    m.insert("unity_SHAr", v(&[0.0, 0.0, 0.0, a[0]]));
    m.insert("unity_SHAg", v(&[0.0, 0.0, 0.0, a[1]]));
    m.insert("unity_SHAb", v(&[0.0, 0.0, 0.0, a[2]]));
    m.insert("unity_AmbientSky", v(&[a[0], a[1], a[2], 1.0]));
    m.insert("unity_AmbientEquator", v(&[a[0], a[1], a[2], 1.0]));
    m.insert("unity_AmbientGround", v(&[a[0], a[1], a[2], 1.0]));
    m.insert("unity_IndirectSpecColor", v(&[a[0], a[1], a[2], 1.0]));
    m.insert("unity_OcclusionMaskSelector", v(&[1.0, 0.0, 0.0, 0.0]));
    m.insert("unity_ProbesOcclusion", v(&[1.0, 1.0, 1.0, 1.0]));
    m.insert("unity_SpecCube0_HDR", v(&[1.0, 1.0, 0.0, 0.0]));
    m.insert("unity_SpecCube1_HDR", v(&[1.0, 1.0, 0.0, 0.0]));
    m.insert("unity_SpecCube0_BoxMin", v(&[-1e9, -1e9, -1e9, 1.0]));
    m.insert("unity_SpecCube0_BoxMax", v(&[1e9, 1e9, 1e9, 0.0]));
    m.insert("unity_LightmapST", v(&[1.0, 1.0, 0.0, 0.0]));
    m.insert("unity_DynamicLightmapST", v(&[1.0, 1.0, 0.0, 0.0]));
    let strength = light.shadows.map_or(1.0, |s| s.strength);
    // x: 1 − strength; z, w: the distance fade (UnityComputeShadowFade), here never fading.
    m.insert("_LightShadowData", v(&[1.0 - strength, 1.0, 0.0, 0.0]));
    m.insert("unity_LightShadowBias", v(&[0.0, 0.0, 0.0, 0.0]));
    m.insert(
        "unity_ColorSpaceDielectricSpec",
        v(&[0.04, 0.04, 0.04, 1.0 - 0.04]),
    );
    m.insert(
        "unity_ColorSpaceLuminance",
        v(&[0.039_681_915, 0.458_021_8, 0.006_096_54, 1.0]),
    );
    m.insert("unity_ColorSpaceGrey", v(&[0.214, 0.214, 0.214, 0.5]));
    m.insert(
        "unity_ColorSpaceDouble",
        v(&[4.594_794, 4.594_794, 4.594_794, 2.0]),
    );
    m
}

/// Values per draw: the renderer's transform.
pub fn draw_values(object_to_world: &Mat4) -> HashMap<&'static str, Val> {
    let mut m = HashMap::new();
    m.insert("unity_ObjectToWorld", Val::M(*object_to_world));
    m.insert(
        "unity_WorldToObject",
        Val::M(math::inverse(object_to_world)),
    );
    let det = {
        let a = object_to_world;
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let sign = if det < 0.0 { -1.0 } else { 1.0 };
    m.insert(
        "unity_WorldTransformParams",
        Val::V(vec![0.0, 0.0, 0.0, sign]),
    );
    m.insert("unity_LODFade", Val::V(vec![1.0, 1.0, 0.0, 0.0]));
    m.insert("unity_RenderingLayer", Val::V(vec![1.0, 0.0, 0.0, 0.0]));
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_converted_as_in_unity() {
        let source = r#"Shader "T" { Properties {
            _Plain ("", Color) = (0.5, 0.5, 2, 0.5)
            [HDR] _Hdr ("", Color) = (0.5, 0.5, 0.5, 0.5)
            [Gamma] _Marked ("", Color) = (0.5, 0.5, 0.5, 0.5)
            _Vector ("", Vector) = (0.5, 0.5, 0.5, 0.5)
            [Gamma] _GammaVector ("", Vector) = (0.5, 0.5, 0.5, 0.5)
            _Float ("", Float) = 0.5
            [Gamma] _GammaFloat ("", Float) = 0.5
            [Gamma] _GammaRange ("", Range(0, 1)) = 0.5
        } SubShader { Pass { } } }"#;
        let shader = shaderlab::parse(source).expect("parses");
        let made = MaterialValues::new(&shader, &MaterialAsset::default(), &|_| None);
        // Read back from Unity 6 with these defaults.
        for (name, want) in [
            ("_Plain", &[0.2140, 0.2140, 4.5948, 0.5][..]),
            ("_Hdr", &[0.5; 4]),
            ("_Marked", &[0.2140, 0.2140, 0.2140, 0.5]),
            ("_Vector", &[0.5; 4]),
            ("_GammaVector", &[0.2140, 0.2140, 0.2140, 0.5]),
            ("_Float", &[0.5]),
            ("_GammaFloat", &[0.2140]),
            ("_GammaRange", &[0.2140]),
        ] {
            let got = &made.values[name];
            assert_eq!(got.len(), want.len(), "{name}");
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-4, "{name}: {got:?}");
            }
        }
        let animated = made.animated("_GammaFloat", &[Some(0.5), None, None, None]);
        assert!((animated[0] - 0.2140).abs() < 1e-4);
    }

    #[test]
    fn euler_round_trips() {
        for e in [
            [10.0, 20.0, 30.0],
            [-45.0, 170.0, 5.0],
            [0.0, -90.0, 0.0],
            [80.0, 0.0, -60.0],
        ] {
            let back = euler_from_quat(euler_deg(e));
            for k in 0..3 {
                assert!((back[k] - e[k]).abs() < 0.01, "{e:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn euler_matches_unity() {
        // qY(-30) * qX(50), worked by hand.
        let q = euler_deg([50.0, -30.0, 0.0]);
        let want = [0.4082, -0.2346, 0.1094, 0.8754];
        for (a, b) in q.iter().zip(want) {
            assert!((a - b).abs() < 1e-3, "{q:?}");
        }
    }
}
