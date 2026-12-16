//! Compiles one Unity shader program variant for d3d11 the way Unity 2022.3 does.
//!
//! Checked against Unity 2022.3.22f1 (docs/formats/unity-shader.md): for `CGPROGRAM` Unity
//! prepends HLSLSupport.cginc, UnityShaderVariables.cginc and UnityShaderUtilities.cginc,
//! defines the graphics-tier keywords plus `SHADER_API_D3D11`, `UNITY_VERSION`,
//! `SHADER_TARGET` and `SHADER_STAGE_*`, compiles with FXC using only
//! `D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY`, and stores the DXBC stripped of reflection,
//! debug and private data. This reproduces Unity's stored bytecode byte for byte.

use std::path::PathBuf;

use crate::d3d::{self, IncludePaths};
use crate::dxbc::{Dxbc, Reflection, SignatureElement};

/// `UNITY_VERSION` for 2022.3.
pub const UNITY_VERSION_2022_3: u32 = 202203;

/// Graphics-tier defines Unity 2022.3 sets for StandaloneWindows64 / d3d11 (identical for all
/// three tiers), without the color-space one.
pub const TIER_DEFINES: &[&str] = &[
    "UNITY_ENABLE_REFLECTION_BUFFERS",
    "UNITY_USE_DITHER_MASK_FOR_ALPHABLENDED_SHADOWS",
    "UNITY_PBS_USE_BRDF1",
    "UNITY_SPECCUBE_BOX_PROJECTION",
    "UNITY_SPECCUBE_BLENDING",
    "UNITY_ENABLE_DETAIL_NORMALMAP",
    "SHADER_API_DESKTOP",
    "UNITY_LIGHT_PROBE_PROXY_VOLUME",
    "UNITY_LIGHTMAP_FULL_HDR",
];

/// Where Unity's built-in shader includes and the project live.
#[derive(Debug, Clone)]
pub struct Environment {
    /// Unity's `CGIncludes` folder (from the built-in shaders download for the version).
    pub cg_includes: PathBuf,
    /// Project root, for `Assets/...` / `Packages/...` includes.
    pub project_root: Option<PathBuf>,
    /// Linear color space (VRChat projects are linear); gamma adds `UNITY_COLORSPACE_GAMMA`.
    pub linear: bool,
}

/// Program block kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// `CGPROGRAM`: Unity prepends its standard includes.
    Cg,
    /// `HLSLPROGRAM`: no implicit includes.
    Hlsl,
}

/// Shader stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Vertex.
    Vertex,
    /// Fragment (pixel).
    Fragment,
    /// Geometry.
    Geometry,
    /// Hull.
    Hull,
    /// Domain.
    Domain,
}

impl Stage {
    fn define(self) -> &'static str {
        match self {
            Stage::Vertex => "SHADER_STAGE_VERTEX",
            Stage::Fragment => "SHADER_STAGE_FRAGMENT",
            Stage::Geometry => "SHADER_STAGE_GEOMETRY",
            Stage::Hull => "SHADER_STAGE_HULL",
            Stage::Domain => "SHADER_STAGE_DOMAIN",
        }
    }

    fn profile_prefix(self) -> &'static str {
        match self {
            Stage::Vertex => "vs",
            Stage::Fragment => "ps",
            Stage::Geometry => "gs",
            Stage::Hull => "hs",
            Stage::Domain => "ds",
        }
    }
}

/// FXC profile for a stage and `#pragma target` (×10, e.g. 25 for 2.5). Unity's d3d11
/// programs are SM4.0 below target 4.5 and SM5.0 from 4.5. `[uncertain]` beyond 2.5/3.0.
pub fn profile(stage: Stage, target: u32) -> String {
    let sm = if target >= 45 { "5_0" } else { "4_0" };
    format!("{}_{sm}", stage.profile_prefix())
}

