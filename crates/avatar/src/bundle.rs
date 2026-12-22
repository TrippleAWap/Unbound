//! Building the avatar's `.vrca`.

use std::path::Path;

use builder::pack::pack;
pub use builder::pack::{Compression, PackOptions, Packed};
use import::pack_source::{PackageSource, ShaderDirs};
use import::project::Project;

use crate::tools;

/// Where a build finds shader sources and keeps its caches.
#[derive(Clone)]
pub struct Dirs {
    pub shaders: ShaderDirs,
    pub textures: std::path::PathBuf,
    pub objects: std::path::PathBuf,
    pub meshes: std::path::PathBuf,
}

/// Packs `prefab` of `project` (a copy is converted; the caller's is left alone), with Modular
/// Avatar's and VRCFury's components applied.
pub fn build(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    options: &PackOptions,
) -> Result<Packed, String> {
    let applied = tools::apply(project, prefab, Some(&dirs.meshes))
        .map_err(|e| format!("applying the avatar's tools: {e}"))?;
    let (mut project, notes) = match applied {
        Some(a) => (a.project, a.notes),
        None => (project.clone(), Vec::new()),
    };
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project)
        .with_shaders(dirs.shaders.clone())?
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
