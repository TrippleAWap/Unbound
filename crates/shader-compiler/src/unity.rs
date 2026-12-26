//! Compiles one Unity shader program variant for d3d11 the way Unity 2022.3 does.
//!
//! Checked against Unity 2022.3.22f1 (docs/formats/unity-shader.md): for `CGPROGRAM` Unity
//! prepends HLSLSupport.cginc, UnityShaderVariables.cginc and UnityShaderUtilities.cginc,
//! defines the graphics-tier keywords plus `SHADER_API_D3D11`, `UNITY_VERSION`,
//! `SHADER_TARGET` and `SHADER_STAGE_*`, compiles with FXC using only
//! `D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY`, and stores the DXBC stripped of reflection,
//! debug and private data. This reproduces Unity's stored bytecode byte for byte.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::constants::{constants_in, with_constants};
use crate::d3d::{self, IncludePaths, IncludeUse};
use crate::dxbc::{Dxbc, Reflection, SignatureElement};
use crate::files::Files;
use crate::reach::reachable;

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
    /// Keywords the program reads from a constant buffer (`dynamic_branch`).
    pub dynamic_keywords: &'a [String],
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

/// The defines Unity passes for every program.
pub fn platform_defines(env: &Environment) -> Vec<(String, String)> {
    let mut d: Vec<(String, String)> = TIER_DEFINES
        .iter()
        .map(|k| (k.to_string(), "1".into()))
        .collect();
    if !env.linear {
        d.push(("UNITY_COLORSPACE_GAMMA".into(), "1".into()));
    }
    d.push(("SHADER_API_D3D11".into(), "1".into()));
    d.push(("UNITY_VERSION".into(), UNITY_VERSION_2022_3.to_string()));
    d
}

