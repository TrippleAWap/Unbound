//! Plays AnimationClips from a `.unitypackage` on an avatar.
//!
//! usage: cargo run --release -p renderer --example animate -- <package> <prefab path>
//!        <builtin_shaders dir> <out dir> [clip name filter...]
//!
//! Without filters it lists every clip with how many of its curves bind to the avatar. With
//! filters it renders, for each matching clip, a contact sheet of frames across the clip.

use std::path::{Path, PathBuf};

use import::clip::Clip;
use import::project::Project;
use renderer::animate::{self, AnimState, Bindings};
use renderer::assets::ShaderFiles;
use renderer::gpu::Gpu;
use renderer::scene::{Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{Camera, Lighting, euler_deg};
use shader_compiler::unity::Environment;

const FRAMES: usize = 6;
const FRAME: (u32, u32) = (320, 640);

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, builtin, out, filters @ ..] = &a[..] else {
        panic!(
            "usage: animate <package> <prefab path> <builtin_shaders dir> <out dir> [filter...]"
        );
    };
    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let mut av = import::avatar::load(&mut project, prefab).unwrap();
    let mut bindings = Bindings::new(&av);
    if let Some(g) = &av.animator_avatar {
        match import::humanoid::Humanoid::load(&mut project, g) {
            Ok(h) => {
                let mapped = h.bones.iter().filter(|b| b.is_some()).count();
                let missing = bindings.set_humanoid(&av, &h);
                println!("humanoid: {mapped} bones mapped, missing transforms {missing:?}");
            }
            Err(e) => println!("humanoid avatar: {e}"),
        }
    }

    let clip_guids: Vec<(String, String)> = project
        .assets
        .iter()
        .filter(|(_, a)| a.path.ends_with(".anim"))
        .map(|(g, a)| (g.clone(), a.path.clone()))
        .collect();
    let mut clips: Vec<(String, Clip)> = Vec::new();
    for (guid, path) in &clip_guids {
        if !filters.is_empty() && !filters.iter().any(|f| path.contains(f.as_str())) {
            continue;
        }
        let objs = match project.objects(guid) {
            Ok(o) => o,
            Err(e) => {
                println!("{path}: {e}");
                continue;
            }
        };
        let Some(v) = objs
            .iter()
            .find(|o| o.class_id == 74)
            .and_then(|o| o.value.as_ref())
        else {
            continue;
        };
        match Clip::from_value(v) {
            Ok(mut c) => {
                c.resolve(&project);
                clips.push((path.clone(), c));
            }
            Err(e) => println!("{path}: {e}"),
        }
    }
    println!("{} clips", clips.len());

    if filters.is_empty() {
        let (mut humanoid, mut generic_ok, mut partial) = (0, 0, 0);
        for (path, c) in &clips {
            let mut s = AnimState::rest(&av);
            let r = animate::apply(&bindings, c, 0.0, &mut s);
            if r.humanoid > 0 {
                humanoid += 1;
            }
            if r.unresolved.is_empty() {
                generic_ok += 1;
            } else {
                partial += 1;
                if partial <= 15 {
                    println!(
                        "  {path}: {} applied, {} unresolved (e.g. {})",
                        r.applied,
                        r.unresolved.len(),
                        r.unresolved[0]
                    );
                }
            }
        }
        println!(
            "{humanoid} clips have humanoid curves; {generic_ok} bind fully, {partial} partially"
        );
        return;
    }

    // Materials the clips swap in.
    let swapped: Vec<String> = clips
        .iter()
        .flat_map(|(_, c)| &c.pptrs)
        .filter(|(b, _)| b.attribute.starts_with("m_Materials."))
        .flat_map(|(_, keys)| keys.iter().filter_map(|k| k.guid.clone()))
        .collect();
    import::avatar::add_materials(&mut project, &mut av, swapped);
    let gpu = Gpu::new().unwrap();
    let target = PathBuf::from("target");
    let mut files = ShaderFiles::new(
        &project,
        &target.join("renderer-project"),
        Path::new(builtin),
    )
    .unwrap();
    let compiler = ShaderCompiler {
        env: Environment {
            cg_includes: Path::new(builtin).join("CGIncludes"),
            project_root: Some(files.project_root.clone()),
            linear: true,
        },
        cache_dir: target.join("shader-cache"),
    };
    let mut scene = Scene::new(
        &gpu,
        &av,
        &project,
        &mut files,
        &compiler,
        &SceneOptions::default(),
    )
    .unwrap();
    // Frame the rest pose once so every sheet uses the same camera.
    let rest = AnimState::rest(&av);
    scene.update(&gpu, &av, &rest);
    let (lo, hi) = scene.bounds();
    let center: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let fov = 30.0f32;
    let dist = (hi[1] - lo[1]) * 0.6 / (fov.to_radians() / 2.0).tan();
    let camera = Camera {
        position: [center[0], center[1], center[2] + dist],
        rotation: euler_deg([0.0, 180.0, 0.0]),
        fov_y: fov,
        near: 0.01,
        far: 100.0,
    };
    std::fs::create_dir_all(out).unwrap();
    for (path, c) in &clips {
        let (start, stop) = c.range;
        let len = (stop - start).max(0.0);
        let mut sheet = vec![0u8; (FRAME.0 as usize * FRAMES) * FRAME.1 as usize * 4];
        let mut report = None;
        for f in 0..FRAMES {
            let t = len * f as f32 / (FRAMES - 1) as f32;
            let mut s = rest.clone();
            let r = animate::apply(&bindings, c, t, &mut s);
            scene.update(&gpu, &av, &s);
            let px = scene.render(&gpu, &camera, &Lighting::default(), t, FRAME);
            let row = FRAME.0 as usize * 4;
            for y in 0..FRAME.1 as usize {
                let dst = (y * FRAMES + f) * row;
                sheet[dst..dst + row].copy_from_slice(&px[y * row..(y + 1) * row]);
            }
            report.get_or_insert(r);
        }
        let r = report.unwrap_or_default();
        println!(
            "{path}: {len:.2}s, {} curves applied, {} humanoid, {} non-visual, {} unresolved",
            r.applied,
            r.humanoid,
            r.non_visual,
            r.unresolved.len()
        );
        for u in r.unresolved.iter().take(3) {
            println!("    unresolved {u}");
        }
        let name: String = c
            .name
            .chars()
            .map(|ch| if ch.is_alphanumeric() { ch } else { '_' })
            .collect();
        let file = Path::new(out).join(format!("{name}.png"));
        write_png(&file, (FRAME.0 * FRAMES as u32, FRAME.1), &sheet);
        println!("  -> {}", file.display());
    }
}

fn write_png(path: &Path, (w, h): (u32, u32), rgba: &[u8]) {
    let f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut wr = e.write_header().unwrap();
    let opaque: Vec<u8> = rgba
        .chunks(4)
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    wr.write_image_data(&opaque).unwrap();
}
