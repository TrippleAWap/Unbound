//! Shader asset (class 48) from a `.shader` file, the way Unity 2022.3 builds it for
//! StandaloneWindows64 / d3d11 in a VR (VRChat) project: ShaderLab parsed form, every pass
//! compiled per variant, and the LZ4 platform blob. Produces TypeTree-shaped JSON
//! ([`crate::json_value`]). Rules come from the Unity-built fixtures in
//! `fixtures/unity-ref/shaders` (see docs/formats/unity-shader.md).
//!
//! Passes have vertex and fragment programs and, on d3d11, geometry and tessellation ones, with
//! keyword variants ([`crate::shader_keywords`]). A `UsePass` is replaced by the pass it names.
//! Fixed-function passes get a program written for them ([`shaderlab::fixed`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value as Json, json};
use shader_compiler::entries::{BlobBuilder, CompiledVariant, VariantParams};
use shader_compiler::files::Files;
use shader_compiler::unity::{
    BlockKind, Environment, Program, Stage, VariantRequest, compile_variant,
    compile_variant_cached, compile_variant_keyed, off_platform_keywords, platform_defines,
    variant_key, variant_key_cached,
};
use shaderlab::{Arg, NormalPass, Pass, Property, PropertyKind, StateCommand, SubShader, fixed};
use unity_assets::typehash::Md4;

use crate::shader_keywords::{
    KeywordTable, KwStage, STEREO_KEYWORDS, StageVariants, Variant, has_instancing, shadow_support,
    stage_variants, variant_target,
};
use crate::shader_library::ShaderLibrary;
use crate::work;

/// Options for [`build_shader`].
#[derive(Debug, Clone)]
pub struct ShaderOptions {
    /// Includes and color space.
    pub env: Environment,
    /// Directory of the .shader file (relative includes).
    pub source_dir: PathBuf,
    /// Keywords enabled by each material using the shader: `shader_feature` variants are
    /// built only for these combinations (plus the all-default one).
    pub material_keywords: Vec<Vec<String>>,
    /// Per-variant compile cache ([`shader_compiler::unity::compile_variant_cached`]); `None`
    /// compiles everything.
    pub cache_dir: Option<PathBuf>,
    /// Where `UsePass` and `Fallback` find other shaders.
    pub library: Arc<ShaderLibrary>,
    /// Set to give up on the build, after the variants in progress.
    pub stop: Arc<AtomicBool>,
}

/// A built shader: TypeTree JSON for class 48 plus the uncompressed d3d11 blob.
#[derive(Debug, Clone)]
pub struct BuiltShader {
    /// Value for [`crate::json_value::value_from_json`] with the Shader tree.
    pub json: Json,
    /// Decompressed d3d11 platform blob.
    pub blob: Vec<u8>,
    /// Path IDs in `Resources/unity_builtin_extra` of the fallback shader and its own fallbacks,
    /// in Unity's order. The top-level `m_Dependencies` in [`Self::json`] is left empty: the
    /// caller fills it with PPtrs once it knows that file's file ID ([`Self::link_dependencies`]).
    pub builtin_dependencies: Vec<i64>,
    /// The textures its programs read.
    pub textures: BTreeSet<String>,
    /// Passes left out and why.
    pub warnings: Vec<String>,
}

impl BuiltShader {
    /// Sets the top-level `m_Dependencies` to PPtrs into `Resources/unity_builtin_extra`, which
    /// the bundle refers to as `builtin_extra_file_id`.
    pub fn link_dependencies(&mut self, builtin_extra_file_id: i32) {
        self.json["m_Dependencies"] = self
            .builtin_dependencies
            .iter()
            .map(|&p| json!({ "m_FileID": builtin_extra_file_id, "m_PathID": p }))
            .collect();
    }
}

/// `m_ShaderRequirements` for a `#pragma target` (×10). [uncertain] 4.6 is assumed equal to
/// 4.5/5.0 (no fixture; Unity strips the Meta pass that had it).
fn requirements(target: u32) -> Result<i64, String> {
    Ok(match target {
        20 | 25 => 33,
        30 => 227,
        35 | 40 => 4075,
        45..=50 => 1_101_803,
        t => {
            return Err(format!(
                "#pragma target {}.{} not supported yet",
                t / 10,
                t % 10
            ));
        }
    })
}

fn property_json(p: &Property) -> Json {
    const FLAGS: [(&str, i64); 9] = [
        ("HideInInspector", 1),
        ("PerRendererData", 2),
        ("NoScaleOffset", 4),
        ("Normal", 8),
        ("HDR", 16),
        ("Gamma", 32),
        ("NonModifiableTextureData", 64),
        ("MainTexture", 128),
        ("MainColor", 256),
    ];
    let mut flags = 0;
    let mut attributes = Vec::new();
    for a in &p.attributes {
        match FLAGS.iter().find(|(n, _)| a.eq_ignore_ascii_case(n)) {
            Some((_, f)) => flags |= f,
            None => attributes.push(a.clone()),
        }
    }
    let (ty, def, tex_name, tex_dim) = match p.kind {
        PropertyKind::Color => (0, p.default, "", 1),
        PropertyKind::Vector => (1, p.default, "", 1),
        PropertyKind::Float | PropertyKind::Int => (2, [p.default[0], 0.0, 0.0, 0.0], "", 1),
        PropertyKind::Range(min, max) => (3, [p.default[0], min, max, 0.0], "", 1),
        PropertyKind::Texture(dim) => (4, [0.0; 4], p.default_texture.as_str(), dim as i64),
        // An Integer default is stored as the int's bits in the float.
        PropertyKind::Integer => (
            5,
            [f32::from_bits(p.default[0] as i32 as u32), 0.0, 0.0, 0.0],
            "",
            1,
        ),
    };
    json!({
        "m_Name": p.name,
        "m_Description": p.description,
        "m_Attributes": attributes,
        "m_Type": ty,
        "m_Flags": flags,
        "m_DefValue[0]": def[0],
        "m_DefValue[1]": def[1],
        "m_DefValue[2]": def[2],
        "m_DefValue[3]": def[3],
        "m_DefTexture": { "m_DefaultName": tex_name, "m_TexDim": tex_dim },
    })
}

/// Unity's tag normalization: some keys are uppercased, some values upper/lowercased.
fn normalize_tag(key: &str, value: &str) -> (String, String) {
    let k = key.to_ascii_uppercase();
    match k.as_str() {
        "LIGHTMODE" => (k, value.to_ascii_uppercase()),
        "QUEUE" | "SHADOWSUPPORT" => (k, value.to_string()),
        "IGNOREPROJECTOR" | "FORCENOSHADOWCASTING" => (k, value.to_ascii_lowercase()),
        "DISABLEBATCHING" => (key.to_string(), value.to_ascii_lowercase()),
        _ => (key.to_string(), value.to_string()),
    }
}