/// The defines Unity passes for a variant.
pub fn defines(env: &Environment, req: &VariantRequest<'_>) -> Vec<(String, String)> {
    let mut d = platform_defines(env);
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
    if !req.dynamic_keywords.is_empty() {
        s.push_str("cbuffer UnityDynamicKeywords {\n");
        for k in req.dynamic_keywords {
            s.push_str(&format!("\tint {k};\n"));
        }
        s.push_str("};\n");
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

/// Compiles a variant, with the constants its source names ([`crate::constants`]).
pub fn compile_variant(env: &Environment, req: &VariantRequest<'_>) -> Result<Program, String> {
    compile_with(env, req, &Arc::default())
}

/// [`compile_variant`] with files that may have been read already.
fn compile_with(
    env: &Environment,
    req: &VariantRequest<'_>,
    files: &Arc<Files>,
) -> Result<Program, String> {
    let constants = constants_in(req.source);
    if constants.is_empty() {
        return compile_plain(env, req, files);
    }
    let (text, uses) = d3d::preprocess_tracked(
        &full_source(req),
        &source_name(req),
        &defines(env, req),
        &include_paths(env, req, files),
    )?;
    let compiled = d3d::compile(
        &with_constants(&String::from_utf8_lossy(&text), &constants),
        &source_name(req),
        &[],
        &IncludePaths::default(),
        req.entry,
        &profile(req.stage, req.target),
        d3d::COMPILE_BACKWARDS_COMPATIBILITY,
    );
    // A program that uses one as if it could change compiles only with variables.
    let Ok(compiled) = compiled else {
        return compile_plain(env, req, files);
    };
    let includes = uses.into_iter().map(|u| u.path).collect();
    Program::from_unstripped(compiled.dxbc, req.stage, includes, compiled.warnings)
}

fn compile_plain(
    env: &Environment,
    req: &VariantRequest<'_>,
    files: &Arc<Files>,
) -> Result<Program, String> {
    let compiled = d3d::compile(
        &full_source(req),
        &source_name(req),
        &defines(env, req),
        &include_paths(env, req, files),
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
const CACHE_VERSION: &[u8] = b"unity-variant-cache-2";

fn include_paths(env: &Environment, req: &VariantRequest<'_>, files: &Arc<Files>) -> IncludePaths {
    let mut search = vec![env.cg_includes.clone()];
    if let Some(p) = &env.project_root {
        search.push(p.clone());
    }
    IncludePaths {
        root_dir: req.source_dir.clone(),
        search,
        files: files.clone(),
    }
}

fn source_name(req: &VariantRequest<'_>) -> String {
    req.source_dir
        .join("shader.hlsl")
        .to_string_lossy()
        .into_owned()
}

/// A variant's identity: MD4 of what its entry point leads to in the preprocessed source, the
/// entry point, profile and flags. Variants with the same key compile to the same program, so a
/// stage compiles each key once and the cache is keyed by it. Preprocessing takes milliseconds
/// where compiling takes seconds.
pub fn variant_key(env: &Environment, req: &VariantRequest<'_>) -> Result<[u8; 16], String> {
    let text = d3d::preprocess(
        &full_source(req),
        &source_name(req),
        &defines(env, req),
        &include_paths(env, req, &Arc::default()),
    )?;
    Ok(key_of(&text, req))
}

/// [`variant_key`] of preprocessed `text`.
fn key_of(text: &[u8], req: &VariantRequest<'_>) -> [u8; 16] {
    let constants = constants_in(req.source);
    let mut text = String::from_utf8_lossy(text);
    if !constants.is_empty() {
        text = with_constants(&text, &constants).into();
    }
    md4(&[
        CACHE_VERSION,
        reachable(&text, req.entry).as_bytes(),
        req.entry.as_bytes(),
        profile(req.stage, req.target).as_bytes(),
        &d3d::COMPILE_BACKWARDS_COMPATIBILITY.to_le_bytes(),
    ])
}

const INPUTS_VERSION: &[u8] = b"unity-variant-inputs-2";

/// Hash of everything [`variant_key`] preprocesses except the include files' contents.
fn inputs_key(env: &Environment, req: &VariantRequest<'_>, inc: &IncludePaths) -> [u8; 16] {
    let mut parts: Vec<Vec<u8>> = vec![
        INPUTS_VERSION.to_vec(),
        full_source(req).into_bytes(),
        source_name(req).into_bytes(),
        inc.root_dir.to_string_lossy().as_bytes().to_vec(),
        req.entry.as_bytes().to_vec(),
        profile(req.stage, req.target).into_bytes(),
    ];
    for (k, v) in defines(env, req) {
        parts.push(k.into_bytes());
        parts.push(v.into_bytes());
    }
    for d in &inc.search {
        parts.push(d.to_string_lossy().as_bytes().to_vec());
    }
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    md4(&refs)
}

/// [`variant_key`] without preprocessing when the cache in `dir` has seen the same inputs:
/// a record there, named by the inputs' hash, holds the key and the includes that
/// preprocessing resolved with their contents' hashes. The record is used only if every
/// include still resolves to the same file (no new file earlier in the search order) with
/// the same contents. Preprocessing a locked Poiyomi pass takes tens of milliseconds, and a
/// build checks thousands of variants.
pub fn variant_key_cached(
    env: &Environment,
    req: &VariantRequest<'_>,
    dir: &Path,
    files: &Arc<Files>,
) -> Result<[u8; 16], String> {
    let inc = include_paths(env, req, files);
    let record = dir
        .join("inputs")
        .join(format!("{}.key", hex(&inputs_key(env, req, &inc))));
    if let Ok(bytes) = std::fs::read(&record)
        && let Some((key, uses)) = decode_inputs(&bytes)
        && uses.iter().all(|(u, hash)| {
            let found = std::iter::once(&u.parent_dir)
                .chain(&inc.search)
                .map(|d| d.join(&u.name))
                .find_map(|p| Some((files.get(&p)?.hash(), p)));
            found.is_some_and(|(h, p)| h == *hash && p == u.path)
        })
    {
        return Ok(key);
    }
    let (text, uses) = d3d::preprocess_tracked(
        &full_source(req),
        &source_name(req),
        &defines(env, req),
        &inc,
    )?;
    let key = key_of(&text, req);
    let hashed: Option<Vec<HashedInclude>> = uses
        .into_iter()
        .map(|u| files.get(&u.path).map(|f| (u, f.hash())))
        .collect();
    if let Some(hashed) = hashed {
        // Not atomic, which also opens and renames another file: `decode_inputs` refuses a part of a record.
        // A failed write only costs work next time.
        let _ = write(&record, &encode_inputs(&key, &hashed));
    }
    Ok(key)
}

fn encode_inputs(key: &[u8; 16], uses: &[HashedInclude]) -> Vec<u8> {
    let mut out = Vec::new();
    put(&mut out, INPUTS_VERSION);
    put(&mut out, key);
    put(&mut out, &(uses.len() as u32).to_le_bytes());
    for (u, h) in uses {
        put(&mut out, u.name.as_bytes());
        put(&mut out, u.parent_dir.to_string_lossy().as_bytes());
        put(&mut out, u.path.to_string_lossy().as_bytes());
        put(&mut out, h);
    }
    out
}

/// An include and the MD4 of its contents.
type HashedInclude = (IncludeUse, [u8; 16]);

fn decode_inputs(mut b: &[u8]) -> Option<([u8; 16], Vec<HashedInclude>)> {
    let b = &mut b;
    if take(b)? != INPUTS_VERSION {
        return None;
    }
    let key = take(b)?.try_into().ok()?;
    let n = u32::from_le_bytes(take(b)?.try_into().ok()?);
    let text = |b: &mut &[u8]| Some(std::str::from_utf8(take(b)?).ok()?.to_owned());
    let uses = (0..n)
        .map(|_| {
            let u = IncludeUse {
                name: text(b)?,
                parent_dir: text(b)?.into(),
                path: text(b)?.into(),
            };
            Some((u, take(b)?.try_into().ok()?))
        })
        .collect::<Option<_>>()?;
    b.is_empty().then_some((key, uses))
}

/// Writes a file, and its folder if that is missing, as it is the first time.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes).or_else(|e| {
        std::fs::create_dir_all(path.parent().ok_or(e)?)?;
        std::fs::write(path, bytes)
    })
}

/// Writes `bytes` to `path` under a unique name and renames it, so concurrent builds never
/// read a partial file. A failed write only costs work next time.
fn write_atomic(path: &Path, bytes: &[u8]) {
    let tmp = path.with_extension(format!(
        "{}-{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    ));
    if write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// [`compile_variant`] through an on-disk cache in `cache_dir` (`None`: no cache), keyed by
/// [`variant_key`].
pub fn compile_variant_cached(
    env: &Environment,
    req: &VariantRequest<'_>,
    cache_dir: Option<&std::path::Path>,
) -> Result<Program, String> {
    match cache_dir {
        Some(dir) => {
            let files = Arc::default();
            let key = variant_key_cached(env, req, dir, &files)?;
            compile_variant_keyed(env, req, &key, dir, &files)
        }
        None => compile_variant(env, req),
    }
}

/// [`compile_variant`] through the cache in `dir`, for a `key` from [`variant_key`].
pub fn compile_variant_keyed(
    env: &Environment,
    req: &VariantRequest<'_>,
    key: &[u8; 16],
    dir: &std::path::Path,
    files: &Arc<Files>,
) -> Result<Program, String> {
    let path = dir.join(format!("{}.bin", hex(key)));
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(p) = decode_record(&bytes, req.stage)
    {
        return Ok(p);
    }
    let p = compile_with(env, req, files)?;
    write_atomic(&path, &encode_record(&p));
    Ok(p)
}

pub(crate) fn md4(parts: &[&[u8]]) -> [u8; 16] {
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

/// Record: version, warnings, include count, include paths, unstripped DXBC.
fn encode_record(p: &Program) -> Vec<u8> {
    let mut out = Vec::new();
    put(&mut out, CACHE_VERSION);
    put(&mut out, p.warnings.as_bytes());
    put(&mut out, &(p.includes.len() as u32).to_le_bytes());
    for inc in &p.includes {
        put(&mut out, inc.to_string_lossy().as_bytes());
    }
    put(&mut out, &p.unstripped);
    out
}

fn decode_record(mut b: &[u8], stage: Stage) -> Option<Program> {
    let b = &mut b;
    if take(b)? != CACHE_VERSION {
        return None;
    }
    let warnings = String::from_utf8(take(b)?.to_vec()).ok()?;
    let n = u32::from_le_bytes(take(b)?.try_into().ok()?);
    let includes = (0..n)
        .map(|_| Some(PathBuf::from(std::str::from_utf8(take(b)?).ok()?)))
        .collect::<Option<Vec<_>>>()?;
    Program::from_unstripped(take(b)?.to_vec(), stage, includes, warnings).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_is_keyed_by_the_preprocessed_source() {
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
            dynamic_keywords: &[],
        };
        let records = || {
            std::fs::read_dir(&cache).map_or(0, |d| {
                d.filter(|e| {
                    e.as_ref()
                        .is_ok_and(|e| e.path().extension() == Some("bin".as_ref()))
                })
                .count()
            })
        };
        let first = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_eq!(records(), 1);
        let hit = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_eq!(hit.unstripped, first.unstripped);
        assert_eq!(hit.dxbc, first.dxbc);
        assert_eq!(hit.includes, first.includes);

        // The include changed, so the preprocessed source and the key: compiled again.
        std::fs::write(
            src_dir.join("c.hlsl"),
            "float4 C() { return float4(0, 1, 0, 1); }",
        )
        .unwrap();
        let changed = compile_variant_cached(&env, &req, Some(&cache)).unwrap();
        assert_ne!(changed.unstripped, first.unstripped);
        assert_eq!(records(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn part_of_an_inputs_record_is_refused() {
        let include = IncludeUse {
            name: "c.hlsl".into(),
            parent_dir: "a".into(),
            path: "a/c.hlsl".into(),
        };
        let (key, uses) = ([7; 16], vec![(include, [9; 16])]);
        let record = encode_inputs(&key, &uses);
        assert_eq!(decode_inputs(&record), Some((key, uses)));
        assert!((0..record.len()).all(|end| decode_inputs(&record[..end]).is_none()));
    }

    #[test]
    fn inputs_record_is_not_used_when_an_include_resolves_elsewhere() {
        let dir = std::env::temp_dir().join(format!("unbound-inputs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        let inc_dir = dir.join("inc");
        let cache = dir.join("cache");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&inc_dir).unwrap();
        std::fs::write(inc_dir.join("c.hlsl"), "float4 C() { return 1; }").unwrap();
        let env = Environment {
            cg_includes: inc_dir.clone(),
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
            dynamic_keywords: &[],
        };
        let key = || variant_key_cached(&env, &req, &cache, &Arc::default()).unwrap();
        let first = key();
        assert_eq!(first, variant_key(&env, &req).unwrap());
        // Answered from the record: same key.
        assert_eq!(key(), first);

        // A file of the same name next to the source now comes first in the search.
        std::fs::write(src_dir.join("c.hlsl"), "float4 C() { return 0; }").unwrap();
        let shadowed = key();
        assert_ne!(shadowed, first);
        assert_eq!(shadowed, variant_key(&env, &req).unwrap());

        // Its contents change.
        std::fs::write(src_dir.join("c.hlsl"), "float4 C() { return 2; }").unwrap();
        assert_eq!(key(), variant_key(&env, &req).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
