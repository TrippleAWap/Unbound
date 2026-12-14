//! Typed extractors for scene-related classes, built on the dynamic [`Value`] tree (spec §6).
//!
//! Field names follow the Unity type tree. Optional fields fall back to defaults so that version
//! drift in non-essential fields does not prevent loading.

use crate::error::{Error, Result};
use crate::value::Value;

/// An object reference (spec §1). `file_id == 0` is this file; `n` is `externals[n-1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PPtr {
    /// `m_FileID`.
    pub file_id: i32,
    /// `m_PathID`.
    pub path_id: i64,
}

impl PPtr {
    /// A null reference has `path_id == 0`.
    pub fn is_null(&self) -> bool {
        self.path_id == 0
    }

    /// Reads `{ m_FileID, m_PathID }`.
    pub fn from_value(v: &Value) -> Result<Self> {
        let file_id = v
            .get("m_FileID")
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::missing("PPtr", "m_FileID"))?;
        let path_id = v
            .get("m_PathID")
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::missing("PPtr", "m_PathID"))?;
        Ok(Self {
            file_id: i32::try_from(file_id)
                .map_err(|_| Error::malformed("m_FileID out of range"))?,
            path_id,
        })
    }
}

pub(crate) fn req<'a>(v: &'a Value, class: &'static str, name: &str) -> Result<&'a Value> {
    v.get(name).ok_or_else(|| Error::missing(class, name))
}

pub(crate) fn req_pptr(v: &Value, class: &'static str, name: &str) -> Result<PPtr> {
    PPtr::from_value(req(v, class, name)?)
}

pub(crate) fn opt_pptr(v: &Value, name: &str) -> Option<PPtr> {
    v.get(name).and_then(|p| PPtr::from_value(p).ok())
}

pub(crate) fn req_i64(v: &Value, class: &'static str, name: &str) -> Result<i64> {
    req(v, class, name)?
        .as_i64()
        .ok_or_else(|| Error::missing(class, name))
}

pub(crate) fn opt_i64(v: &Value, name: &str, default: i64) -> i64 {
    v.get(name).and_then(Value::as_i64).unwrap_or(default)
}

pub(crate) fn opt_bool(v: &Value, name: &str, default: bool) -> bool {
    v.get(name).and_then(Value::as_bool).unwrap_or(default)
}

