//! Building the avatar's `.vrca`.

use std::path::Path;

use builder::pack::pack;
pub use builder::pack::{Compression, PackOptions, Packed};
use import::pack_source::{PackageSource, ShaderDirs};
use import::project::Project;

/// Where a build finds shader sources and keeps its caches.
#[derive(Clone)]
pub struct Dirs {
    pub shaders: ShaderDirs,
    pub textures: std::path::PathBuf,
    pub objects: std::path::PathBuf,
}

/// Packs `prefab` of `project` (a copy is converted; the caller's is left alone).
pub fn build(
    project: &Project,
    prefab: &str,
    dirs: &Dirs,
    options: &PackOptions,
) -> Result<Packed, String> {
    let mut project = project.clone();
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project)
        .with_shaders(dirs.shaders.clone())?
        .with_texture_cache(&dirs.textures)
        .with_object_cache(&dirs.objects);
    let (guid, root) = source.prefab_root(prefab)?;
    pack(&trees, &mut source, (&guid, root), options)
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
