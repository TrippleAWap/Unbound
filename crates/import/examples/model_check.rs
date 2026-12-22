//! Dev aid: compares our import of a model with the one Unity made of it.
//!
//! `model_check <model.fbx> <folder of the unpacked prefab and its assets>`

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use import::humanoid::{BONE_NAMES, HumanBone, Humanoid};
use import::model::settings::Settings;
use import::model::{self, Model};
use import::project::Project;
use import::unitypackage::PackageAsset;
use import::yaml::{Document, Node as Yaml};
use unity_assets::mesh::Mesh;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, model_path, folder] = &args[..] else {
        panic!("usage: model_check <model> <unity folder>");
    };
    let meta = std::fs::read_to_string(format!("{model_path}.meta")).expect("meta");
    let settings = Settings::from_meta(&meta).expect("settings");
    let data = std::fs::read(model_path).expect("model");
    let model = model::fbx::read(&data, &settings).expect("import");
    let mut unity = read_folder(Path::new(folder));
    let prefab = unity
        .guid_of_extension("prefab")
        .expect("a prefab in the folder");
    compare_nodes(&model, &unity.nodes(&prefab));
    if let Some(theirs) = unity.humanoid() {
        compare_humanoids(&model, &settings, &theirs);
    }
    for (i, g) in model.meshes.iter().enumerate() {
        let Some(theirs) = unity.mesh(&g.name) else {
            println!("mesh {}: not in Unity's import", g.name);
            continue;
        };
        println!("mesh {}", g.name);
        let ours = model.build_mesh(i, &settings.build);
        compare_meshes(&ours, &theirs);
    }
}

struct Unity(Project);

fn read_folder(folder: &Path) -> Unity {
    let mut assets = BTreeMap::new();
    for e in std::fs::read_dir(folder).expect("folder") {
        let path = e.expect("entry").path();
        let Ok(meta) = std::fs::read_to_string(format!("{}.meta", path.display())) else {
            continue;
        };
        let guid = meta.split("guid: ").nth(1).expect("guid")[..32].to_owned();
        let asset = PackageAsset {
            path: path.to_string_lossy().into_owned(),
            data: std::fs::read(&path).ok().map(Into::into),
            ..Default::default()
        };
        assets.insert(guid, asset);
    }
    Unity(Project::from_assets(assets))
}

struct UnityNode {
    values: [Vec<f32>; 3],
}

impl Unity {
    fn guid_of_extension(&self, extension: &str) -> Option<String> {
        let mut all = self.0.assets.iter();
        let found = all.find(|(_, a)| a.path.ends_with(extension))?;
        Some(found.0.clone())
    }

    fn mesh(&mut self, name: &str) -> Option<Mesh> {
        let clean: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let guid = self.0.assets.iter().find_map(|(g, a)| {
            let file = Path::new(&a.path).file_name()?.to_str()?;
            let rest = file.strip_suffix(".asset")?.split_once('_')?.1;
            (rest == clean).then(|| g.clone())
        })?;
        import::avatar::load_mesh(&mut self.0, &guid).ok()
    }

    fn humanoid(&mut self) -> Option<Humanoid> {
        let guid = self.guid_of_extension("Avatar.asset")?;
        Humanoid::load(&mut self.0, &guid).ok()
    }

    fn nodes(&self, prefab: &str) -> Vec<(String, UnityNode)> {
        let docs = self.0.documents(prefab).unwrap().unwrap();
        let bodies: HashMap<i64, &Yaml> = docs.iter().map(|d| (d.file_id, &d.body)).collect();
        let id = |n: &Yaml| n.get("fileID").and_then(Yaml::as_i64).unwrap_or_default();
        let transforms = docs.iter().filter(|d| d.class_id == 4);
        let root = transforms
            .clone()
            .find(|d| id(d.body.get("m_Father").unwrap()) == 0)
            .expect("root");
        let mut out = Vec::new();
        let mut open = vec![(root.file_id, String::new())];
        while let Some((t, parent)) = open.pop() {
            let body = bodies[&t];
            let object = bodies[&id(body.get("m_GameObject").unwrap())];
            let name = object.get("m_Name").and_then(Yaml::as_str).unwrap();
            let path = format!("{parent}/{name}");
            let floats = |key: &str| {
                let Some(Yaml::Map(m)) = body.get(key) else {
                    panic!("{key}");
                };
                let numbers = m.iter().map(|(_, v)| v.as_str().unwrap().parse().unwrap());
                numbers.collect()
            };
            for c in body.get("m_Children").unwrap().items().iter().rev() {
                open.push((id(c), path.clone()));
            }
            let values = ["m_LocalPosition", "m_LocalRotation", "m_LocalScale"].map(floats);
            out.push((path, UnityNode { values }));
        }
        out
    }
}

