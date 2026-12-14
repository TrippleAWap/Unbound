//! Writes the Phase 1 slice avatar.
//!
//! `build-slice <out.vrca> [--name NAME] [--no-test-marker] [--no-pipeline] [--no-descriptor] [--no-animator] [--material none|builtin-extra|inline-standard|inline-no-shader]`

use builder::slice::{SliceMaterial, SliceOptions, build_slice};
use builder::typetrees::TypeTrees;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args
        .next()
        .expect("usage: build-slice <out.vrca> [--name NAME] [--no-test-marker] [--no-pipeline] [--no-descriptor] [--no-animator] [--material none|builtin-extra|inline-standard|inline-no-shader]");
    let mut opts = SliceOptions::default();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--name" => opts.name = args.next().expect("--name value"),
            "--no-test-marker" => opts.test_marker = false,
            "--no-pipeline" => opts.pipeline_manager = false,
            "--no-descriptor" => opts.descriptor = false,
            "--no-animator" => opts.animator = false,
            "--material" => {
                opts.material = match args.next().expect("--material value").as_str() {
                    "none" => SliceMaterial::None,
                    "builtin-extra" => SliceMaterial::BuiltinExtra,
                    "inline-standard" => SliceMaterial::InlineStandard,
                    "inline-no-shader" => SliceMaterial::InlineNoShader,
                    m => panic!("unknown material {m}"),
                }
            }
            _ => panic!("unknown arg {a}"),
        }
    }
    let trees = TypeTrees::unity_2022_3_22f1();
    let bytes = build_slice(&trees, &opts).unwrap_or_else(|e| panic!("build failed: {e}"));
    std::fs::write(&out, &bytes).expect("write");
    println!("wrote {out} ({} bytes)", bytes.len());
}