/// One program variant to compile.
#[derive(Debug, Clone)]
pub struct VariantRequest<'a> {
    /// Program text (CGINCLUDE text already prepended, as Unity does).
    pub source: &'a str,
    /// Directory of the .shader file, for relative includes.
    pub source_dir: PathBuf,
    /// Block kind.
    pub kind: BlockKind,
    /// Stage.
    pub stage: Stage,
    /// Entry point.
    pub entry: &'a str,
    /// `#pragma target` ×10 (default 25).
    pub target: u32,
    /// Enabled keywords.
    pub keywords: &'a [String],
    /// For a pass with keyword sets: the keywords Unity declares off, as
    /// `static const int <KEYWORD> = 0;` lines ahead of the source (see
    /// [`off_platform_keywords`]). `None` for a pass without keyword sets (no such lines).
    pub off_keywords: Option<&'a [String]>,
}

/// Platform keywords (`BuiltinShaderDefine`) that are off for d3d11 / StandaloneWindows64,
/// in the order Unity declares them off (Ref/Surface preprocess dump, linear color space).
const OFF_PLATFORM_KEYWORDS: &[&str] = &[
    "UNITY_NO_DXT5nm",
    "UNITY_FRAMEBUFFER_FETCH_AVAILABLE",
    "UNITY_METAL_SHADOWS_USE_POINT_FILTERING",
    "UNITY_NO_SCREENSPACE_SHADOWS",
    "UNITY_PBS_USE_BRDF2",
    "UNITY_PBS_USE_BRDF3",
    "UNITY_NO_FULL_STANDARD_SHADER",
    "UNITY_HARDWARE_TIER1",
    "UNITY_HARDWARE_TIER2",
    "UNITY_HARDWARE_TIER3",
    "UNITY_COLORSPACE_GAMMA",
    "UNITY_HALF_PRECISION_FRAGMENT_SHADER_REGISTERS",
    "UNITY_LIGHTMAP_DLDR_ENCODING",
    "UNITY_LIGHTMAP_RGBM_ENCODING",
    "UNITY_VIRTUAL_TEXTURING",
    "UNITY_PRETRANSFORM_TO_DISPLAY_ORIENTATION",
    "UNITY_ASTC_NORMALMAP_ENCODING",
    "SHADER_API_GLES30",
    "UNITY_UNIFIED_SHADER_PRECISION_MODEL",
];

/// The platform keywords Unity declares off, after a pass's own off keywords.
/// [uncertain] `UNITY_COLORSPACE_GAMMA` is assumed to drop out in gamma projects (it is on).
pub fn off_platform_keywords(env: &Environment) -> impl Iterator<Item = &'static str> {
    let linear = env.linear;
    OFF_PLATFORM_KEYWORDS
        .iter()
        .copied()
        .filter(move |k| linear || *k != "UNITY_COLORSPACE_GAMMA")
}

/// A compiled variant.
#[derive(Debug, Clone)]
pub struct Program {
    /// DXBC as Unity stores it (reflection etc. stripped).
    pub dxbc: Vec<u8>,
    /// Reflection from the unstripped DXBC.
    pub reflection: Reflection,
    /// Input signature (vertex inputs for the vertex stage).
    pub inputs: Vec<SignatureElement>,
    /// STAT chunk words (instruction counts), see [`crate::dxbc::stat`].
    pub stats: Vec<u32>,
    /// Stage compiled.
    pub stage: Stage,
    /// Include files used.
    pub includes: Vec<PathBuf>,
    /// Compiler warnings.
    pub warnings: String,
    /// FXC's output before stripping (keeps reflection; what a compile cache stores).
    pub unstripped: Vec<u8>,
}

impl Program {
    /// Rebuilds a program from FXC's unstripped output (e.g. from a cache).
    pub fn from_unstripped(
        unstripped: Vec<u8>,
        stage: Stage,
        includes: Vec<PathBuf>,
        warnings: String,
    ) -> Result<Self, String> {
        let parsed = Dxbc::parse(&unstripped)?;
        let reflection = parsed.reflection()?;
        let inputs = parsed.inputs()?;
        let stats = parsed.stats()?;
        let dxbc = d3d::strip(&unstripped, d3d::STRIP_ALL)?;
        Ok(Program {
            dxbc,
            reflection,
            inputs,
            stats,
            stage,
            includes,
            warnings,
            unstripped,
        })
    }
}

