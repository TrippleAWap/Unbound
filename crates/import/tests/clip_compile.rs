//! Clips compiled and played as Unity 2022.3 does, against what its runtime played
//! (`tools/unity-ref` `RefClipRules.Run`, clip-weighted: `<clip>.anim` as the editor saved it
//! and `<clip>.tsv` with the runtime values through an `AnimationClipPlayable`).
//!
//! Each clip has a weighted `c.x` merged with a plain every-frame `c.y` (one Vector3 curve), an
//! every-frame `d.x` of its own (dense in a low-quality clip), a constant scale `e`, and a
//! weighted rotation `r`. The `lone` clips weight only their first keys' in tangents: no
//! weighted segment, so the editor compiles an empty curve and drops it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use import::clip::{Clip, Compiled, Curve};
use import::project::Project;
use import::unitypackage::PackageAsset;

fn dir() -> PathBuf {
    std::env::var_os("CLIP_COMPILE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/unity-ref/clip-weighted"),
        PathBuf::from,
    )
}

fn load(anim: &Path) -> Clip {
    let guid = "0123456789abcdef0123456789abcdef".to_string();
    let mut assets = BTreeMap::new();
    assets.insert(
        guid.clone(),
        PackageAsset {
            path: format!("Assets/{}", anim.file_name().unwrap().to_string_lossy()),
            data: Some(std::fs::read(anim).unwrap().into()),
            meta: None,
        },
    );
    Clip::load(&mut Project::from_assets(assets), &guid).unwrap()
}

fn find<'a, const N: usize>(list: &'a [(String, Curve<N>)], path: &str) -> Option<&'a Curve<N>> {
    list.iter().find(|c| c.0 == path).map(|c| &c.1)
}

fn norm(q: [f32; 4]) -> [f32; 4] {
    let d = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    let s = 1.0 / d.sqrt();
    q.map(|x| x * s)
}

#[test]
fn compiled_clips_play_as_unity() {
    let dir = dir();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "anim"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for anim in files {
        let clip = load(&anim);
        let name = anim.file_name().unwrap().to_string_lossy().into_owned();
        let lq = name.contains("-lq");
        let c = find(&clip.positions, "c").unwrap();
        let d = find(&clip.positions, "d").unwrap();
        let e = find(&clip.scales, "e").unwrap();
        let r = find(&clip.rotations, "r");
        assert_eq!(c.compiled, Compiled::Streamed, "{name}");
        let dense = if lq {
            Compiled::Dense
        } else {
            Compiled::Streamed
        };
        assert_eq!(d.compiled, dense, "{name}");
        assert_eq!(e.compiled, Compiled::Constant, "{name}");
        assert_eq!(r.is_none(), name.contains("lone"), "{name}");
        let tsv = std::fs::read_to_string(anim.with_extension("tsv")).unwrap();
        let rows: Vec<Vec<f32>> = tsv
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| l.split('\t').map(|x| x.parse().unwrap()).collect())
            .collect();
        for v in &rows {
            let t = clip.local_time(v[0]);
            let at = format!("{name} t={}", v[0]);
            assert_eq!(clip.eval(c, t)[..2], v[2..4], "c {at}");
            assert_eq!(clip.eval(d, t)[0], v[4], "d {at}");
            assert_eq!(clip.eval(e, t)[0], v[5], "e {at}");
            match r {
                // The curve itself is exact; the runtime's quaternion normalization
                // (somewhere on its pose path, not found yet) differs by up to 2 ULPs.
                Some(r) => {
                    let q = norm(clip.eval(r, t));
                    for i in 0..4 {
                        assert!(
                            (q[i] - v[6 + i]).abs() <= 2.4e-7,
                            "r {at}: {q:?} vs {:?}",
                            &v[6..]
                        );
                    }
                }
                // Dropped: the Transform keeps whatever it had.
                None => assert_eq!(v[6..], rows[0][6..], "r {at}"),
            }
        }
    }
}