pub(crate) fn opt_string(v: &Value, name: &str) -> String {
    v.get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(crate) fn floats<const N: usize>(v: &Value, names: [&str; N]) -> Option<[f32; N]> {
    let mut out = [0f32; N];
    for (o, n) in out.iter_mut().zip(names) {
        *o = v.get(n)?.as_f32()?;
    }
    Some(out)
}

pub(crate) fn vec3(v: &Value) -> Option<[f32; 3]> {
    floats(v, ["x", "y", "z"])
}

pub(crate) fn vec2(v: &Value) -> Option<[f32; 2]> {
    floats(v, ["x", "y"])
}

pub(crate) fn pptr_array(v: &Value, class: &'static str, name: &str) -> Result<Vec<PPtr>> {
    match v.get(name) {
        None => Ok(Vec::new()),
        Some(a) => a
            .as_array()
            .ok_or_else(|| Error::missing(class, name))?
            .iter()
            .map(PPtr::from_value)
            .collect(),
    }
}

pub(crate) fn string_array(v: &Value, name: &str) -> Vec<String> {
    v.get(name)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Axis-aligned bounds: center and extent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Aabb {
    /// Center.
    pub center: [f32; 3],
    /// Half-size.
    pub extent: [f32; 3],
}

impl Aabb {
    pub(crate) fn from_value(v: Option<&Value>) -> Self {
        let Some(v) = v else { return Self::default() };
        Self {
            center: v.get("m_Center").and_then(vec3).unwrap_or_default(),
            extent: v.get("m_Extent").and_then(vec3).unwrap_or_default(),
        }
    }
}

/// GameObject (class 1, spec §6.2).
#[derive(Debug, Clone, PartialEq)]
pub struct GameObject {
    /// Name.
    pub name: String,
    /// Layer.
    pub layer: u32,
    /// Tag.
    pub tag: u16,
    /// `m_IsActive`.
    pub is_active: bool,
    /// Components, in order (Transform first by convention).
    pub components: Vec<PPtr>,
}

impl GameObject {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "GameObject";
        let comps = req(v, C, "m_Component")?
            .as_array()
            .ok_or_else(|| Error::missing(C, "m_Component"))?;
        let components = comps
            .iter()
            .map(|e| {
                // 5.5+: ComponentPair { component }; older: pair { first: classID, second }.
                let p = e
                    .get("component")
                    .or_else(|| e.get("second"))
                    .ok_or_else(|| Error::missing(C, "m_Component.component"))?;
                PPtr::from_value(p)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            name: opt_string(v, "m_Name"),
            layer: opt_i64(v, "m_Layer", 0) as u32,
            tag: opt_i64(v, "m_Tag", 0) as u16,
            is_active: opt_bool(v, "m_IsActive", true),
            components,
        })
    }
}

/// Transform (4) or RectTransform (224), spec §6.3. Unity space: left-handed, Y-up.
#[derive(Debug, Clone, PartialEq)]
pub struct Transform {
    /// Owning GameObject.
    pub game_object: PPtr,
    /// Local rotation quaternion `[x, y, z, w]`.
    pub local_rotation: [f32; 4],
    /// Local position.
    pub local_position: [f32; 3],
    /// Local scale.
    pub local_scale: [f32; 3],
    /// Children.
    pub children: Vec<PPtr>,
    /// Parent (null for roots).
    pub father: PPtr,
}

impl Transform {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "Transform";
        Ok(Self {
            game_object: req_pptr(v, C, "m_GameObject")?,
            local_rotation: floats(req(v, C, "m_LocalRotation")?, ["x", "y", "z", "w"])
                .ok_or_else(|| Error::missing(C, "m_LocalRotation"))?,
            local_position: vec3(req(v, C, "m_LocalPosition")?)
                .ok_or_else(|| Error::missing(C, "m_LocalPosition"))?,
            local_scale: vec3(req(v, C, "m_LocalScale")?)
                .ok_or_else(|| Error::missing(C, "m_LocalScale"))?,
            children: pptr_array(v, C, "m_Children")?,
            father: opt_pptr(v, "m_Father").unwrap_or_default(),
        })
    }
}

/// MeshFilter (33), spec §6.4.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshFilter {
    /// Owning GameObject.
    pub game_object: PPtr,
    /// Mesh.
    pub mesh: PPtr,
}

impl MeshFilter {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            game_object: req_pptr(v, "MeshFilter", "m_GameObject")?,
            mesh: req_pptr(v, "MeshFilter", "m_Mesh")?,
        })
    }
}

/// Fields shared by all renderers (spec §6.5).
#[derive(Debug, Clone, PartialEq)]
pub struct RendererBase {
    /// Owning GameObject.
    pub game_object: PPtr,
    /// `m_Enabled`.
    pub enabled: bool,
    /// Materials; material *i* applies to submesh *i*.
    pub materials: Vec<PPtr>,
    /// Static batching: first submesh of the combined mesh.
    pub static_batch_first_submesh: u16,
    /// Static batching: submesh count (0 = not batched).
    pub static_batch_submesh_count: u16,
    /// Static batch root.
    pub static_batch_root: PPtr,
    /// Sorting order.
    pub sorting_order: i16,
    /// `m_LightmapIndex`: index into `LightmapSettings::lightmaps`, or
    /// [`LIGHTMAP_NONE`](Self::LIGHTMAP_NONE) (not lightmapped, the default) /
    /// [`LIGHTMAP_REALTIME_ONLY`](Self::LIGHTMAP_REALTIME_ONLY) (realtime GI only, no baked map).
    pub lightmap_index: u16,
    /// `m_LightmapIndexDynamic`: realtime-GI lightmap index, same sentinels. Default `0xFFFF`.
    pub lightmap_index_dynamic: u16,
    /// `m_LightmapTilingOffset` `(x, y, z, w)`: `lightmap_uv = uv1 * xy + zw`. Default `[1, 1, 0, 0]`.
    pub lightmap_scale_offset: [f32; 4],
    /// `m_LightProbeUsage`: 0 Off, 1 BlendProbes (default), 2 UseProxyVolume, 4 CustomProvided.
    /// Unity 4 - 5.3 `bool m_UseLightProbes` maps to 1 / 0.
    pub light_probe_usage: u8,
    /// `m_ReflectionProbeUsage`: 0 Off, 1 BlendProbes (default), 2 BlendProbesAndSkybox, 3 Simple.
    pub reflection_probe_usage: u8,
    /// `m_ProbeAnchor` (Unity 4: `m_LightProbeAnchor`): Transform whose position selects probes
    /// instead of the bounds centre; null when unset.
    pub probe_anchor: PPtr,
    /// `m_CastShadows` (`ShadowCastingMode`): 0 Off, 1 On (default), 2 TwoSided, 3 ShadowsOnly.
    pub cast_shadows: u8,
    /// `m_ReceiveShadows`. Default `true`.
    pub receive_shadows: bool,
    /// `m_SortingLayerID` (the 32-bit pattern is kept when a version stores it unsigned). Default 0.
    pub sorting_layer_id: i32,
    /// `m_RendererPriority` (2018.3+). Default 0.
    pub renderer_priority: i32,
}