/// The defines Unity passes for a variant.
pub fn defines(env: &Environment, req: &VariantRequest<'_>) -> Vec<(String, String)> {
    let mut d: Vec<(String, String)> = TIER_DEFINES
        .iter()
        .map(|k| (k.to_string(), "1".into()))
        .collect();
    if !env.linear {
        d.push(("UNITY_COLORSPACE_GAMMA".into(), "1".into()));
    }
    d.push(("SHADER_API_D3D11".into(), "1".into()));
    d.push(("UNITY_VERSION".into(), UNITY_VERSION_2022_3.to_string()));
    d.push(("SHADER_TARGET".into(), req.target.to_string()));
    d.push((req.stage.define().into(), "1".into()));
    for k in req.keywords {
        d.push((k.clone(), "1".into()));
    }
    d
}

/// Source text Unity compiles for a variant. The off-keyword declarations change FXC's output
/// (Ref/Surface: one instruction pair reassociates without them).
pub fn full_source(req: &VariantRequest<'_>) -> String {
    let mut s = String::new();
    for k in req.off_keywords.unwrap_or_default() {
        s.push_str(&format!("static const int {k} = 0;\n"));
    }
    match req.kind {
        BlockKind::Cg => s.push_str(&format!(
            "#include \"HLSLSupport.cginc\"\n#include \"UnityShaderVariables.cginc\"\n#include \"UnityShaderUtilities.cginc\"\n#line 1\n{}",
            req.source
        )),
        BlockKind::Hlsl => s.push_str(req.source),
    }
    s
}

/// Compiles a variant.
pub fn compile_variant(env: &Environment, req: &VariantRequest<'_>) -> Result<Program, String> {
    let mut search = vec![env.cg_includes.clone()];
    if let Some(p) = &env.project_root {
        search.push(p.clone());
    }
    let includes = IncludePaths {
        root_dir: req.source_dir.clone(),
        search,
    };
    let name = req.source_dir.join("shader.hlsl");
    let compiled = d3d::compile(
        &full_source(req),
        &name.to_string_lossy(),
        &defines(env, req),
        &includes,
        req.entry,
        &profile(req.stage, req.target),
        d3d::COMPILE_BACKWARDS_COMPATIBILITY,
    )?;
    Program::from_unstripped(
        compiled.dxbc,
        req.stage,
        compiled.includes,
        compiled.warnings,
    )
}

/// Bump when anything that changes compiled output or the cache record format changes.
const CACHE_VERSION: &[u8] = b"unity-variant-cache-1";

