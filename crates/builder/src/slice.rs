//! Phase 1 vertical slice: the smallest avatar that should load in VRChat.
//!
//! Hierarchy: `<name>` (Transform, Animator, VRCAvatarDescriptor, PipelineManager,
//! VRCTestMarker) → `Body` (Transform, MeshFilter → built-in Cube, MeshRenderer →
//! a material inside the bundle, see [`SliceMaterial`]). No shader compiling and no humanoid rig.

use rand_digits::digits;
use unity_assets::value::{Object, Value};

use crate::assetbundle::{AssetBundleBuilder, builtin, class, pptr, quat, vec3};
use crate::typetrees::TypeTrees;

mod rand_digits {
    /// Ten pseudo-random digits from the clock, like the SDK's `GetRandomDigits(10)`.
    pub fn digits() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{:010}", nanos % 10_000_000_000)
    }
}

/// Options for the slice avatar.
#[derive(Debug, Clone)]
pub struct SliceOptions {
    /// Avatar name (root GameObject).
    pub name: String,
    /// Blueprint ID; empty for local tests.
    pub blueprint_id: String,
    /// Cube height in metres (the cube stands on the ground).
    pub height: f32,
    /// Adds `VRCTestMarker`, as the SDK does for Build & Test.
    pub test_marker: bool,
    /// Adds `PipelineManager`.
    pub pipeline_manager: bool,
    /// Adds `VRCAvatarDescriptor`.
    pub descriptor: bool,
    /// Adds an `Animator` to the root.
    pub animator: bool,
    /// The cube's material.
    pub material: SliceMaterial,
    /// Shader asset JSON (class 48, see [`crate::json_value`]) for [`SliceMaterial::InlineShader`].
    pub shader: Option<serde_json::Value>,
    /// The shader's fallback chain in `unity_builtin_extra`
    /// ([`crate::shader::BuiltShader::builtin_dependencies`]); written as its top-level
    /// `m_Dependencies`.
    pub shader_dependencies: Vec<i64>,
    /// Material color properties for [`SliceMaterial::InlineShader`].
    pub colors: Vec<(String, [f32; 4])>,
    /// Keywords enabled on the material for [`SliceMaterial::InlineShader`] (the shader must
    /// have been built with them so their `shader_feature` variants exist).
    pub keywords: Vec<String>,
}

/// Material choices for the slice cube.
///
/// VRChat's player `unity_builtin_extra` lacks Default-Material (10303) and the Standard shader
/// (46): a bundle referencing either fails with "Error unpacking asset" (tested in VRChat
/// 2026-12-13). Unity copies built-in-extra assets into each bundle; until we compile shaders
/// into the bundle, the slice uses a shaderless material (renders as the error shader).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceMaterial {
    /// No material slots.
    None,
    /// External `unity_builtin_extra` Default-Material (fails in VRChat).
    BuiltinExtra,
    /// Material inside the bundle using the built-in-extra Standard shader (fails in VRChat).
    InlineStandard,
    /// Material inside the bundle with no shader (loads in VRChat).
    InlineNoShader,
    /// Material inside the bundle using [`SliceOptions::shader`], a Shader built into the
    /// bundle, with [`SliceOptions::colors`].
    InlineShader,
}

impl Default for SliceOptions {
    fn default() -> Self {
        Self {
            // No spaces: VRChat builds an API URL from the test avatar file name.
            name: "vrc-avatar-mcp-slice".into(),
            blueprint_id: String::new(),
            height: 1.0,
            test_marker: true,
            pipeline_manager: true,
            descriptor: true,
            animator: true,
            material: SliceMaterial::InlineNoShader,
            shader: None,
            shader_dependencies: Vec::new(),
            colors: Vec::new(),
            keywords: Vec::new(),
        }
    }
}

/// The asset path and bundle name the SDK would use for this build.
pub fn sdk_names(blueprint_id: &str) -> (String, String) {
    names_for(&sdk_prefab_name(blueprint_id))
}

