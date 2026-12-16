//! Packs a `.unitypackage` prefab into an avatar bundle and lists what was left out.
//!
//! usage: cargo run --release -p import --example pack -- <file.unitypackage> <prefab path> <out.vrca>
//!        [--blueprint <id>] [--shaders <source dir> <CGIncludes dir>] [--shader-cache <dir>]
//!
//! `--shaders` builds the package's shaders (Windows): their sources are written under
//! `<source dir>`, and `<CGIncludes dir>` is Unity's built-in includes
//! (`fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes`). Compiled variants are cached in
//! `--shader-cache` (default `target/shader-cache/variants`, shared with the renderer).

use builder::pack::{PackOptions, pack};
use import::pack_source::PackageSource;
use import::project::Project;

const USAGE: &str = "usage: pack <file.unitypackage> <prefab path> <out.vrca> [--blueprint <id>] [--shaders <source dir> <CGIncludes dir>] [--shader-cache <dir>]";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, pkg, prefab, out, rest @ ..] = &args[..] else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let mut opts = PackOptions::default();
    let mut shaders = None;
    let mut cache = String::from("target/shader-cache/variants");
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--blueprint" => opts.blueprint_id = Some(it.next().expect(USAGE).clone()),
            "--shader-cache" => cache = it.next().expect(USAGE).clone(),
            "--shaders" => {
                let dir = it.next().expect(USAGE);
                let inc = it.next().expect(USAGE);
                shaders = Some((dir.clone(), inc.clone()));
            }
            _ => panic!("unknown argument {a}\n{USAGE}"),
        }
    }
    let t = std::time::Instant::now();
    let mut project = Project::open_unitypackage(pkg.as_ref()).unwrap();
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project);
    if let Some((dir, inc)) = &shaders {
        source = source
            .with_shaders(import::pack_source::ShaderDirs {
                project_root: dir.into(),
                cg_includes: inc.into(),
                cache_dir: Some(cache.into()),
            })
            .unwrap();
    }
    let (guid, root) = source.prefab_root(prefab).unwrap();
    let packed = pack(&trees, &mut source, (&guid, root), &opts).unwrap();
    std::fs::write(out, &packed.bytes).unwrap();
    println!(
        "{} objects, {} bytes in {:.1?}",
        packed.objects,
        packed.bytes.len(),
        t.elapsed()
    );
    for w in &packed.warnings {
        println!("left out: {w}");
    }
}