impl RendererBase {
    /// [`lightmap_index`](Self::lightmap_index) of a renderer without any lightmap.
    pub const LIGHTMAP_NONE: u16 = 0xFFFF;
    /// [`lightmap_index`](Self::lightmap_index) of a renderer lit by realtime GI only (no baked
    /// lightmap).
    pub const LIGHTMAP_REALTIME_ONLY: u16 = 0xFFFE;

    /// The baked lightmap set this renderer samples (index into `LightmapSettings::lightmaps`),
    /// or `None` for the two sentinels.
    pub fn baked_lightmap(&self) -> Option<usize> {
        (self.lightmap_index < Self::LIGHTMAP_REALTIME_ONLY)
            .then_some(usize::from(self.lightmap_index))
    }

    pub(crate) fn from_value(v: &Value, class: &'static str) -> Result<Self> {
        let sbi = v.get("m_StaticBatchInfo");
        let small = |name: &str, default: u8| {
            u8::try_from(opt_i64(v, name, default.into())).unwrap_or(default)
        };
        let index =
            |name: &str| u16::try_from(opt_i64(v, name, 0xFFFF)).unwrap_or(Self::LIGHTMAP_NONE);
        let legacy_probes = v.get("m_UseLightProbes").and_then(Value::as_bool);
        let light_probe_usage = match (v.get("m_LightProbeUsage"), legacy_probes) {
            (Some(_), _) | (None, None) => small("m_LightProbeUsage", 1),
            (None, Some(on)) => u8::from(on),
        };
        Ok(Self {
            game_object: req_pptr(v, class, "m_GameObject")?,
            enabled: opt_bool(v, "m_Enabled", true),
            materials: pptr_array(v, class, "m_Materials")?,
            static_batch_first_submesh: sbi.map_or(0, |s| opt_i64(s, "firstSubMesh", 0) as u16),
            static_batch_submesh_count: sbi.map_or(0, |s| opt_i64(s, "subMeshCount", 0) as u16),
            static_batch_root: opt_pptr(v, "m_StaticBatchRoot").unwrap_or_default(),
            sorting_order: opt_i64(v, "m_SortingOrder", 0) as i16,
            // SPEC-GAP: Unity 4 stored `m_LightmapIndex` as a byte with 255 = none; it is not
            // remapped to 0xFFFF (VRChat content is Unity 5.6+).
            lightmap_index: index("m_LightmapIndex"),
            lightmap_index_dynamic: index("m_LightmapIndexDynamic"),
            lightmap_scale_offset: v
                .get("m_LightmapTilingOffset")
                .and_then(|o| floats(o, ["x", "y", "z", "w"]))
                .unwrap_or([1.0, 1.0, 0.0, 0.0]),
            light_probe_usage,
            reflection_probe_usage: small("m_ReflectionProbeUsage", 1),
            probe_anchor: opt_pptr(v, "m_ProbeAnchor")
                .or_else(|| opt_pptr(v, "m_LightProbeAnchor"))
                .unwrap_or_default(),
            cast_shadows: small("m_CastShadows", 1),
            receive_shadows: opt_bool(v, "m_ReceiveShadows", true),
            sorting_layer_id: opt_i64(v, "m_SortingLayerID", 0) as i32,
            renderer_priority: opt_i64(v, "m_RendererPriority", 0) as i32,
        })
    }
}

