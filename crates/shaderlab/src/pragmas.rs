//! `#pragma` directives of a program's text (entry points, target, keyword sets). Scanned
//! textually after removing comments, like Unity's ShaderLab pre-pass. As Unity documents, those
//! inside `#if` count when the condition, worked out from the program's own `#define`s and the
//! platform's, is met.

use crate::conditions::Conditions;

/// How a keyword set is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetKind {
    /// `multi_compile*`: every keyword is always compiled.
    MultiCompile,
    /// `shader_feature*`: only keywords materials use are compiled.
    ShaderFeature,
    /// `dynamic_branch*`: no variants.
    DynamicBranch,
}

/// One keyword set, e.g. `#pragma multi_compile _ FOO BAR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeywordSet {
    /// Declaration kind.
    pub kind: SetKind,
    /// `_local` suffix.
    pub local: bool,
    /// Stage suffix (`vertex`, `fragment`, ...), if any.
    pub stage: Option<String>,
    /// Keywords; `""` stands for "none" (`_` or `__`). A one-keyword `shader_feature` gets an
    /// implicit `""` first, as in Unity.
    pub keywords: Vec<String>,
    /// Position among all keyword directives (user and built-in sets) of the program.
    pub position: usize,
}

/// A built-in shorthand set, e.g. `#pragma multi_compile_fwdbase nolightmap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinSet {
    /// Directive, e.g. `multi_compile_fwdbase`.
    pub name: String,
    /// Options after it (`nolightmap`, `noshadowmask`, ...).
    pub options: Vec<String>,
    /// Position among all keyword directives (user and built-in sets) of the program.
    pub position: usize,
}