fn compare_nodes(model: &Model, theirs: &[(String, UnityNode)]) {
    println!(
        "nodes: {} ours, {} Unity's",
        model.nodes.len(),
        theirs.len()
    );
    let mut worst = [
        (0.0f32, String::new()),
        (0.0, String::new()),
        (0.0, String::new()),
    ];
    for (n, (path, u)) in model.nodes.iter().zip(theirs) {
        if n.parent.is_some() && path.rsplit('/').next() != Some(n.name.as_str()) {
            println!("  order: ours {}, Unity's {path}", n.name);
            return;
        }
        let ours = [
            n.local.position.to_vec(),
            n.local.rotation.to_vec(),
            n.local.scale.to_vec(),
        ];
        for (k, (a, b)) in ours.iter().zip(&u.values).enumerate() {
            let distance = |sign: f32| {
                let squares = a.iter().zip(b).map(|(a, b)| (a - sign * b).powi(2));
                squares.sum::<f32>().sqrt()
            };
            let d = if k == 1 {
                distance(1.0).min(distance(-1.0))
            } else {
                distance(1.0)
            };
            if d > worst[k].0 {
                worst[k] = (d, path.clone());
            }
        }
    }
    println!(
        "  worst position {:?}, rotation {:?}, scale {:?}",
        worst[0], worst[1], worst[2]
    );
}

fn compare_humanoids(model: &Model, settings: &Settings, theirs: &Humanoid) {
    let mut description = settings.human.clone();
    if description.bones.is_empty() {
        description = match model::avatar::describe(model) {
            Ok(d) => d,
            Err(e) => return println!("avatar: {e}"),
        };
    }
    let body = match model::avatar::build(model, Some(&description)) {
        Ok(b) => b,
        Err(e) => return println!("avatar: {e}"),
    };
    let document = Document {
        class_id: 90,
        file_id: 9_000_000,
        stripped: false,
        type_name: "Avatar".into(),
        body,
    };
    let object = Project::from_assets(BTreeMap::new()).convert(&document);
    println!("avatar: {:?}", object.warnings);
    let ours = Humanoid::from_value(&object.value.expect("a value")).expect("a humanoid");
    println!("  scale {}, Unity's {}", ours.scale, theirs.scale);
    println!(
        "  root off by {} {}",
        distance(&ours.root_t, &theirs.root_t),
        turn(ours.root_q, theirs.root_q)
    );
    println!("  masses off by {}", distance(&ours.masses, &theirs.masses));
    for (name, (a, b)) in BONE_NAMES.iter().zip(ours.bones.iter().zip(&theirs.bones)) {
        let (Some(a), Some(b)) = (a, b) else {
            if a.is_some() != b.is_some() {
                let path = |b: &Option<HumanBone>| b.as_ref().map(|b| b.path.clone());
                println!("  {name}: {:?}, Unity's {:?}", path(a), path(b));
            }
            continue;
        };
        if a.path != b.path {
            println!("  {name}: {}, Unity's {}", a.path, b.path);
            continue;
        }
        let place = distance(&a.t_pose, &b.t_pose);
        let (Some(x), Some(y)) = (a.axes, b.axes) else {
            println!("  {name}: no axes");
            continue;
        };
        let values = [
            place,
            turn(x.pre_q, y.pre_q),
            turn(x.post_q, y.post_q),
            distance(&x.sgn, &y.sgn),
            distance(&x.min, &y.min),
            distance(&x.max, &y.max),
            (x.length - y.length).abs(),
        ];
        if values.iter().any(|v| *v > 1e-4) {
            println!("  {name}: place, pre, post, signs, min, max, length off by {values:?}");
        }
    }
}

