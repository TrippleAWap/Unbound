//! Finds what a material needs on disk: its shader source (from the package or Unity's
//! built-in shader sources) and decoded textures.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use builder::shader_library::ShaderLibrary;
use import::avatar::MaterialAsset;
use import::hdr;
use import::pack_source::ShaderDirs;
use import::parallel;
use import::project::Project;
use import::texture::{self, Image, ImportSettings};

use crate::shaders::ShaderSource;

/// GUID of `Resources/unity_builtin_extra`.
pub const BUILTIN_EXTRA: &str = "0000000000000000f000000000000000";

/// Shader sources for a project.
pub struct ShaderFiles {
    /// Where the package's shader sources were written (`<root>/Assets/...`), the include
    /// root for `#include "Assets/..."`.
    pub project_root: PathBuf,
    /// Unity's built-in shader sources (`builtin_shaders-<version>`).
    pub builtin_root: PathBuf,
    /// The package's and the built-in shaders by name.
    pub library: std::sync::Arc<ShaderLibrary>,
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
        project.write_shader_sources(project_root)?;
        let dirs = ShaderDirs::new(
            project,
            project_root.to_path_buf(),
            builtin_root.join("CGIncludes"),
            None,
        );
        Ok(ShaderFiles {
            project_root: project_root.to_path_buf(),
            builtin_root: builtin_root.to_path_buf(),
            library: dirs.library,
            parsed: HashMap::new(),
        })
    }

    /// Parses the shaders of `materials` ahead of [`Self::for_material`], several at a time.
    pub fn parse_all<'m>(
        &mut self,
        project: &Project,
        materials: impl Iterator<Item = &'m MaterialAsset>,
    ) {
        let new: BTreeSet<(&str, i64)> = materials
            .filter_map(|m| Some((m.shader.as_deref()?, m.material.shader.path_id)))
            .filter(|&(guid, id)| !self.parsed.contains_key(&shader_key(guid, id)))
            .collect();
        let new = Vec::from_iter(new);
        let parsed = parallel::map(&new, |&(guid, id)| self.load(project, guid, id));
        let keys = new.iter().map(|&(guid, id)| shader_key(guid, id));
        self.parsed.extend(keys.zip(parsed));
    }

    /// The parsed shader a material uses.
    pub fn for_material(
        &mut self,
        project: &Project,
        m: &MaterialAsset,
    ) -> Result<std::sync::Arc<ShaderSource>, String> {
        let guid = m.shader.as_deref().ok_or("shader reference missing")?;
        let key = shader_key(guid, m.material.shader.path_id);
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
            let name = builder::builtin_shaders::shader_name(path_id)
                .ok_or_else(|| format!("built-in shader {path_id} is unknown"))?;
            self.library
                .get(name)
                .map(Path::to_path_buf)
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
        ShaderSource::parse(&text, dir, &self.library)
            .map(std::sync::Arc::new)
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn shader_key(guid: &str, path_id: i64) -> String {
    format!("{guid}:{path_id}")
}

/// A decoded texture with its importer settings.
pub struct TextureData {
    /// Importer settings from the `.meta`.
    pub settings: ImportSettings,
    /// Mip chain per layer (one layer, or six cubemap faces +X, −X, +Y, −Y, +Z, −Z); one
    /// level when mipmaps are off. Empty when [`TextureData::encoded`] holds the texels.
    pub layers: Vec<Vec<Image>>,
    /// Texel data in a GPU format, uploaded as is.
    pub encoded: Option<Encoded>,
}

/// A texture's mips in a GPU format, rows bottom to top (top to bottom in cubemap faces).
#[derive(Debug, Clone)]
pub struct Encoded {
    /// Format.
    pub format: wgpu::TextureFormat,
    /// Mip 0 size.
    pub size: (u32, u32),
    /// 6 for a cubemap.
    pub layers: usize,
    /// Mip levels, largest first, tightly packed; every level of a layer, then the next's.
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
    let data = std::fs::read(dir.join("rawtex").join(format!("{guid}.bin")))
        .map_err(|e| format!("rawtex {guid}: {e}"))?;
    let levels = split_levels(&data, format, (w, h), mips).map_err(|e| format!("{guid}: {e}"))?;
    Ok(Some(TextureData {
        settings,
        layers: Vec::new(),
        encoded: Some(Encoded {
            format,
            size: (w, h),
            layers: 1,
            levels,
        }),
    }))
}

/// The mip levels of a 2D texture's texels, which Unity keeps back to back.
fn split_levels(
    data: &[u8],
    format: wgpu::TextureFormat,
    (w, h): (u32, u32),
    mips: u32,
) -> Result<Vec<Vec<u8>>, String> {
    let (bw, bh) = format.block_dimensions();
    let block = u64::from(format.block_copy_size(None).expect("color format"));
    let mut rest = data;
    (0..mips)
        .map(|m| {
            let (mw, mh) = ((w >> m).max(1), (h >> m).max(1));
            let len = u64::from(mw.div_ceil(bw)) * u64::from(mh.div_ceil(bh)) * block;
            let (level, after) = usize::try_from(len)
                .ok()
                .and_then(|len| rest.split_at_checked(len))
                .ok_or_else(|| format!("{} bytes of texels, short at mip {m}", data.len()))?;
            rest = after;
            Ok(level.to_vec())
        })
        .collect()
}

/// The most mips a texture can have: down from Unity's largest side, 16384.
const MAX_MIPS: i64 = 15;

/// A Texture2D saved as an asset file (`.asset`) with its texels, as scripts make them.
fn load_native(file: &[u8]) -> Result<TextureData, String> {
    let text = std::str::from_utf8(file).map_err(|_| "a binary asset file isn't read")?;
    let documents = import::yaml::parse(text).map_err(|e| e.to_string())?;
    let body = documents
        .iter()
        .find(|d| d.class_id == builder::texture::TEXTURE_2D)
        .map(|d| &d.body)
        .ok_or("this kind of texture is not read")?;
    let int = |path: &str| {
        path.split('.')
            .try_fold(body, |node, key| node.get(key))
            .and_then(import::yaml::Node::as_i64)
    };
    let side = |key: &str| {
        int(key)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| format!("no usable {key}"))
    };
    let size = (side("m_Width")?, side("m_Height")?);
    let mips = int("m_MipCount").unwrap_or(1).clamp(1, MAX_MIPS) as u32;
    let texels = body
        .get("_typelessdata")
        .and_then(import::yaml::Node::as_str)
        .filter(|hex| !hex.is_empty())
        .ok_or("no texels in the file")?;
    let texels = import::to_value::hex(texels).ok_or("the texels are not hex")?;

    use wgpu::TextureFormat as F;
    let srgb = int("m_ColorSpace").unwrap_or(1) == 1;
    let pick = |linear: F, color: F| if srgb { color } else { linear };
    let format = match int("m_TextureFormat").unwrap_or_default() {
        4 => pick(F::Rgba8Unorm, F::Rgba8UnormSrgb),
        10 => pick(F::Bc1RgbaUnorm, F::Bc1RgbaUnormSrgb),
        12 => pick(F::Bc3RgbaUnorm, F::Bc3RgbaUnormSrgb),
        17 => F::Rgba16Float,
        20 => F::Rgba32Float,
        24 => F::Bc6hRgbUfloat,
        25 => pick(F::Bc7RgbaUnorm, F::Bc7RgbaUnormSrgb),
        26 => F::Bc4RUnorm,
        27 => F::Bc5RgUnorm,
        other => return Err(format!("Unity's texture format {other} isn't read")),
    };
    let defaults = ImportSettings::default();
    let setting = |key: &str| int(&format!("m_TextureSettings.{key}"));
    Ok(TextureData {
        settings: ImportSettings {
            srgb,
            mipmaps: mips > 1,
            filter: setting("m_FilterMode").map_or(defaults.filter, |v| v.clamp(0, 2) as u32),
            aniso: setting("m_Aniso").map_or(defaults.aniso, |v| v as i32),
            wrap: ["m_WrapU", "m_WrapV"].map(|k| setting(k).map_or(0, |v| v as i32)),
            ..defaults
        },
        layers: Vec::new(),
        encoded: Some(Encoded {
            format,
            size,
            layers: 1,
            levels: split_levels(&texels, format, size, mips)?,
        }),
    })
}

