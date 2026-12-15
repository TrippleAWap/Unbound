//! Compares our humanoid solver with Unity's: poses the rig with the muscle values Unity's
//! `HumanPoseHandler.SetHumanPose` used (from `tools/unity-ref` RefAvatar's `humanoid.json`) and
//! reports how far each human bone's local rotation and the hips' position are from Unity's.
//! The "clip" group samples RefAvatar's clips (`AnimationMode.SampleAnimationClip`, no root
//! motion, no foot IK) with our clip sampler; the "ik" group the same clips with foot IK on
//! (`clips_ik`). The "set" group is RefAvatar.Humanoid's `humanoid-fit.json` (random
//! `SetHumanPose` cases); `PER_BONE=1` prints each bone's error and exact matches.
//!
//! usage: cargo run --release -p renderer --example humanoid_check -- <package> <prefab path>
//!        <humanoid.json>

use std::path::Path;

use import::clip::Clip;
use import::humanoid::{BONE_NAMES, Humanoid, muscle_target};
use import::project::Project;
use renderer::animate::{self, AnimState, Bindings, Prop, Sample};

/// Group, label, muscles by `muscle_names` index, body position, body rotation, Unity's nodes.
type Case<'a> = (
    &'a str,
    String,
    Vec<f32>,
    Vec<f32>,
    Vec<f32>,
    &'a serde_json::Value,
);

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [pkg, prefab, json] = &a[..] else {
        panic!("usage: humanoid_check <package> <prefab path> <humanoid.json>");
    };
    let mut project = Project::open_unitypackage(Path::new(pkg)).unwrap();
    let av = import::avatar::load(&mut project, prefab).unwrap();
    let h = Humanoid::load(
        &mut project,
        av.animator_avatar.as_ref().expect("no avatar"),
    )
    .unwrap();
    let mut b = Bindings::new(&av);
    b.set_humanoid(&av, &h);
    let node_of: std::collections::HashMap<&str, usize> = b
        .paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    let bone_nodes: Vec<(usize, usize)> = h
        .bones
        .iter()
        .enumerate()
        .filter_map(|(i, bn)| Some((i, *node_of.get(bn.as_ref()?.path.as_str())?)))
        .collect();

    let j: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(json).unwrap()).unwrap();
    let names: Vec<&str> = j["muscle_names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let unmapped: Vec<&&str> = names
        .iter()
        .filter(|n| muscle_target(n).is_none())
        .collect();
    println!(
        "muscles: {} ({} unmapped: {unmapped:?})",
        names.len(),
        unmapped.len()
    );
    let f = |v: &serde_json::Value| v.as_f64().unwrap() as f32;
    let fv = |v: &serde_json::Value| -> Vec<f32> { v.as_array().unwrap().iter().map(f).collect() };
    let mut cases: Vec<Case> = Vec::new();
    for (pi, pose) in j["poses"].as_array().into_iter().flatten().enumerate() {
        cases.push((
            "random",
            format!("pose {pi}"),
            fv(&pose["muscles"]),
            fv(&pose["body_position"]),
            fv(&pose["body_rotation"]),
            &pose["nodes"],
        ));
    }
    for pose in j["muscle_poses"].as_array().into_iter().flatten() {
        let m = pose["muscle"].as_i64().unwrap();
        let v = f(&pose["value"]);
        let mut ms = vec![0.0; names.len()];
        let label = if m >= 0 {
            ms[m as usize] = v;
            format!("{} {v}", names[m as usize])
        } else {
            "zero".to_string()
        };
        cases.push((
            "muscle",
            label,
            ms,
            vec![0.0, 1.0, 0.0],
            vec![0.0, 0.0, 0.0, 1.0],
            &pose["nodes"],
        ));
    }
    for pose in j["body_poses"].as_array().into_iter().flatten() {
        if pose.get("nodes").is_none() {
            continue;
        }
        let bp = fv(&pose["body_position"]);
        let br = fv(&pose["body_rotation"]);
        cases.push((
            "body",
            format!("body {bp:?} {br:?}"),
            vec![0.0; names.len()],
            bp,
            br,
            &pose["nodes"],
        ));
    }
    // RefAvatar.Humanoid's humanoid-fit.json: many random SetHumanPose cases.
    for pose in j["set"].as_array().into_iter().flatten() {
        cases.push((
            "set",
            format!("set {}", cases.len()),
            fv(&pose["muscles"]),
            fv(&pose["body_position"]),
            fv(&pose["body_rotation"]),
            &pose["nodes"],
        ));
    }
    let rest = AnimState::rest(&av);
    let mut states: Vec<(&str, String, AnimState, &serde_json::Value)> = Vec::new();
    for (group, label, muscles, bp, br, nodes) in &cases {
        let mut s = Sample::default();
        for (m, v) in names.iter().zip(muscles) {
            if let Some((bone, axis)) = muscle_target(m) {
                s.floats.insert(Prop::Muscle(bone, axis as u8), *v);
            }
        }
        for (k, v) in bp.iter().enumerate().take(3) {
            s.floats.insert(Prop::RootT(k as u8), *v);
        }
        s.rotations.insert(None, [br[0], br[1], br[2], br[3]]);
        let mut st = rest.clone();
        animate::write(&b, &s, &mut st);
        states.push((group, label.clone(), st, nodes));
    }
    for c in j["clips"].as_array().into_iter().flatten() {
        let path = c["path"].as_str().unwrap();
        let t = f(&c["time"]);
        let Some(guid) = project
            .assets
            .iter()
            .find(|(_, a)| a.path == path)
            .map(|(g, _)| g.clone())
        else {
            continue;
        };
        let clip = Clip::load(&mut project, &guid).unwrap();
        let mut st = rest.clone();
        animate::apply(&b, &clip, t, &mut st);
        states.push(("clip", format!("{} @{t:.2}", clip.name), st, &c["nodes"]));
    }
    // The same clips with foot IK on (RefAvatar's PlayableGraph with `SetApplyFootIK`).
    for c in j["clips_ik"].as_array().into_iter().flatten() {
        if !c["ik"].as_bool().unwrap_or(false) {
            continue;
        }
        let path = c["path"].as_str().unwrap();
        let t = f(&c["time"]);
        let Some(guid) = project.guid_of(path).map(str::to_string) else {
            continue;
        };
        let clip = Clip::load(&mut project, &guid).unwrap();
        let mut s = Sample::default();
        animate::sample(&b, &clip, clip.local_time(t), &mut s);
        s.floats.insert(Prop::FootIk, 1.0);
        let mut st = rest.clone();
        animate::write(&b, &s, &mut st);
        states.push(("ik", format!("{} @{t:.2}", clip.name), st, &c["nodes"]));
    }
    let mut groups: std::collections::BTreeMap<&str, (f32, f32, f32, usize)> = Default::default();
    // Per group and bone: summed and max angle, exact rotations, count.
    let mut per_bone: std::collections::BTreeMap<(&str, usize), (f32, f32, usize, usize)> =
        Default::default();
    let mut worst: Vec<(f32, String)> = Vec::new();
    let mut worst_pos: Vec<(f32, String)> = Vec::new();
    for (group, label, st, nodes) in &states {
        let g = groups.entry(group).or_insert((0.0, 0.0, 0.0, 0));
        for &(bone, n) in &bone_nodes {
            let Some(u) = nodes.get(&b.paths[n]).and_then(|v| v.as_array()) else {
                continue;
            };
            let uq = [f(&u[3]), f(&u[4]), f(&u[5]), f(&u[6])];
            // In f64, from the vector part: 2·acos of an f32 dot can't resolve below 0.056°.
            let (a, q) = (uq.map(f64::from), st.pose.rotation[n].map(f64::from));
            let d = [
                a[3] * q[0] - a[0] * q[3] - a[1] * q[2] + a[2] * q[1],
                a[3] * q[1] - a[1] * q[3] - a[2] * q[0] + a[0] * q[2],
                a[3] * q[2] - a[2] * q[3] - a[0] * q[1] + a[1] * q[0],
                a[3] * q[3] + a[0] * q[0] + a[1] * q[1] + a[2] * q[2],
            ];
            let v = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let ang = (2.0 * v.atan2(d[3].abs())).to_degrees() as f32;
            g.0 += ang;
            g.1 = g.1.max(ang);
            g.3 += 1;
            let pb = per_bone.entry((group, bone)).or_default();
            pb.0 += ang;
            pb.1 = pb.1.max(ang);
            let q = st.pose.rotation[n];
            pb.2 += usize::from(q == uq || q == uq.map(|x| -x));
            pb.3 += 1;
            worst.push((ang, format!("{label}: {}", BONE_NAMES[bone])));
            if bone == 0 {
                let up = [f(&u[0]), f(&u[1]), f(&u[2])];
                let p = st.pose.position[n];
                let dist = ((0..3).map(|k| (p[k] - up[k]).powi(2)).sum::<f32>()).sqrt();
                g.2 = g.2.max(dist);
                worst_pos.push((dist, label.clone()));
            }
        }
    }
    for (g, (sum, max, pos, n)) in &groups {
        println!(
            "{g}: mean bone rotation error {:.6}°, max {max:.6}°, max hips position error {:.2} mm",
            sum / (*n).max(1) as f32,
            pos * 1000.0
        );
    }
    if std::env::var("PER_BONE").is_ok() {
        for ((g, bone), (sum, max, exact, n)) in &per_bone {
            println!(
                "{g:7} {:16} mean {:.4}° max {max:.4}° exact {exact}/{n}",
                BONE_NAMES[*bone],
                sum / (*n).max(1) as f32
            );
        }
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    worst_pos.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("worst rotations: {:?}", &worst[..worst.len().min(8)]);
    println!(
        "worst hips positions: {:?}",
        &worst_pos[..worst_pos.len().min(5)]
    );
}
