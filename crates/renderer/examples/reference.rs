//! Renders the shots `tools/unity-ref` `RefAvatar.Capture` takes (same camera, light,
//! ambient and background) and scores them against Unity's PNGs with SSIM.
//!
//! usage: cargo run --release -p renderer --example reference -- <package> <prefab path>
//!        <builtin_shaders dir> <unity ref dir> <out dir> [--unity-textures]
//!
//! `--only <a;b>` draws only those renderers (RefAvatar `-Only`).
//! `--unity-textures` draws with Unity's own imported texel data (RefAvatar `-RawTextures`
//! dump in the ref dir) to tell texture import differences from rendering ones.
//!
//! `<unity ref dir>` holds RefAvatar's rest-front.png, rest-face.png, clip-<i>-<k>.png and
//! humanoid.json (for the clip paths and times). For every shot it writes ours as
//! `<out>/<name>.png` and `<out>/cmp-<name>.png` (Unity | ours | difference), and prints
//! SSIM over the whole image and over the avatar (pixels where either image is not
//! background).

use std::path::{Path, PathBuf};

use import::clip::Clip;
use import::project::Project;
use renderer::animate::{self, AnimState, Bindings};
use renderer::assets::ShaderFiles;
use renderer::gpu::Gpu;
use renderer::scene::{CameraTarget, Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use renderer::uniforms::{
    Camera, LightKind, Lighting, PixelLight, Shadows, euler_deg, srgb_to_linear,
};
use serde_json::Value as Json;
use shader_compiler::unity::Environment;

const FOV: f32 = 30.0;

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    // --unity-textures: draw with Unity's imported texel data from the ref dir's rawtex/.
    let unity_textures = a
        .iter()
        .position(|x| x == "--unity-textures")
        .map(|i| a.remove(i));
    // --only <a;b;..>: draw only these renderers (framing still uses all of them), to compare
    // with RefAvatar's REF_ONLY shots.
    let only: Vec<String> = match a.iter().position(|x| x == "--only") {
        Some(i) => {
            a.remove(i);
            a.remove(i).split(';').map(str::to_string).collect()
        }
        None => Vec::new(),
    };
    let [pkg, prefab, builtin, unity, out] = &a[..] else {
        panic!(
            "usage: reference [--unity-textures] <package> <prefab path> <builtin_shaders dir> \
             <unity ref dir> <out dir>"
        );
    };
    let unity = Path::new(unity);
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(unity.join("humanoid.json")).unwrap())
            .unwrap();

    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let mut av = import::avatar::load(&mut project, prefab).unwrap();
    let mut bindings = Bindings::new(&av);
    if let Some(g) = &av.animator_avatar
        && let Ok(h) = import::humanoid::Humanoid::load(&mut project, g)
    {
        bindings.set_humanoid(&av, &h);
    }

    // Clip shots, in RefAvatar's order: clip-<i>-<k> for each distinct path.
    let mut paths: Vec<String> = Vec::new();
    let mut shots: Vec<(String, usize, f32)> = Vec::new(); // (name, clip index, time)
    for (n, c) in json["clips"].as_array().into_iter().flatten().enumerate() {
        let path = c["path"].as_str().unwrap().to_string();
        if !paths.contains(&path) {
            paths.push(path.clone());
        }
        let ci = paths.iter().position(|p| *p == path).unwrap();
        shots.push((
            format!("clip-{ci}-{}", n % 3),
            ci,
            c["time"].as_f64().unwrap() as f32,
        ));
    }
    let mut clips: Vec<Clip> = Vec::new();
    for path in &paths {
        let guid = project
            .assets
            .iter()
            .find(|(_, a)| a.path == *path)
            .map(|(g, _)| g.clone())
            .unwrap_or_else(|| panic!("clip {path} not in the package"));
        let c = Clip::load(&mut project, &guid).unwrap();
        clips.push(c);
    }
    let swapped: Vec<String> = clips
        .iter()
        .flat_map(|c| &c.pptrs)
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
        &SceneOptions {
            unity_textures: unity_textures.map(|_| unity.to_path_buf()),
            camera: camera_target(unity),
            ..SceneOptions::default()
        },
    )
    .unwrap();

    for w in &scene.warnings {
        println!("scene: {w}");
    }
    for (name, queue, passes) in scene.material_summary() {
        println!("material {name:<32} queue {queue} passes {passes}");
    }

    // RefAvatar frames the rest pose by its renderers' bounds.
    let mut rest = AnimState::rest(&av);
    scene.update(&gpu, &av, &rest);
    let (lo, hi) = scene.bounds();
    if !only.is_empty() {
        for (i, r) in av.renderers.iter().enumerate() {
            if !only.contains(&av.nodes[r.node].name) {
                rest.renderer_enabled[i] = false;
            }
        }
        scene.update(&gpu, &av, &rest);
    }
    let center: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let height = hi[1] - lo[1];
    let dist = height * 0.55 / (FOV.to_radians() / 2.0).tan();
    let head = [center[0], hi[1] - height * 0.1, center[2]];
    let camera = |at: [f32; 3], d: f32| Camera {
        position: [at[0], at[1], at[2] + d],
        rotation: euler_deg([0.0, 180.0, 0.0]),
        fov_y: FOV,
        near: 0.01,
        far: 100.0,
        // RefAvatar's camera asks for no depth texture (shadows still make one).
        depth_texture: false,
    };
    if let Some(b) = json["bounds"].as_array() {
        println!("bounds ours {lo:?}..{hi:?}, Unity {:?}..{:?}", b[0], b[1]);
    }

    std::fs::create_dir_all(out).unwrap();
    let out = Path::new(out);
    let mut rows: Vec<(String, f64, f64)> = Vec::new();
    let mut score = |name: &str, size: (u32, u32), px: Vec<u8>| {
        save_png(&out.join(format!("{name}.png")), size, &px);
        let path = unity.join(format!("{name}.png"));
        let Some((uw, uh, upx)) = load_png(&path) else {
            println!("{name}: no Unity image {}", path.display());
            return;
        };
        assert_eq!((uw, uh), size, "{name}: size differs from Unity's");
        let (whole, avatar, diff) = compare(size, &upx, &px);
        let mut sheet = Vec::with_capacity(px.len() * 3);
        for y in 0..size.1 as usize {
            let row = size.0 as usize * 4;
            for img in [&upx, &px, &diff] {
                sheet.extend_from_slice(&img[y * row..(y + 1) * row]);
            }
        }
        save_png(
            &out.join(format!("cmp-{name}.png")),
            (size.0 * 3, size.1),
            &sheet,
        );
        rows.push((name.to_string(), whole, avatar));
    };

    let front = (512, 1024);
    let px = scene.render(
        &gpu,
        &camera(center, dist),
        &Lighting::default(),
        0.0,
        front,
    );
    let rest_front = px.clone();
    score("rest-front", front, px);
    let face = (512, 512);
    let px = scene.render(
        &gpu,
        &camera(head, height * 0.35),
        &Lighting::default(),
        0.0,
        face,
    );
    score("rest-face", face, px);
    // Additional pixel lights (lights.json from RefAvatar): score the shot and compare the
    // light each adds over the rest shot (mean added sRGB value per channel, Unity vs ours).
    let lights_json: Json = std::fs::read_to_string(unity.join("lights.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Json::Null);
    let unity_rest = load_png(&unity.join("rest-front.png"));
    for (name, key) in [("point-front", "point"), ("spot-front", "spot")] {
        let l = &lights_json[key];
        if l.is_null() {
            continue;
        }
        let f = |v: &Json| v.as_f64().unwrap_or(0.0) as f32;
        let arr = |k: &str| -> Vec<f32> {
            l[k].as_array()
                .map(|a| a.iter().map(f).collect())
                .unwrap_or_default()
        };
        let (p, c, q) = (arr("position"), arr("color"), arr("rotation"));
        let intensity = f(&l["intensity"]);
        let kind = if key == "spot" {
            LightKind::Spot {
                angle: f(&l["angle"]),
            }
        } else {
            LightKind::Point
        };
        let mut lighting = Lighting::default();
        lighting.lights.push(PixelLight {
            kind,
            position: [p[0], p[1], p[2]],
            rotation: if q.len() == 4 {
                [q[0], q[1], q[2], q[3]]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            },
            color: std::array::from_fn(|k| srgb_to_linear(c[k]) * intensity),
            range: f(&l["range"]),
        });
        let px = scene.render(&gpu, &camera(center, dist), &lighting, 0.0, front);
        let added = |base: &[u8], lit: &[u8]| -> [f64; 3] {
            let mut sum = [0.0; 3];
            for (b, l) in base.chunks(4).zip(lit.chunks(4)) {
                for k in 0..3 {
                    sum[k] += (l[k] as f64 - b[k] as f64).max(0.0);
                }
            }
            sum.map(|v| v / (base.len() / 4) as f64)
        };
        let ours = added(&rest_front, &px);
        if let (Some((_, _, ur)), Some((_, _, ul))) =
            (&unity_rest, load_png(&unity.join(format!("{name}.png"))))
        {
            let theirs = added(ur, &ul);
            println!("{name}: light added (mean sRGB) Unity {theirs:.3?}, ours {ours:.3?}");
        }
        score(name, front, px);
    }
    // Directional light shadows (RefAvatar's quality: one cascade, soft, High resolution).
    let sh = &lights_json["shadow"];
    if !sh.is_null() {
        let f = |k: &str, d: f32| sh[k].as_f64().map_or(d, |v| v as f32);
        let lighting = Lighting {
            shadows: Some(Shadows {
                strength: f("strength", 1.0),
                bias: f("bias", 0.05),
                normal_bias: f("normal_bias", 0.4),
                distance: f("distance", 20.0),
                ..Shadows::default()
            }),
            ..Lighting::default()
        };
        let px = scene.render(&gpu, &camera(center, dist), &lighting, 0.0, front);
        score("shadow-front", front, px);
        let px = scene.render(&gpu, &camera(head, height * 0.35), &lighting, 0.0, face);
        score("shadow-face", face, px);
    }
    for (name, ci, t) in &shots {
        let mut s = rest.clone();
        animate::apply(&bindings, &clips[*ci], *t, &mut s);
        scene.update(&gpu, &av, &s);
        let px = scene.render(
            &gpu,
            &camera(center, dist),
            &Lighting::default(),
            0.0,
            front,
        );
        score(name, front, px);
    }

    println!("{:<14} {:>8} {:>8}", "shot", "SSIM", "avatar");
    for (name, whole, avatar) in &rows {
        println!("{name:<14} {whole:>8.4} {avatar:>8.4}");
    }
    for (i, p) in paths.iter().enumerate() {
        println!("clip-{i}: {p}");
    }
}

/// SSIM of luma (Wang et al. 2004: 11×11 Gaussian window, σ 1.5) over the whole image and
/// over pixels where either image differs from the background (its top-left pixel), plus a
/// difference image (|Unity − ours| per channel, amplified 4×).
fn compare((w, h): (u32, u32), a: &[u8], b: &[u8]) -> (f64, f64, Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let luma = |p: &[u8]| -> Vec<f64> {
        p.chunks(4)
            .map(|c| 0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64)
            .collect()
    };
    let (x, y) = (luma(a), luma(b));
    let xx: Vec<f64> = x.iter().map(|v| v * v).collect();
    let yy: Vec<f64> = y.iter().map(|v| v * v).collect();
    let xy: Vec<f64> = x.iter().zip(&y).map(|(p, q)| p * q).collect();
    let [mx, my, sxx, syy, sxy] = [&x, &y, &xx, &yy, &xy].map(|v| blur(v, w, h));
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let bg = |p: &[u8], i: usize| p[i * 4..i * 4 + 3] == p[0..3];
    let (mut all, mut fg, mut nfg) = (0.0, 0.0, 0usize);
    for i in 0..w * h {
        let (vx, vy, cov) = (
            sxx[i] - mx[i] * mx[i],
            syy[i] - my[i] * my[i],
            sxy[i] - mx[i] * my[i],
        );
        let s = ((2.0 * mx[i] * my[i] + c1) * (2.0 * cov + c2))
            / ((mx[i] * mx[i] + my[i] * my[i] + c1) * (vx + vy + c2));
        all += s;
        if !bg(a, i) || !bg(b, i) {
            fg += s;
            nfg += 1;
        }
    }
    let diff = a
        .chunks(4)
        .zip(b.chunks(4))
        .flat_map(|(p, q)| {
            let d = |k: usize| ((p[k] as i32 - q[k] as i32).unsigned_abs() * 4).min(255) as u8;
            [d(0), d(1), d(2), 255]
        })
        .collect();
    (all / (w * h) as f64, fg / nfg.max(1) as f64, diff)
}

/// Separable 11-tap Gaussian (σ 1.5), clamping at the edges.
fn blur(v: &[f64], w: usize, h: usize) -> Vec<f64> {
    let k: Vec<f64> = (-5..=5)
        .map(|i: i32| (-(i * i) as f64 / (2.0 * 1.5 * 1.5)).exp())
        .collect();
    let sum: f64 = k.iter().sum();
    let k: Vec<f64> = k.iter().map(|v| v / sum).collect();
    let pass = |src: &[f64], horizontal: bool| -> Vec<f64> {
        let mut dst = vec![0.0; w * h];
        for yy in 0..h {
            for xx in 0..w {
                let mut acc = 0.0;
                for (t, kv) in k.iter().enumerate() {
                    let o = t as isize - 5;
                    let (sx, sy) = if horizontal {
                        ((xx as isize + o).clamp(0, w as isize - 1) as usize, yy)
                    } else {
                        (xx, (yy as isize + o).clamp(0, h as isize - 1) as usize)
                    };
                    acc += kv * src[sy * w + sx];
                }
                dst[yy * w + xx] = acc;
            }
        }
        dst
    };
    pass(&pass(v, true), false)
}

fn load_png(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut d = png::Decoder::new(f);
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let px: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks(2)
            .flat_map(|c| [c[0], c[0], c[0], 255])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    Some((info.width, info.height, px))
}

/// The camera RefAvatar rendered with (its `camera.json`; older dumps: HDR at the Ultra
/// level's 2× MSAA into a 4× target).
fn camera_target(unity: &Path) -> CameraTarget {
    let j: Json = std::fs::read_to_string(unity.join("camera.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Json::Null);
    let n = |k: &str, d: u64| j[k].as_u64().unwrap_or(d) as u32;
    CameraTarget::unity(
        j["allowHDR"].as_bool().unwrap_or(true),
        n("qualityAntiAliasing", 2),
        n("targetMsaa", 4),
    )
}

fn save_png(path: &Path, (w, h): (u32, u32), rgba: &[u8]) {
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