/// MeshRenderer (23).
#[derive(Debug, Clone, PartialEq)]
pub struct MeshRenderer {
    /// Shared renderer fields.
    pub base: RendererBase,
    /// `m_AdditionalVertexStreams`, when present.
    pub additional_vertex_streams: Option<PPtr>,
}

impl MeshRenderer {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            base: RendererBase::from_value(v, "MeshRenderer")?,
            additional_vertex_streams: opt_pptr(v, "m_AdditionalVertexStreams")
                .filter(|p| !p.is_null()),
        })
    }
}

/// SkinnedMeshRenderer (137), spec §6.6.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinnedMeshRenderer {
    /// Shared renderer fields.
    pub base: RendererBase,
    /// `m_Quality`.
    pub quality: i32,
    /// `m_UpdateWhenOffscreen`.
    pub update_when_offscreen: bool,
    /// Mesh.
    pub mesh: PPtr,
    /// Bones, parallel to `Mesh::bind_poses`.
    pub bones: Vec<PPtr>,
    /// Blend-shape weights (0..100).
    pub blend_shape_weights: Vec<f32>,
    /// Root bone, when present.
    pub root_bone: Option<PPtr>,
    /// Bounds.
    pub aabb: Aabb,
}

impl SkinnedMeshRenderer {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "SkinnedMeshRenderer";
        Ok(Self {
            base: RendererBase::from_value(v, C)?,
            quality: opt_i64(v, "m_Quality", 0) as i32,
            update_when_offscreen: opt_bool(v, "m_UpdateWhenOffscreen", false),
            mesh: req_pptr(v, C, "m_Mesh")?,
            bones: pptr_array(v, C, "m_Bones")?,
            blend_shape_weights: v
                .get("m_BlendShapeWeights")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f32).collect())
                .unwrap_or_default(),
            root_bone: opt_pptr(v, "m_RootBone").filter(|p| !p.is_null()),
            aabb: Aabb::from_value(v.get("m_AABB")),
        })
    }
}

/// A material texture slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexEnv {
    /// Texture reference.
    pub texture: PPtr,
    /// UV scale.
    pub scale: [f32; 2],
    /// UV offset.
    pub offset: [f32; 2],
}

/// Material (21), spec §6.10.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    /// Name.
    pub name: String,
    /// Shader reference.
    pub shader: PPtr,
    /// Enabled keywords.
    pub valid_keywords: Vec<String>,
    /// Disabled keywords.
    pub invalid_keywords: Vec<String>,
    /// Custom render queue (-1 = shader default).
    pub custom_render_queue: i32,
    /// `stringTagMap`.
    pub string_tags: Vec<(String, String)>,
    /// Texture properties.
    pub textures: Vec<(String, TexEnv)>,
    /// Int properties.
    pub ints: Vec<(String, i32)>,
    /// Float properties.
    pub floats: Vec<(String, f32)>,
    /// Color properties (RGBA).
    pub colors: Vec<(String, [f32; 4])>,
}

fn prop_key(k: &Value) -> Option<String> {
    // 2017+: plain string; older: FastPropertyName { name }.
    k.as_str()
        .or_else(|| k.get("name").and_then(Value::as_str))
        .map(str::to_owned)
}

fn props<T>(v: Option<&Value>, f: impl Fn(&Value) -> Option<T>) -> Vec<(String, T)> {
    v.and_then(Value::as_pairs)
        .map(|ps| {
            ps.into_iter()
                .filter_map(|(k, val)| Some((prop_key(k)?, f(val)?)))
                .collect()
        })
        .unwrap_or_default()
}

