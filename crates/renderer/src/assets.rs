//! Finds what a material needs on disk: its shader source (from the package or Unity's
//! built-in shader sources) and decoded textures.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use import::avatar::MaterialAsset;
use import::project::Project;
use import::texture::{self, Image, ImportSettings};

use crate::shaders::ShaderSource;

/// GUID of `Resources/unity_builtin_extra`.
pub const BUILTIN_EXTRA: &str = "0000000000000000f000000000000000";

/// Built-in shaders outside the Legacy table, by path ID in `unity_builtin_extra`.
/// [uncertain] IDs 210/211 are from observed material references, not a dump.
const BUILTIN_EXTRA_SHADERS: &[(i64, &str)] = &[
    (45, "Standard (Specular setup)"),
    (46, "Standard"),
    (210, "Particles/Standard Surface"),
    (211, "Particles/Standard Unlit"),
];

/// Extensions of text files shaders can include.
const SOURCE_EXTENSIONS: &[&str] = &["shader", "cginc", "hlsl", "hlslinc", "glslinc", "cg"];

/// Shader sources for a project.
pub struct ShaderFiles {
    /// Where the package's shader sources were written (`<root>/Assets/...`), the include
    /// root for `#include "Assets/..."`.
    pub project_root: PathBuf,
    /// Unity's built-in shader sources (`builtin_shaders-<version>`).
    pub builtin_root: PathBuf,
    builtin_by_name: HashMap<String, PathBuf>,
    parsed: HashMap<String, Result<std::sync::Arc<ShaderSource>, String>>,
}

impl ShaderFiles {
    /// Writes the package's shader sources under `project_root` (so includes resolve) and
    /// indexes the built-in shader sources by name.
    pub fn new(
        project: &Project,
        project_root: &Path,
        builtin_root: &Path,
    ) -> Result<Self, String> {
        for a in project.assets.values() {
            let ext = Path::new(&a.path)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let Some(data) = &a.data else { continue };
            if !ext.is_some_and(|e| SOURCE_EXTENSIONS.contains(&e.as_str())) {
                continue;
            }
            let dst = project_root.join(&a.path);
            if std::fs::read(&dst).is_ok_and(|old| old == *data) {
                continue;
            }
            if let Some(d) = dst.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&dst, data).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
        let mut builtin_by_name = HashMap::new();
        index_builtin(builtin_root, &mut builtin_by_name);
        Ok(ShaderFiles {
            project_root: project_root.to_path_buf(),
            builtin_root: builtin_root.to_path_buf(),
            builtin_by_name,
            parsed: HashMap::new(),
        })
    }

    /// The parsed shader a material uses.
    pub fn for_material(
        &mut self,
        project: &Project,
        m: &MaterialAsset,
    ) -> Result<std::sync::Arc<ShaderSource>, String> {
        let guid = m.shader.as_deref().ok_or("shader reference missing")?;
        let key = format!("{guid}:{}", m.material.shader.path_id);
        if let Some(r) = self.parsed.get(&key) {
            return r.clone();
        }
        let r = self.load(project, guid, m.material.shader.path_id);
        self.parsed.insert(key, r.clone());
        r
    }

    fn load(
        &self,
        project: &Project,
        guid: &str,
        path_id: i64,
    ) -> Result<std::sync::Arc<ShaderSource>, String> {
        let path = if guid == BUILTIN_EXTRA {
            let name = builder::builtin_shaders::LEGACY_SHADERS
                .iter()
                .find(|s| s.0 == path_id)
                .map(|s| s.1)
                .or_else(|| {
                    BUILTIN_EXTRA_SHADERS
                        .iter()
                        .find(|s| s.0 == path_id)
                        .map(|s| s.1)
                })
                .ok_or_else(|| format!("built-in shader {path_id} is unknown"))?;
            self.builtin_by_name
                .get(name)
                .cloned()
                .ok_or_else(|| format!("built-in shader {name:?}: source not found"))?
        } else {
            let a = project
                .assets
                .get(guid)
                .ok_or_else(|| format!("shader {guid} is not in the package"))?;
            self.project_root.join(&a.path)
        };
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        ShaderSource::parse(&text, dir)
            .map(std::sync::Arc::new)
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn index_builtin(dir: &Path, out: &mut HashMap<String, PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            index_builtin(&p, out);
        } else if p.extension().is_some_and(|x| x == "shader")
            && let Ok(t) = std::fs::read_to_string(&p)
            && let Some(name) = shader_name(&t)
        {
            out.entry(name).or_insert(p);
        }
    }
}

/// The name in `Shader "name" {`.
fn shader_name(text: &str) -> Option<String> {
    let i = text.find("Shader")?;
    let rest = &text[i + 6..];
    let a = rest.find('"')?;
    let b = rest[a + 1..].find('"')?;
    Some(rest[a + 1..a + 1 + b].to_string())
}