fn tags_json(tags: &BTreeMap<String, String>) -> Json {
    json!({ "tags": tags.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>() })
}

fn tag_map(tags: &[(String, String)]) -> BTreeMap<String, String> {
    tags.iter().map(|(k, v)| normalize_tag(k, v)).collect()
}

/// A `SerializedShaderFloatValue`.
fn fv(v: f32) -> Json {
    json!({ "val": v, "name": "<noninit>" })
}

fn word_value(cmd: &str, w: &str) -> Result<f32, String> {
    let w = w.to_ascii_lowercase();
    let v = match w.as_str() {
        "off" | "false" => 0.0,
        "on" | "true" => 1.0,
        _ => match cmd {
            "cull" => match w.as_str() {
                "front" => 1.0,
                "back" => 2.0,
                _ => return Err(format!("Cull {w}")),
            },
            "ztest" | "comp" | "compfront" | "compback" => match w.as_str() {
                "never" => 1.0,
                "less" => 2.0,
                "equal" => 3.0,
                "lequal" | "lessequal" => 4.0,
                "greater" => 5.0,
                "notequal" => 6.0,
                "gequal" | "greaterequal" => 7.0,
                "always" => 8.0,
                "disabled" => 0.0,
                _ => return Err(format!("comparison {w}")),
            },
            "blend" => match w.as_str() {
                "zero" => 0.0,
                "one" => 1.0,
                "dstcolor" => 2.0,
                "srccolor" => 3.0,
                "oneminusdstcolor" => 4.0,
                "srcalpha" => 5.0,
                "oneminussrccolor" => 6.0,
                "dstalpha" => 7.0,
                "oneminusdstalpha" => 8.0,
                "srcalphasaturate" => 9.0,
                "oneminussrcalpha" => 10.0,
                _ => return Err(format!("blend factor {w}")),
            },
            "blendop" => match w.as_str() {
                "add" => 0.0,
                "sub" => 1.0,
                "revsub" => 2.0,
                "min" => 3.0,
                "max" => 4.0,
                _ => return Err(format!("BlendOp {w} not supported yet")),
            },
            "stencilop" => match w.as_str() {
                "keep" => 0.0,
                "zero" => 1.0,
                "replace" => 2.0,
                "incrsat" => 3.0,
                "decrsat" => 4.0,
                "invert" => 5.0,
                "incrwrap" => 6.0,
                "decrwrap" => 7.0,
                _ => return Err(format!("stencil op {w}")),
            },
            "colormask" => {
                let mut m = 0;
                for c in w.chars() {
                    m |= match c {
                        'r' => 8,
                        'g' => 4,
                        'b' => 2,
                        'a' => 1,
                        _ => return Err(format!("ColorMask {w}")),
                    };
                }
                m as f32
            }
            _ => return Err(format!("{cmd} {w}")),
        },
    };
    Ok(v)
}

/// A state argument: a literal, or a `[_Property]` reference (stored with value 0).
fn arg_value(cmd: &str, a: &Arg) -> Result<Json, String> {
    Ok(match a {
        Arg::Number(n) => fv(*n),
        Arg::Word(w) => fv(word_value(cmd, w)?),
        Arg::Property(p) => json!({ "val": 0.0, "name": p }),
        a => return Err(format!("{cmd}: unexpected argument {a:?}")),
    })
}

fn default_state() -> Json {
    let rt = json!({
        "srcBlend": fv(1.0), "destBlend": fv(0.0), "srcBlendAlpha": fv(1.0),
        "destBlendAlpha": fv(0.0), "blendOp": fv(0.0), "blendOpAlpha": fv(0.0),
        "colMask": fv(15.0),
    });
    let stencil = json!({ "pass": fv(0.0), "fail": fv(0.0), "zFail": fv(0.0), "comp": fv(8.0) });
    let mut s = json!({
        "m_Name": "",
        "rtSeparateBlend": false,
        "zClip": fv(1.0), "zTest": fv(4.0), "zWrite": fv(1.0), "culling": fv(2.0),
        "conservative": fv(0.0), "offsetFactor": fv(0.0), "offsetUnits": fv(0.0),
        "alphaToMask": fv(0.0),
        "stencilOp": stencil, "stencilOpFront": stencil, "stencilOpBack": stencil,
        "stencilReadMask": fv(255.0), "stencilWriteMask": fv(255.0), "stencilRef": fv(0.0),
        "fogStart": { "val": 0.0, "name": "unity_FogStart" },
        "fogEnd": { "val": 0.0, "name": "unity_FogEnd" },
        "fogDensity": { "val": 0.0, "name": "unity_FogDensity" },
        "fogColor": { "x": fv(0.0), "y": fv(0.0), "z": fv(0.0), "w": fv(0.0), "name": "unity_FogColor" },
        "fogMode": -1,
        "gpuProgramID": 0,
        "m_Tags": { "tags": [] },
        "m_LOD": 0,
        "lighting": false,
    });
    for i in 0..8 {
        s[format!("rtBlend{i}")] = rt.clone();
    }
    s
}