impl Material {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "Material";
        let mut valid_keywords = string_array(v, "m_ValidKeywords");
        if valid_keywords.is_empty() {
            if let Some(s) = v.get("m_ShaderKeywords").and_then(Value::as_str) {
                valid_keywords = s.split_whitespace().map(str::to_owned).collect();
            }
        }
        let saved = v.get("m_SavedProperties");
        let sp = |n: &str| saved.and_then(|s| s.get(n));
        Ok(Self {
            name: opt_string(v, "m_Name"),
            shader: req_pptr(v, C, "m_Shader")?,
            valid_keywords,
            invalid_keywords: string_array(v, "m_InvalidKeywords"),
            custom_render_queue: opt_i64(v, "m_CustomRenderQueue", -1) as i32,
            string_tags: props(v.get("stringTagMap"), |x| x.as_str().map(str::to_owned)),
            textures: props(sp("m_TexEnvs"), |t| {
                Some(TexEnv {
                    texture: PPtr::from_value(t.get("m_Texture")?).ok()?,
                    scale: t.get("m_Scale").and_then(vec2).unwrap_or([1.0, 1.0]),
                    offset: t.get("m_Offset").and_then(vec2).unwrap_or([0.0, 0.0]),
                })
            }),
            ints: props(sp("m_Ints"), |x| x.as_i64().map(|i| i as i32)),
            floats: props(sp("m_Floats"), Value::as_f32),
            colors: props(sp("m_Colors"), |c| floats(c, ["r", "g", "b", "a"])),
        })
    }

    /// Texture slot by property name (e.g. `"_MainTex"`).
    pub fn texture(&self, name: &str) -> Option<&TexEnv> {
        self.textures
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t)
    }

    /// Float property by name.
    pub fn float(&self, name: &str) -> Option<f32> {
        self.floats.iter().find(|(n, _)| n == name).map(|(_, f)| *f)
    }

    /// Color property by name.
    pub fn color(&self, name: &str) -> Option<[f32; 4]> {
        self.colors.iter().find(|(n, _)| n == name).map(|(_, c)| *c)
    }

    /// Whether a keyword is enabled.
    pub fn has_keyword(&self, kw: &str) -> bool {
        self.valid_keywords.iter().any(|k| k == kw)
    }
}

/// Shader name lookup (spec §6.11). Only the name is used to pick a substitute shader.
pub fn shader_name(v: &Value) -> Option<String> {
    // SPEC-GAP: §6.11 field path from a real bundle unconfirmed; tries m_ParsedForm.m_Name then m_Name.
    v.path("m_ParsedForm.m_Name")
        .and_then(Value::as_str)
        .or_else(|| v.get("m_Name").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// StreamingInfo (spec §6.9): pixel or vertex data stored in a `.resS` node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StreamingInfo {
    /// Byte offset within the resource node.
    pub offset: u64,
    /// Byte count.
    pub size: u32,
    /// Resource path, e.g. `"archive:/CAB-x/CAB-x.resS"`.
    pub path: String,
}

impl StreamingInfo {
    /// Extracts from a decoded value; `None` when absent or empty.
    pub fn from_value(v: Option<&Value>) -> Option<Self> {
        let v = v?;
        let s = Self {
            offset: v.get("offset").and_then(Value::as_u64)?,
            size: v.get("size").and_then(Value::as_u64)? as u32,
            path: opt_string(v, "path"),
        };
        (!s.path.is_empty()).then_some(s)
    }
}

/// `AssetInfo` inside the AssetBundle manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetInfo {
    /// Start index into the preload table.
    pub preload_index: i32,
    /// Number of preload entries.
    pub preload_size: i32,
    /// Asset reference.
    pub asset: PPtr,
}

impl AssetInfo {
    fn from_value(v: &Value) -> Result<Self> {
        Ok(Self {
            preload_index: opt_i64(v, "preloadIndex", 0) as i32,
            preload_size: opt_i64(v, "preloadSize", 0) as i32,
            asset: req_pptr(v, "AssetInfo", "asset")?,
        })
    }
}