/// A decoded texture with its importer settings.
pub struct TextureData {
    /// Importer settings from the `.meta`.
    pub settings: ImportSettings,
    /// Mip chain per layer (one layer, or six cubemap faces +X, −X, +Y, −Y, +Z, −Z); one
    /// level when mipmaps are off. Empty when [`TextureData::encoded`] holds the texels.
    pub layers: Vec<Vec<Image>>,
    /// Texel data in a GPU format, uploaded as is (2D only).
    pub encoded: Option<Encoded>,
}

/// A 2D texture's mips in a GPU format, rows bottom to top.
#[derive(Debug, Clone)]
pub struct Encoded {
    /// Format.
    pub format: wgpu::TextureFormat,
    /// Mip 0 size.
    pub size: (u32, u32),
    /// Mip levels, largest first, tightly packed.
    pub levels: Vec<Vec<u8>>,
}

/// Unity's own imported texel data for a texture, from a `tools/unity-ref` RefAvatar dump
/// (`REF_RAW_TEXTURES`: `<dir>/rawtex.json` and `<dir>/rawtex/<guid>.bin`). Dev only: it
/// separates texture import differences from rendering ones. `Ok(None)` when the dump doesn't
/// have the texture or its format isn't handled here.
pub fn load_unity_texture(
    dir: &Path,
    guid: &str,
    settings: ImportSettings,
) -> Result<Option<TextureData>, String> {
    let index = std::fs::read_to_string(dir.join("rawtex.json"))
        .map_err(|e| format!("{}: {e}", dir.join("rawtex.json").display()))?;
    let index: serde_json::Value = serde_json::from_str(&index).map_err(|e| e.to_string())?;
    let Some(entry) = index
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["guid"].as_str() == Some(guid))
    else {
        return Ok(None);
    };
    let num = |k: &str| entry[k].as_u64().unwrap_or(0) as u32;
    let (w, h, mips) = (num("width"), num("height"), num("mips").max(1));
    let srgb = entry["srgb"].as_bool().unwrap_or(false);
    use wgpu::TextureFormat as F;
    let pick = |lin: F, s: F| if srgb { s } else { lin };
    let format = match entry["format"].as_str().unwrap_or("") {
        "DXT1" => pick(F::Bc1RgbaUnorm, F::Bc1RgbaUnormSrgb),
        "DXT5" => pick(F::Bc3RgbaUnorm, F::Bc3RgbaUnormSrgb),
        "BC4" => F::Bc4RUnorm,
        "BC5" => F::Bc5RgUnorm,
        "BC7" => pick(F::Bc7RgbaUnorm, F::Bc7RgbaUnormSrgb),
        "RGBA32" => pick(F::Rgba8Unorm, F::Rgba8UnormSrgb),
        _ => return Ok(None),
    };
    let (bw, bh) = format.block_dimensions();
    if w % bw != 0 || h % bh != 0 {
        return Ok(None);
    }
    let block = u64::from(format.block_copy_size(None).expect("color format"));
    let data = std::fs::read(dir.join("rawtex").join(format!("{guid}.bin")))
        .map_err(|e| format!("rawtex {guid}: {e}"))?;
    let mut levels = Vec::new();
    let mut at = 0usize;
    for m in 0..mips {
        let (mw, mh) = ((w >> m).max(1), (h >> m).max(1));
        let len = (u64::from(mw.div_ceil(bw)) * u64::from(mh.div_ceil(bh)) * block) as usize;
        let Some(level) = data.get(at..at + len) else {
            return Err(format!(
                "rawtex {guid}: {} bytes, short at mip {m}",
                data.len()
            ));
        };
        levels.push(level.to_vec());
        at += len;
    }
    Ok(Some(TextureData {
        settings,
        layers: Vec::new(),
        encoded: Some(Encoded {
            format,
            size: (w, h),
            levels,
        }),
    }))
}

impl TextureData {
    /// Whether this is a cubemap.
    pub fn is_cube(&self) -> bool {
        self.layers.len() == 6 && self.settings.cubemap
    }
}

/// Decodes a texture asset as Unity's importer would (PNG only so far).
pub fn load_texture(project: &Project, guid: &str) -> Result<TextureData, String> {
    let a = project
        .assets
        .get(guid)
        .ok_or_else(|| format!("texture {guid} is not in the package"))?;
    let lower = a.path.to_ascii_lowercase();
    if !lower.ends_with(".png") {
        return Err(format!("{}: only PNG textures are decoded so far", a.path));
    }
    let meta = a.meta.as_deref().ok_or("texture has no .meta")?;
    let settings = ImportSettings::from_meta(meta)?;
    let data = a.data.as_deref().ok_or("texture asset has no data")?;
    let img = texture::decode_png(data).map_err(|e| format!("{}: {e}", a.path))?;
    let faces = if settings.cubemap {
        texture::cube_faces(&img).map_err(|e| format!("{}: {e}", a.path))?
    } else {
        // Unity stores 2D texture rows bottom to top (v = 0 is the image's last PNG row) and
        // uploads them in that order, so row 0 of the GPU texture is the bottom of the PNG.
        let row = img.width as usize * 4;
        let rgba = img
            .rgba
            .chunks_exact(row)
            .rev()
            .flatten()
            .copied()
            .collect();
        vec![texture::Image { rgba, ..img }]
    };
    let layers = faces
        .into_iter()
        .map(|f| {
            let f = texture::apply_import(f, &settings);
            if settings.mipmaps {
                texture::mip_chain(f, settings.srgb)
            } else {
                vec![f]
            }
        })
        .collect();
    Ok(TextureData {
        settings,
        layers,
        encoded: None,
    })
}