/// Applies one render-state command to `state`.
fn apply_state(state: &mut Json, c: &StateCommand) -> Result<(), String> {
    let name = c.name.to_ascii_lowercase();
    let one = |field: &str, state: &mut Json| -> Result<(), String> {
        let [a] = c.args.as_slice() else {
            return Err(format!("{}: expected one argument", c.name));
        };
        state[field] = arg_value(&name, a)?;
        Ok(())
    };
    match name.as_str() {
        "cull" => one("culling", state)?,
        "zwrite" => one("zWrite", state)?,
        "ztest" => one("zTest", state)?,
        "zclip" => one("zClip", state)?,
        "conservative" => one("conservative", state)?,
        "alphatomask" => one("alphaToMask", state)?,
        "lighting" => {
            state["lighting"] =
                json!(matches!(c.args.as_slice(), [Arg::Word(w)] if w.eq_ignore_ascii_case("on")));
        }
        "offset" => {
            let [f, u] = c.args.as_slice() else {
                return Err("Offset: expected two arguments".into());
            };
            state["offsetFactor"] = arg_value(&name, f)?;
            state["offsetUnits"] = arg_value(&name, u)?;
        }
        "blend" | "blendop" | "colormask" => {
            // A render-target index selects rtBlendN and switches on separate blending: first
            // for Blend/BlendOp (`Blend 1 One One`), last for ColorMask (`ColorMask RGB 1`).
            let (rt, args) = match (name.as_str(), c.args.as_slice()) {
                ("colormask", [m, Arg::Number(n)]) => (Some(*n as usize), std::slice::from_ref(m)),
                ("colormask", args) => (None, args),
                (_, [Arg::Number(n), rest @ ..]) if !rest.is_empty() => (Some(*n as usize), rest),
                (_, args) => (None, args),
            };
            if let Some(i) = rt {
                if i > 7 {
                    return Err(format!("{}: render target {i}", c.name));
                }
                state["rtSeparateBlend"] = json!(true);
            }
            let b = &mut state[format!("rtBlend{}", rt.unwrap_or(0))];
            match (name.as_str(), args) {
                ("blend", [Arg::Word(w)]) if w.eq_ignore_ascii_case("off") => {
                    b["srcBlend"] = fv(1.0);
                    b["destBlend"] = fv(0.0);
                    b["srcBlendAlpha"] = fv(1.0);
                    b["destBlendAlpha"] = fv(0.0);
                }
                ("blend", [s, d]) => {
                    b["srcBlend"] = arg_value("blend", s)?;
                    b["destBlend"] = arg_value("blend", d)?;
                    b["srcBlendAlpha"] = b["srcBlend"].clone();
                    b["destBlendAlpha"] = b["destBlend"].clone();
                }
                ("blend", [s, d, sa, da]) => {
                    b["srcBlend"] = arg_value("blend", s)?;
                    b["destBlend"] = arg_value("blend", d)?;
                    b["srcBlendAlpha"] = arg_value("blend", sa)?;
                    b["destBlendAlpha"] = arg_value("blend", da)?;
                }
                ("blendop", [o]) => {
                    b["blendOp"] = arg_value("blendop", o)?;
                    b["blendOpAlpha"] = b["blendOp"].clone();
                }
                ("blendop", [o, oa]) => {
                    b["blendOp"] = arg_value("blendop", o)?;
                    b["blendOpAlpha"] = arg_value("blendop", oa)?;
                }
                ("colormask", [m]) => b["colMask"] = arg_value("colormask", m)?,
                _ => return Err(format!("{}: unsupported arguments {:?}", c.name, c.args)),
            }
        }
        "stencil" => {
            for s in &c.block {
                let n = s.name.to_ascii_lowercase();
                let [a] = s.args.as_slice() else {
                    return Err(format!("Stencil {}: expected one argument", s.name));
                };
                let (field, kind) = match n.as_str() {
                    "ref" => (("stencilRef", ""), "number"),
                    "readmask" => (("stencilReadMask", ""), "number"),
                    "writemask" => (("stencilWriteMask", ""), "number"),
                    "comp" => (("stencilOp", "comp"), "comp"),
                    "pass" => (("stencilOp", "pass"), "stencilop"),
                    "fail" => (("stencilOp", "fail"), "stencilop"),
                    "zfail" => (("stencilOp", "zFail"), "stencilop"),
                    "compfront" => (("stencilOpFront", "comp"), "comp"),
                    "passfront" => (("stencilOpFront", "pass"), "stencilop"),
                    "failfront" => (("stencilOpFront", "fail"), "stencilop"),
                    "zfailfront" => (("stencilOpFront", "zFail"), "stencilop"),
                    "compback" => (("stencilOpBack", "comp"), "comp"),
                    "passback" => (("stencilOpBack", "pass"), "stencilop"),
                    "failback" => (("stencilOpBack", "fail"), "stencilop"),
                    "zfailback" => (("stencilOpBack", "zFail"), "stencilop"),
                    _ => return Err(format!("Stencil {} not supported", s.name)),
                };
                let v = arg_value(kind, a)?;
                if field.1.is_empty() {
                    state[field.0] = v;
                } else {
                    state[field.0][field.1] = v;
                }
            }
        }
        "fog" => apply_fog(state, &c.block)?,
        _ if fixed::COMMANDS
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&name)) => {}
        _ => return Err(format!("render state `{}` not supported yet", c.name)),
    }
    Ok(())
}

/// `Fog { Mode ... Color ... Density ... Range ... }`.
fn apply_fog(state: &mut Json, block: &[StateCommand]) -> Result<(), String> {
    let property = |p: &String| json!({ "val": 0.0, "name": p });
    for c in block {
        match (c.name.to_ascii_lowercase().as_str(), c.args.as_slice()) {
            ("mode", [Arg::Word(w)]) => {
                state["fogMode"] = json!(match w.to_ascii_lowercase().as_str() {
                    "global" => -1,
                    "off" => 0,
                    "linear" => 1,
                    "exp" => 2,
                    "exp2" => 3,
                    _ => return Err(format!("Fog Mode {w}")),
                });
            }
            ("color", [Arg::Property(p)]) => state["fogColor"]["name"] = json!(p),
            ("color", [Arg::Group(parts)]) => {
                state["fogColor"]["name"] = json!("<noninit>");
                for (axis, part) in ["x", "y", "z", "w"].iter().zip(parts) {
                    state["fogColor"][axis] = arg_value("fog", part)?;
                }
            }
            ("density", [a]) => state["fogDensity"] = arg_value("fog", a)?,
            ("range", [Arg::Property(p)]) => state["fogEnd"] = property(p),
            ("range", [start, end]) => {
                state["fogStart"] = arg_value("fog", start)?;
                state["fogEnd"] = arg_value("fog", end)?;
            }
            (n, a) => return Err(format!("Fog {n}: unsupported arguments {a:?}")),
        }
    }
    Ok(())
}

/// Per-pass name table (`m_NameIndices`): indices in first-use order, serialized sorted.
#[derive(Default)]
struct Names(BTreeMap<String, i64>);

impl Names {
    fn get(&mut self, name: &str) -> i64 {
        let n = self.0.len() as i64;
        *self.0.entry(name.to_string()).or_insert(n)
    }
}

/// `m_CommonParameters` of a stage; assigns names: textures, cbuffer names, each cbuffer's
/// vectors and matrices, then cbuffer bindings.
fn common_json(c: &VariantParams, names: &mut Names) -> Json {
    for t in &c.textures {
        names.get(&t.name);
    }
    for cb in &c.cbuffers {
        names.get(&cb.name);
    }
    for cb in &c.cbuffers {
        for v in cb.vectors.iter().chain(&cb.matrices) {
            names.get(&v.name);
        }
    }
    for b in &c.cbuffer_bindings {
        names.get(&b.name);
    }
    let textures: Vec<Json> = c
        .textures
        .iter()
        .map(|t| {
            let extra = t.texture_extra.unwrap_or(0);
            json!({
                "m_NameIndex": names.get(&t.name),
                "m_Index": t.index,
                "m_SamplerIndex": t.extra,
                "m_MultiSampled": extra & 1 != 0,
                "m_Dim": extra >> 1,
            })
        })
        .collect();
    let cbuffers: Vec<Json> = c
        .cbuffers
        .iter()
        .map(|cb| {
            json!({
                "m_NameIndex": names.get(&cb.name),
                "m_MatrixParams": cb.matrices.iter().map(|m| json!({
                    "m_NameIndex": names.get(&m.name), "m_Index": m.index,
                    "m_ArraySize": m.array_size, "m_Type": m.ty, "m_RowCount": m.rows,
                })).collect::<Vec<_>>(),
                "m_VectorParams": cb.vectors.iter().map(|v| json!({
                    "m_NameIndex": names.get(&v.name), "m_Index": v.index,
                    "m_ArraySize": v.array_size, "m_Type": v.ty, "m_Dim": v.cols,
                })).collect::<Vec<_>>(),
                "m_StructParams": [],
                "m_Size": cb.size,
                "m_IsPartialCB": true,
            })
        })
        .collect();
    let bindings: Vec<Json> = c
        .cbuffer_bindings
        .iter()
        .map(|b| json!({ "m_NameIndex": names.get(&b.name), "m_Index": b.index, "m_ArraySize": 1 }))
        .collect();
    let samplers: Vec<Json> = c
        .samplers
        .iter()
        .map(|s| json!({ "sampler": s.extra as u32, "bindPoint": s.index }))
        .collect();
    json!({
        "m_VectorParams": [], "m_MatrixParams": [], "m_TextureParams": textures,
        "m_BufferParams": [], "m_ConstantBuffers": cbuffers,
        "m_ConstantBufferBindings": bindings, "m_UAVParams": [], "m_Samplers": samplers,
    })
}