/// AssetBundle manifest object (142), spec §6.12.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetBundleManifest {
    /// Name.
    pub name: String,
    /// Preload table.
    pub preload_table: Vec<PPtr>,
    /// Container: asset path → asset info.
    pub container: Vec<(String, AssetInfo)>,
    /// Main asset.
    pub main_asset: Option<AssetInfo>,
    /// Runtime compatibility.
    pub runtime_compatibility: u32,
    /// Bundle name.
    pub asset_bundle_name: String,
    /// Dependencies.
    pub dependencies: Vec<String>,
    /// True for world (streamed scene) bundles.
    pub is_streamed_scene_asset_bundle: bool,
}

impl AssetBundleManifest {
    /// Extracts from a decoded value.
    pub fn from_value(v: &Value) -> Result<Self> {
        const C: &str = "AssetBundle";
        let container = match v.get("m_Container").and_then(Value::as_pairs) {
            Some(ps) => ps
                .into_iter()
                .map(|(k, val)| {
                    Ok((
                        k.as_str().unwrap_or_default().to_owned(),
                        AssetInfo::from_value(val)?,
                    ))
                })
                .collect::<Result<_>>()?,
            None => Vec::new(),
        };
        Ok(Self {
            name: opt_string(v, "m_Name"),
            preload_table: pptr_array(v, C, "m_PreloadTable")?,
            container,
            main_asset: v
                .get("m_MainAsset")
                .and_then(|m| AssetInfo::from_value(m).ok()),
            runtime_compatibility: opt_i64(v, "m_RuntimeCompatibility", 0) as u32,
            asset_bundle_name: opt_string(v, "m_AssetBundleName"),
            dependencies: string_array(v, "m_Dependencies"),
            is_streamed_scene_asset_bundle: opt_bool(v, "m_IsStreamedSceneAssetBundle", false),
        })
    }

    /// Preload entries for an asset (bounds-checked).
    pub fn preload_for(&self, info: &AssetInfo) -> &[PPtr] {
        let start = usize::try_from(info.preload_index).unwrap_or(usize::MAX);
        let len = usize::try_from(info.preload_size).unwrap_or(0);
        self.preload_table
            .get(start..start.saturating_add(len))
            .unwrap_or(&[])
    }
}

#[cfg(test)]
pub(crate) mod test_values {
    //! Helpers to construct values in tests.
    use crate::value::{Object, Value};

    pub fn obj(t: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Object(Object {
            type_name: t.into(),
            fields: fields.into_iter().map(|(n, v)| (n.into(), v)).collect(),
        })
    }

    pub fn pptr(file_id: i32, path_id: i64) -> Value {
        obj(
            "PPtr",
            vec![
                ("m_FileID", Value::Int(file_id.into())),
                ("m_PathID", Value::Int(path_id)),
            ],
        )
    }

    pub fn v3(x: f32, y: f32, z: f32) -> Value {
        obj(
            "Vector3f",
            vec![
                ("x", Value::Float(x)),
                ("y", Value::Float(y)),
                ("z", Value::Float(z)),
            ],
        )
    }

    pub fn s(x: &str) -> Value {
        Value::String(x.into())
    }
}

#[cfg(test)]
mod tests {
    use super::test_values::*;
    use super::*;

    #[test]
    fn game_object_and_transform() {
        let go = obj(
            "GameObject",
            vec![
                (
                    "m_Component",
                    Value::Array(vec![obj("ComponentPair", vec![("component", pptr(0, 2))])]),
                ),
                ("m_Layer", Value::UInt(5)),
                ("m_Name", s("Cube")),
                ("m_Tag", Value::UInt(0)),
                ("m_IsActive", Value::Bool(false)),
            ],
        );
        let g = GameObject::from_value(&go).unwrap();
        assert_eq!(g.name, "Cube");
        assert_eq!(g.layer, 5);
        assert!(!g.is_active);
        assert_eq!(
            g.components,
            vec![PPtr {
                file_id: 0,
                path_id: 2
            }]
        );

        let q = obj(
            "Quaternionf",
            vec![
                ("x", Value::Float(0.0)),
                ("y", Value::Float(0.0)),
                ("z", Value::Float(0.0)),
                ("w", Value::Float(1.0)),
            ],
        );
        let t = obj(
            "Transform",
            vec![
                ("m_GameObject", pptr(0, 1)),
                ("m_LocalRotation", q),
                ("m_LocalPosition", v3(1.0, 2.0, 3.0)),
                ("m_LocalScale", v3(1.0, 1.0, 1.0)),
                ("m_Children", Value::Array(vec![pptr(0, 9)])),
                ("m_Father", pptr(0, 0)),
            ],
        );
        let t = Transform::from_value(&t).unwrap();
        assert_eq!(t.local_position, [1.0, 2.0, 3.0]);
        assert_eq!(t.local_rotation[3], 1.0);
        assert!(t.father.is_null());
        assert!(Transform::from_value(&obj("Transform", vec![])).is_err());
    }

