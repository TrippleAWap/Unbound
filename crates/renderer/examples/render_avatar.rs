//! Renders an avatar prefab from a `.unitypackage` to PNGs (front, three-quarter, back).
//!
//! usage: cargo run --release -p renderer --example render_avatar -- <package> <prefab path>
//!        <builtin_shaders dir> <out dir>

use std::path::{Path, PathBuf};

use import::project::Project;
use renderer::animate::AnimState;
use renderer::assets::ShaderFiles;
use renderer::scene::{Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{Camera, Lighting, euler_deg};
use shader_compiler::unity::Environment;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, builtin, out] = &a[..] else {
        panic!("usage: render_avatar <package> <prefab path> <builtin_shaders dir> <out dir>");
    };
    let t = std::time::Instant::now();
    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let av = import::avatar::load(&mut project, prefab).unwrap();
    println!(
        "loaded {} nodes, {} renderers, {} materials in {:.1?}",
        av.nodes.len(),
        av.renderers.len(),
        av.materials.len(),
        t.elapsed()
    );
    for w in &av.warnings {
        println!("  import: {w}");
    }
    let device =
        renderer::backend::Device::open(renderer::backend::BackendKind::from_env(), None).unwrap();
    println!("adapter: {}", device.adapter());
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
    let t = std::time::Instant::now();
    let mut scene = Scene::new(
        &device,
        &av,
        &project,
        &mut files,
        &compiler,
        &SceneOptions::default(),
    )
    .unwrap();
    println!("scene built in {:.1?}", t.elapsed());
    for w in &scene.warnings {
        println!("  scene: {w}");
    }
    for (name, queue, passes) in scene.material_summary() {
        println!("  material {name:<32} queue {queue} passes {passes}");
    }

    let state = AnimState::rest(&av);
    scene.update(&av, &state);
    let (lo, hi) = scene.bounds();
    println!("bounds {lo:?} .. {hi:?}");
    for (i, a, b) in scene.renderer_bounds() {
        let size: f32 = (0..3).map(|k| b[k] - a[k]).fold(0.0, f32::max);
        if size > 1.5 {
            println!(
                "  large renderer {}: {a:?} .. {b:?}",
                av.path(av.renderers[i].node)
            );
        }
    }
    let center: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let height = hi[1] - lo[1];
    let fov = 30.0f32;
    let dist = height * 0.55 / (fov.to_radians() / 2.0).tan();
    std::fs::create_dir_all(out).unwrap();
    let head = [center[0], hi[1] - height * 0.1, center[2]];
    let views = [
        ("front", 180.0f32, center, dist, (512, 1024)),
        ("three-quarter", 215.0, center, dist, (512, 1024)),
        ("back", 0.0, center, dist, (512, 1024)),
        ("face", 180.0, head, height * 0.35, (512, 512)),
    ];
    for (name, yaw, target, dist, size) in views {
        // Orbit around the target; the avatar faces +Z, so yaw 180 looks at its front.
        let rot = euler_deg([0.0, yaw, 0.0]);
        let fwd = [yaw.to_radians().sin(), 0.0, yaw.to_radians().cos()];
        let camera = Camera {
            position: std::array::from_fn(|k| target[k] - fwd[k] * dist),
            rotation: rot,
            fov_y: fov,
            near: 0.01,
            far: 100.0,
            depth_texture: false,
        };
        let t = std::time::Instant::now();
        let px = scene.render(&camera, &Lighting::default(), 1.0, size);
        let path = Path::new(out).join(format!("{name}.png"));
        write_png(&path, size, &px);
        println!("{} in {:.1?}", path.display(), t.elapsed());
    }
}

fn write_png(path: &Path, (w, h): (u32, u32), rgba: &[u8]) {
    let f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut wr = e.write_header().unwrap();
    // Opaque output: the clear alpha is 0 where nothing was drawn.
    let opaque: Vec<u8> = rgba
        .chunks(4)
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    wr.write_image_data(&opaque).unwrap();
}
