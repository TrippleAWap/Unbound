//! Dev tool: compiles one pass variant of a shader and prints its vertex inputs, constant
//! buffers and resource bindings.
//!
//! usage: cargo run --release -p renderer --example reflect -- <file.shader> <cg-includes>
//!        [pass index] [KEYWORD...]

use std::path::Path;

use renderer::shaders::{ShaderCompiler, ShaderSource, passes};
use shader_compiler::unity::{Environment, Program};

fn dump(name: &str, p: &Program) {
    println!("== {name}: {} bytes", p.unstripped.len());
    for i in &p.inputs {
        println!(
            "  input {}{} reg {} mask {:#x}",
            i.semantic, i.semantic_index, i.register, i.mask
        );
    }
    for b in &p.reflection.bindings {
        println!(
            "  bind {:<36} type {} dim {} slot {} count {}",
            b.name, b.input_type, b.dimension, b.bind_point, b.bind_count
        );
    }
    for cb in &p.reflection.cbuffers {
        let used: Vec<_> = cb.variables.iter().filter(|v| v.used()).collect();
        println!(
            "  cbuffer {} size {} ({} used vars)",
            cb.name,
            cb.size,
            used.len()
        );
        for v in used.iter().take(400) {
            println!(
                "    {:<40} off {:>5} size {:>4} class {} base {} {}x{} n{}",
                v.name,
                v.offset,
                v.size,
                v.ty.class,
                v.ty.base,
                v.ty.rows,
                v.ty.columns,
                v.ty.elements
            );
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("shader file");
    let includes = args.next().expect("cg includes");
    let pass: usize = args.next().map_or(0, |p| p.parse().expect("pass index"));
    let keywords: Vec<String> = args.collect();
    let text = std::fs::read_to_string(&file).unwrap();
    let src = ShaderSource::parse(
        &text,
        Path::new(&file).parent().unwrap(),
        &Default::default(),
    )
    .unwrap();
    for (i, _, mode) in passes(src.subshader().unwrap()) {
        println!("pass {i}: {mode:?}");
    }
    let c = ShaderCompiler {
        env: Environment {
            cg_includes: includes.into(),
            project_root: None,
            linear: true,
        },
        cache_dir: "target/shader-cache".into(),
    };
    let t = std::time::Instant::now();
    let v = c.pass_variant(&src, pass, &[], &keywords).unwrap();
    println!("compiled in {:.1?}; keywords {:?}", t.elapsed(), v.keywords);
    println!("state {}", v.state);
    dump("vertex", &v.vertex);
    dump("fragment", &v.fragment);
}
