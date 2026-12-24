//! Compiles the variant of a shader pass the renderer needs, through the same path as the
//! bundle builder ([`builder::shader::compile_pass_variant`]), with an on-disk cache: big
//! shaders (locked Poiyomi) take tens of seconds per variant in FXC.

use std::path::{Path, PathBuf};

use builder::shader::{PassVariant, ShaderOptions, compile_pass_variant};
use builder::shader_library::ShaderLibrary;
use shader_compiler::unity::{Environment, Program, Stage};
use shaderlab::{NormalPass, Pass, Shader, SubShader};
use unity_assets::typehash::Md4;

/// Bump when anything that changes compiled output or the cache format changes.
const CACHE_VERSION: &str = "renderer-shader-cache-1";

/// Compiles pass variants, caching them in a directory.
pub struct ShaderCompiler {
    /// Includes and color space.
    pub env: Environment,
    /// Cache directory (created on first write).
    pub cache_dir: PathBuf,
}

/// A parsed shader and where its source lives.
pub struct ShaderSource {
    /// Source text after surface-shader expansion.
    pub text: String,
    /// The parsed shader.
    pub shader: Shader,
    /// Directory for relative includes.
    pub dir: PathBuf,
    /// Index of the subshader in use.
    pub sub: usize,
}

impl ShaderSource {
    /// Expands and parses `.shader` text; passes it uses from other shaders come from
    /// `library`.
    pub fn parse(text: &str, dir: &Path, library: &ShaderLibrary) -> Result<Self, String> {
        let text = shaderlab::surface::expand(text)?;
        let mut shader = shaderlab::parse(&text).map_err(|e| e.to_string())?;
        // A missing one just doesn't draw.
        library.inline_used_passes(&mut shader);
        Ok(ShaderSource {
            text,
            shader,
            dir: dir.to_path_buf(),
            sub: 0,
        })
    }

    /// The subshader in use: the first one unless [`Self::select_subshader`] picked another
    /// (Unity picks the first one the hardware supports; every subshader of the material
    /// shaders seen so far runs on d3d11).
    pub fn subshader(&self) -> Option<&SubShader> {
        self.shader.subshaders.get(self.sub)
    }

    /// Uses the first subshader whose tag `key` is `value`, as `Shader::GetSubShaderWithTagValue`
    /// finds it. `false` if there is none.
    pub fn select_subshader(&mut self, key: &str, value: &str) -> bool {
        let found = self.shader.subshaders.iter().position(|s| {
            s.tags
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case(key) && v == value)
        });
        if let Some(i) = found {
            self.sub = i;
        }
        found.is_some()
    }
}

/// Normal passes of a subshader with their light modes (uppercased), in order.
pub fn passes(sub: &SubShader) -> Vec<(usize, &NormalPass, Option<String>)> {
    sub.passes
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match p {
            Pass::Normal(n) => {
                let mode = n
                    .tags_in(sub)
                    .find(|(k, _)| k.eq_ignore_ascii_case("LightMode"))
                    .map(|(_, v)| v.to_ascii_uppercase());
                Some((i, n, mode))
            }
            _ => None,
        })
        .collect()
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
    let v = b.get(4..4 + n)?;
    *b = &b[4 + n..];
    Some(v)
}

impl ShaderCompiler {
    /// The variant of pass `pass_index` (index into the subshader's passes) that runs with
    /// `material_keywords` and `global_keywords` enabled.
    pub fn pass_variant(
        &self,
        src: &ShaderSource,
        pass_index: usize,
        material_keywords: &[String],
        global_keywords: &[String],
    ) -> Result<PassVariant, String> {
        let sub = src.subshader().ok_or("shader has no subshader")?;
        let Some(Pass::Normal(pass)) = sub.passes.get(pass_index) else {
            return Err(format!("pass {pass_index} is not a normal pass"));
        };
        let mut enabled: Vec<String> = material_keywords
            .iter()
            .chain(global_keywords)
            .cloned()
            .collect();
        enabled.sort();
        enabled.dedup();
        let mut h = Md4::new();
        for part in [
            CACHE_VERSION,
            &src.text,
            &pass_index.to_string(),
            &enabled.join(" "),
            &material_keywords.join(" "),
            &self.env.cg_includes.to_string_lossy(),
            if self.env.linear { "linear" } else { "gamma" },
        ] {
            h.update(part.as_bytes());
            h.update(&[0]);
        }
        // A used pass comes from another file.
        if pass.used_from.is_some() {
            let source = src.shader.program_source(sub, pass).unwrap_or_default();
            h.update(source.as_bytes());
        }
        // Keeps existing cache entries (all subshader 0) valid.
        if src.sub != 0 {
            h.update(format!("subshader {}", src.sub).as_bytes());
        }
        let path = self.cache_dir.join(format!("{}.bin", hex(&h.finish())));
        if let Ok(bytes) = std::fs::read(&path)
            && let Some(v) = Self::decode(&bytes)
        {
            return Ok(v);
        }
        let opts = ShaderOptions {
            env: self.env.clone(),
            source_dir: src.dir.clone(),
            material_keywords: vec![material_keywords.to_vec()],
            // Shared with the bundle builder's per-variant cache.
            cache_dir: Some(self.cache_dir.join("variants")),
            // The passes are in place already ([`ShaderSource::parse`]).
            library: Default::default(),
            stop: Default::default(),
        };
        let v = compile_pass_variant(&src.shader, sub, pass, &opts, &enabled)?;
        if std::fs::create_dir_all(&self.cache_dir).is_ok() {
            // A failed cache write only costs a recompile next time.
            let _ = std::fs::write(&path, Self::encode(&v));
        }
        Ok(v)
    }

    fn encode(v: &PassVariant) -> Vec<u8> {
        let mut out = Vec::new();
        put(&mut out, CACHE_VERSION.as_bytes());
        put(&mut out, v.state.to_string().as_bytes());
        put(&mut out, v.light_mode.as_deref().unwrap_or("").as_bytes());
        put(&mut out, v.keywords[0].join(" ").as_bytes());
        put(&mut out, v.keywords[1].join(" ").as_bytes());
        put(&mut out, &v.vertex.unstripped);
        put(&mut out, &v.fragment.unstripped);
        for (stage, p) in &v.extra {
            out.push(*stage as u8);
            put(&mut out, &p.unstripped);
        }
        out
    }

    fn decode(mut b: &[u8]) -> Option<PassVariant> {
        let b = &mut b;
        if take(b)? != CACHE_VERSION.as_bytes() {
            return None;
        }
        let text = |s: &[u8]| String::from_utf8(s.to_vec()).ok();
        let state = serde_json::from_slice(take(b)?).ok()?;
        let mode = text(take(b)?)?;
        let words = |s: String| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let vk = words(text(take(b)?)?);
        let fk = words(text(take(b)?)?);
        let program = |bytes: &[u8], stage| {
            Program::from_unstripped(bytes.to_vec(), stage, Vec::new(), String::new()).ok()
        };
        let vertex = program(take(b)?, Stage::Vertex)?;
        let fragment = program(take(b)?, Stage::Fragment)?;
        let mut extra = Vec::new();
        while let Some((&s, rest)) = b.split_first() {
            *b = rest;
            let stage = [Stage::Geometry, Stage::Hull, Stage::Domain]
                .into_iter()
                .find(|x| *x as u8 == s)?;
            extra.push((stage, program(take(b)?, stage)?));
        }
        Some(PassVariant {
            vertex,
            fragment,
            extra,
            keywords: [vk, fk],
            state,
            light_mode: (!mode.is_empty()).then_some(mode),
        })
    }
}
