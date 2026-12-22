//! Building the avatar's `.vrca`.

use std::path::Path;

use builder::pack::{PackOptions, Packed, pack};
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
pub fn build(project: &Project, prefab: &str, dirs: &Dirs) -> Result<Packed, String> {
    let mut project = project.clone();
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project)
        .with_shaders(dirs.shaders.clone())?
        .with_texture_cache(&dirs.textures)
        .with_object_cache(&dirs.objects);
    let (guid, root) = source.prefab_root(prefab)?;
    // The prefab's own blueprint ID; the upload step will set the one it reserves.
    pack(&trees, &mut source, (&guid, root), &PackOptions::default())
}

/// [`build`], saved to `out`.
pub fn save(project: &Project, prefab: &str, dirs: &Dirs, out: &Path) -> Result<Packed, String> {
    let packed = build(project, prefab, dirs)?;
    std::fs::write(out, &packed.bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(packed)
}
