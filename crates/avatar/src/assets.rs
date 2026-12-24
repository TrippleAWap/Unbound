//! New assets and references to assets.

use import::avatar::split_material_key;
use import::project::Project;
use import::unitypackage::PackageAsset;
use import::yaml::{Node, parse_mapping};
use import::yaml_edit::asset_ref;
use unity_assets::typehash::Md4;

/// Where new assets go in the project.
pub const FOLDER: &str = "Assets/Unbound";

/// MD4 of the parts as hex: GUIDs that come out the same when a recipe is replayed.
pub(crate) fn digest(parts: &[&str]) -> [u8; 16] {
    let mut h = Md4::new();
    h.update(b"unbound");
    for p in parts {
        h.update(&[0]);
        h.update(p.as_bytes());
    }
    h.finish()
}

/// A stable, positive, non-zero file ID.
pub(crate) fn file_id(parts: &[&str], taken: impl Fn(i64) -> bool) -> i64 {
    (0u32..)
        .map(|n| {
            let n = n.to_string();
            let d = digest(&[parts, &[&n]].concat());
            i64::from_le_bytes(d[..8].try_into().expect("8 bytes")) & i64::MAX
        })
        .find(|&id| id != 0 && !taken(id))
        .expect("some ID is free")
}

/// A name usable as a file name.
pub(crate) fn file_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = t.trim().trim_end_matches('.');
    if t.is_empty() { "Unnamed" } else { t }.to_string()
}

/// An unused path `folder/name[ n].ext` and its GUID.
pub(crate) fn free_path(
    project: &Project,
    folder: &str,
    name: &str,
    ext: &str,
) -> (String, String) {
    let name = file_name(name);
    (0..)
        .map(|n| {
            let path = match n {
                0 => format!("{folder}/{name}.{ext}"),
                n => format!("{folder}/{name} {n}.{ext}"),
            };
            let guid = digest(&[&path])
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            (path, guid)
        })
        .find(|(p, g): &(String, String)| {
            !project.assets.contains_key(g)
                && !project
                    .assets
                    .values()
                    .any(|a| a.path.eq_ignore_ascii_case(p))
        })
        .expect("some name is free")
}

/// A new native asset whose main object is `main`.
pub(crate) fn native(path: &str, guid: &str, main: i64, data: Vec<u8>) -> PackageAsset {
    let meta = format!(
        "fileFormatVersion: 2\nguid: {guid}\nNativeFormatImporter:\n  externalObjects: {{}}\n  mainObjectFileID: {main}\n  userData: \n  assetBundleName: \n  assetBundleVariant: \n"
    );
    PackageAsset {
        path: path.to_string(),
        data: Some(data.into()),
        meta: Some(meta.into_bytes().into()),
    }
}

/// The main object of an asset by its extension, and the reference type Unity writes.
fn main_object(path: &str) -> Option<(i64, i32)> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mat" => (2_100_000, 2),
        "anim" => (7_400_000, 2),
        "controller" => (9_100_000, 2),
        "asset" => (11_400_000, 2),
        "mask" => (31_900_000, 2),
        "shader" => (4_800_000, 3),
        "png" | "jpg" | "jpeg" | "tga" | "psd" | "tif" | "tiff" | "bmp" | "exr" | "hdr" => {
            (2_800_000, 3)
        }
        "wav" | "mp3" | "ogg" | "aif" | "aiff" | "flac" => (8_300_000, 3),
        _ => return None,
    })
}

/// An asset's GUID from its GUID or project path.
pub fn find(project: &Project, asset: &str) -> Result<String, String> {
    if project.assets.contains_key(asset) {
        return Ok(asset.to_string());
    }
    project
        .guid_of(asset)
        .map(str::to_string)
        .ok_or_else(|| format!("no asset {asset:?} in the package"))
}

/// Whether the asset at `path` can be what a reference to a `class` names.
pub fn holds(class: &str, path: &str) -> bool {
    let Some((id, _)) = main_object(path) else {
        return false;
    };
    match class {
        "Material" => id == 2_100_000,
        "AnimationClip" | "Motion" => id == 7_400_000,
        "RuntimeAnimatorController" | "AnimatorController" => id == 9_100_000,
        "AvatarMask" => id == 31_900_000,
        "Shader" => id == 4_800_000,
        "Texture" | "Texture2D" => id == 2_800_000,
        "AudioClip" => id == 8_300_000,
        // Script assets and the like.
        _ => id == 11_400_000,
    }
}

/// Whether an asset can be bound as a texture.
pub fn is_texture(path: &str) -> bool {
    main_object(path).is_some_and(|m| m.0 == 2_800_000)
}

/// A reference to a material by its key.
pub(crate) fn material_reference(key: &str) -> Node {
    let (guid, id) = split_material_key(key);
    asset_ref(id.unwrap_or(2_100_000), guid, 2)
}

/// A reference to an asset's main object.
pub(crate) fn reference(project: &Project, asset: &str) -> Result<Node, String> {
    let guid = find(project, asset)?;
    let path = &project.assets[&guid].path;
    let (id, kind) = main_object(path)
        .ok_or_else(|| format!("{path}: this kind of asset can't be referenced yet"))?;
    Ok(asset_ref(id, &guid, kind))
}

/// A mapping from a literal in this crate's source.
pub(crate) fn template(yaml: &str) -> Node {
    parse_mapping(yaml).expect("template is valid YAML")
}