/// The pragmas of one program.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pragmas {
    /// `#pragma vertex`.
    pub vertex: Option<String>,
    /// `#pragma fragment`.
    pub fragment: Option<String>,
    /// `#pragma geometry`.
    pub geometry: Option<String>,
    /// `#pragma hull`.
    pub hull: Option<String>,
    /// `#pragma domain`.
    pub domain: Option<String>,
    /// `#pragma surface` (surface shaders; not supported by the compiler yet).
    pub surface: Option<String>,
    /// `#pragma target` × 10 as written (`None` = default).
    pub target: Option<u32>,
    /// Keyword sets in declaration order.
    pub keyword_sets: Vec<KeywordSet>,
    /// Built-in shorthand sets (`multi_compile_instancing`, `multi_compile_fwdbase`, ...).
    pub builtin_sets: Vec<BuiltinSet>,
    /// `#pragma skip_variants`: keywords whose variants are not compiled.
    pub skip_variants: Vec<String>,
    /// `#pragma only_renderers`.
    pub only_renderers: Vec<String>,
    /// `#pragma exclude_renderers`.
    pub exclude_renderers: Vec<String>,
    /// Other pragmas, verbatim after `#pragma`.
    pub other: Vec<String>,
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("//") {
            rest = &r[r.find('\n').unwrap_or(r.len())..];
        } else if let Some(r) = rest.strip_prefix("/*") {
            let end = r.find("*/").map_or(r.len(), |i| i + 2);
            out.extend(r[..end].chars().filter(|&c| c == '\n'));
            rest = &r[end..];
        } else {
            let c = rest.chars().next().expect("non-empty");
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Joins backslash-continued lines.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for l in text.lines() {
        if let Some(head) = l.strip_suffix('\\') {
            cur.push_str(head);
            cur.push(' ');
        } else {
            cur.push_str(l);
            lines.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

const STAGES: &[&str] = &[
    "vertex",
    "fragment",
    "geometry",
    "hull",
    "domain",
    "raytracing",
];

fn parse_set(directive: &str, args: &[&str], position: usize) -> Option<KeywordSet> {
    let (kind, mut rest) = [
        ("multi_compile", SetKind::MultiCompile),
        ("shader_feature", SetKind::ShaderFeature),
        ("dynamic_branch", SetKind::DynamicBranch),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| directive.strip_prefix(prefix).map(|r| (kind, r)))?;
    let mut local = false;
    if let Some(r) = rest.strip_prefix("_local") {
        local = true;
        rest = r;
    }
    let stage = match rest.strip_prefix('_') {
        Some(s) if STAGES.contains(&s) => Some(s.to_string()),
        None if rest.is_empty() => None,
        _ => return None,
    };
    let mut keywords: Vec<String> = args
        .iter()
        .map(|k| {
            if k.chars().all(|c| c == '_') {
                String::new()
            } else {
                k.to_string()
            }
        })
        .collect();
    if kind != SetKind::MultiCompile && keywords.len() == 1 {
        keywords.insert(0, String::new());
    }
    Some(KeywordSet {
        kind,
        local,
        stage,
        keywords,
        position,
    })
}

/// Reads the pragmas of a program's text. `platform`: what is defined before its first line.
pub fn parse(text: &str, platform: &[(String, String)]) -> Pragmas {
    let mut conditions = Conditions::new(platform);
    let mut p = Pragmas::default();
    for line in logical_lines(&strip_comments(text)) {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix('#') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("pragma") else {
            conditions.directive(rest);
            continue;
        };
        if !conditions.active() {
            continue;
        }
        let words: Vec<&str> = rest.split_whitespace().collect();
        let Some((&directive, args)) = words.split_first() else {
            continue;
        };
        let first = args.first().map(|s| s.to_string());
        match directive {
            "vertex" => p.vertex = first,
            "fragment" => p.fragment = first,
            "geometry" => p.geometry = first,
            "hull" => p.hull = first,
            "domain" => p.domain = first,
            "surface" => p.surface = first,
            "target" => {
                p.target = first
                    .as_deref()
                    .and_then(|t| t.parse::<f32>().ok())
                    .map(|t| (t * 10.0).round() as u32);
            }
            "skip_variants" => p.skip_variants.extend(args.iter().map(|s| s.to_string())),
            "only_renderers" => p.only_renderers.extend(args.iter().map(|s| s.to_string())),
            "exclude_renderers" => p
                .exclude_renderers
                .extend(args.iter().map(|s| s.to_string())),
            d => {
                let position = p.keyword_sets.len() + p.builtin_sets.len();
                match parse_set(d, args, position) {
                    Some(set) => p.keyword_sets.push(set),
                    None if d.starts_with("multi_compile_") => p.builtin_sets.push(BuiltinSet {
                        name: d.to_string(),
                        options: args.iter().map(|s| s.to_string()).collect(),
                        position,
                    }),
                    None => p.other.push(rest.trim().to_string()),
                }
            }
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_entry_points_target_and_sets() {
        let p = parse(
            "#pragma vertex vert\n  #  pragma fragment frag // x\n#pragma target 3.0\n\
             /* #pragma geometry g */\n#pragma multi_compile _ FOO BAR\n\
             #pragma shader_feature_local_fragment _EMISSION\n#pragma multi_compile_instancing\n\
             #pragma multi_compile __ \\\n  BAZ\n#pragma exclude_renderers gles\n\
             #pragma skip_variants FOG_EXP INSTANCING_ON\n",
            &[],
        );
        assert_eq!(p.vertex.as_deref(), Some("vert"));
        assert_eq!(p.fragment.as_deref(), Some("frag"));
        assert_eq!(p.geometry, None);
        assert_eq!(p.target, Some(30));
        assert_eq!(p.keyword_sets.len(), 3);
        assert_eq!(p.keyword_sets[0].keywords, ["", "FOO", "BAR"]);
        assert_eq!(p.keyword_sets[1].kind, SetKind::ShaderFeature);
        assert!(p.keyword_sets[1].local);
        assert_eq!(p.keyword_sets[1].stage.as_deref(), Some("fragment"));
        assert_eq!(p.keyword_sets[1].keywords, ["", "_EMISSION"]);
        assert_eq!(p.keyword_sets[2].keywords, ["", "BAZ"]);
        assert_eq!(p.builtin_sets[0].name, "multi_compile_instancing");
        assert_eq!(p.builtin_sets[0].position, 2);
        assert_eq!(p.keyword_sets[2].position, 3);
        assert_eq!(p.exclude_renderers, ["gles"]);
        assert_eq!(p.skip_variants, ["FOG_EXP", "INSTANCING_ON"]);
    }

    #[test]
    fn only_pragmas_whose_condition_is_met_count() {
        let p = parse(
            "#define BUILT_IN 1\n#define PIPE BUILT_IN\n\
             #if PIPE == 2\n#pragma multi_compile _ URP\n#elif PIPE == BUILT_IN\n\
             #pragma multi_compile _ BIRP\n#if UNITY_VERSION >= 600000\n\
             #pragma multi_compile _ UNITY_6\n#else\n#pragma multi_compile _ UNITY_2022\n\
             #endif\n#else\n#pragma multi_compile _ NONE\n#endif\n\
             #ifndef WORLD\n#pragma skip_variants LIGHTMAP_ON\n#endif\n",
            &[("UNITY_VERSION".into(), "202203".into())],
        );
        let sets: Vec<_> = p.keyword_sets.iter().map(|s| &s.keywords[1]).collect();
        assert_eq!(sets, ["BIRP", "UNITY_2022"]);
        assert_eq!(p.skip_variants, ["LIGHTMAP_ON"]);
    }
}
