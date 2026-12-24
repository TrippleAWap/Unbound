//! Applies an avatar's tools as a build does and saves the outcome as a `.unitypackage`, to look
//! at what they did.
//!
//! usage: cargo run --profile fast -p avatar --example apply_tools -- <package> <prefab path>
//!        <builtin_shaders dir> <out package> [tool folder...]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use avatar::ToolHost;
use avatar::bundle::{Dirs, apply_tools};
use import::pack_source::ShaderDirs;
use import::project::Project;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [package, prefab, builtin, out, tools @ ..] = &args[..] else {
        return Err(
            "usage: apply_tools <package> <prefab> <builtin_shaders> <out> [tool...]".into(),
        );
    };
    let project = Project::open(Path::new(package))?;
    let target = PathBuf::from("target");
    let sources = target.join("apply-tools-project");
    project.write_shader_sources(&sources)?;
    let shaders = ShaderDirs::new(
        &project,
        sources,
        Path::new(builtin).join("CGIncludes"),
        Some(target.join("shader-cache")),
    );
    let dirs = Dirs {
        shaders,
        textures: target.join("tools-textures"),
        objects: target.join("tools-objects"),
        meshes: target.join("tools-meshes"),
        tools: ToolHost::new(
            tools.iter().map(PathBuf::from).collect(),
            target.join("tools-compiled"),
        ),
    };
    let started = std::time::Instant::now();
    let applied = apply_tools(&project, prefab, &dirs)?;
    println!("applied in {:.1?}", started.elapsed());
    for note in &applied.notes {
        println!("  {note}");
    }
    let file = File::create(out).map_err(|e| format!("{out}: {e}"))?;
    import::unitypackage::write(&applied.project.assets, BufWriter::new(file))
}
