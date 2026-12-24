//! Material values that never change, compiled into a program instead of being read when it runs:
//! what they switch off costs nothing any more. A program names them in lines such as
//! `#pragma unbound_constant _Color 1 0.5 0.5 1`, as its shader sees them.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::reach::{declarations, is_number_type, normalized};

const PRAGMA: &str = "#pragma unbound_constant ";
const COMPONENTS: usize = 4;

/// The line that makes `name` a constant. `None` for a value that can't be written.
pub fn constant_line(name: &str, value: &[f32]) -> Option<String> {
    let is_plain = (1..=COMPONENTS).contains(&value.len()) && value.iter().all(|v| v.is_finite());
    let value: String = value.iter().map(|v| format!(" {v:?}")).collect();
    is_plain.then(|| format!("{PRAGMA}{name}{value}\n"))
}

/// What the lines of `source` name.
pub(crate) fn constants_in(source: &str) -> HashMap<&str, Vec<&str>> {
    let lines = source.lines().filter_map(|l| l.trim().strip_prefix(PRAGMA));
    let named = lines.filter_map(|l| {
        let mut words = l.split_ascii_whitespace();
        Some((words.next()?, words.collect()))
    });
    named.collect()
}

/// The preprocessed program `text` with its variables that `constants` names as constants.
/// Variables whose declaration isn't a plain one stay: the material still has their values.
pub(crate) fn with_constants(text: &str, constants: &HashMap<&str, Vec<&str>>) -> String {
    let text = normalized(text);
    let Some(declarations) = declarations(&text) else {
        return text;
    };
    let mut out = String::with_capacity(text.len());
    // The lines themselves would tell programs apart that don't use what they name.
    let is_code = |d: &&str| !d.trim_start().starts_with(PRAGMA);
    for declaration in declarations.into_iter().filter(is_code) {
        out.push_str(&declare(declaration, constants));
    }
    out
}

fn declare<'a>(declaration: &'a str, constants: &HashMap<&str, Vec<&str>>) -> Cow<'a, str> {
    if !declaration.trim_start().starts_with("cbuffer ") {
        return split(declaration, constants).map_or(declaration.into(), |d| d.concat().into());
    }
    let (Some(open), Some(close)) = (declaration.find('{'), declaration.rfind('}')) else {
        return declaration.into();
    };
    let mut members = String::new();
    let mut fixed = String::new();
    for member in declaration[open + 1..close].split_inclusive(';') {
        match split(member, constants) {
            Some([variables, now_constant]) => {
                members.push_str(&variables);
                fixed.push_str(&now_constant);
            }
            None => members.push_str(member),
        }
    }
    if fixed.is_empty() {
        return declaration.into();
    }
    if members.trim().is_empty() {
        return fixed.into();
    }
    let (head, tail) = (&declaration[..=open], &declaration[close..]);
    format!("{head}{members}{tail} {fixed}").into()
}

/// Declares a declaration's variables that stay and those that become constants apart. `None` if
/// all stay.
fn split(declaration: &str, constants: &HashMap<&str, Vec<&str>>) -> Option<[String; 2]> {
    let plain = declaration.trim().strip_suffix(';')?.trim();
    let plain = plain.strip_prefix("uniform ").unwrap_or(plain);
    let (kind, names) = plain.split_once(' ')?;
    let size = components(kind)?;
    let names: Vec<&str> = names.split(',').map(str::trim).collect();
    let is_name = |n: &&str| n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !names.iter().all(is_name) {
        return None;
    }
    let value = |name: &str| constants.get(name).filter(|v| v.len() >= size);
    if !names.iter().any(|n| value(n).is_some()) {
        return None;
    }
    let mut out = [String::new(), String::new()];
    for name in names {
        match value(name) {
            Some(v) => {
                let v = v[..size].join(", ");
                // Not `const`: programs may write to their own copy of a variable.
                out[1].push_str(&format!("static {kind} {name} = {kind}({v}); "));
            }
            None => out[0].push_str(&format!("{kind} {name}; ")),
        }
    }
    Some(out)
}

/// How many numbers a scalar or vector type has.
fn components(kind: &str) -> Option<usize> {
    let size = kind.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let is_vector = is_number_type(kind) && !size.contains('x');
    match size {
        "" if is_vector => Some(1),
        _ if is_vector => size.parse().ok().filter(|n| (1..=COMPONENTS).contains(n)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_variables_become_constants() {
        let lines: String = [
            constant_line("_Color", &[1.0, 0.5, 0.25, 1.0]),
            constant_line("_Cutoff", &[1e-7]),
            constant_line("_Steps", &[3.0]),
            constant_line("_Wide", &[2.0]),
            constant_line("_Broken", &[f32::NAN]),
        ]
        .into_iter()
        .flatten()
        .collect();
        let constants = constants_in(&lines);
        assert_eq!(constants.len(), 4);
        let program = "#line 3\nuniform float3 _Color;\nfloat _Cutoff, _Other;\nfloat4 _Wide;\n\
            Texture2D _Tex;\ncbuffer Some : register(b2) { int _Steps; float _Left[2]; }\n\
            cbuffer All { half _Cutoff; };\nfloat f(float _Cutoff) { float _Steps; return _Cutoff; }\n";
        let out = with_constants(program, &constants);
        for part in [
            "static float3 _Color = float3(1.0, 0.5, 0.25);",
            "float _Other; static float _Cutoff = float(1e-7);",
            "float4 _Wide;",
            "cbuffer Some : register(b2) { float _Left[2]; } static int _Steps = int(3.0);",
            "static half _Cutoff = half(1e-7);",
            "float f(float _Cutoff) { float _Steps; return _Cutoff; }",
        ] {
            assert!(out.contains(part), "{part}: {out}");
        }
        assert!(!out.contains("cbuffer All"));
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_writes_to_a_constant_compiles_without_what_it_switches_off() {
        use crate::d3d::{COMPILE_BACKWARDS_COMPATIBILITY, IncludePaths, compile};
        use crate::dxbc::Dxbc;

        let program = "float _Glow; float4 _Color; Texture2D _Tex; SamplerState sampler_Tex;\n\
            float4 frag(float2 uv : TEXCOORD0) : SV_Target {\n\
            _Color.a *= 0.5; if (_Glow > 0) _Color += _Tex.Sample(sampler_Tex, uv); return _Color; }";
        let textures = |glow: f32| -> Vec<String> {
            let lines = [
                constant_line("_Glow", &[glow]),
                constant_line("_Color", &[1.0; 4]),
            ];
            let lines: String = lines.into_iter().flatten().collect();
            let compiled = compile(
                &with_constants(program, &constants_in(&lines)),
                "test.hlsl",
                &[],
                &IncludePaths::default(),
                "frag",
                "ps_5_0",
                COMPILE_BACKWARDS_COMPATIBILITY,
            );
            let dxbc = compiled.unwrap().dxbc;
            let reflection = Dxbc::parse(&dxbc).unwrap().reflection().unwrap();
            assert!(reflection.cbuffers.is_empty());
            reflection.textures().map(str::to_string).collect()
        };
        assert!(textures(0.0).is_empty());
        assert!(textures(1.0).contains(&"_Tex".to_string()));
    }
}
