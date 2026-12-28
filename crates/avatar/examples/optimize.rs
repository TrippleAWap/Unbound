//! Optimizes an avatar, says what that saved and draws both versions in every state to see that
//! they look the same.
//!
//! usage: cargo run --profile fast -p avatar --example optimize -- <package> <prefab path>
//!        <folder for pictures of differences> [--size] [--package <file to write the result to>]
//!        [--no-pictures]
//!
//! `--size` optimizes for size instead of rendering.
//! Shaders and caches are those of the editor (`UNBOUND_CACHE`, `UNBOUND_BUILTIN_SHADERS`).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use avatar::Session;
use avatar::looks::{Difference, Pictures};
use avatar::tools::{OptimizeFor, as_built, optimize};
use import::project::Project;
use renderer::backend::{BackendKind, Device};
use renderer::preview::Folders;

const PICTURES: usize = 12;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [package, prefab, out, rest @ ..] = &args[..] else {
        return Err(
            "usage: optimize <package> <prefab> <out dir> [--size] [--package <file>]".into(),
        );
    };
    let goal = match rest.iter().any(|a| a == "--size") {
        true => OptimizeFor::Size,
        false => OptimizeFor::Rendering,
    };
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    let folders = Folders::from_settings()?;
    let meshes = folders.meshes();
    let project = Project::open(Path::new(package))?;
    let built = as_built(&project, Path::new(package), prefab, Some(&meshes))?;
    let before = match built {
        Some(built) => built.session,
        None => Session::new(project, Path::new(package), prefab, Some(&meshes))?,
    };

    let started = Instant::now();
    let optimized = optimize(before.project(), prefab, Some(&meshes), goal)?;
    println!("optimized in {:.1?}", started.elapsed());
    println!(
        "before {:?}\nafter  {:?}",
        optimized.before, optimized.after
    );
    println!("{} materials simplified", optimized.simplified_materials);
    for note in &optimized.notes {
        println!("  {note}");
    }
    if let Some(at) = rest.iter().position(|a| a == "--package") {
        let file = rest.get(at + 1).ok_or("--package needs a file")?;
        let to = File::create(file).map_err(|e| format!("{file}: {e}"))?;
        import::unitypackage::write(&optimized.project.assets, BufWriter::new(to))?;
    }

    if rest.iter().any(|a| a == "--no-pictures") {
        return Ok(());
    }
    let device = Device::open(BackendKind::from_env(), None)?;
    let started = Instant::now();
    let pictures = Pictures::take(&before, &folders, &device)?;
    let after = Session::new(optimized.project, Path::new(package), prefab, Some(&meshes))?;
    let mut differences = pictures.differences(&after, &folders, &device)?;
    println!(
        "{} of {} pictures differ, drawn in {:.1?}",
        differences.len(),
        pictures.len(),
        started.elapsed()
    );
    differences.sort_by_key(|d| std::cmp::Reverse(d.pixels));
    for (i, d) in differences.iter().enumerate() {
        println!("  {:>6} pixels: {}", d.pixels, d.look);
        if i < PICTURES {
            save(&Path::new(out).join(format!("{i:02}.png")), d)?;
        }
    }
    Ok(())
}

/// Before, after and where they differ, side by side.
fn save(path: &Path, d: &Difference) -> Result<(), String> {
    let (width, height) = Pictures::SIZE;
    let row = width as usize * 4;
    let mut rgb = Vec::with_capacity(row * height as usize * 9 / 4);
    for (before, after) in d.before.chunks_exact(row).zip(d.after.chunks_exact(row)) {
        for pixel in [before, after]
            .into_iter()
            .flat_map(|r| r.as_chunks::<4>().0)
        {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let both = before
            .as_chunks::<4>()
            .0
            .iter()
            .zip(after.as_chunks::<4>().0);
        for (a, b) in both {
            rgb.extend([0, 1, 2].map(|i| a[i].abs_diff(b[i]).saturating_mul(4)));
        }
    }
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut png = png::Encoder::new(BufWriter::new(file), width * 3, height);
    png.set_color(png::ColorType::Rgb);
    let writer = png.write_header();
    writer
        .and_then(|mut w| w.write_image_data(&rgb))
        .map_err(|e| e.to_string())
}
