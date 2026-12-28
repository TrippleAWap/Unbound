//! Builds an avatar as an upload does, plain and optimized, says how large the bundles are and how
//! much the textures changed, and draws the avatar with what is in them to see that it looks the
//! same.
//!
//! usage: cargo run --profile fast -p avatar --example bundle_size -- <package> <prefab path>
//!        <folder for the bundles and pictures of differences> [--size] [--bc7] [--no-pictures]
//!
//! `--size` optimizes for size instead of rendering. `--bc7` imports all textures in high quality,
//! as many avatars have them.
//! Shaders and caches are those of the editor (`UNBOUND_CACHE`, `UNBOUND_BUILTIN_SHADERS`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use avatar::bundle::{self, BuildOptions, Compression, Dirs};
use avatar::looks::Pictures;
use avatar::tools::{OptimizeFor, optimize};
use avatar::{Op, Session};
use import::mesh_cache;
use import::project::Project;
use renderer::backend::{BackendKind, Device};
use renderer::preview::Folders;
use unity_assets::LoadOptions;
use unity_assets::bundle::UnityFsBundle;
use unity_assets::mesh::Mesh;
use unity_assets::reader::Endian;
use unity_assets::serialized::SerializedFile;
use unity_assets::texture::Texture2D;
use unity_assets::value::{ReadLimits, Value};

const MATERIAL: i32 = 21;
const TEXTURE_2D: i32 = 28;
const MESH: i32 = 43;

/// The settings of a texture importer that has none for platforms.
const HIGH_QUALITY: &str = "
  platformSettings:
  - buildTarget: DefaultTexturePlatform
    textureCompression: 2
";

/// The textures, meshes and materials of a bundle by name.
#[derive(Default)]
struct Contents {
    textures: BTreeMap<String, Value>,
    meshes: BTreeMap<String, Mesh>,
    /// The names of the texture slots each material has something in.
    filled_slots: BTreeMap<String, BTreeSet<String>>,
    /// Bytes of each class before compression.
    sizes: BTreeMap<i32, usize>,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [package, prefab, out, rest @ ..] = &args[..] else {
        return Err("usage: bundle_size <package> <prefab> <out dir> [--size] [--bc7]".into());
    };
    let has = |flag: &str| rest.iter().any(|a| a == flag);
    let goal = match has("--size") {
        true => OptimizeFor::Size,
        false => OptimizeFor::Rendering,
    };
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    let folders = Folders::from_settings()?;
    let mut project = Project::open(Path::new(package))?;
    if has("--bc7") {
        import_in_high_quality(&mut project);
    }
    folders.write_shaders(&project)?;
    let dirs = Dirs {
        shaders: folders.shaders(&project),
        textures: folders.cache.join("bundle-textures"),
        objects: folders.cache.join("bundle-objects"),
        meshes: folders.meshes(),
        tools: None,
    };
    let mut made = Vec::new();
    for (name, optimize) in [("plain", None), ("optimized", Some(goal))] {
        let options = BuildOptions {
            compression: Compression::Lzma,
            optimize,
            ..BuildOptions::default()
        };
        let started = Instant::now();
        let file = Path::new(out).join(format!("{name}.vrca"));
        let packed = bundle::save(&project, prefab, &dirs, &options, &file)?;
        println!(
            "{name}: {} bytes, {} unpacked, {} objects, built in {:.1?}",
            packed.bytes.len(),
            packed.unpacked,
            packed.objects,
            started.elapsed()
        );
        let contents = read(packed.bytes).map_err(|e| e.to_string())?;
        for (class, bytes) in &contents.sizes {
            println!("  class {class:>10}: {bytes:>10} bytes unpacked");
        }
        made.push(contents);
    }
    let [plain, optimized] = &made[..] else {
        return Ok(());
    };
    for (name, texture) in &optimized.textures {
        if let Some(before) = plain.textures.get(name) {
            println!("  {:>5.1} dB: {name}", likeness(before, texture)?);
        }
    }
    if has("--no-pictures") {
        return Ok(());
    }

