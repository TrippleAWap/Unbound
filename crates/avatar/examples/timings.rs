//! Times what the editor does to open an avatar and to build it, step by step.
//!
//! usage: cargo run --profile fast -p avatar --example timings -- <package> <prefab path>
//!        <folder for the bundles>
//!
//! `UNBOUND_CACHE` picks the caches: an empty folder for the first time an avatar is opened, the
//! same again for later ones.

use std::path::Path;
use std::time::Instant;

use avatar::Session;
use avatar::bundle::{self, BuildOptions, Compression, Dirs};
use avatar::tools::{OptimizeFor, as_built};
use import::project::Project;
use renderer::backend::{BackendKind, Device};
use renderer::preview::Folders;

/// Windows' own is slow when many threads take and free memory at once, as they do here.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn timed<R>(what: &str, work: impl FnOnce() -> Result<R, String>) -> Result<R, String> {
    let started = Instant::now();
    let result = work();
    println!("{:>8.0} ms  {what}", started.elapsed().as_secs_f64() * 1e3);
    result
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [package, prefab, out] = &args[..] else {
        return Err("usage: timings <package> <prefab> <out dir>".into());
    };
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    let (path, folders) = (Path::new(package), Folders::from_settings()?);
    let meshes = folders.meshes();

    let device = timed("graphics device", || {
        Device::open(BackendKind::from_env(), None)
    })?;
    let opening = Instant::now();
    let project = timed("read the package", || {
        Project::open_indexed(path, Some(&folders.packages()))
    })?;
    let session = timed("import the avatar", || {
        Session::new(project, path, prefab, Some(&meshes))
    })?;
    let built = timed("apply its tools", || {
        as_built(session.project(), path, prefab, Some(&meshes))
    })?;
    let shown = built.as_ref().map_or(&session, |b| &b.session);
    timed("make the scene", || {
        folders.scene(&device, shown.avatar(), shown.project())
    })?;
    println!(
        "{:>8.0} ms  to open it",
        opening.elapsed().as_secs_f64() * 1e3
    );

    let project = session.project();
    let dirs = Dirs {
        shaders: {
            folders.write_shaders(project)?;
            folders.shaders(project)
        },
        textures: folders.cache.join("bundle-textures"),
        objects: folders.cache.join("bundle-objects"),
        meshes,
        tools: None,
    };
    for (name, optimize) in [
        ("plain", None),
        ("for rendering", Some(OptimizeFor::Rendering)),
        ("for size", Some(OptimizeFor::Size)),
    ] {
        let options = BuildOptions {
            compression: Compression::Lzma,
            optimize,
            ..BuildOptions::default()
        };
        let file = Path::new(out).join(format!("{name}.vrca"));
        let packed = timed(&format!("build it, {name}"), || {
            bundle::save(project, prefab, &dirs, &options, &file)
        })?;
        println!("             {} bytes", packed.bytes.len());
    }
    Ok(())
}