/// The prefab file name (without `.prefab`) the SDK saves the avatar as before building:
/// `prefab-id-v1_<blueprint id>_<10 digits>`. Saving names the prefab's root after it.
pub fn sdk_prefab_name(blueprint_id: &str) -> String {
    format!("prefab-id-v1_{blueprint_id}_{}", digits())
}

/// The asset path and bundle name for a prefab saved as `<stem>.prefab`.
pub fn names_for(stem: &str) -> (String, String) {
    let file = format!("{stem}.prefab");
    let asset_path = format!("assets/{file}").to_lowercase();
    let bundle_name = format!("{file}.unity3d").to_lowercase();
    (asset_path, bundle_name)
}

fn components(ids: &[i64]) -> Value {
    Value::Array(
        ids.iter()
            .map(|&id| {
                Value::Object(Object {
                    type_name: "ComponentPair".into(),
                    fields: vec![("component".into(), pptr(0, id))],
                })
            })
            .collect(),
    )
}

/// Builds the slice avatar bundle (`.vrca` bytes).
pub fn build_slice(trees: &TypeTrees, opts: &SliceOptions) -> Result<Vec<u8>, String> {
    let mut b = AssetBundleBuilder::new(trees);
    let e = |r: unity_assets::Result<()>| r.map_err(|e| e.to_string());

    let root_go = b.alloc();
    let root_tr = b.alloc();
    let animator = b.alloc();
    let descriptor = b.alloc();
    let pipeline = b.alloc();
    let marker = b.alloc();
    let body_go = b.alloc();
    let body_tr = b.alloc();
    let filter = b.alloc();
    let renderer = b.alloc();

    let mut root_components = vec![root_tr];
    for (on, id) in [
        (opts.animator, animator),
        (opts.descriptor, descriptor),
        (opts.pipeline_manager, pipeline),
        (opts.test_marker, marker),
    ] {
        if on {
            root_components.push(id);
        }
    }

    // Root GameObject.
    let mut go = b.new_value(class::GAME_OBJECT)?;
    e(go.set("m_Component", components(&root_components)))?;
    e(go.set("m_Name", Value::String(opts.name.clone())))?;
    e(go.set("m_IsActive", Value::Bool(true)))?;
    b.add(root_go, class::GAME_OBJECT, go);

    let mut tr = b.new_value(class::TRANSFORM)?;
    e(tr.set("m_GameObject", pptr(0, root_go)))?;
    e(tr.set("m_LocalRotation", quat(0.0, 0.0, 0.0, 1.0)))?;
    e(tr.set("m_LocalScale", vec3(1.0, 1.0, 1.0)))?;
    e(tr.set("m_Children", Value::Array(vec![pptr(0, body_tr)])))?;
    b.add(root_tr, class::TRANSFORM, tr);

    if opts.animator {
        let mut an = b.new_value(class::ANIMATOR)?;
        e(an.set("m_GameObject", pptr(0, root_go)))?;
        e(an.set("m_Enabled", Value::UInt(1)))?;
        e(an.set("m_HasTransformHierarchy", Value::Bool(true)))?;
        e(an.set("m_AllowConstantClipSamplingOptimization", Value::Bool(true)))?;
        b.add(animator, class::ANIMATOR, an);
    }

    // VRCAvatarDescriptor.
    if opts.descriptor {
        let mut d = b.new_script_value("VRCAvatarDescriptor")?;
        e(d.set("m_GameObject", pptr(0, root_go)))?;
        e(d.set("m_Enabled", Value::UInt(1)))?;
        e(d.set(
            "ViewPosition",
            vec3(0.0, opts.height * 0.9, opts.height * 0.3),
        ))?;
        e(d.set("ScaleIPD", Value::UInt(1)))?;
        e(d.set("lipSyncJawClosed", quat(0.0, 0.0, 0.0, 1.0)))?;
        e(d.set("lipSyncJawOpen", quat(0.0, 0.0, 0.0, 1.0)))?;
        e(d.set("unityVersion", Value::String(trees.unity_version.clone())))?;
        e(d.set(
            "portraitCameraPositionOffset",
            vec3(0.0, opts.height * 0.9, 1.0),
        ))?;
        e(d.set("portraitCameraRotationOffset", quat(0.0, 1.0, 0.0, 0.0)))?;
        e(d.set("autoFootsteps", Value::UInt(1)))?;
        e(d.set("autoLocomotion", Value::UInt(1)))?;
        b.add_script(descriptor, "VRCAvatarDescriptor", d);
    }

    if opts.pipeline_manager {
        let mut pm = b.new_script_value("PipelineManager")?;
        e(pm.set("m_GameObject", pptr(0, root_go)))?;
        e(pm.set("m_Enabled", Value::UInt(1)))?;
        e(pm.set("blueprintId", Value::String(opts.blueprint_id.clone())))?;
        e(pm.set(
            "assetBundleUnityVersion",
            Value::String(trees.unity_version.clone()),
        ))?;
        b.add_script(pipeline, "PipelineManager", pm);
    }

    if opts.test_marker {
        let mut tm = b.new_script_value("VRCTestMarker")?;
        e(tm.set("m_GameObject", pptr(0, root_go)))?;
        e(tm.set("m_Enabled", Value::UInt(1)))?;
        b.add_script(marker, "VRCTestMarker", tm);
    }

    // Body: a cube standing on the ground.
    let mut go = b.new_value(class::GAME_OBJECT)?;
    e(go.set("m_Component", components(&[body_tr, filter, renderer])))?;
    e(go.set("m_Name", Value::String("Body".into())))?;
    e(go.set("m_IsActive", Value::Bool(true)))?;
    b.add(body_go, class::GAME_OBJECT, go);

    let mut tr = b.new_value(class::TRANSFORM)?;
    e(tr.set("m_GameObject", pptr(0, body_go)))?;
    e(tr.set("m_LocalRotation", quat(0.0, 0.0, 0.0, 1.0)))?;
    e(tr.set("m_LocalPosition", vec3(0.0, opts.height / 2.0, 0.0)))?;
    e(tr.set(
        "m_LocalScale",
        vec3(opts.height * 0.5, opts.height, opts.height * 0.5),
    ))?;
    e(tr.set("m_Father", pptr(0, root_tr)))?;
    b.add(body_tr, class::TRANSFORM, tr);

    // Registered before the cube: Unity lists externals in the order objects (Shader first, by
    // path ID) refer to them (ref-fallbackdiffuse: unity_builtin_extra, then default resources).
    let shader_dependencies: Vec<serde_json::Value> = match opts.material {
        SliceMaterial::InlineShader => opts
            .shader_dependencies
            .iter()
            .map(|&p| {
                let file_id = match b.external(builtin::BUILTIN_EXTRA, p).get("m_FileID") {
                    Some(&Value::Int(f)) => f,
                    _ => unreachable!("external() returns a PPtr"),
                };
                serde_json::json!({ "m_FileID": file_id, "m_PathID": p })
            })
            .collect(),
        _ => Vec::new(),
    };
    let cube = b.external(builtin::DEFAULT_RESOURCES, builtin::CUBE_MESH);
    let mut mf = b.new_value(class::MESH_FILTER)?;
    e(mf.set("m_GameObject", pptr(0, body_go)))?;
    e(mf.set("m_Mesh", cube))?;
    b.add(filter, class::MESH_FILTER, mf);

    let materials = match opts.material {
        SliceMaterial::None => vec![],
        SliceMaterial::BuiltinExtra => {
            vec![b.external(builtin::BUILTIN_EXTRA, builtin::DEFAULT_MATERIAL)]
        }
        SliceMaterial::InlineStandard
        | SliceMaterial::InlineNoShader
        | SliceMaterial::InlineShader => {
            let shader = match opts.material {
                SliceMaterial::InlineStandard => {
                    b.external(builtin::BUILTIN_EXTRA, builtin::STANDARD_SHADER)
                }
                SliceMaterial::InlineShader => {
                    let mut json = opts
                        .shader
                        .clone()
                        .ok_or("InlineShader needs SliceOptions::shader")?;
                    json["m_Dependencies"] = serde_json::Value::Array(shader_dependencies);
                    let tree = trees.class(class::SHADER).ok_or("no Shader type tree")?;
                    let value = crate::json_value::value_from_json(tree, &json)?;
                    let id = b.alloc();
                    b.add(id, class::SHADER, value);
                    pptr(0, id)
                }
                _ => pptr(0, 0),
            };
            let mat_id = b.alloc();
            let mut mat = b.new_value(class::MATERIAL)?;
            e(mat.set("m_Name", Value::String("Default-Material".into())))?;
            e(mat.set("m_Shader", shader))?;
            e(mat.set("m_CustomRenderQueue", Value::Int(-1)))?;
            if opts.material == SliceMaterial::InlineShader {
                // As Unity writes a new material (RefMaterial in the ref-unlit fixture).
                e(mat.set("m_LightmapFlags", Value::UInt(4)))?;
                // Unity stores enabled keywords byte-sorted (RefMaterial in ref-keywordsmix).
                let mut keywords = opts.keywords.clone();
                keywords.sort();
                keywords.dedup();
                e(mat.set(
                    "m_ValidKeywords",
                    Value::Array(keywords.into_iter().map(Value::String).collect()),
                ))?;
                let mut saved = mat
                    .get("m_SavedProperties")
                    .cloned()
                    .ok_or("Material without m_SavedProperties")?;
                let colors = opts
                    .colors
                    .iter()
                    .map(|(n, c)| {
                        (
                            Value::String(n.clone()),
                            crate::assetbundle::floats(&["r", "g", "b", "a"], c),
                        )
                    })
                    .collect();
                e(saved.set("m_Colors", Value::Map(colors)))?;
                e(mat.set("m_SavedProperties", saved))?;
            }
            b.add(mat_id, class::MATERIAL, mat);
            vec![pptr(0, mat_id)]
        }
    };
    let mut mr = b.new_value(class::MESH_RENDERER)?;
    e(mr.set("m_GameObject", pptr(0, body_go)))?;
    e(mr.set("m_Enabled", Value::Bool(true)))?;
    for (f, v) in [
        ("m_CastShadows", 1),
        ("m_ReceiveShadows", 1),
        ("m_DynamicOccludee", 1),
        ("m_MotionVectors", 1),
        ("m_LightProbeUsage", 1),
        ("m_ReflectionProbeUsage", 1),
        ("m_RayTracingMode", 2),
        ("m_RenderingLayerMask", 1),
        ("m_LightmapIndex", 65535),
        ("m_LightmapIndexDynamic", 65535),
    ] {
        e(mr.set(f, Value::UInt(v)))?;
    }
    for f in ["m_LightmapTilingOffset", "m_LightmapTilingOffsetDynamic"] {
        e(mr.set(
            f,
            crate::assetbundle::floats(&["x", "y", "z", "w"], &[1.0, 1.0, 0.0, 0.0]),
        ))?;
    }
    e(mr.set("m_Materials", Value::Array(materials)))?;
    b.add(renderer, class::MESH_RENDERER, mr);

    let (asset_path, bundle_name) = sdk_names(&opts.blueprint_id);
    b.build(&bundle_name, &asset_path, root_go)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::LoadOptions;
    use unity_assets::bundle::UnityFsBundle;
    use unity_assets::serialized::SerializedFile;
    use unity_assets::value::ReadLimits;

    #[test]
    fn slice_reads_back() {
        let trees = TypeTrees::unity_2022_3_22f1();
        let bytes = build_slice(&trees, &SliceOptions::default()).unwrap();
        let b = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        assert_eq!(b.header().flags, 0x243);
        let node = b.nodes()[0].clone();
        assert!(node.path.starts_with("CAB-"));
        let f = SerializedFile::parse(b.read_node(&node).unwrap()).unwrap();
        assert_eq!(f.unity_version, "2022.3.22f1");
        // VRChat can't resolve unity_builtin_extra assets: only default resources (Cube mesh).
        let externals: Vec<&str> = f.externals.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(externals, [builtin::DEFAULT_RESOURCES.0]);
        assert_eq!(f.script_types.len(), 3);
        let limits = ReadLimits::default();
        // Every object reads back through its own type tree.
        let mut names = Vec::new();
        for o in &f.objects {
            let v = f
                .read_value(o, &limits)
                .unwrap_or_else(|e| panic!("object {}: {e}", o.path_id));
            if o.class_id == 1 {
                names.push(v.get("m_Name").unwrap().as_str().unwrap().to_owned());
            }
            if o.class_id == 115 {
                assert!(
                    v.get("m_AssemblyName")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .ends_with(".dll")
                );
            }
        }
        assert_eq!(names, ["vrc-avatar-mcp-slice", "Body"]);
        let ab = f.read_value(f.object(1).unwrap(), &limits).unwrap();
        let container = ab.get("m_Container").unwrap();
        let Value::Map(m) = container else { panic!() };
        assert!(
            m[0].0
                .as_str()
                .unwrap()
                .starts_with("assets/prefab-id-v1__")
        );
        // MonoBehaviour types point at script types, and MonoScript hashes match type hashes.
        for t in f.types.iter().filter(|t| t.class_id == 114) {
            assert!(t.script_type_index >= 0);
        }
    }

    #[test]
    fn shader_fallback_references_builtin_extra() {
        let fx = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/unity-ref/shaders/ref-fallbackdiffuse");
        let read = |ext: &str| std::fs::read(fx.with_extension(ext)).unwrap();
        let mut shader: serde_json::Value = serde_json::from_slice(&read("shader.json")).unwrap();
        // The dump abbreviates the blob.
        let compressed = lz4_flex::block::compress(&read("d3d11.blob"));
        shader["compressedLengths"] = serde_json::json!([[compressed.len()]]);
        shader["compressedBlob"] = serde_json::json!(compressed);
        // Ours is built with the dependencies left empty; the slice fills them in.
        shader["m_Dependencies"] = serde_json::json!([]);
        let opts = SliceOptions {
            material: SliceMaterial::InlineShader,
            shader: Some(shader),
            shader_dependencies: vec![7, 6],
            ..SliceOptions::default()
        };
        let trees = TypeTrees::unity_2022_3_22f1();
        let bytes = build_slice(&trees, &opts).unwrap();
        let b = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        let f = SerializedFile::parse(b.read_node(&b.nodes()[0].clone()).unwrap()).unwrap();
        // As in Unity's ref-fallbackdiffuse bundle.
        let externals: Vec<&str> = f.externals.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            externals,
            [builtin::BUILTIN_EXTRA.0, builtin::DEFAULT_RESOURCES.0]
        );
        let o = f.objects.iter().find(|o| o.class_id == 48).unwrap();
        let v = f.read_value(o, &ReadLimits::default()).unwrap();
        let deps: Vec<(i64, i64)> = match v.get("m_Dependencies") {
            Some(Value::Array(a)) => a
                .iter()
                .map(|p| match (p.get("m_FileID"), p.get("m_PathID")) {
                    (Some(&Value::Int(f)), Some(&Value::Int(p))) => (f, p),
                    other => panic!("{other:?}"),
                })
                .collect(),
            other => panic!("{other:?}"),
        };
        assert_eq!(deps, [(1, 7), (1, 6)]);
    }
}