    #[test]
    fn material_properties() {
        let texenv = obj(
            "UnityTexEnv",
            vec![
                ("m_Texture", pptr(0, 7)),
                (
                    "m_Scale",
                    obj(
                        "Vector2f",
                        vec![("x", Value::Float(2.0)), ("y", Value::Float(2.0))],
                    ),
                ),
                (
                    "m_Offset",
                    obj(
                        "Vector2f",
                        vec![("x", Value::Float(0.0)), ("y", Value::Float(0.5))],
                    ),
                ),
            ],
        );
        let color = obj(
            "ColorRGBA",
            vec![
                ("r", Value::Float(1.0)),
                ("g", Value::Float(0.5)),
                ("b", Value::Float(0.0)),
                ("a", Value::Float(1.0)),
            ],
        );
        let m = obj(
            "Material",
            vec![
                ("m_Name", s("Mat")),
                ("m_Shader", pptr(1, 46)),
                ("m_ValidKeywords", Value::Array(vec![s("_ALPHATEST_ON")])),
                ("m_CustomRenderQueue", Value::Int(2450)),
                (
                    "m_SavedProperties",
                    obj(
                        "UnityPropertySheet",
                        vec![
                            ("m_TexEnvs", Value::Map(vec![(s("_MainTex"), texenv)])),
                            (
                                "m_Floats",
                                Value::Map(vec![(s("_Cutoff"), Value::Float(0.5))]),
                            ),
                            (
                                "m_Colors",
                                Value::Array(vec![obj(
                                    "pair",
                                    vec![("first", s("_Color")), ("second", color)],
                                )]),
                            ),
                        ],
                    ),
                ),
            ],
        );
        let m = Material::from_value(&m).unwrap();
        assert_eq!(
            m.shader,
            PPtr {
                file_id: 1,
                path_id: 46
            }
        );
        assert!(m.has_keyword("_ALPHATEST_ON"));
        assert_eq!(m.texture("_MainTex").unwrap().texture.path_id, 7);
        assert_eq!(m.texture("_MainTex").unwrap().offset, [0.0, 0.5]);
        assert_eq!(m.float("_Cutoff"), Some(0.5));
        assert_eq!(m.color("_Color"), Some([1.0, 0.5, 0.0, 1.0]));
        assert_eq!(m.custom_render_queue, 2450);
    }

    #[test]
    fn manifest_preload_bounds() {
        let ai = obj(
            "AssetInfo",
            vec![
                ("preloadIndex", Value::Int(1)),
                ("preloadSize", Value::Int(5)),
                ("asset", pptr(0, 3)),
            ],
        );
        let m = obj(
            "AssetBundle",
            vec![
                ("m_Name", s("bundle")),
                (
                    "m_PreloadTable",
                    Value::Array(vec![pptr(0, 1), pptr(0, 2), pptr(0, 3)]),
                ),
                (
                    "m_Container",
                    Value::Map(vec![(s("assets/x.prefab"), ai.clone())]),
                ),
                ("m_MainAsset", ai),
                ("m_IsStreamedSceneAssetBundle", Value::Bool(false)),
            ],
        );
        let m = AssetBundleManifest::from_value(&m).unwrap();
        assert_eq!(m.container[0].0, "assets/x.prefab");
        // preloadSize past the end is clamped to empty rather than panicking.
        assert!(m.preload_for(&m.container[0].1).is_empty());
        let ok = AssetInfo {
            preload_index: 1,
            preload_size: 2,
            asset: PPtr::default(),
        };
        assert_eq!(m.preload_for(&ok).len(), 2);
    }
}
