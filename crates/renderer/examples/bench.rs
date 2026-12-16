//! Times interactive rendering (the editor viewport's path): CPU time to record and submit a
//! frame with `render_texture`, then the wait for the GPU to finish it. `UNBOUND_BACKEND`
//! (`auto`, `dx11`, `dx12`) picks the backend. `BENCH_SAVE=<dir>` saves each mode's first
//! frame, read back both blocking and polled (`polled/`).
//!
//! usage: cargo run --release -p renderer --example bench -- <package> <prefab path>
//!        <builtin_shaders dir> [width height] [frames]

use std::path::{Path, PathBuf};
use std::time::Instant;

use import::project::Project;
use renderer::animate::AnimState;
use renderer::assets::ShaderFiles;
use renderer::scene::{FrameRead, Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{Camera, Lighting, Shadows, euler_deg};
use shader_compiler::unity::Environment;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, builtin, rest @ ..] = &a[..] else {
        panic!("usage: bench <package> <prefab path> <builtin_shaders dir> [w h] [frames]");
    };
    let w: u32 = rest.first().map_or(1100, |s| s.parse().unwrap());
    let h: u32 = rest.get(1).map_or(660, |s| s.parse().unwrap());
    let frames: usize = rest.get(2).map_or(20, |s| s.parse().unwrap());

    let t0 = Instant::now();
    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    println!("open package: {:.1} s", t0.elapsed().as_secs_f32());
    let t0 = Instant::now();
    let compress = std::env::var_os("BENCH_COMPRESS").is_some();
    let av = import::avatar::load_cached(
        &mut project,
        prefab,
        compress.then(|| Path::new("target/mesh-cache")),
    )
    .unwrap();
    println!("import avatar: {:.1} s", t0.elapsed().as_secs_f32());
    let device =
        renderer::backend::Device::open(renderer::backend::BackendKind::from_env(), None).unwrap();
    println!("adapter: {}", device.adapter());
    let target = PathBuf::from("target");
    let t0 = Instant::now();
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
        &device,
        &av,
        &project,
        &mut files,
        &compiler,
        // BENCH_COMPRESS: as the editor loads (BC textures and meshes, cached).
        &SceneOptions {
            compress_textures: compress,
            texture_cache: Some(target.join("texture-cache")),
            ..SceneOptions::default()
        },
    )
    .unwrap();
    println!(
        "build scene (shaders, textures, pipelines): {:.1} s",
        t0.elapsed().as_secs_f32()
    );
    let m = scene.memory;
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    println!(
        "GPU memory: textures {:.0} MB ({} uncompressed, {:.0} MB), meshes {:.0} MB",
        mb(m.textures),
        m.uncompressed_textures,
        mb(m.uncompressed_bytes),
        mb(m.meshes)
    );
    scene.update(&av, &AnimState::rest(&av));
    println!("backend: {}", scene.backend().label());
    // BENCH_PROFILE: GPU timestamps per pass (excludes time queued behind other apps).
    let profiling = std::env::var_os("BENCH_PROFILE").is_some() && scene.set_profiling(true);
    if std::env::var_os("BENCH_PROFILE").is_some() && !profiling {
        println!("profile: backend has no timestamps between passes");
    }
    let (lo, hi) = scene.bounds();
    let c: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let dist = (hi[1] - lo[1]) * 0.62 / 15f32.to_radians().tan();

    for (label, shadows, draft) in [
        ("shadows", true, false),
        ("no shadows", false, false),
        ("draft", false, true),
    ] {
        let light = Lighting {
            shadows: shadows.then(Shadows::default),
            ..Lighting::default()
        };
        let (mut cpu, mut gpu_wait) = (Vec::new(), Vec::new());
        let mut spans: Vec<(&'static str, f64)> = Vec::new();
        for f in 0..frames {
            let yaw = 180.0 + f as f32 * 3.0;
            let (s, co) = yaw.to_radians().sin_cos();
            let camera = Camera {
                position: [c[0] - s * dist, c[1], c[2] - co * dist],
                rotation: euler_deg([0.0, yaw, 0.0]),
                fov_y: 30.0,
                near: 0.01,
                far: 100.0,
                depth_texture: false,
            };
            let t = Instant::now();
            if draft {
                scene.render_draft_texture(&camera, &light, (w, h));
            } else {
                scene.render_texture(&camera, &light, 0.0, (w, h));
            }
            let t1 = t.elapsed();
            scene.wait();
            let t2 = t.elapsed() - t1;
            if f > 1 && profiling {
                for (k, (label, ms)) in scene.profile().into_iter().enumerate() {
                    match spans.get_mut(k) {
                        Some(s) => s.1 += ms,
                        None => spans.push((label, ms)),
                    }
                }
            }
            if f == 0
                && let Ok(dir) = std::env::var("BENCH_SAVE")
            {
                let px = if draft {
                    scene.render_draft(&camera, &light, (w, h))
                } else {
                    scene.render(&camera, &light, 0.0, (w, h))
                };
                save(&px, (w, h), &Path::new(&dir).join(format!("{label}.png")));
                // The same frame through the polled readback the editor uses.
                scene.begin_render(&camera, &light, 0.0, (w, h), draft);
                let px = loop {
                    match scene.poll_render() {
                        FrameRead::Ready(px) => break px,
                        FrameRead::Pending => std::thread::yield_now(),
                        FrameRead::Idle => panic!("no frame started"),
                    }
                };
                let dir = Path::new(&dir).join("polled");
                std::fs::create_dir_all(&dir).unwrap();
                save(&px, (w, h), &dir.join(format!("{label}.png")));
            }
            if f > 1 {
                cpu.push(t1.as_secs_f64() * 1e3);
                gpu_wait.push(t2.as_secs_f64() * 1e3);
            }
        }
        let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        println!(
            "{label} {w}x{h}: record+submit {:.1} ms, then GPU wait {:.1} ms (avg of {})",
            avg(&cpu),
            avg(&gpu_wait),
            cpu.len()
        );
        if !spans.is_empty() {
            let n = cpu.len() as f64;
            let total: f64 = spans.iter().map(|s| s.1).sum::<f64>() / n;
            println!("  GPU execution {total:.1} ms:");
            for (label, ms) in &spans {
                println!("    {label:<26} {:>7.2} ms", ms / n);
            }
        }
    }
}

/// Writes top-row-first RGBA8 pixels to a PNG.
fn save(px: &[u8], (w, h): (u32, u32), path: &Path) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut e = png::Encoder::new(file, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(px).unwrap();
}
