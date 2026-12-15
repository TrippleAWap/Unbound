//! Runs an avatar's VRChat animator controllers (the descriptor's playable layers) with chosen
//! parameter values and renders a contact sheet over time.
//!
//! usage: cargo run --release -p renderer --example play -- <package> <prefab path>
//!        <builtin_shaders dir> <out png> [seconds] [Param=value ...]
//!
//! Parameters are set before the first step; `seconds` (default 2) is spread over 6 frames.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use import::clip::Clip;
use import::controller::{AvatarMask, Controller, descriptor, expression_parameters};
use import::project::Project;
use renderer::animate::{AnimState, Bindings};
use renderer::animator::{Animator, PlayableSource, clip_guids, layer_type_name};
use renderer::assets::ShaderFiles;
use renderer::gpu::Gpu;
use renderer::scene::{Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{Camera, Lighting, euler_deg};
use shader_compiler::unity::Environment;

const FRAMES: usize = 6;
const FRAME: (u32, u32) = (320, 640);
const FPS: f32 = 60.0;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, builtin, out, rest_args @ ..] = &a[..] else {
        panic!(
            "usage: play <package> <prefab path> <builtin_shaders dir> <out png> [seconds] [P=v...]"
        );
    };
    let (seconds, sets): (f32, Vec<(String, f32)>) = {
        let mut secs = 2.0;
        let mut sets = Vec::new();
        for x in rest_args {
            if let Some((k, v)) = x.split_once('=') {
                let v = match v {
                    "true" => 1.0,
                    "false" => 0.0,
                    v => v.parse().expect("parameter value"),
                };
                sets.push((k.to_string(), v));
            } else {
                secs = x.parse().expect("seconds");
            }
        }
        (secs, sets)
    };

    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let mut av = import::avatar::load(&mut project, prefab).unwrap();
    let mut bindings = Bindings::new(&av);
    if let Some(g) = &av.animator_avatar
        && let Ok(h) = import::humanoid::Humanoid::load(&mut project, g)
    {
        bindings.set_humanoid(&av, &h);
    }
    let prefab_guid = project.guid_of(prefab).expect("prefab").to_string();
    let desc = descriptor(&project, &prefab_guid)
        .unwrap()
        .expect("no VRCAvatarDescriptor");
    let mut sources = Vec::new();
    for l in &desc.layers {
        // Sitting, TPose and IKPose run only in special situations.
        if l.ty > 5 {
            continue;
        }
        let Some(g) = &l.controller else {
            println!(
                "{}: VRChat default controller (not available)",
                layer_type_name(l.ty)
            );
            continue;
        };
        let controller = match Controller::load(&project, g) {
            Ok(c) => c,
            Err(e) => {
                println!("{}: {e}", layer_type_name(l.ty));
                continue;
            }
        };
        let mask = l
            .mask
            .as_ref()
            .and_then(|m| AvatarMask::load(&project, m).ok());
        let layer_masks = controller
            .layers
            .iter()
            .map(|cl| {
                cl.mask
                    .as_ref()
                    .and_then(|m| AvatarMask::load(&project, m).ok())
            })
            .collect();
        println!(
            "{}: {} ({} layers, {} states, {} clips)",
            layer_type_name(l.ty),
            controller.name,
            controller.layers.len(),
            controller.states.len(),
            controller.clips().len()
        );
        sources.push(PlayableSource {
            ty: l.ty,
            controller,
            mask,
            layer_masks,
        });
    }
    sources.sort_by_key(|s| s.ty);

    let mut clips: HashMap<String, Arc<Clip>> = HashMap::new();
    for g in clip_guids(&sources) {
        let Ok(objs) = project.objects(&g) else {
            continue;
        };
        let Some(v) = objs
            .iter()
            .find(|o| o.class_id == 74)
            .and_then(|o| o.value.as_ref())
        else {
            continue;
        };
        if let Ok(mut c) = Clip::from_value(v) {
            c.resolve(&project);
            clips.insert(g, Arc::new(c));
        }
    }
    let swapped: Vec<String> = clips
        .values()
        .flat_map(|c| &c.pptrs)
        .filter(|(b, _)| b.attribute.starts_with("m_Materials."))
        .flat_map(|(_, keys)| keys.iter().filter_map(|k| k.guid.clone()))
        .collect();
    import::avatar::add_materials(&mut project, &mut av, swapped);
    println!("{} clips loaded", clips.len());

    let expr: Vec<(String, f32)> = desc
        .expression_parameters
        .as_ref()
        .and_then(|g| expression_parameters(&project, g).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.name, p.default))
        .collect();
    let rest = AnimState::rest(&av);
    let mut animator = Animator::new(&bindings, &rest, sources, clips, &expr);
    for (k, v) in &sets {
        animator.set(k, *v);
    }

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

    let mut sheet = vec![0u8; (FRAME.0 as usize * FRAMES) * FRAME.1 as usize * 4];
    let total = (seconds * FPS).round().max(1.0) as usize;
    let shots: Vec<usize> = (0..FRAMES).map(|f| f * total / (FRAMES - 1)).collect();
    let mut t = 0.0;
    for step in 0..=total {
        let state = animator.step(&bindings, &rest, 1.0 / FPS);
        t += 1.0 / FPS;
        if step <= 2 || step == 12 {
            for (ty, l, st) in animator.current_states() {
                if ty == 0 {
                    println!("step {step} Base/{l}: {st}");
                }
            }
        }
        if step == 1 || step == total {
            let mut diffs: Vec<(f32, String)> = Vec::new();
            for n in 0..av.nodes.len() {
                let d = (0..3)
                    .map(|k| {
                        (state.pose.position[n][k] - rest.pose.position[n][k]).abs()
                            + (state.pose.scale[n][k] - rest.pose.scale[n][k]).abs()
                    })
                    .sum::<f32>();
                if d > 0.05 {
                    diffs.push((
                        d,
                        format!(
                            "{} pos {:?} scale {:?}",
                            bindings.paths[n], state.pose.position[n], state.pose.scale[n]
                        ),
                    ));
                }
            }
            diffs.sort_by(|a, b| b.0.total_cmp(&a.0));
            println!("step {step}: {} nodes moved/scaled", diffs.len());
            for (_, d) in diffs.iter().take(8) {
                println!("  {d}");
            }
        }
        if let Some(f) = shots.iter().position(|&s| s == step) {
            scene.update(&gpu, &av, &state);
            let px = scene.render(&gpu, &camera, &Lighting::default(), t, FRAME);
            let row = FRAME.0 as usize * 4;
            for y in 0..FRAME.1 as usize {
                let dst = (y * FRAMES + f) * row;
                sheet[dst..dst + row].copy_from_slice(&px[y * row..(y + 1) * row]);
            }
        }
    }
    println!("weights: {:?}", animator.playable_weights());
    println!("states entered (last 20):");
    let n = std::env::var("PLAY_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    for e in animator.entered.iter().rev().take(n).rev() {
        println!("  {e}");
    }
    write_png(Path::new(out), (FRAME.0 * FRAMES as u32, FRAME.1), &sheet);
    println!("-> {out}");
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
