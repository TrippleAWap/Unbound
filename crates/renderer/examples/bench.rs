//! Times interactive rendering (the editor viewport's path): CPU time to record and submit a
//! frame with `render_texture`, then the wait for the GPU to finish it.
//!
//! usage: cargo run --release -p renderer --example bench -- <package> <prefab path>
//!        <builtin_shaders dir> [width height] [frames]

use std::path::{Path, PathBuf};
use std::time::Instant;

use import::project::Project;
use renderer::animate::AnimState;
use renderer::assets::ShaderFiles;
use renderer::gpu::Gpu;
use renderer::scene::{Scene, SceneOptions};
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
    let av = import::avatar::load(&mut project, prefab).unwrap();
    println!("import avatar: {:.1} s", t0.elapsed().as_secs_f32());
    let gpu = Gpu::new().unwrap();
    println!("adapter: {}", gpu.adapter);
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
        &gpu,
        &av,
        &project,
        &mut files,
        &compiler,
        &SceneOptions::default(),
    )
    .unwrap();
    println!(
        "build scene (shaders, textures, pipelines): {:.1} s",
        t0.elapsed().as_secs_f32()
    );
    scene.update(&gpu, &av, &AnimState::rest(&av));
    let (lo, hi) = scene.bounds();
    let c: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let dist = (hi[1] - lo[1]) * 0.62 / 15f32.to_radians().tan();

    for (label, shadows) in [("shadows", true), ("no shadows", false)] {
        let light = Lighting {
            shadows: shadows.then(Shadows::default),
            ..Lighting::default()
        };
        let (mut cpu, mut gpu_wait) = (Vec::new(), Vec::new());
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
            scene.render_texture(&gpu, &camera, &light, 0.0, (w, h));
            let t1 = t.elapsed();
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let t2 = t.elapsed() - t1;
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
    }
}