fn empty_stage() -> Json {
    json!({
        "m_SubPrograms": [], "m_PlayerSubPrograms": [], "m_ParameterBlobIndices": [],
        "m_CommonParameters": common_json(&VariantParams::default(), &mut Names::default()),
        "m_SerializedKeywordStateMask": [],
    })
}

fn hash128(bytes: &[u8]) -> [u8; 16] {
    let mut h = Md4::new();
    h.update(bytes);
    h.finish()
}

/// What compiling a variant of a pass needs besides the variant.
struct PassUnit<'a> {
    opts: &'a ShaderOptions,
    source_dir: &'a Path,
    source: String,
    kind: BlockKind,
    pass_target: u32,
    pass_define: Option<String>,
    has_sets: bool,
}

impl PassUnit<'_> {
    /// Compiles variant `v` of a stage the way Unity does.
    fn compile(
        &self,
        of: &StagePlan,
        v: &Variant,
        table: &KeywordTable,
    ) -> Result<Program, String> {
        let cache = self.opts.cache_dir.as_deref();
        self.with_request(of, v, table, |req| {
            compile_variant_cached(&self.opts.env, req, cache)
        })
    }

    /// [`variant_key`] of variant `v` (from the cache when it has seen the same inputs).
    fn key(
        &self,
        of: &StagePlan,
        v: &Variant,
        table: &KeywordTable,
        files: &Arc<Files>,
    ) -> Result<[u8; 16], String> {
        self.with_request(of, v, table, |req| match self.opts.cache_dir.as_deref() {
            Some(dir) => variant_key_cached(&self.opts.env, req, dir, files),
            None => variant_key(&self.opts.env, req),
        })
    }

    /// [`Self::compile`] for a variant whose [`Self::key`] is known.
    fn compile_keyed(
        &self,
        of: &StagePlan,
        v: &Variant,
        table: &KeywordTable,
        key: &[u8; 16],
        files: &Arc<Files>,
    ) -> Result<Program, String> {
        self.with_request(of, v, table, |req| match self.opts.cache_dir.as_deref() {
            Some(dir) => compile_variant_keyed(&self.opts.env, req, key, dir, files),
            None => compile_variant(&self.opts.env, req),
        })
    }

    /// Runs `f` with Unity's compile request for variant `v` of a stage.
    fn with_request<R>(
        &self,
        of: &StagePlan,
        v: &Variant,
        table: &KeywordTable,
        f: impl FnOnce(&VariantRequest<'_>) -> R,
    ) -> R {
        let sv = &of.variants;
        let target = variant_target(self.pass_target, &v.keywords);
        let defines: Vec<String> = self
            .pass_define
            .clone()
            .into_iter()
            .chain(v.keywords.iter().cloned())
            .collect();
        // Keywords the stage declares that are off here (stereo ones never listed), then the
        // platform's off keywords.
        let off: Vec<String> = sv
            .mask
            .iter()
            .filter(|&&i| i >= STEREO_KEYWORDS.len() && !v.indices.contains(&i))
            .filter(|&&i| !sv.dynamic.contains(&table.names[i]))
            .map(|&i| table.names[i].clone())
            .chain(off_platform_keywords(&self.opts.env).map(String::from))
            .collect();
        f(&VariantRequest {
            source: &self.source,
            source_dir: self.source_dir.to_path_buf(),
            kind: self.kind,
            stage: of.stage,
            entry: &of.entry,
            target,
            keywords: &defines,
            off_keywords: self.has_sets.then_some(&off[..]),
            dynamic_keywords: &sv.dynamic,
        })
    }
}

/// The light mode of a pass (pass tags, then subshader tags), uppercased.
fn light_mode(sub: &SubShader, pass: &NormalPass) -> Option<String> {
    pass.tags_in(sub)
        .find(|(k, _)| k.eq_ignore_ascii_case("LightMode"))
        .map(|(_, v)| v.to_ascii_uppercase())
}

/// One variant of a pass, compiled for running (the preview renderer).
#[derive(Debug, Clone)]
pub struct PassVariant {
    /// Vertex program.
    pub vertex: Program,
    /// Fragment program.
    pub fragment: Program,
    /// Geometry, hull and domain programs, where the pass has them.
    pub extra: Vec<(Stage, Program)>,
    /// Keywords of the chosen vertex and fragment variants.
    pub keywords: [Vec<String>; 2],
    /// `m_State` JSON (blend, depth, cull, stencil; `[_Prop]` arguments carry their name).
    pub state: Json,
    /// Light mode (`FORWARDBASE`, ...), uppercased.
    pub light_mode: Option<String>,
}

/// The programs of a pass in the order Unity stores them: stage, entry point, JSON key and bit
/// in `m_ProgramMask`.
type StageEntry<'p> = (Stage, KwStage, &'p str, &'static str, i64);

fn stage_entries(p: &shaderlab::pragmas::Pragmas) -> Result<Vec<StageEntry<'_>>, String> {
    if p.surface.is_some() {
        return Err("this kind of surface program is not supported yet".into());
    }
    if p.hull.is_some() != p.domain.is_some() {
        return Err("a hull program needs a domain program".into());
    }
    let need = |e: &'_ Option<String>, what: &str| {
        if e.is_none() {
            return Err(format!("{what}: no #pragma entry point"));
        }
        Ok(())
    };
    need(&p.vertex, "progVertex")?;
    need(&p.fragment, "progFragment")?;
    use {KwStage as K, Stage as S};
    let all: [(S, K, &Option<String>, &'static str, i64); 5] = [
        (S::Vertex, K::Vertex, &p.vertex, "progVertex", 2),
        (S::Fragment, K::Fragment, &p.fragment, "progFragment", 4),
        (S::Geometry, K::Geometry, &p.geometry, "progGeometry", 8),
        (S::Hull, K::Hull, &p.hull, "progHull", 16),
        (S::Domain, K::Domain, &p.domain, "progDomain", 32),
    ];
    Ok(all
        .into_iter()
        .filter_map(|(s, k, e, key, bit)| Some((s, k, e.as_deref()?, key, bit)))
        .collect())
}