/// Bump when the compressed texture cache's contents or format change.
const TEXTURE_CACHE_VERSION: &[u8] = b"unbound-tex-1";

/// [`load_texture`], block-compressed (see [`import::bc`]) when it is a 2D texture whose size
/// allows it, and cached in `cache` (keyed by the texture's bytes and `.meta`) so later loads
/// skip decoding, importing, mipmapping and compressing.
pub fn load_texture_compressed(
    project: &Project,
    guid: &str,
    cache: Option<&Path>,
) -> Result<TextureData, String> {
    use unity_assets::typehash::Md4;
    let a = project
        .assets
        .get(guid)
        .ok_or_else(|| format!("texture {guid} is not in the package"))?;
    let path = match (cache, a.meta.as_deref(), a.data.as_deref()) {
        (Some(dir), Some(meta), Some(data)) => {
            let mut h = Md4::new();
            for part in [TEXTURE_CACHE_VERSION, meta, data] {
                h.update(part);
                h.update(&[0]);
            }
            let hex: String = h.finish().iter().map(|b| format!("{b:02x}")).collect();
            Some(dir.join(format!("{hex}.tex")))
        }
        _ => None,
    };
    if let Some(p) = &path
        && let Ok(bytes) = std::fs::read(p)
        && let Some(encoded) = decode_cached(&bytes)
    {
        let meta = a.meta.as_deref().ok_or("texture has no .meta")?;
        return Ok(TextureData {
            settings: ImportSettings::from_meta(meta)?,
            layers: Vec::new(),
            encoded: Some(encoded),
        });
    }
    let t = load_texture(project, guid)?;
    let [mips] = &t.layers[..] else {
        return Ok(t);
    };
    let base = &mips[0];
    if t.is_cube() || base.width % 4 != 0 || base.height % 4 != 0 {
        return Ok(t);
    }
    let alpha = mips.iter().any(|m| import::bc::has_alpha(&m.rgba));
    use wgpu::TextureFormat as F;
    let format = match (alpha, t.settings.srgb) {
        (false, false) => F::Bc1RgbaUnorm,
        (false, true) => F::Bc1RgbaUnormSrgb,
        (true, false) => F::Bc3RgbaUnorm,
        (true, true) => F::Bc3RgbaUnormSrgb,
    };
    let encoded = Encoded {
        format,
        size: (base.width, base.height),
        levels: mips
            .iter()
            .map(|m| import::bc::compress(&m.rgba, m.width, m.height, alpha))
            .collect(),
    };
    if let (Some(p), Some(dir)) = (&path, cache) {
        // A failed cache write only costs a recompress next time.
        let _ = std::fs::create_dir_all(dir);
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, encode_cached(&encoded)).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }
    Ok(TextureData {
        settings: t.settings,
        layers: Vec::new(),
        encoded: Some(encoded),
    })
}

const CACHED_FORMATS: [wgpu::TextureFormat; 4] = [
    wgpu::TextureFormat::Bc1RgbaUnorm,
    wgpu::TextureFormat::Bc1RgbaUnormSrgb,
    wgpu::TextureFormat::Bc3RgbaUnorm,
    wgpu::TextureFormat::Bc3RgbaUnormSrgb,
];

fn encode_cached(e: &Encoded) -> Vec<u8> {
    let code = CACHED_FORMATS
        .iter()
        .position(|f| *f == e.format)
        .expect("only BC1/BC3 are cached") as u32;
    let mut out = Vec::new();
    for v in [code, e.size.0, e.size.1, e.levels.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for l in &e.levels {
        out.extend_from_slice(&(l.len() as u32).to_le_bytes());
        out.extend_from_slice(l);
    }
    out
}

fn decode_cached(mut b: &[u8]) -> Option<Encoded> {
    let u32_at = |b: &mut &[u8]| -> Option<u32> {
        let v = u32::from_le_bytes(b.get(..4)?.try_into().ok()?);
        *b = &b[4..];
        Some(v)
    };
    let format = *CACHED_FORMATS.get(u32_at(&mut b)? as usize)?;
    let size = (u32_at(&mut b)?, u32_at(&mut b)?);
    let n = u32_at(&mut b)?;
    let mut levels = Vec::new();
    for _ in 0..n {
        let len = u32_at(&mut b)? as usize;
        levels.push(b.get(..len)?.to_vec());
        b = &b[len..];
    }
    b.is_empty().then_some(Encoded {
        format,
        size,
        levels,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_shader_name() {
        assert_eq!(
            super::shader_name("// c\nShader \"Particles/Standard Unlit\"\n{").as_deref(),
            Some("Particles/Standard Unlit")
        );
    }
}