/// [`compile_variant`] through an on-disk cache in `cache_dir` (`None`: no cache). The key is
/// everything FXC is given (full source, defines, entry, profile, flags) plus the include
/// directories; a record also lists each include file it read with an MD4 of its contents, and
/// is only used while those files are unchanged. [uncertain] A new file that would shadow an
/// include (an earlier search directory) is not noticed.
pub fn compile_variant_cached(
    env: &Environment,
    req: &VariantRequest<'_>,
    cache_dir: Option<&std::path::Path>,
) -> Result<Program, String> {
    let Some(dir) = cache_dir else {
        return compile_variant(env, req);
    };
    let path = dir.join(format!("{}.bin", hex(&variant_key(env, req))));
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(p) = decode_record(&bytes, req.stage)
    {
        return Ok(p);
    }
    let p = compile_variant(env, req)?;
    if let Some(record) = encode_record(&p) {
        // A failed cache write only costs a recompile next time. Written under a unique name
        // and renamed, so concurrent builds never read a partial record.
        let tmp = path.with_extension(format!(
            "{}-{:?}.tmp",
            std::process::id(),
            std::thread::current().id()
        ));
        if std::fs::create_dir_all(dir).is_ok()
            && std::fs::write(&tmp, record).is_ok()
            && std::fs::rename(&tmp, &path).is_err()
        {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(p)
}

fn md4(parts: &[&[u8]]) -> [u8; 16] {
    let mut h = unity_assets::typehash::Md4::new();
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finish()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn variant_key(env: &Environment, req: &VariantRequest<'_>) -> [u8; 16] {
    let source = full_source(req);
    let defines: String = defines(env, req)
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect();
    let profile = profile(req.stage, req.target);
    let flags = d3d::COMPILE_BACKWARDS_COMPATIBILITY.to_le_bytes();
    let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let dirs = [
        path(&req.source_dir),
        path(&env.cg_includes),
        env.project_root.as_deref().map(path).unwrap_or_default(),
    ];
    md4(&[
        CACHE_VERSION,
        source.as_bytes(),
        defines.as_bytes(),
        req.entry.as_bytes(),
        profile.as_bytes(),
        &flags,
        dirs[0].as_bytes(),
        dirs[1].as_bytes(),
        dirs[2].as_bytes(),
    ])
}

fn put(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

fn take<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let v = b.get(4..4usize.checked_add(n)?)?;
    *b = &b[4 + n..];
    Some(v)
}

/// Record: version, warnings, include count, (path, MD4 of contents) per include, unstripped
/// DXBC. `None` if an include can't be read now.
fn encode_record(p: &Program) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    put(&mut out, CACHE_VERSION);
    put(&mut out, p.warnings.as_bytes());
    put(&mut out, &(p.includes.len() as u32).to_le_bytes());
    for inc in &p.includes {
        let contents = std::fs::read(inc).ok()?;
        put(&mut out, inc.to_str()?.as_bytes());
        put(&mut out, &md4(&[&contents]));
    }
    put(&mut out, &p.unstripped);
    Some(out)
}

fn decode_record(mut b: &[u8], stage: Stage) -> Option<Program> {
    let b = &mut b;
    if take(b)? != CACHE_VERSION {
        return None;
    }
    let warnings = String::from_utf8(take(b)?.to_vec()).ok()?;
    let n = u32::from_le_bytes(take(b)?.try_into().ok()?);
    let mut includes = Vec::new();
    for _ in 0..n {
        let inc = PathBuf::from(std::str::from_utf8(take(b)?).ok()?);
        let hash = take(b)?;
        if md4(&[&std::fs::read(&inc).ok()?]) != hash {
            return None;
        }
        includes.push(inc);
    }
    Program::from_unstripped(take(b)?.to_vec(), stage, includes, warnings).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_reuses_variants_until_an_include_changes() {
        let dir =
            std::env::temp_dir().join(format!("unbound-variant-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        let cache = dir.join("cache");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(
            src_dir.join("c.hlsl"),
            "float4 C() { return float4(1, 0, 0, 1); }",
        )
        .unwrap();
        let env = Environment {
            cg_includes: dir.join("none"),
            project_root: None,
            linear: true,
        };
        let req = VariantRequest {
            source: "#include \"c.hlsl\"\nfloat4 frag() : SV_Target { return C(); }",
            source_dir: src_dir.clone(),
            kind: BlockKind::Hlsl,
            stage: Stage::Fragment,
            entry: "frag",
            target: 50,
            keywords: &[],
            off_keywords: None,
        };
        let records = || std::fs::read_dir(&cache).map_or(0, |d| d.count());
        let first = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_eq!(records(), 1);
        let hit = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_eq!(hit.unstripped, first.unstripped);
        assert_eq!(hit.dxbc, first.dxbc);
        assert_eq!(hit.includes, first.includes);

        // Same key, but the include changed: compiled again (and the record replaced).
        std::fs::write(
            src_dir.join("c.hlsl"),
            "float4 C() { return float4(0, 1, 0, 1); }",
        )
        .unwrap();
        let changed = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_ne!(changed.unstripped, first.unstripped);
        assert_eq!(records(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
