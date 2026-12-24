//! Packs a `.unitypackage` prefab into an avatar bundle and lists what was left out.
//!
//! usage: cargo run --release -p import --example pack -- <file.unitypackage> <prefab path> <out.vrca>
//!        [--blueprint <id>] [--shaders <source dir> <CGIncludes dir>] [--shader-cache <dir>]
//!        [--texture-cache <dir>] [--object-cache <dir>] [--lzma]
//!
//! `--shaders` builds the package's shaders (Windows): their sources are written under
//! `<source dir>`, and `<CGIncludes dir>` is Unity's built-in includes
//! (`fixtures/large/builtin_shaders-2022.3.22f1/CGIncludes`). Compiled variants are cached in
//! `--shader-cache` (default `target/shader-cache/variants`, shared with the renderer), and
//! encoded textures in `--texture-cache`, converted meshes in `--object-cache`. Prints where
//! the time went.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use builder::pack::{Loaded, PackOptions, ShaderBuild, ShaderRequest, Source, pack};
use import::pack_source::PackageSource;
use import::project::Project;

const USAGE: &str = "usage: pack <file.unitypackage> <prefab path> <out.vrca> [--blueprint <id>] [--shaders <source dir> <CGIncludes dir>] [--shader-cache <dir>] [--texture-cache <dir>] [--object-cache <dir>] [--lzma]";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, pkg, prefab, out, rest @ ..] = &args[..] else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let mut opts = PackOptions::default();
    let mut shaders = None;
    let mut textures = None;
    let mut objects = None;
    let mut cache = String::from("target/shader-cache/variants");
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--blueprint" => opts.blueprint_id = Some(it.next().expect(USAGE).clone()),
            "--lzma" => opts.compression = builder::pack::Compression::Lzma,
            "--shader-cache" => cache = it.next().expect(USAGE).clone(),
            "--texture-cache" => textures = Some(it.next().expect(USAGE).clone()),
            "--object-cache" => objects = Some(it.next().expect(USAGE).clone()),
            "--shaders" => {
                let dir = it.next().expect(USAGE);
                let inc = it.next().expect(USAGE);
                shaders = Some((dir.clone(), inc.clone()));
            }
            _ => panic!("unknown argument {a}\n{USAGE}"),
        }
    }
    let t = Instant::now();
    let mut project = Project::open_unitypackage(pkg.as_ref()).unwrap();
    let trees = project.trees().clone();
    let read = t.elapsed();
    let shader_dirs = shaders.as_ref().map(|(dir, inc)| {
        let cache = Some(cache.into());
        import::pack_source::ShaderDirs::new(&project, dir.into(), inc.into(), cache)
    });
    let mut source = PackageSource::new(&mut project);
    if let Some(dir) = &textures {
        source = source.with_texture_cache(dir.as_ref());
    }
    if let Some(dir) = &objects {
        source = source.with_object_cache(dir.as_ref());
    }
    if let Some(dirs) = shader_dirs {
        source = source.with_shaders(dirs).unwrap();
    }
    let sources = t.elapsed() - read;
    let (guid, root) = source.prefab_root(prefab).unwrap();
    let mut timed = Timed {
        inner: source,
        times: BTreeMap::new(),
    };
    let t_pack = Instant::now();
    let packed = pack(&trees, &mut timed, (&guid, root), &opts).unwrap();
    let packing = t_pack.elapsed();
    std::fs::write(out, &packed.bytes).unwrap();
    println!("read package {read:.1?}, write shader sources {sources:.1?}, pack {packing:.1?}");
    let mut spent = Duration::ZERO;
    for (what, (n, d)) in &timed.times {
        println!("  {what}: {n} in {d:.1?}");
        spent += *d;
    }
    println!(
        "  rest of pack (walk, serialize, compress): {:.1?}",
        packing - spent
    );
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

/// Times each kind of object a [`Source`] loads.
struct Timed<S> {
    inner: S,
    times: BTreeMap<String, (usize, Duration)>,
}

impl<S> Timed<S> {
    fn add(&mut self, what: String, d: Duration) {
        let e = self.times.entry(what).or_default();
        e.0 += 1;
        e.1 += d;
    }
}

impl<S: Source> Source for Timed<S> {
    fn load(&mut self, guid: &str, path_id: i64) -> Result<Option<Loaded>, String> {
        let t = Instant::now();
        let r = self.inner.load(guid, path_id);
        let what = match &r {
            Ok(Some(Loaded::Object { class_id, .. })) => format!("load class {class_id}"),
            Ok(Some(Loaded::Script { script, .. })) => format!("load {script}"),
            Ok(Some(Loaded::Resource { class_id, .. })) => format!("load class {class_id}"),
            Ok(Some(Loaded::Shader)) => "load shader".into(),
            Ok(Some(Loaded::MonoScript { .. })) => "load MonoScript".into(),
            Ok(Some(Loaded::Unsupported(_))) => "load unsupported".into(),
            Ok(Some(Loaded::Packed { class_id, .. })) => format!("load class {class_id} (cached)"),
            Ok(None) => "load missing".into(),
            Err(_) => "load failed".into(),
        };
        self.add(what, t.elapsed());
        r
    }

    fn guid(&self, file_id: i64) -> Option<String> {
        self.inner.guid(file_id)
    }

    fn packed(&mut self, guid: &str, path_id: i64, class_id: i32, data: &[u8]) {
        self.inner.packed(guid, path_id, class_id, data);
    }

    fn shader_fallbacks(&mut self, guid: &str, path_id: i64) -> Vec<(String, i64)> {
        self.inner.shader_fallbacks(guid, path_id)
    }

    fn prepare(&mut self, next: &[(&str, i64)]) {
        let t = Instant::now();
        self.inner.prepare(next);
        self.add("prepare".into(), t.elapsed());
    }

    fn build_shaders(&mut self, shaders: &[ShaderRequest]) -> Vec<Result<ShaderBuild, String>> {
        let t = Instant::now();
        let r = self.inner.build_shaders(shaders);
        self.add("build shaders".into(), t.elapsed());
        r
    }
}