/// The `#pragma target` a pass is compiled at: geometry programs need 4.0, tessellation 4.6.
fn pass_target(p: &shaderlab::pragmas::Pragmas) -> u32 {
    let least = match (&p.hull, &p.geometry) {
        (Some(_), _) => 46,
        (_, Some(_)) => 40,
        _ => 0,
    };
    p.target.unwrap_or(25).max(least)
}

/// `m_ShaderRequirements` bits of a pass's stages: geometry; tessellation (both kinds).
fn stage_requirements(p: &shaderlab::pragmas::Pragmas) -> i64 {
    let geometry = if p.geometry.is_some() { 1 << 12 } else { 0 };
    let tessellation = if p.hull.is_some() { 3 << 16 } else { 0 };
    geometry | tessellation
}

/// Whether the pass only lists other platforms (`only_renderers`, `exclude_renderers`).
fn for_other_platforms(p: &shaderlab::pragmas::Pragmas) -> bool {
    let d3d11 = |l: &[String]| l.iter().any(|r| r.eq_ignore_ascii_case("d3d11"));
    (!p.only_renderers.is_empty() && !d3d11(&p.only_renderers)) || d3d11(&p.exclude_renderers)
}

/// Picks the variant Unity would run with `enabled` keywords on: among the variants whose
/// keywords are all enabled, the one with the most. A set with no "none" choice may leave no such
/// variant; then it is the first of those with the fewest others. [uncertain] Unity's exact tie-breaking
/// between equally good variants is not checked.
fn select_variant<'v>(sv: &'v StageVariants, enabled: &[String]) -> Option<&'v Variant> {
    sv.variants
        .iter()
        .filter(|v| v.keywords.iter().all(|k| enabled.contains(k)))
        .max_by_key(|v| v.keywords.len())
        .or_else(|| {
            sv.variants.iter().min_by_key(|v| {
                let on = v.keywords.iter().filter(|k| enabled.contains(k)).count();
                (v.keywords.len() - on, std::cmp::Reverse(on))
            })
        })
}

/// Compiles the variant of `pass` that runs with `enabled` keywords (material and global),
/// through the same path as [`build_shader`].
pub fn compile_pass_variant(
    shader: &shaderlab::Shader,
    sub: &SubShader,
    pass: &NormalPass,
    opts: &ShaderOptions,
    enabled: &[String],
) -> Result<PassVariant, String> {
    let mut table = KeywordTable::default();
    let plan = plan_pass(shader, sub, pass, opts, &mut table)?;
    let mut compiled = Vec::new();
    for st in &plan.stages {
        let sv = &st.variants;
        let v = select_variant(sv, enabled).ok_or("no variant matches the keywords")?;
        compiled.push((plan.unit.compile(st, v, &table)?, v.keywords.clone()));
    }
    let mut state = default_state();
    for c in pass.state_in(sub) {
        apply_state(&mut state, c)?;
    }
    let extra = compiled.split_off(2);
    let (fragment, fk) = compiled.pop().expect("two stages");
    let (vertex, vk) = compiled.pop().expect("two stages");
    Ok(PassVariant {
        vertex,
        fragment,
        extra: (plan.stages[2..].iter().map(|s| s.stage))
            .zip(extra.into_iter().map(|(p, _)| p))
            .collect(),
        keywords: [vk, fk],
        state,
        light_mode: light_mode(sub, pass),
    })
}

/// One stage of a [`PassPlan`].
struct StagePlan {
    stage: Stage,
    entry: String,
    /// `progVertex`, `progFragment`, ...
    key: &'static str,
    variants: StageVariants,
}

/// A pass with its variants enumerated, ready to compile ([`compile_passes`]) and then
/// assemble ([`finish_pass`]).
struct PassPlan<'a> {
    pass: &'a NormalPass,
    unit: PassUnit<'a>,
    pragmas: shaderlab::pragmas::Pragmas,
    stages: Vec<StagePlan>,
    mask: i64,
}

fn pragmas(source: &str, opts: &ShaderOptions) -> shaderlab::pragmas::Pragmas {
    shaderlab::pragmas::parse(source, &platform_defines(&opts.env))
}

/// Enumerates a pass's variants, registering its keywords in `table` in Unity's order.
fn plan_pass<'a>(
    shader: &shaderlab::Shader,
    sub: &SubShader,
    pass: &'a NormalPass,
    opts: &'a ShaderOptions,
    table: &mut KeywordTable,
) -> Result<PassPlan<'a>, String> {
    let program = pass
        .program
        .as_ref()
        .ok_or("this fixed-function pass is not supported yet")?;
    let source = shader.program_source(sub, pass).expect("program present");
    let pragmas = pragmas(&source, opts);
    let entries = stage_entries(&pragmas)?;
    let pass_target = pass_target(&pragmas);
    requirements(pass_target)?;
    let kind = if program.hlsl {
        BlockKind::Hlsl
    } else {
        BlockKind::Cg
    };
    // Unity defines UNITY_PASS_<LIGHTMODE> for passes with a known LightMode (the surface
    // generator relies on it: Ref/Surface's DEFERRED pass skips reflection probes with it).
    let light_mode = light_mode(sub, pass);
    let pass_define = light_mode.as_deref().and_then(|m| {
        matches!(
            m,
            "FORWARDBASE"
                | "FORWARDADD"
                | "DEFERRED"
                | "SHADOWCASTER"
                | "META"
                | "PREPASSBASE"
                | "PREPASSFINAL"
        )
        .then(|| format!("UNITY_PASS_{m}"))
    });
    let has_sets = !pragmas.keyword_sets.is_empty() || !pragmas.builtin_sets.is_empty();
    let mut stages = Vec::new();
    let mut mask = 0;
    for (stage, kw_stage, entry, key, bit) in entries {
        mask |= bit;
        let variants = stage_variants(&pragmas, kw_stage, &opts.material_keywords, table)?;
        stages.push(StagePlan {
            stage,
            entry: entry.to_owned(),
            key,
            variants,
        });
    }
    Ok(PassPlan {
        pass,
        unit: PassUnit {
            opts,
            source_dir: pass.used_from.as_ref().unwrap_or(&opts.source_dir),
            source,
            kind,
            pass_target,
            pass_define,
            has_sets,
        },
        pragmas,
        stages,
        mask,
    })
}

