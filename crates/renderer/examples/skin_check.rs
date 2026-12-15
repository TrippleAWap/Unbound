//! Compares our rest-pose bone matrices and skinned vertices with what Unity rendered, bit for
//! bit: RefAvatar's `REF_SKIN` dump (`skin.json`, `skin/<i>.bin`).
//!
//! usage: cargo run --release -p renderer --example skin_check -- <package> <prefab path>
//!        <unity ref dir>
//!
//! Per renderer it prints how many bone matrix elements match exactly (and the largest ULP
//! distance), then the same for skinned positions, normals and tangents.

use std::path::Path;

use import::project::Project;
use renderer::math::Mat4;
use renderer::pose::{self, Pose};

fn ulps(a: f32, b: f32) -> u32 {
    let key = |x: f32| {
        let i = x.to_bits() as i32;
        if i < 0 { i32::MIN - i } else { i }
    };
    key(a).abs_diff(key(b))
}

#[derive(Default)]
struct Stat {
    n: usize,
    exact: usize,
    max_ulps: u32,
    max_abs: f32,
}

impl Stat {
    fn add(&mut self, ours: f32, unity: f32) {
        self.n += 1;
        let u = ulps(ours, unity);
        if u == 0 {
            self.exact += 1;
        }
        self.max_ulps = self.max_ulps.max(u);
        self.max_abs = self.max_abs.max((ours - unity).abs());
    }
    fn show(&self) -> String {
        format!(
            "{:>8}/{:<8} exact, max {} ulps, max |d| {:e}",
            self.exact, self.n, self.max_ulps, self.max_abs
        )
    }
}

fn matrix(v: &serde_json::Value) -> Option<Mat4> {
    let a = v.as_array()?;
    // Column-major float bits.
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| f32::from_bits(a[c * 4 + r].as_i64().unwrap() as i32 as u32))
    }))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, unity] = &a[..] else {
        panic!("usage: skin_check <package> <prefab path> <unity ref dir>");
    };
    let unity = Path::new(unity);
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(unity.join("skin.json")).unwrap()).unwrap();
    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let av = import::avatar::load(&mut project, prefab).unwrap();
    let world = Pose::rest(&av).world_matrices(&av);
    let path_of = |mut n: usize| {
        let mut p = av.nodes[n].name.clone();
        while let Some(parent) = av.nodes[n].parent {
            n = parent;
            p = format!("{}/{p}", av.nodes[n].name);
        }
        p
    };

    let (mut bones_all, mut pos_all, mut nrm_all, mut tan_all) = (
        Stat::default(),
        Stat::default(),
        Stat::default(),
        Stat::default(),
    );
    for e in json.as_array().unwrap() {
        let path = e["path"].as_str().unwrap();
        // The avatar root's name differs (Unity's instance is "<name>(Clone)").
        let tail = |p: &str| {
            p.split_once('/')
                .map_or(String::new(), |(_, t)| t.to_string())
        };
        let Some(r) = av
            .renderers
            .iter()
            .find(|r| tail(&path_of(r.node)) == tail(path))
        else {
            println!("{path}: no renderer of ours");
            continue;
        };
        let mut bones = Stat::default();
        for (b, ub) in r.bones.iter().zip(e["bones"].as_array().unwrap()) {
            let (Some(b), Some(m)) = (b, matrix(ub)) else {
                continue;
            };
            for (row, urow) in world[*b].iter().zip(&m) {
                for (x, y) in row.iter().zip(urow) {
                    bones.add(*x, *y);
                    bones_all.add(*x, *y);
                }
            }
        }
        let Some(mesh) = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g)) else {
            continue;
        };
        let d = pose::deform(r, mesh, &world, &r.blend_shape_weights);
        let (mut p, mut nr, mut t) = (Stat::default(), Stat::default(), Stat::default());
        if let (Some(stride), Ok(buf)) = (
            e["stride"].as_u64(),
            std::fs::read(unity.join("skin").join(format!("{}.bin", e["index"]))),
        ) {
            let stride = stride as usize;
            let f = |v: usize, k: usize| {
                let o = v * stride + k * 4;
                f32::from_le_bytes(buf[o..o + 4].try_into().unwrap())
            };
            for v in 0..d.positions.len().min(buf.len() / stride) {
                for k in 0..3 {
                    p.add(d.positions[v][k], f(v, k));
                    pos_all.add(d.positions[v][k], f(v, k));
                    if stride >= 24 && !d.normals.is_empty() {
                        nr.add(d.normals[v][k], f(v, 3 + k));
                        nrm_all.add(d.normals[v][k], f(v, 3 + k));
                    }
                }
                if stride >= 40 && !d.tangents.is_empty() {
                    for k in 0..4 {
                        t.add(d.tangents[v][k], f(v, 6 + k));
                        tan_all.add(d.tangents[v][k], f(v, 6 + k));
                    }
                }
            }
            println!(
                "{path} (stride {stride})\n  bones {}\n  pos   {}\n  nrm   {}\n  tan   {}",
                bones.show(),
                p.show(),
                nr.show(),
                t.show()
            );
        } else {
            println!("{path}: no buffer\n  bones {}", bones.show());
        }
    }
    println!(
        "ALL\n  bones {}\n  pos   {}\n  nrm   {}\n  tan   {}",
        bones_all.show(),
        pos_all.show(),
        nrm_all.show(),
        tan_all.show()
    );
}
