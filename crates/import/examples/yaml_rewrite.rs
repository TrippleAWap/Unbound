//! Rewrites every document of every YAML asset in a package with [`import::yaml_edit`] and
//! checks each reads back unchanged (the edit itself refuses otherwise).
//!
//! usage: cargo run --release -p import --example yaml_rewrite -- <package>

use import::project::Project;
use import::yaml_edit::YamlFile;

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: yaml_rewrite <package>");
    let p = Project::open_unitypackage(path.as_ref()).unwrap();
    let (mut files, mut docs, mut same, mut bad) = (0, 0, 0, 0);
    for a in p.assets.values() {
        let Some(data) = &a.data else { continue };
        let Ok(mut f) = YamlFile::split(data) else {
            continue;
        };
        files += 1;
        assert_eq!(f.to_bytes(), data[..], "{}", a.path);
        for (_, id) in f.ids().collect::<Vec<_>>() {
            docs += 1;
            if let Err(e) = f.edit(id, |_| Ok(())) {
                bad += 1;
                println!("{} &{id}: {e}", a.path);
            }
        }
        same += usize::from(f.to_bytes() == data[..]);
    }
    println!("{files} files, {docs} documents, {bad} failed; {same} files byte-identical");
    std::process::exit(i32::from(bad > 0));
}