/// Distance between rotations; `q` and `-q` are one.
fn turn(a: [f32; 4], b: [f32; 4]) -> f32 {
    distance(&a, &b).min(distance(&a, &b.map(|x| -x)))
}

fn compare_meshes(ours: &Mesh, theirs: &Mesh) {
    let counts = |m: &Mesh| (m.vertex_count, m.indices.len(), m.submeshes.len());
    println!(
        "  vertices, indices, submeshes: {:?}, Unity's {:?}",
        counts(ours),
        counts(theirs)
    );
    let sizes = |m: &Mesh| -> Vec<u32> { m.submeshes.iter().map(|s| s.index_count).collect() };
    println!("  submeshes {:?}, Unity's {:?}", sizes(ours), sizes(theirs));
    if std::env::var_os("MODEL_CHECK_TRIANGLES").is_some() {
        for (name, m) in [("ours", ours), ("Unity", theirs)] {
            for t in m.indices.chunks(3).take(12) {
                let at = |k: usize| m.positions[t[k] as usize];
                println!("  {name} {t:?} {:?} {:?} {:?}", at(0), at(1), at(2));
            }
        }
    }
    let pairs = pair_up(ours, theirs);
    println!("  unmatched vertices: {}", ours.vertex_count - pairs.len());
    if pairs.is_empty() {
        return;
    }
    report("normal", &pairs, |i, j| {
        distance(&at(&ours.normals, i), &at(&theirs.normals, j))
    });
    if std::env::var_os("MODEL_CHECK_NORMALS").is_some() {
        let off =
            |&&(i, j): &&(usize, usize)| distance(&ours.normals[i], &theirs.normals[j]) > 0.01;
        for (i, j) in pairs.iter().filter(off).take(20) {
            println!(
                "  at {:?}: normal {:?}, Unity's {:?}",
                ours.positions[*i], ours.normals[*i], theirs.normals[*j]
            );
        }
        for s in 0..ours.blend_shapes.shapes.len() {
            let (x, y) = (shape_deltas(ours, s), shape_deltas(theirs, s));
            let off = |&&(i, j): &&(usize, usize)| distance(&x[i][1], &y[j][1]) > 0.01;
            println!("  shape {s}: {} differ", pairs.iter().filter(off).count());
            for (i, j) in pairs.iter().filter(off).take(8) {
                println!(
                    "  {:?} n {:?}: {:?}, Unity's {:?}",
                    ours.positions[*i], ours.normals[*i], x[*i], y[*j]
                );
            }
        }
    }
    report("tangent", &pairs, |i, j| {
        distance(&at(&ours.tangents, i), &at(&theirs.tangents, j))
    });
    report("color", &pairs, |i, j| {
        distance(&at(&ours.colors, i), &at(&theirs.colors, j))
    });
    for k in 0..4 {
        report("uv", &pairs, |i, j| {
            distance(uv(ours, k, i), uv(theirs, k, j))
        });
    }
    let weights = |m: &Mesh, v: usize| {
        let mut out = vec![0.0; theirs.bone_name_hashes.len()];
        if let Some(w) = m.bone_weights.get(v) {
            for (i, w) in w.indices.iter().zip(w.weights) {
                out[*i as usize] += w;
            }
        }
        out
    };
    report("weights", &pairs, |i, j| {
        distance(&weights(ours, i), &weights(theirs, j))
    });
    println!(
        "  same bones: {}",
        ours.bone_name_hashes == theirs.bone_name_hashes
    );
    let binds = ours.bind_poses.iter().zip(&theirs.bind_poses);
    let off = binds.map(|(a, b)| distance(a, b)).fold(0.0, f32::max);
    println!("  bind poses off by {off}");
    let (a, b) = (&ours.blend_shapes, &theirs.blend_shapes);
    println!(
        "  shapes {}, Unity's {}",
        a.channels.len(),
        b.channels.len()
    );
    let names = |m: &Mesh| -> Vec<String> {
        m.blend_shapes
            .channels
            .iter()
            .map(|c| c.name.clone())
            .collect()
    };
    if names(ours) != names(theirs) {
        println!(
            "  shape names {:?}, Unity's {:?}",
            names(ours),
            names(theirs)
        );
        return;
    }
    if a.shapes.len() != b.shapes.len() {
        return;
    }
    let mut worst = [(0.0f32, 0); 3];
    let mut entries = (0, 0);
    for s in 0..a.shapes.len() {
        let (x, y) = (shape_deltas(ours, s), shape_deltas(theirs, s));
        entries.0 += a.shapes[s].vertex_count;
        entries.1 += b.shapes[s].vertex_count;
        for &(i, j) in &pairs {
            for k in 0..3 {
                let d = distance(&x[i][k], &y[j][k]);
                if d > worst[k].0 {
                    worst[k] = (d, s);
                }
            }
        }
    }
    println!("  shape entries {entries:?}, worst (by, shape): vertex, normal, tangent {worst:?}");
}

