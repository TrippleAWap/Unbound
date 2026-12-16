//! Packs a `.unitypackage` prefab into an avatar bundle and lists what was left out.
//!
//! usage: cargo run --release -p import --example pack -- <file.unitypackage> <prefab path> <out.vrca> [blueprint id]

use builder::pack::{PackOptions, pack};
use import::pack_source::PackageSource;
use import::project::Project;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, pkg, prefab, out, rest @ ..] = &args[..] else {
        eprintln!("usage: pack <file.unitypackage> <prefab path> <out.vrca> [blueprint id]");
        std::process::exit(2);
    };
    let t = std::time::Instant::now();
    let mut project = Project::open_unitypackage(pkg.as_ref()).unwrap();
    let trees = project.trees().clone();
    let mut source = PackageSource::new(&mut project);
    let (guid, root) = source.prefab_root(prefab).unwrap();
    let opts = PackOptions {
        blueprint_id: rest.first().cloned().unwrap_or_default(),
        test_marker: false,
    };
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
