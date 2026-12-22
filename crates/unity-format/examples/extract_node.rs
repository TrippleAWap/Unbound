//! Dev tool: writes a bundle's file at index N as stored in the archive.
//!
//! `cargo run -p unity-format --example extract_node -- <bundle> <index> <out>`
use unity_assets::bundle::UnityFsBundle;
use unity_assets::LoadOptions;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let b = UnityFsBundle::parse(std::fs::read(&a[0]).unwrap(), &LoadOptions::default()).unwrap();
    let n = b.nodes()[a[1].parse::<usize>().unwrap()].clone();
    println!("{} flags {}", n.path, n.flags);
    std::fs::write(&a[2], b.read_node(&n).unwrap()).unwrap();
}