/// The error of builds given up on ([`ShaderOptions::stop`]).
const STOPPED: &str = "stopped";

/// The programs of a pass per stage, or why it doesn't compile.
type CompiledPass = Result<Vec<Vec<Program>>, String>;

/// Compiles every variant of every planned pass in one pool, fragment stages first (they are
/// the expensive ones: a locked Poiyomi ForwardBase fragment takes seconds, a vertex stage
/// a tenth of that), so no stage waits for another's stragglers. Returns the programs per pass,
/// per stage, in variant order, or why a pass doesn't compile. Variants with the same
/// [`variant_key`] are compiled once, and those of different passes take turns. `look` is shown
/// each, until `is_over`.
fn compile_passes(
    plans: &[PassPlan<'_>],
    table: &KeywordTable,
    is_over: &(dyn Fn() -> bool + Sync),
    look: &(dyn Fn(&Program) + Sync),
) -> Vec<CompiledPass> {
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    for (p, plan) in plans.iter().enumerate() {
        for (s, st) in plan.stages.iter().enumerate() {
            jobs.extend((0..st.variants.variants.len()).map(|v| (p, s, v)));
        }
    }
    let request = |&(p, s, v): &(usize, usize, usize)| {
        let st = &plans[p].stages[s];
        (&plans[p].unit, st, &st.variants.variants[v])
    };
    let files = Arc::default();
    let keys = work::map(&jobs, |j| {
        let (unit, st, v) = request(j);
        unit.key(st, v, table, &files)
    });
    let mut first: HashMap<[u8; 16], usize> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        if let Ok(k) = k {
            first.entry(*k).or_insert(i);
        }
    }
    let mut unique: Vec<usize> = first.into_values().collect();
    unique.sort_by_key(|&i| {
        let (p, s, v) = jobs[i];
        (plans[p].stages[s].stage != Stage::Fragment, v, p, s)
    });
    let compiled = work::map(&unique, |&i| {
        let (unit, st, v) = request(&jobs[i]);
        let key = keys[i].as_ref().expect("only jobs with a key are unique");
        if is_over() {
            return (*key, Err(STOPPED.into()));
        }
        let made = unit.compile_keyed(st, v, table, key, &files);
        made.iter().for_each(look);
        (*key, made)
    });
    if is_over() {
        return plans.iter().map(|_| Err(STOPPED.into())).collect();
    }
    let by_key: HashMap<[u8; 16], Result<Program, String>> = compiled.into_iter().collect();
    let mut out: Vec<CompiledPass> = plans
        .iter()
        .map(|p| Ok(p.stages.iter().map(|_| Vec::new()).collect()))
        .collect();
    for (job, key) in jobs.iter().zip(&keys) {
        let &(p, s, _) = job;
        let Ok(stages) = &mut out[p] else { continue };
        let program = match key {
            Err(e) => Err(e.clone()),
            Ok(k) => by_key[k].clone().or_else(|_| {
                // The one compiled for all may have failed over code that only it has.
                let (unit, st, v) = request(job);
                unit.compile_keyed(st, v, table, k, &files)
            }),
        };
        match program {
            Ok(program) => stages[s].push(program),
            Err(e) => out[p] = Err(e),
        }
    }
    out
}

/// A pass's JSON from its plan and compiled programs; adds its entries to `blob`.
fn finish_pass(
    shader: &shaderlab::Shader,
    sub: &SubShader,
    plan: &PassPlan<'_>,
    programs: &[Vec<Program>],
    blob: &mut BlobBuilder,
) -> Result<Json, String> {
    let (pass, pragmas, pass_target) = (plan.pass, &plan.pragmas, plan.unit.pass_target);
    let mut names = Names::default();
    let mut stages = BTreeMap::new();
    for (st, programs) in plan.stages.iter().zip(programs) {
        let sv = &st.variants;
        let blob_keywords: Vec<Vec<String>> =
            sv.variants.iter().map(|v| v.blob_keywords()).collect();
        let compiled: Vec<CompiledVariant<'_>> = programs
            .iter()
            .zip(&blob_keywords)
            .map(|(p, kw)| CompiledVariant {
                keywords: kw,
                dxbc: &p.dxbc,
                reflection: &p.reflection,
                inputs: &p.inputs,
                stats: &p.stats,
            })
            .collect();
        let idx = blob.add_stage(&compiled)?;
        let subprograms: Vec<Json> = sv
            .variants
            .iter()
            .zip(&idx.programs)
            .zip(&compiled)
            .map(|((kw, &blob_index), v)| {
                let req = requirements(variant_target(pass_target, &kw.keywords))?
                    | stage_requirements(pragmas);
                Ok(json!({
                    "m_BlobIndex": blob_index,
                    "m_KeywordIndices": kw.indices,
                    "m_ShaderRequirements": req,
                    "m_GpuProgramType": shader_compiler::entries::gpu_program_type(v.dxbc)?,
                }))
            })
            .collect::<Result<_, String>>()?;
        stages.insert(
            st.key,
            json!({
                "m_SubPrograms": [],
                "m_PlayerSubPrograms": [[], [], [], subprograms],
                "m_ParameterBlobIndices": [[], [], [], idx.params],
                "m_CommonParameters": common_json(&idx.common, &mut names),
                "m_SerializedKeywordStateMask": sv.mask,
            }),
        );
    }

    let mut state = default_state();
    for c in pass.state_in(sub) {
        apply_state(&mut state, c)?;
    }
    let mut tags = BTreeMap::new();
    for (k, v) in pass.tags_in(sub) {
        let (k, v) = normalize_tag(k, v);
        tags.entry(k).or_insert(v);
    }
    if shadow_support(pragmas) {
        tags.insert("SHADOWSUPPORT".into(), "true".into());
    }
    let name = pass.name.clone().unwrap_or_default();
    let hash = hash128(format!("{}\0{name}\0{}", shader.name, plan.unit.source).as_bytes());
    state["m_Name"] = json!(name);
    state["m_Tags"] = tags_json(&tags);
    state["m_LOD"] = json!(sub.lod);
    // [uncertain] Unity's gpuProgramID is an editor-session counter; any id appears to work.
    state["gpuProgramID"] = json!(u32::from_le_bytes([hash[0], hash[1], hash[2], 0]) as i64);

    let mut p = json!({
        // [uncertain] Unity's editor hash; inputs unknown, so a hash of the pass source.
        "m_EditorDataHash": [ (0..16).map(|i| (format!("bytes[{i}]"), json!(hash[i]))).collect::<serde_json::Map<_, _>>() ],
        "m_Platforms": [4],
        "m_NameIndices": names.0.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "m_Type": 0,
        "m_State": state,
        "m_ProgramMask": plan.mask,
        "progGeometry": empty_stage(),
        "progHull": empty_stage(),
        "progDomain": empty_stage(),
        "progRayTracing": empty_stage(),
        "m_HasInstancingVariant": has_instancing(pragmas),
        "m_HasProceduralInstancingVariant": false,
        "m_UseName": "",
        "m_Name": "",
        "m_TextureName": "",
        "m_Tags": { "tags": [] },
    });
    for (k, v) in stages {
        p[k] = v;
    }
    Ok(p)
}

