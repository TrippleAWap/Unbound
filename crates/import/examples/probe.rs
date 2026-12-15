//! Dev probe: loads a `.unitypackage`, converts every YAML object, decodes meshes, and prints
//! counts and the most common conversion warnings.
//!
//! usage: cargo run --release -p import --example probe -- <file.unitypackage>

use std::collections::BTreeMap;
use std::time::Instant;

use import::project::Project;
use unity_assets::reader::Endian;

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: probe <file.unitypackage> [prefab path]");
    let prefab = std::env::args().nth(2);
    let t = Instant::now();
    let mut p = Project::open_unitypackage(path.as_ref()).unwrap();
    println!("{} assets read in {:.1?}", p.assets.len(), t.elapsed());

    let guids: Vec<String> = p.assets.keys().cloned().collect();
    let mut classes: BTreeMap<(i32, String), (usize, usize)> = BTreeMap::new();
    let mut warnings: BTreeMap<String, usize> = BTreeMap::new();
    let (mut meshes, mut mesh_errors) = (0, Vec::new());
    let mut parse_errors = Vec::new();
    let t = Instant::now();
    for g in &guids {
        let objects = match p.objects(g) {
            Ok(o) => o,
            Err(e) => {
                parse_errors.push(e);
                continue;
            }
        };
        for o in objects {
            let e = classes
                .entry((o.class_id, o.type_name.clone()))
                .or_default();
            e.0 += 1;
            if o.value.is_none() {
                e.1 += 1;
            }
            for w in &o.warnings {
                // Group by field path without the leading class.
                *warnings.entry(format!("{}: {w}", o.type_name)).or_default() += 1;
            }
            if o.class_id == 43
                && let Some(v) = &o.value
            {
                match unity_assets::mesh::Mesh::from_value(v, Endian::Little, None) {
                    Ok(m) => {
                        meshes += 1;
                        if meshes <= 3 {
                            println!(
                                "mesh {:?}: {} verts, {} submeshes, {} bones, {} blendshapes",
                                m.name,
                                m.vertex_count,
                                m.submeshes.len(),
                                m.bind_poses.len(),
                                m.blend_shapes.channels.len()
                            );
                        }
                    }
                    Err(e) => mesh_errors.push(format!("{}: {e}", p.assets[g].path)),
                }
            }
        }
    }
    println!("converted in {:.1?}", t.elapsed());
    println!("\nclasses (count, without type tree):");
    for ((id, name), (n, untyped)) in &classes {
        println!("  {id:>6} {name:<28} {n:>6} {untyped:>6}");
    }
    println!("\nmeshes decoded: {meshes}, failed: {}", mesh_errors.len());
    for e in mesh_errors.iter().take(10) {
        println!("  {e}");
    }
    println!("\nparse errors: {}", parse_errors.len());
    for e in parse_errors.iter().take(10) {
        println!("  {e}");
    }
    let mut w: Vec<_> = warnings.into_iter().collect();
    w.sort_by_key(|a| std::cmp::Reverse(a.1));
    println!("\nwarnings: {} kinds", w.len());
    for (k, n) in w.iter().take(40) {
        println!("  {n:>6} {k}");
    }

    if let Some(prefab) = prefab {
        let t = Instant::now();
        let av = import::avatar::load(&mut p, &prefab).unwrap();
        println!(
            "\navatar {prefab}: {} nodes, {} renderers, {} meshes, {} materials in {:.1?}",
            av.nodes.len(),
            av.renderers.len(),
            av.meshes.len(),
            av.materials.len(),
            t.elapsed()
        );
        for r in &av.renderers {
            let mesh = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g));
            println!(
                "  {:<40} active {:<5} enabled {:<5} verts {:>6} bones {:>3} mats {:?}",
                av.path(r.node),
                av.active_in_hierarchy(r.node),
                r.enabled,
                mesh.map_or(0, |m| m.vertex_count),
                r.bones.iter().flatten().count(),
                r.materials
                    .iter()
                    .map(|m| m
                        .as_ref()
                        .and_then(|g| av.materials.get(g))
                        .map(|m| m.material.name.as_str()))
                    .collect::<Vec<_>>()
            );
        }
        for w in &av.warnings {
            println!("  warning: {w}");
        }
    }
}
