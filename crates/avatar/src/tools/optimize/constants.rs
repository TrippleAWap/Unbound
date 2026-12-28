//! Gives materials copies of their shaders that have the values compiled in which nothing animates.
//! What is switched off then isn't there any more, as when Poiyomi locks a material.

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
use super::OptimizeFor;
use super::animated::Animated;
use crate::assets;

const MATERIAL: i32 = 21;
const SHADER_FILE_ID: i64 = 4_800_000;
/// How Poiyomi and lilToon name shaders that had this done to them already.
const LOCKED: [&str; 2] = ["Hidden/Locked/", "Hidden/lilToonGenerated/"];
/// Renderers set these themselves, whatever the material has.
const PER_RENDERER: &str = "PerRendererData";

/// What became of the materials.
#[derive(Default)]
pub(super) struct Copied {
    /// How many got a copy.
    pub materials: usize,
    /// See [`super::Optimized::own_shaders`].
    pub own_shaders: HashMap<String, String>,
}

/// `materials`: all that end up in the avatar's file.
pub(super) fn compile_in(
    project: &mut Project,
    materials: &[(&str, &MaterialAsset)],
    animated: &Animated,
    goal: OptimizeFor,
) -> Result<Copied, String> {
    let mut by_shader: BTreeMap<&str, Vec<(&str, &MaterialAsset)>> = BTreeMap::new();
    for &(key, material) in materials {
        if let Some(shader) = &material.shader {
            by_shader.entry(shader).or_default().push((key, material));
        }
    }
    let mut copier = Copier::new(project);
    let mut copied = Copied::default();
    for (shader, users) in by_shader {
        let Some(parsed) = changeable(project, shader) else {
            continue;
        };
        let mut files = Vec::new();
        let mut own_lines = Vec::new();
        for (key, material) in &users {
            if let Some(file) = MaterialFile::open(project, key)? {
                files.push(file);
                own_lines.push(constant_lines(&parsed, material, animated));
            }
        }
        // An original that others still need is in the file anyway. A copy would come on top.
        let original_stays = files.len() < users.len();
        let common = match original_stays {
            true => Vec::new(),
            false => in_common(&own_lines),
        };
        for (file, own) in files.into_iter().zip(&own_lines) {
            let lines = match goal {
                OptimizeFor::Rendering => own,
                OptimizeFor::Size => &common,
            };
            if lines.len() < own.len()
                && let Some(own) = copier.copy(project, shader, &own.concat())
            {
                copied.own_shaders.insert(file.guid.to_string(), own);
            }
            if let Some(copy) = copier.copy(project, shader, &lines.concat()) {
                file.use_shader(project, &copy)?;
                copied.materials += 1;
            }
        }
    }
    Ok(copied)
}

/// A material whose shader can be replaced.
struct MaterialFile<'k> {
    guid: &'k str,
    docs: Docs,
    id: i64,
}

impl<'k> MaterialFile<'k> {
    /// `None` for a material that shares its file with others.
    fn open(project: &Project, key: &'k str) -> Result<Option<Self>, String> {
        if !project.assets.contains_key(key) {
            return Ok(None);
        }
        let docs = Docs::load(project, key)?;
        let id = docs.first(MATERIAL);
        // Variants of materials take their shader from their parent.
        let is_variant = |id| {
            let parent = docs.get(id).and_then(|d| d.body.get("m_Parent"));
            docs::reference(parent).is_some()
        };
        let id = id.filter(|id| !is_variant(*id));
        Ok(id.map(|id| MaterialFile {
            guid: key,
            docs,
            id,
        }))
    }

    fn use_shader(mut self, project: &mut Project, guid: &str) -> Result<(), String> {
        let body = self.docs.body_mut(self.id);
        let body = body.ok_or("a material without fields")?;
        body.set("m_Shader", shader_reference(guid));
        self.docs.save(project, self.guid)
    }
}

fn shader_reference(guid: &str) -> Node {
    map_of([
        ("fileID", text(SHADER_FILE_ID)),
        ("guid", text(guid)),
        ("type", text(3)),
    ])
}

/// `None` for a shader that is better left as it is.
fn changeable(project: &Project, shader: &str) -> Option<Shader> {
    let source = source(project, shader)?;
    let parsed = shaderlab::parse(&source).ok()?;
    let is_locked = LOCKED.iter().any(|l| parsed.name.starts_with(l));
    // Surface shaders are programs that write programs.
    let is_surface = source.contains("#pragma surface");
    (!is_locked && !is_surface).then_some(parsed)
}

/// The lines that name the material's values, one for each.
fn constant_lines(shader: &Shader, material: &MaterialAsset, animated: &Animated) -> Vec<String> {
    let values = MaterialValues::new(shader, material, &|_| None).values;
    let is_shared = |p: &&shaderlab::Property| {
        let mut attributes = p.attributes.iter();
        !attributes.any(|a| a.eq_ignore_ascii_case(PER_RENDERER))
    };
    let names = shader
        .properties
        .iter()
        .filter(is_shared)
        .map(|p| match p.kind {
            PropertyKind::Texture(_) => format!("{}_ST", p.name),
            _ => p.name.clone(),
        });
    let fixed = names.filter(|n| !animated.is_property_animated(n));
    fixed
        .filter_map(|n| constant_line(&n, values.get(&n)?))
        .collect()
}

/// The lines that all materials have.
fn in_common(lines: &[Vec<String>]) -> Vec<String> {
    let mut materials_with: HashMap<&str, usize> = HashMap::new();
    for line in lines.iter().flatten() {
        *materials_with.entry(line).or_default() += 1;
    }
    let first = lines.first().into_iter().flatten();
    first
        .filter(|line| materials_with[line.as_str()] == lines.len())
        .cloned()
        .collect()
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

    /// The GUID of the shader with `lines` in its programs and those of the passes it uses. `None`
    /// if there is nothing to write into them.
    fn copy(&mut self, project: &mut Project, shader: &str, lines: &str) -> Option<String> {
        if lines.is_empty() {
            return None;
        }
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
