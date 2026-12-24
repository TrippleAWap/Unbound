//! Gives materials shaders of their own that have the values compiled in which nothing animates.
//! What a material leaves off then isn't there any more, as when Poiyomi locks it.

use std::collections::{BTreeMap, HashMap};

use builder::shader_library::shader_name;
use import::avatar::MaterialAsset;
use import::project::Project;
use import::yaml::Node;
use import::yaml_edit::{map_of, text};
use renderer::uniforms::MaterialValues;
use shader_compiler::constants::constant_line;
use shaderlab::{Pass, PropertyKind, Shader};
use unity_assets::typehash::Md4;

use super::super::docs::{self, Docs};
use super::animated::Animated;
use crate::{Session, assets};

const MATERIAL: i32 = 21;
const SHADER_FILE_ID: i64 = 4_800_000;
/// How Poiyomi and lilToon name shaders that had this done to them already.
const LOCKED: [&str; 2] = ["Hidden/Locked/", "Hidden/lilToonGenerated/"];
/// Renderers set these themselves, whatever the material has.
const PER_RENDERER: &str = "PerRendererData";

/// Returns how many materials got a shader of their own.
pub(super) fn compile_in(
    project: &mut Project,
    session: &Session,
    animated: &Animated,
) -> Result<usize, String> {
    let mut copier = Copier::new(project);
    let mut count = 0;
    for (material, asset) in &session.avatar().materials {
        let Some(shader) = &asset.shader else {
            continue;
        };
        let lines = constant_lines(project, shader, asset, animated);
        let Some(lines) = lines.filter(|_| project.assets.contains_key(material)) else {
            continue;
        };
        let mut docs = Docs::load(project, material)?;
        let Some(id) = docs.first(MATERIAL) else {
            continue;
        };
        let body = docs.body_mut(id).ok_or("a material without fields")?;
        // Variants of materials take their shader from their parent.
        if docs::reference(body.get("m_Parent")).is_some() {
            continue;
        }
        let Some(own) = copier.copy(project, shader, &lines) else {
            continue;
        };
        body.set("m_Shader", shader_reference(&own));
        docs.save(project, material)?;
        count += 1;
    }
    Ok(count)
}

fn shader_reference(guid: &str) -> Node {
    map_of([
        ("fileID", text(SHADER_FILE_ID)),
        ("guid", text(guid)),
        ("type", text(3)),
    ])
}

/// The lines that name the values. `None` if the shader is better left as it is.
fn constant_lines(
    project: &Project,
    shader: &str,
    material: &MaterialAsset,
    animated: &Animated,
) -> Option<String> {
    let source = source(project, shader)?;
    // Surface shaders are programs that write programs.
    let parsed = shaderlab::parse(&source).ok()?;
    if source.contains("#pragma surface") || LOCKED.iter().any(|l| parsed.name.starts_with(l)) {
        return None;
    }
    let values = MaterialValues::new(&parsed, material, &|_| None).values;
    let is_shared = |p: &&shaderlab::Property| {
        let mut attributes = p.attributes.iter();
        !attributes.any(|a| a.eq_ignore_ascii_case(PER_RENDERER))
    };
    let names = parsed
        .properties
        .iter()
        .filter(is_shared)
        .map(|p| match p.kind {
            PropertyKind::Texture(_) => format!("{}_ST", p.name),
            _ => p.name.clone(),
        });
    let fixed = names.filter(|n| !animated.is_property_animated(n));
    let lines: String = fixed
        .filter_map(|n| constant_line(&n, values.get(&n)?))
        .collect();
    (!lines.is_empty()).then_some(lines)
}

fn source(project: &Project, guid: &str) -> Option<String> {
    let asset = project.assets.get(guid)?;
    let is_shader = asset.path.to_ascii_lowercase().ends_with(".shader");
    let data = asset.data.as_deref().filter(|_| is_shader)?;
    Some(String::from_utf8_lossy(data).into_owned())
}

/// Makes copies of shaders with constants, one for all materials with the same.
struct Copier {
    /// GUIDs of the package's shaders by their names.
    by_name: HashMap<String, String>,
    copies: BTreeMap<(String, String), Option<String>>,
}

impl Copier {
    fn new(project: &Project) -> Copier {
        let named = project.assets.keys().filter_map(|guid| {
            let name = shader_name(&source(project, guid)?)?;
            Some((name, guid.clone()))
        });
        Copier {
            by_name: named.collect(),
            copies: BTreeMap::new(),
        }
    }

    /// The GUID of the shader with `lines` in its programs and those of the passes it uses.
    fn copy(&mut self, project: &mut Project, shader: &str, lines: &str) -> Option<String> {
        let key = (shader.to_string(), lines.to_string());
        if let Some(known) = self.copies.get(&key) {
            return known.clone();
        }
        // A shader that uses its own passes would not end otherwise.
        self.copies.insert(key.clone(), None);
        let copy = self.make(project, shader, lines);
        self.copies.insert(key, copy.clone());
        copy
    }

    fn make(&mut self, project: &mut Project, shader: &str, lines: &str) -> Option<String> {
        let mut source = source(project, shader)?;
        let parsed = shaderlab::parse(&source).ok()?;
        let suffix = suffix(lines);
        for used in used_shaders(&parsed) {
            let guid = self.by_name.get(used)?.clone();
            self.copy(project, &guid, lines)?;
            source = source.replace(&format!("\"{used}/"), &format!("\"{used}{suffix}/"));
        }
        let name = format!("\"{}\"", parsed.name);
        let source = source.replacen(&name, &format!("\"{}{suffix}\"", parsed.name), 1);

        // Beside the original, whose includes it shares.
        let path = &project.assets[shader].path;
        let (folder, file) = path.rsplit_once('/')?;
        let stem = file.rsplit_once('.')?.0.to_string() + &suffix;
        let (path, guid) = assets::free_path(project, folder, &stem, "shader");
        let asset = assets::native(&path, &guid, SHADER_FILE_ID, with_lines(&source, lines));
        project.assets.insert(guid.clone(), asset);
        Some(guid)
    }
}

/// Tells copies with different constants apart.
fn suffix(lines: &str) -> String {
    let mut hash = Md4::new();
    hash.update(lines.as_bytes());
    let digest: String = hash.finish()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(" {digest}")
}

/// The names of the shaders whose passes `shader` has instead of its own.
fn used_shaders(shader: &Shader) -> Vec<&str> {
    let passes = shader.subshaders.iter().flat_map(|s| &s.passes);
    let mut names: Vec<&str> = passes
        .filter_map(|p| match p {
            Pass::Use(target) => Some(target.rsplit_once('/')?.0),
            _ => None,
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn with_lines(source: &str, lines: &str) -> Vec<u8> {
    let mut out = String::with_capacity(source.len() + lines.len());
    for line in source.split_inclusive('\n') {
        out.push_str(line);
        if matches!(line.trim(), "CGPROGRAM" | "HLSLPROGRAM") {
            out.push_str(lines);
        }
    }
    out.into_bytes()
}