fn shape_deltas(m: &Mesh, shape: usize) -> Vec<[[f32; 3]; 3]> {
    let mut out = vec![[[0.0; 3]; 3]; m.vertex_count];
    let s = &m.blend_shapes.shapes[shape];
    let first = s.first_vertex as usize;
    for v in &m.blend_shapes.vertices[first..first + s.vertex_count as usize] {
        out[v.index as usize] = [v.vertex, v.normal, v.tangent];
    }
    out
}

fn at<const N: usize>(values: &[[f32; N]], v: usize) -> Vec<f32> {
    values.get(v).map(|x| x.to_vec()).unwrap_or_default()
}

fn distance(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return f32::INFINITY;
    }
    let squares = a.iter().zip(b).map(|(a, b)| (a - b).powi(2));
    squares.sum::<f32>().sqrt()
}

fn uv(m: &Mesh, set: usize, v: usize) -> &[f32] {
    let d = m.uvs[set].dimension as usize;
    m.uvs[set].data.get(v * d..(v + 1) * d).unwrap_or(&[])
}

/// Our vertices with Unity's at the same place: importers may order them differently.
fn pair_up(ours: &Mesh, theirs: &Mesh) -> Vec<(usize, usize)> {
    let cell = |v: f32| (v * 1e4).round() as i64;
    let mut at_place: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (j, p) in theirs.positions.iter().enumerate() {
        at_place.entry(p.map(cell)).or_default().push(j);
    }
    let mut out = Vec::new();
    for (i, p) in ours.positions.iter().enumerate() {
        let mut candidates: Vec<usize> = Vec::new();
        for step in 0..27 {
            let c = [step % 3 - 1, step / 3 % 3 - 1, step / 9 - 1];
            let place = std::array::from_fn(|a| cell(p[a]) + c[a]);
            candidates.extend(at_place.get(&place).into_iter().flatten());
        }
        let difference = |j: usize| {
            10.0 * distance(uv(ours, 0, i), uv(theirs, 0, j))
                + distance(&at(&ours.normals, i), &at(&theirs.normals, j))
                + 0.1 * distance(&at(&ours.tangents, i), &at(&theirs.tangents, j)).min(3.0)
        };
        let best = candidates
            .into_iter()
            .min_by(|a, b| difference(*a).total_cmp(&difference(*b)));
        out.extend(best.map(|j| (i, j)));
    }
    out
}

fn report(what: &str, pairs: &[(usize, usize)], off: impl Fn(usize, usize) -> f32) {
    let mut all: Vec<f32> = pairs.iter().map(|&(i, j)| off(i, j)).collect();
    all.sort_by(f32::total_cmp);
    let q = |p: f32| all[((all.len() - 1) as f32 * p) as usize];
    if q(1.0) < 1e-4 {
        return;
    }
    println!(
        "  {what}: median {} 95% {} 99% {} max {}",
        q(0.5),
        q(0.95),
        q(0.99),
        q(1.0)
    );
}
