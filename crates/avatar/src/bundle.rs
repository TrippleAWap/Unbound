//! Building the avatar's `.vrca`.

use std::collections::HashMap;
use std::path::Path;

use builder::pack::PackOptions;
use builder::pack::pack;
pub use builder::pack::{Compression, Packed};
use import::pack_source::{PackageSource, ShaderDirs};
use import::project::Project;

use crate::tools::{self, Applied, OptimizeFor, Package};
use crate::{ToolHost, external};

/// How a bundle is made.
#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// The avatar ID it carries, when not the prefab's own.
    pub blueprint_id: Option<String>,
    pub compression: Compression,
    /// Makes the avatar smaller and cheaper to draw where nobody can see it
    /// ([`tools::optimize`]).
    pub optimize: Option<OptimizeFor>,
}

/// Where a build finds shader sources and keeps its caches.
#[derive(Clone)]
pub struct Dirs {
    pub shaders: ShaderDirs,
    pub textures: std::path::PathBuf,
    pub objects: std::path::PathBuf,
    pub meshes: std::path::PathBuf,
    /// Runs the tools the user has for Unity.
    pub tools: Option<ToolHost>,
}

/// A copy of `project` with Modular Avatar's and VRCFury's components on `prefab` applied and the
/// user's tools run on it, as avatars are uploaded.
///
/// A package the user has runs itself; ours stand in for those that are missing or fail.
pub fn apply_tools(project: &Project, prefab: &str, dirs: &Dirs) -> Result<Applied, String> {
    let Some(host) = &dirs.tools else {
        let applied = apply_packages(project, prefab, dirs, &[])?;
        return Ok(applied.unwrap_or_else(|| Applied {
            project: project.clone(),
            notes: Vec::new(),
        }));
    };
    let installed = host.packages();
    let mut own = Package::used_by(project, prefab)?;
    own.retain(|p| installed.iter().any(|name| name == p.id()));
    let run = run_tools(project, prefab, dirs, host, &own);
    let problems = match &run {
        Ok(run) => run.failures.clone(),
        Err(e) => vec![e.clone()],
    };
    if own.is_empty() || problems.is_empty() {
        return run.map(Run::with_notes);
    }
    let mut stand_in = run_tools(project, prefab, dirs, host, &[])?;
    if let Ok(run) = run
        && stand_in.failures.len() >= run.failures.len()
    {
        return Ok(run.with_notes());
    }
    let names: Vec<&str> = own.iter().map(|p| p.id()).collect();
    let why = problems.join("; ");
    let note = format!("{} failed, so ours was used: {why}", names.join(" and "));
    stand_in.applied.notes.insert(0, note);
    Ok(stand_in.with_notes())
}

/// The user's tools run on an avatar, and what went wrong in them.
struct Run {
    applied: Applied,
    failures: Vec<String>,
}

impl Run {
    fn with_notes(mut self) -> Applied {
        self.applied.notes.append(&mut self.failures);
        self.applied
    }
}

fn apply_packages(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    others: &[Package],
) -> Result<Option<Applied>, String> {
    tools::apply(project, prefab, Some(&dirs.meshes), others)
        .map_err(|e| format!("applying the avatar's tools: {e}"))
}

/// Applies the components of all packages but `own`, which run themselves with the other tools.
fn run_tools(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    host: &ToolHost,
    own: &[Package],
) -> Result<Run, String> {
    let applied = apply_packages(project, prefab, dirs, own)?;
    let (project, notes) = match &applied {
        Some(a) => (&a.project, a.notes.clone()),
        None => (project, Vec::new()),
    };
    let done: Vec<&str> = Package::ALL
        .iter()
        .filter(|p| !own.contains(p))
        .map(|p| p.id())
        .collect();
    let run = external::run(host, project, prefab, dirs, &done)
        .map_err(|e| format!("running your Unity tools: {e}"))?;
    // Lock-in tools make shaders.
    run.project
        .write_shader_sources(&dirs.shaders.project_root)?;
    Ok(Run {
        applied: Applied {
            project: run.project,
            notes,
        },
        failures: run.notes,
    })
}

/// Packs `prefab` of `project`, after [`apply_tools`]; the caller's project is left alone.
pub fn build(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    options: &BuildOptions,
) -> Result<Packed, String> {
    let applied = apply_tools(project, prefab, dirs)?;
    let (mut project, mut notes) = (applied.project, applied.notes);
    let mut shaders = dirs.shaders.clone();
    let mut own_shaders = HashMap::new();
    if let Some(goal) = options.optimize {
        let optimized = tools::optimize(&project, prefab, Some(&dirs.meshes), goal)
            .map_err(|e| format!("optimizing the avatar: {e}"))?;
        project = optimized.project;
        project.write_shader_sources(&shaders.project_root)?;
        notes.extend(optimized.notes);
        own_shaders = optimized.own_shaders;
    }
    if dirs.tools.is_some() || options.optimize.is_some() {
        shaders = ShaderDirs::new(
            &project,
            shaders.project_root,
            shaders.cg_includes,
            shaders.cache_dir,
        );
    }
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project)
        .with_shaders(shaders)?
        .with_texture_cache(&dirs.textures)
        .with_object_cache(&dirs.objects);
    let (guid, root) = source.prefab_root(prefab)?;
    let options = PackOptions {
        blueprint_id: options.blueprint_id.clone(),
        compression: options.compression,
        drop_unread_textures: options.optimize.is_some(),
        own_shaders,
        shrink: options.optimize.is_some(),
        ..PackOptions::default()
    };
    let mut packed = pack(&trees, &mut source, (&guid, root), &options)?;
    packed.warnings.splice(0..0, notes);
    Ok(packed)
}

/// [`build`], saved to `out`.
pub fn save(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    options: &BuildOptions,
    out: &Path,
) -> Result<Packed, String> {
    let packed = build(project, prefab, dirs, options)?;
    builder::files::write(out, &packed.bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(packed)
}
