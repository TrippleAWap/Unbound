//! Building the avatar's `.vrca`.

use std::path::Path;

use builder::pack::pack;
pub use builder::pack::{Compression, PackOptions, Packed};
use import::pack_source::{PackageSource, ShaderDirs};
use import::project::Project;

use crate::tools::{self, Applied};
use crate::{ToolHost, external};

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
pub fn apply_tools(project: &Project, prefab: &str, dirs: &Dirs) -> Result<Applied, String> {
    let applied = tools::apply(project, prefab, Some(&dirs.meshes))
        .map_err(|e| format!("applying the avatar's tools: {e}"))?;
    let Some(host) = &dirs.tools else {
        return Ok(applied.unwrap_or_else(|| Applied {
            project: project.clone(),
            notes: Vec::new(),
        }));
    };
    let (project, mut notes) = match &applied {
        Some(a) => (&a.project, a.notes.clone()),
        None => (project, Vec::new()),
    };
    let run = external::run(host, project, prefab, dirs)
        .map_err(|e| format!("running your Unity tools: {e}"))?;
    // Lock-in tools make shaders.
    run.project
        .write_shader_sources(&dirs.shaders.project_root)?;
    notes.extend(run.notes);
    Ok(Applied {
        project: run.project,
        notes,
    })
}

/// Packs `prefab` of `project`, after [`apply_tools`]; the caller's project is left alone.
pub fn build(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    options: &PackOptions,
) -> Result<Packed, String> {
    let Applied { mut project, notes } = apply_tools(project, prefab, dirs)?;
    let mut shaders = dirs.shaders.clone();
    if dirs.tools.is_some() {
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
    let mut packed = pack(&trees, &mut source, (&guid, root), options)?;
    packed.warnings.splice(0..0, notes);
    Ok(packed)
}

/// [`build`], saved to `out`. `id`: the avatar ID it carries, when not the prefab's own.
pub fn save(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    id: Option<&str>,
    out: &Path,
) -> Result<Packed, String> {
    let options = PackOptions {
        blueprint_id: id.map(str::to_string),
        ..PackOptions::default()
    };
    let packed = build(project, prefab, dirs, &options)?;
    std::fs::write(out, &packed.bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(packed)
}