impl TextureData {
    /// Whether this is a cubemap.
    pub fn is_cube(&self) -> bool {
        self.layer_count() == 6 && self.settings.cubemap
    }

    /// 6 for a cubemap, else 1.
    pub fn layer_count(&self) -> usize {
        self.encoded
            .as_ref()
            .map_or(self.layers.len(), |e| e.layers)
    }
}

/// Decodes a texture asset as Unity's importer would.
pub fn load_texture(project: &Project, guid: &str) -> Result<TextureData, String> {
    let a = project
        .assets
        .get(guid)
        .ok_or_else(|| format!("texture {guid} is not in the package"))?;
    if !texture::is_texture(&a.path) {
        let data = a.data.as_deref().ok_or("texture asset has no data")?;
        return load_native(data).map_err(|e| format!("{}: {e}", a.path));
    }
    let meta = a.meta.as_deref().ok_or("texture has no .meta")?;
    let settings = ImportSettings::from_meta(meta)?;
    let data = a.data.as_deref().ok_or("texture asset has no data")?;
    if hdr::is_hdr(data) {
        return load_hdr(data, &settings, None).map_err(|e| format!("{}: {e}", a.path));
    }
    let layers = texture::import_layers(data, &settings).map_err(|e| format!("{}: {e}", a.path))?;
    Ok(TextureData {
        settings,
        layers,
        encoded: None,
    })
}

