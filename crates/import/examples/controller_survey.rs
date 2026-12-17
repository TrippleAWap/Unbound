//! Compiles every AnimatorController in a `.unitypackage` ([`import::controller_build`]) and
//! lists the ones that fail, with what they hold.
//!
//! usage: cargo run --release -p import --example controller_survey -- <file.unitypackage>

use import::project::Project;
use unity_assets::value::Value;

fn len(v: &Value, path: &[&str]) -> usize {
    let mut v = v;
    for p in path {
        match v.get(p) {
            Some(x) => v = x,
            None => return 0,
        }
    }
    v.as_array().map_or(0, <[Value]>::len)
}

fn main() {
    let pkg = std::env::args()
        .nth(1)
        .expect("usage: controller_survey <file.unitypackage>");
    let mut project = Project::open_unitypackage(pkg.as_ref()).unwrap();
    let mut controllers: Vec<(String, String)> = project
        .assets
        .iter()
        .filter(|(_, a)| a.path.to_ascii_lowercase().ends_with(".controller"))
        .map(|(g, a)| (a.path.clone(), g.clone()))
        .collect();
    controllers.sort();
    let (mut ok, mut failed) = (0, 0);
    for (path, guid) in &controllers {
        let t = std::time::Instant::now();
        match import::controller_build::build(&mut project, guid) {
            Ok(v) => {
                ok += 1;
                let c = v.get("m_Controller").unwrap();
                println!(
                    "ok   {path}: {} layers, {} machines, {} clips, {} behaviours, size {} ({:.0?})",
                    len(c, &["m_LayerArray"]),
                    len(c, &["m_StateMachineArray"]),
                    len(&v, &["m_AnimationClips"]),
                    len(&v, &["m_StateMachineBehaviours"]),
                    v.get("m_ControllerSize")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    t.elapsed()
                );
            }
            Err(e) => {
                failed += 1;
                println!("FAIL {path}: {e}");
            }
        }
    }
    println!(
        "{ok} of {} controllers compile ({failed} failed)",
        controllers.len()
    );
}
