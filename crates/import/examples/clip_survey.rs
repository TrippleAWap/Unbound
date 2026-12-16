//! Compiles every AnimationClip of a `.unitypackage` and tallies why any can't be.

use std::collections::BTreeMap;

use import::project::Project;
use import::unitypackage;

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: clip_survey <package>");
    let f = std::fs::File::open(&path).expect("open");
    let assets = unitypackage::read(std::io::BufReader::new(f)).expect("package");
    let guids: Vec<String> = assets
        .iter()
        .filter(|(_, a)| a.path.ends_with(".anim"))
        .map(|(g, _)| g.clone())
        .collect();
    let mut p = Project::from_assets(assets);
    let (mut ok, mut reasons) = (0, BTreeMap::<String, usize>::new());
    for g in &guids {
        match import::clip_build::build(&mut p, g) {
            Ok(_) => ok += 1,
            Err(e) => {
                let key = e.split(" (").next().unwrap_or(&e);
                let key = key.split(" is not").next().unwrap_or(key);
                let key = if key.starts_with("Animator curve") {
                    "Animator curve <parameter>".to_owned()
                } else {
                    key.to_owned()
                };
                *reasons.entry(key).or_default() += 1;
            }
        }
    }
    println!("{ok} of {} clips compile", guids.len());
    let mut r: Vec<_> = reasons.into_iter().collect();
    r.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (k, n) in r.iter().take(25) {
        println!("{n:6}  {k}");
    }
}