    let project = optimize(&project, prefab, Some(&folders.meshes()), goal)?.project;
    let device = Device::open(BackendKind::from_env(), None)?;
    let session = |project| Session::new(project, Path::new(package), prefab, None);
    let mut before = project.clone();
    put(&mut before, &plain.textures, &BTreeMap::new());
    let mut after = project;
    let put = put(&mut after, &optimized.textures, &optimized.meshes);
    let mut emptying = session(after)?;
    let emptied = empty_slots(&mut emptying, &optimized.filled_slots);
    let after = Project::clone(emptying.project());
    let pictures = Pictures::take(&session(before)?, &folders, &device)?;
    let differences = pictures.differences(&session(after)?, &folders, &device)?;
    println!(
        "{} of {} pictures differ with {put} textures and meshes of the optimized bundle and {emptied} texture slots empty as there",
        differences.len(),
        pictures.len()
    );
    for (i, d) in differences.iter().enumerate() {
        println!("  {:>6} pixels: {}", d.pixels, d.look);
        for (which, picture) in [("before", &d.before), ("after", &d.after)] {
            save(&Path::new(out).join(format!("{i:02}-{which}.png")), picture)?;
        }
    }
    Ok(())
}

fn import_in_high_quality(project: &mut Project) {
    for asset in project.assets.values_mut() {
        let Some(meta) = asset
            .meta
            .as_deref()
            .and_then(|m| std::str::from_utf8(m).ok())
        else {
            continue;
        };
        let meta = if meta.contains("platformSettings:") {
            meta.replace("textureCompression: 1", "textureCompression: 2")
        } else if meta.contains("TextureImporter:") {
            format!("{}{HIGH_QUALITY}", meta.trim_end())
        } else {
            continue;
        };
        asset.meta = Some(meta.into_bytes().into());
    }
}

fn read(bundle: Vec<u8>) -> unity_assets::Result<Contents> {
    let bundle = UnityFsBundle::parse(bundle, &LoadOptions::default())?;
    let node = bundle.nodes()[0].clone();
    let file = SerializedFile::parse(bundle.read_node(&node)?)?;
    let mut contents = Contents::default();
    for object in &file.objects {
        *contents.sizes.entry(object.class_id).or_default() += object.byte_size as usize;
        if !matches!(object.class_id, MATERIAL | TEXTURE_2D | MESH) {
            continue;
        }
        let value = file.read_value(object, &ReadLimits::default())?;
        let name = value.get("m_Name").and_then(Value::as_str);
        let name = name.unwrap_or_default().to_string();
        match object.class_id {
            MATERIAL => {
                let filled = contents.filled_slots.entry(name).or_default();
                filled.extend(filled_slots(&value));
            }
            MESH => {
                let mesh = Mesh::from_value(&value, Endian::Little, None)?;
                contents.meshes.insert(name, mesh);
            }
            _ => {
                contents.textures.insert(name, value);
            }
        }
    }
    Ok(contents)
}

fn filled_slots(material: &Value) -> impl Iterator<Item = String> {
    let slots = match material.path("m_SavedProperties.m_TexEnvs") {
        Some(Value::Map(slots)) => slots.as_slice(),
        _ => &[],
    };
    let is_filled = |slot: &Value| {
        let texture = slot.path("m_Texture.m_PathID").and_then(Value::as_i64);
        texture.is_some_and(|id| id != 0)
    };
    let filled = slots.iter().filter(move |(_, slot)| is_filled(slot));
    filled.filter_map(|(name, _)| name.as_str().map(str::to_string))
}

/// Empties the texture slots that are empty in a bundle, whose materials have these filled.
/// Returns how many.
fn empty_slots(session: &mut Session, filled: &BTreeMap<String, BTreeSet<String>>) -> usize {
    let assets = session.project().assets.iter();
    let materials = assets.filter(|(_, asset)| asset.path.ends_with(".mat"));
    let materials = materials.map(|(guid, _)| guid.clone()).collect();
    session.add_materials(materials);
    let mut empty = Vec::new();
    for (key, asset) in &session.avatar().materials {
        let Some(filled) = filled.get(&asset.material.name) else {
            continue;
        };
        let unread = asset.textures.keys().filter(|name| !filled.contains(*name));
        empty.extend(unread.map(|name| Op::SetMaterialTexture {
            material: key.clone(),
            property: name.clone(),
            texture: None,
        }));
    }
    // This doesn't work for slots that the shader doesn't know, which don't show either way.
    empty.retain(|op| session.apply(op.clone()).is_ok());
    empty.len()
}