/// What the avatar bundle gets of a texture with colors beyond 0-1.
fn load_hdr(
    data: &[u8],
    settings: &ImportSettings,
    cache: Option<&Path>,
) -> Result<TextureData, String> {
    let t = texture::import_2d_pc_cached(data, settings, cache)?;
    let format = match t.format {
        texture::format::BC6H => wgpu::TextureFormat::Bc6hRgbUfloat,
        _ => wgpu::TextureFormat::Rgba16Float,
    };
    let encoded = Encoded {
        format,
        size: (t.width, t.height),
        layers: if settings.cubemap { 6 } else { 1 },
        levels: t.levels,
    };
    Ok(TextureData {
        settings: t.settings,
        layers: Vec::new(),
        encoded: Some(encoded),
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
    if let (Some(meta), Some(data)) = (a.meta.as_deref(), a.data.as_deref())
        && hdr::is_hdr(data)
    {
        let settings = ImportSettings::from_meta(meta)?;
        return load_hdr(data, &settings, cache).map_err(|e| format!("{}: {e}", a.path));
    }
    if !texture::is_texture(&a.path) {
        return load_texture(project, guid);
    }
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
        layers: 1,
        levels: mips
            .iter()
            .map(|m| import::bc::compress(&m.rgba, m.width, m.height, alpha))
            .collect(),
    };
    if let (Some(p), Some(dir)) = (&path, cache) {
        // A failed cache write only costs a recompress next time.
        let _ = std::fs::create_dir_all(dir);
        let tmp = p.with_extension("tmp");
        if builder::files::write(&tmp, &encode_cached(&encoded)).is_ok() {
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
        layers: 1,
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native_texture(texel_bytes: usize) -> String {
        format!(
            "--- !u!28 &2800000\nTexture2D:\n  m_Name: Made\n  m_Width: 2\n  m_Height: 2\n  \
             m_TextureFormat: 4\n  m_MipCount: 2\n  m_ColorSpace: 0\n  m_TextureSettings:\n    \
             m_FilterMode: 0\n    m_WrapU: 1\n    m_WrapV: 0\n  _typelessdata: {}\n",
            "7f".repeat(texel_bytes)
        )
    }

    #[test]
    fn asset_file_texture_keeps_its_mips_and_settings() {
        let t = load_native(native_texture(4 * 4 + 4).as_bytes()).unwrap();
        let encoded = t.encoded.unwrap();
        assert_eq!(encoded.format, wgpu::TextureFormat::Rgba8Unorm);
        let sizes: Vec<usize> = encoded.levels.iter().map(Vec::len).collect();
        assert_eq!(sizes, [16, 4]);
        assert_eq!((t.settings.filter, t.settings.wrap), (0, [1, 0]));
    }

    #[test]
    fn asset_file_texture_short_of_texels_is_refused() {
        let error = load_native(native_texture(16).as_bytes()).err().unwrap();
        assert!(error.contains("short at mip 1"), "{error}");
    }
}