/// A `GrabPass`'s JSON (type 2): no programs, a default state; its tags are the pass's own.
fn grab_pass(texture: Option<&str>, tags: &[(String, String)], name: Option<&str>) -> Json {
    json!({
        "m_EditorDataHash": [],
        "m_Platforms": [],
        "m_NameIndices": [],
        "m_Type": 2,
        "m_State": default_state(),
        "m_ProgramMask": 0,
        "progVertex": empty_stage(),
        "progFragment": empty_stage(),
        "progGeometry": empty_stage(),
        "progHull": empty_stage(),
        "progDomain": empty_stage(),
        "progRayTracing": empty_stage(),
        "m_HasInstancingVariant": false,
        "m_HasProceduralInstancingVariant": false,
        "m_UseName": "",
        "m_Name": name.unwrap_or_default(),
        "m_TextureName": texture.unwrap_or_default(),
        "m_Tags": tags_json(&tag_map(tags)),
    })
}

/// Order in which Unity appends a fallback chain's keywords that the shader itself lacks.
/// [uncertain] Not the fallback's own table order (Legacy Diffuse stores `INSTANCING_ON` before
/// the fog keywords and the shadow-caster keywords last); presumably the editor's global
/// keyword registration order. Taken from Ref/FallbackDiffuse, the only fixture; other keywords
/// come after these.
const FALLBACK_KEYWORD_ORDER: &[&str] = &[
    "FOG_LINEAR",
    "FOG_EXP",
    "FOG_EXP2",
    "INSTANCING_ON",
    "DIRECTIONAL",
    "LIGHTPROBE_SH",
    "SHADOWS_SHADOWMASK",
    "DYNAMICLIGHTMAP_ON",
    "LIGHTMAP_ON",
    "LIGHTMAP_SHADOW_MIXING",
    "DIRLIGHTMAP_COMBINED",
    "SHADOWS_SCREEN",
    "VERTEXLIGHT_ON",
    "SHADOWS_DEPTH",
    "SHADOWS_CUBE",
    "POINT",
    "SPOT",
    "POINT_COOKIE",
    "DIRECTIONAL_COOKIE",
    "UNITY_HDR_ON",
    "EDITOR_VISUALIZATION",
];

/// Appends the fallback chain's keywords that `table` lacks, as global keywords.
fn add_fallback_keywords<'k>(table: &mut KeywordTable, keywords: impl Iterator<Item = &'k str>) {
    let mut extra = Vec::new();
    for k in keywords {
        if table.names.iter().any(|n| n == k) {
            continue;
        }
        let order = FALLBACK_KEYWORD_ORDER;
        extra.push((order.iter().position(|o| *o == k).unwrap_or(order.len()), k));
    }
    extra.sort_by_key(|e| e.0);
    for (_, k) in extra {
        table.index(k, 0);
    }
}

/// Whether a pass bakes lightmaps: Unity leaves those out of players.
fn is_meta(p: &NormalPass) -> bool {
    p.tags
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("LightMode") && v.eq_ignore_ascii_case("Meta"))
}

/// lilToon has passes with a light mode that nothing draws. One doesn't compile in Unity either.
fn is_never_drawn(sub: &SubShader, p: &NormalPass) -> bool {
    light_mode(sub, p).as_deref() == Some("NEVER")
}

/// The keywords of the shader `name` and what it falls back to.
fn chain_keywords(name: &str, opts: &ShaderOptions) -> Vec<String> {
    let mut table = KeywordTable::default();
    let mut seen = Vec::new();
    let mut next = Some(name.to_owned());
    while let Some(name) = next.take().filter(|n| !seen.contains(n)) {
        if let Some(legacy) = crate::builtin_shaders::legacy_fallback(&name) {
            add_fallback_keywords(&mut table, legacy.keywords.iter().copied());
            break;
        }
        let Ok((mut shader, _)) = opts.library.open(&name) else {
            break;
        };
        opts.library.inline_used_passes(&mut shader);
        for sub in &shader.subshaders {
            for pass in &sub.passes {
                let Pass::Normal(p) = pass else { continue };
                let Some(source) = shader.program_source(sub, p) else {
                    continue;
                };
                let pragmas = pragmas(&source, opts);
                for (_, stage, ..) in stage_entries(&pragmas).unwrap_or_default() {
                    // A pass that can't be built is left out of the fallback too.
                    let _ = stage_variants(&pragmas, stage, &opts.material_keywords, &mut table);
                }
            }
        }
        next = shader.fallback;
        seen.push(name);
    }
    table.names
}

/// Those of `textures` that the programs of a `.shader` file read, or why that isn't certain.
/// Compiles only until it has seen all of them.
pub fn textures_read(
    text: &str,
    opts: &ShaderOptions,
    textures: &BTreeSet<String>,
) -> Result<BTreeSet<String>, String> {
    let text = shaderlab::surface::expand(text)?;
    let mut shader = shaderlab::parse(&text).map_err(|e| e.to_string())?;
    let unknown = opts.library.inline_used_passes(&mut shader);
    if let Some(e) = unknown.into_iter().next() {
        return Err(e);
    }
    let read = Mutex::new(BTreeSet::new());
    let read_so_far = || read.lock().unwrap_or_else(PoisonError::into_inner);
    let is_stopped = || opts.stop.load(Ordering::Relaxed);
    let look = |program: &Program| {
        let known = program.reflection.textures();
        let known = known.filter(|t| textures.contains(*t));
        read_so_far().extend(known.map(str::to_string));
    };
    for sub in &shader.subshaders {
        let mut table = KeywordTable::default();
        let is_drawn = |p: &NormalPass| {
            let source = shader.program_source(sub, p);
            let pragmas = source.map(|s| pragmas(&s, opts));
            let is_for_others = pragmas.is_some_and(|p| for_other_platforms(&p));
            !is_for_others && !is_meta(p) && !is_never_drawn(sub, p)
        };
        let passes = sub.passes.iter().filter_map(|pass| match pass {
            Pass::Normal(p) if is_drawn(p) => Some(p),
            _ => None,
        });
        let plans: Vec<_> = passes
            .map(|p| plan_pass(&shader, sub, p, opts, &mut table))
            .collect::<Result<_, _>>()?;
        let are_all_read = || read_so_far().len() == textures.len();
        let is_over = || is_stopped() || are_all_read();
        let made = compile_passes(&plans, &table, &is_over, &look);
        if are_all_read() {
            break;
        }
        // A pass that doesn't compile could read any of them.
        made.into_iter().collect::<Result<Vec<_>, _>>()?;
    }
    Ok(std::mem::take(&mut read_so_far()))
}