fn texels(texture: &Value) -> &[u8] {
    let data = texture.get("image data").and_then(Value::as_bytes);
    data.unwrap_or_default()
}

/// Peak signal-to-noise ratio of the largest mip; infinite for the same picture.
fn likeness(before: &Value, after: &Value) -> Result<f64, String> {
    let decoded = |texture: &Value| {
        let decoded = Texture2D::from_value(texture)?.decode_mip0(texels(texture), None)?;
        Ok(decoded.rgba)
    };
    let text = |e: unity_assets::Error| e.to_string();
    let (before, after) = (
        decoded(before).map_err(text)?,
        decoded(after).map_err(text)?,
    );
    let squares = before
        .iter()
        .zip(&after)
        .map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2));
    let mean = squares.sum::<f64>() / before.len() as f64;
    Ok(10.0 * (255.0 * 255.0 / mean).log10())
}

/// Puts these in place of the project's assets of the same names. Returns how many it had.
fn put(
    project: &mut Project,
    textures: &BTreeMap<String, Value>,
    meshes: &BTreeMap<String, Mesh>,
) -> usize {
    let mut count = 0;
    for asset in project.assets.values_mut() {
        let file = asset.path.rsplit('/').next().unwrap_or_default();
        let Some((name, extension)) = file.rsplit_once('.') else {
            continue;
        };
        let data = if import::texture::is_texture(file) {
            textures.get(name).map(as_asset)
        } else if extension == "asset" && asset.data.as_deref().is_some_and(is_mesh) {
            meshes.get(name).map(mesh_cache::encode)
        } else {
            None
        };
        if let Some(data) = data {
            count += 1;
            asset.data = Some(data.into());
            asset.path = format!("{}.asset", asset.path);
        }
    }
    count
}

/// Menus are `.asset` files too, and often have the name of the mesh that they show.
fn is_mesh(asset: &[u8]) -> bool {
    let first_object = asset.split(|byte| *byte == b'\n').nth(2);
    mesh_cache::is_encoded(asset)
        || first_object.is_some_and(|line| line.starts_with(b"--- !u!43 "))
}

fn as_asset(texture: &Value) -> Vec<u8> {
    let mut text = String::from("%YAML 1.1\n--- !u!28 &2800000\nTexture2D:\n");
    let mut field = |indent: &str, name: &str, value: Option<&Value>| {
        let value = value.and_then(Value::as_i64).unwrap_or_default();
        let _ = writeln!(text, "{indent}{name}: {value}");
    };
    for name in [
        "m_Width",
        "m_Height",
        "m_MipCount",
        "m_TextureFormat",
        "m_ColorSpace",
    ] {
        field("  ", name, texture.get(name));
    }
    let _ = writeln!(text, "  m_TextureSettings:");
    for name in ["m_FilterMode", "m_Aniso", "m_WrapU", "m_WrapV"] {
        let value = texture.path(&format!("m_TextureSettings.{name}"));
        let value = value.and_then(Value::as_i64).unwrap_or_default();
        let _ = writeln!(text, "    {name}: {value}");
    }
    text.push_str("  _typelessdata: ");
    for byte in texels(texture) {
        let _ = write!(text, "{byte:02x}");
    }
    text.push('\n');
    text.into_bytes()
}

fn save(path: &Path, rgba: &[u8]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (width, height) = Pictures::SIZE;
    let mut png = png::Encoder::new(BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    let writer = png.write_header();
    writer
        .and_then(|mut w| w.write_image_data(rgba))
        .map_err(|e| e.to_string())
}
