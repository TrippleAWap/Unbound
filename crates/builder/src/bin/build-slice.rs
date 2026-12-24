//! Writes the Phase 1 slice avatar.
//!
//! `build-slice <out.vrca> [--name NAME] [--blueprint-id avtr_…] [--no-test-marker] [--no-pipeline] [--no-descriptor]
//! [--no-animator] [--material none|builtin-extra|inline-standard|inline-no-shader]
//! [--shader <file.shader> --cg-includes <CGIncludes dir> [--color NAME=r,g,b,a]...
//! [--keyword KEYWORD]...]`
//!
//! `--shader` compiles the shader into the bundle and puts it on the cube (Windows only);
//! `--keyword` enables a keyword on the cube's material (and builds its variants).
//! `--blueprint-id` is the avatar id the bundle is uploaded as (its PipelineManager's
//! `blueprintId`, reserved by `POST /avatars`).

use std::path::{Path, PathBuf};

use builder::slice::{SliceMaterial, SliceOptions, build_slice};
use builder::typetrees::TypeTrees;

const USAGE: &str = "usage: build-slice <out.vrca> [--name NAME] [--blueprint-id avtr_…] [--no-test-marker] [--no-pipeline] [--no-descriptor] [--no-animator] [--material none|builtin-extra|inline-standard|inline-no-shader] [--shader FILE --cg-includes DIR [--shader-cache DIR] [--color NAME=r,g,b,a]... [--keyword KEYWORD]...]";

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect(USAGE);
    assert!(!out.starts_with("--"), "{USAGE}");
    let mut opts = SliceOptions::default();
    let mut shader_file = None;
    let mut cg_includes = None;
    let mut shader_cache = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--name" => opts.name = args.next().expect("--name value"),
            "--blueprint-id" => opts.blueprint_id = args.next().expect("--blueprint-id value"),
            "--no-test-marker" => opts.test_marker = false,
            "--no-pipeline" => opts.pipeline_manager = false,
            "--no-descriptor" => opts.descriptor = false,
            "--no-animator" => opts.animator = false,
            "--material" => {
                opts.material = match args.next().expect("--material value").as_str() {
                    "none" => SliceMaterial::None,
                    "builtin-extra" => SliceMaterial::BuiltinExtra,
                    "inline-standard" => SliceMaterial::InlineStandard,
                    "inline-no-shader" => SliceMaterial::InlineNoShader,
                    m => panic!("unknown material {m}"),
                }
            }
            "--shader" => shader_file = Some(PathBuf::from(args.next().expect("--shader value"))),
            "--shader-cache" => {
                shader_cache = Some(PathBuf::from(args.next().expect("--shader-cache value")));
            }
            "--cg-includes" => {
                cg_includes = Some(PathBuf::from(args.next().expect("--cg-includes value")));
            }
            "--color" => {
                let v = args.next().expect("--color NAME=r,g,b,a");
                let (name, rgba) = v.split_once('=').expect("--color NAME=r,g,b,a");
                let c: Vec<f32> = rgba
                    .split(',')
                    .map(|x| x.trim().parse().expect("--color component"))
                    .collect();
                let c: [f32; 4] = c.try_into().expect("--color needs 4 components");
                opts.colors.push((name.to_string(), c));
            }
            "--keyword" => opts.keywords.push(args.next().expect("--keyword value")),
            _ => panic!("unknown arg {a}\n{USAGE}"),
        }
    }
    if let Some(file) = shader_file {
        let includes = cg_includes.expect("--shader needs --cg-includes");
        let (shader, dependencies) = compile_shader(&file, includes, shader_cache, &opts.keywords);
        opts.shader = Some(shader);
        opts.shader_dependencies = dependencies;
        opts.material = SliceMaterial::InlineShader;
    }
    let trees = TypeTrees::unity_2022_3_22f1();
    let bytes = build_slice(&trees, &opts).unwrap_or_else(|e| panic!("build failed: {e}"));
    std::fs::write(&out, &bytes).expect("write");
    println!("wrote {out} ({} bytes)", bytes.len());
}

#[cfg(windows)]
fn compile_shader(
    file: &Path,
    cg_includes: PathBuf,
    cache_dir: Option<PathBuf>,
    keywords: &[String],
) -> (serde_json::Value, Vec<i64>) {
    use builder::shader::{ShaderOptions, build_shader};
    let text = std::fs::read_to_string(file).expect("read shader");
    let opts = ShaderOptions {
        library: Default::default(),
        stop: Default::default(),
        env: shader_compiler::unity::Environment {
            cg_includes,
            project_root: None,
            linear: true,
        },
        source_dir: file.parent().unwrap_or(Path::new(".")).to_path_buf(),
        material_keywords: vec![keywords.to_vec()],
        cache_dir,
    };
    let built = build_shader(&text, &opts).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    (built.json, built.builtin_dependencies)
}

#[cfg(not(windows))]
fn compile_shader(
    _: &Path,
    _: PathBuf,
    _: Option<PathBuf>,
    _: &[String],
) -> (serde_json::Value, Vec<i64>) {
    panic!("--shader needs Windows (d3dcompiler_47.dll)")
}
