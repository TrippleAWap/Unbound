//! Dev aid: prints an avatar's objects and renderers, in the layout the Unity script it is
//! compared with uses.
//!
//! `flatten_check <package> <prefab path>`

use import::project::Project;

fn numbers(v: &[f32]) -> String {
    let short = |x: &f32| {
        let rounded = (f64::from(*x) * 1e4).round() / 1e4;
        (rounded + 0.0).to_string()
    };
    v.iter().map(short).collect::<Vec<_>>().join(",")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, package, prefab] = &args[..] else {
        panic!("usage: flatten_check <package> <prefab path>");
    };
    let start = std::time::Instant::now();
    let mut project = Project::open_unitypackage(package.as_ref()).expect("package");
    let av = import::avatar::load(&mut project, prefab).expect("avatar");
    eprintln!("{:?}, warnings {:?}", start.elapsed(), av.warnings);
    let path = |n: Option<usize>| n.map_or("-".into(), |n| av.path(n));
    for (i, n) in av.nodes.iter().enumerate() {
        println!(
            "{}|{}|{}|{}|{}",
            av.path(i),
            u8::from(n.active),
            numbers(&n.position),
            numbers(&n.scale),
            n.transform_id
        );
        for r in av.renderers.iter().filter(|r| r.node == i) {
            let mesh = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g));
            let materials: Vec<&str> = r
                .materials
                .iter()
                .map(|m| {
                    let found = m.as_ref().and_then(|g| av.materials.get(g));
                    found.map_or("-", |m| m.material.name.as_str())
                })
                .collect();
            let skin = if r.skinned {
                let fifth = path(r.bones.get(5).copied().flatten());
                format!("{},{},{fifth}", r.bones.len(), path(r.root_bone))
            } else {
                String::new()
            };
            println!(
                "  R|{}|{}|{}|{}|{skin}",
                mesh.map_or("-", |m| m.name.as_str()),
                mesh.map_or(0, |m| m.vertex_count),
                materials.join(","),
                r.component_id
            );
        }
    }
}