/// Builds the Shader asset JSON for a `.shader` file.
pub fn build_shader(text: &str, opts: &ShaderOptions) -> Result<BuiltShader, String> {
    // Surface programs become the vertex/fragment passes Unity generates for them.
    let text = shaderlab::surface::expand(text)?;
    let mut shader = shaderlab::parse(&text).map_err(|e| e.to_string())?;
    // Unity resolves the fallback when building; its shader goes in the bundle, or is one every
    // player has (the packer's part). A name nothing has is no fallback.
    let legacy = (shader.fallback.as_deref()).and_then(crate::builtin_shaders::legacy_fallback);
    let mut warnings: Vec<String> = opts
        .library
        .inline_used_passes(&mut shader)
        .into_iter()
        .map(|e| format!("{}: a pass is left out: {e}", shader.name))
        .collect();
    let mut blob = BlobBuilder::default();
    let mut table = KeywordTable::default();
    let mut subshaders = Vec::new();
    let mut kinds: Vec<&'static str> = Vec::new();
    let mut textures = BTreeSet::new();
    for sub in &shader.subshaders {
        if sub.surface.is_some() {
            return Err("this kind of surface shader is not supported yet".into());
        }
        /// A pass in order: a GrabPass's JSON, or an index into the plans.
        enum Slot {
            Grab(Json),
            Plan(usize),
        }
        let mut slots = Vec::new();
        let mut plans = Vec::new();
        let mut skipped = None;
        for pass in &sub.passes {
            let p = match pass {
                Pass::Grab {
                    texture,
                    tags,
                    name,
                } => {
                    slots.push(Slot::Grab(grab_pass(
                        texture.as_deref(),
                        tags,
                        name.as_deref(),
                    )));
                    continue;
                }
                Pass::Normal(p) => p,
                Pass::Use(_) => unreachable!("inlined above"),
            };
            let pragmas = (shader.program_source(sub, p)).map(|s| pragmas(&s, opts));
            // Unity strips lightmap-baking Meta passes from player builds, but their keywords
            // still enter the shader's keyword table (Ref/Surface: EDITOR_VISUALIZATION).
            if is_meta(p) {
                if let Some(pragmas) = pragmas {
                    for stage in [KwStage::Vertex, KwStage::Fragment] {
                        stage_variants(&pragmas, stage, &opts.material_keywords, &mut table)?;
                    }
                }
                continue;
            }
            if pragmas.as_ref().is_some_and(for_other_platforms) {
                continue;
            }
            // A failed plan may have added keywords; those are dropped with it.
            let before = table.clone();
            match plan_pass(&shader, sub, p, opts, &mut table) {
                Ok(p) => {
                    slots.push(Slot::Plan(plans.len()));
                    plans.push(p);
                }
                Err(e) => {
                    table = before;
                    warnings.push(format!("{}: a pass is left out: {e}", shader.name));
                    skipped.get_or_insert(e);
                }
            }
        }
        let is_over = || opts.stop.load(Ordering::Relaxed);
        let programs = compile_passes(&plans, &table, &is_over, &|_| {});
        for (plan, made) in plans.iter().zip(&programs) {
            let Err(e) = made else { continue };
            if !is_never_drawn(sub, plan.pass) {
                warnings.push(format!("{}: a pass is left out: {e}", shader.name));
            }
            skipped.get_or_insert_with(|| e.clone());
        }
        // Nothing left of a subshader that had passes: the next one, as if unsupported.
        if programs.iter().all(Result::is_err)
            && let Some(e) = skipped
        {
            if shader.subshaders.len() == 1 {
                return Err(e);
            }
            continue;
        }
        let compiled = plans.iter().zip(&programs).filter(|(_, made)| made.is_ok());
        for st in compiled.flat_map(|(plan, _)| &plan.stages) {
            if !kinds.contains(&st.key) {
                kinds.push(st.key);
            }
        }
        for program in programs.iter().flatten().flatten().flatten() {
            textures.extend(program.reflection.textures().map(str::to_string));
        }
        let mut passes = Vec::new();
        for slot in slots {
            match slot {
                Slot::Grab(json) => passes.push(json),
                Slot::Plan(i) => {
                    if let Ok(programs) = &programs[i] {
                        passes.push(finish_pass(&shader, sub, &plans[i], programs, &mut blob)?);
                    }
                }
            }
        }
        subshaders.push(json!({
            "m_Passes": passes,
            "m_Tags": tags_json(&tag_map(&sub.tags)),
            "m_LOD": sub.lod,
        }));
    }
    if subshaders.is_empty() {
        return Err(warnings
            .pop()
            .unwrap_or_else(|| "the shader has no subshader".into()));
    }
    match (&legacy, &shader.fallback) {
        (Some(l), _) => add_fallback_keywords(&mut table, l.keywords.iter().copied()),
        (None, Some(name)) => {
            let keywords = chain_keywords(name, opts);
            add_fallback_keywords(&mut table, keywords.iter().map(String::as_str));
        }
        (None, None) => {}
    }
    let blob_bytes = blob.finish();
    let compressed = lz4_flex::block::compress(&blob_bytes);
    let json = json!({
        "m_Name": "",
        "m_ParsedForm": {
            "m_PropInfo": { "m_Props": shader.properties.iter().map(property_json).collect::<Vec<_>>() },
            "m_SubShaders": subshaders,
            "m_KeywordNames": table.names,
            "m_KeywordFlags": table.flags,
            "m_Name": shader.name,
            "m_CustomEditorName": shader.custom_editor.clone().unwrap_or_default(),
            "m_FallbackName": shader.fallback.clone().unwrap_or_default(),
            "m_Dependencies": [],
            "m_CustomEditorForRenderPipelines": [],
            // Ref/FallbackOff.
            "m_DisableNoSubshadersMessage": shader.fallback_off,
        },
        "platforms": [4],
        "offsets": [[0]],
        "compressedLengths": [[compressed.len()]],
        "decompressedLengths": [[blob_bytes.len()]],
        "compressedBlob": compressed,
        // Kinds of programs: 2 with vertex and fragment ones, 3 with geometry, 4 with hull and
        // domain (Unity 6 reference shaders). [uncertain] for passes with different kinds.
        "stageCounts": [kinds.len().max(1)],
        "m_Dependencies": [],
        "m_NonModifiableTextures": [],
        "m_ShaderIsBaked": true,
    });
    Ok(BuiltShader {
        json,
        blob: blob_bytes,
        textures,
        builtin_dependencies: legacy.map(|f| f.dependencies).unwrap_or_default(),
        warnings,
    })
}
