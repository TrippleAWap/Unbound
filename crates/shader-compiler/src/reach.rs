//! The part of a preprocessed program that decides what it compiles to: keywords change functions
//! and constants that many variants never use, and those variants needn't be compiled again.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A top-level declaration, which the compiler ignores unless something names it.
struct Item<'a> {
    text: Cow<'a, str>,
    /// Empty: always counts.
    names: Vec<&'a str>,
}

/// What a constant buffer's name is to the variables outside of any: they share one, whose layout
/// covers all of them as soon as one is used.
const LOOSE_VARIABLES: &str = "$Globals";

/// `text` without `#line`s, extra whitespace, branches that never run and the locals, functions, structs
/// and static variables that `entry` doesn't lead to.
pub(crate) fn reachable(text: &str, entry: &str) -> String {
    let text = normalized(text);
    let Some(declarations) = declarations(&text) else {
        return text;
    };
    let items: Vec<Item<'_>> = declarations.into_iter().map(item).collect();
    let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        for name in &item.names {
            named.entry(name).or_default().push(i);
        }
    }
    let mut kept: Vec<bool> = items.iter().map(|i| i.names.is_empty()).collect();
    let mut unread: Vec<usize> = (0..items.len()).filter(|&i| kept[i]).collect();
    let mut wanted = vec![entry];
    let mut seen = HashSet::new();
    loop {
        while let Some(word) = wanted.pop() {
            for &i in named.get(word).into_iter().flatten() {
                if !kept[i] {
                    kept[i] = true;
                    unread.push(i);
                }
            }
        }
        let Some(i) = unread.pop() else { break };
        if items[i].names.last() == Some(&LOOSE_VARIABLES) {
            wanted.push(LOOSE_VARIABLES);
        }
        wanted.extend(words(&items[i].text).filter(|w| seen.insert(*w)));
    }
    let kept = items.iter().zip(&kept).filter(|(_, kept)| **kept);
    kept.map(|(i, _)| &*i.text).collect()
}

/// `text` without `#line`s and extra whitespace.
pub(crate) fn normalized(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.trim_end_matches('\0').lines() {
        let line = line.trim();
        if let Some(directive) = line.strip_prefix('#') {
            if !directive.trim_start().starts_with("line") {
                out.push('\n');
                out.push_str(line);
                out.push('\n');
            }
            continue;
        }
        for word in line.split_ascii_whitespace() {
            out.push_str(word);
            out.push(' ');
        }
    }
    out
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.starts_with(|c: char| !c.is_ascii_digit()))
}

/// Splits a [`normalized`] program into its top-level declarations and the directives between
/// them; `None` when its brackets don't match.
pub(crate) fn declarations(text: &str) -> Option<Vec<&str>> {
    let bytes = text.as_bytes();
    let mut all = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' if depth == 0 && text[start..at].trim().is_empty() => {
                // A directive that is not about lines, on a line of its own.
                let end = text[at + 1..].find('\n')? + at + 2;
                all.push(&text[start..end]);
                start = end;
                at = end;
                continue;
            }
            b'"' => at += text[at + 1..].find('"')? + 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' => depth = depth.checked_sub(1)?,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && ends_with_its_body(&text[start..at]) {
                    all.push(&text[start..=at]);
                    start = at + 1;
                }
            }
            b';' if depth == 0 => {
                all.push(&text[start..=at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    (depth == 0 && text[start..].trim().is_empty()).then_some(all)
}

/// Unlike a struct or an initializer, which a `;` follows.
fn ends_with_its_body(text: &str) -> bool {
    let first = words(text).next().unwrap_or_default();
    matches!(first, "cbuffer" | "tbuffer") || function_name(text).is_some()
}

fn item(text: &str) -> Item<'_> {
    if text.trim_start().starts_with('#') {
        return Item {
            text: text.into(),
            names: Vec::new(),
        };
    }
    let is_function = function_name(text).is_some();
    Item {
        text: if is_function {
            without_unused_locals(without_dead_branches(text)).into()
        } else {
            text.into()
        },
        names: names_of(text).unwrap_or_default(),
    }
}

/// Empties the blocks of `if`s that numbers alone decide, as in shaders whose material was locked.
fn without_dead_branches(function: &str) -> String {
    let mut out = String::with_capacity(function.len());
    let mut rest = function;
    while let Some(at) = find_word(rest, "if") {
        let decided = condition_and_block(&rest[at..])
            .and_then(|(condition, block)| Some((constant(condition)? != 0.0, block)));
        let Some((is_taken, block)) = decided else {
            out.push_str(&rest[..at + 2]);
            rest = &rest[at + 2..];
            continue;
        };
        out.push_str(&rest[..at]);
        rest = &rest[at + block.end..];
        if is_taken {
            out.push_str("if (1) ");
            let taken = &function[function.len() - rest.len() - block.len()..][..block.len()];
            out.push_str(&without_dead_branches(taken));
            rest = after_else(rest);
        } else {
            out.push_str("if (0) {}");
        }
    }
    out.push_str(rest);
    out
}

/// `rest` without the `else` blocks it starts with.
fn after_else(mut rest: &str) -> &str {
    while let Some(other) = rest.trim_start().strip_prefix("else ") {
        let other = other.trim_start();
        if other.starts_with('{') {
            return bracketed(other).map_or(rest, |block| &other[block.len()..]);
        }
        let Some((_, block)) = condition_and_block(other) else {
            return rest;
        };
        rest = &other[block.end..];
    }
    rest
}

/// The condition of the `if` that `text` starts with and where its block is.
fn condition_and_block(text: &str) -> Option<(&str, Range<usize>)> {
    let after_if = text.strip_prefix("if")?.trim_start();
    let condition = bracketed(after_if).filter(|c| c.starts_with('('))?;
    let after = after_if[condition.len()..].trim_start();
    let block = bracketed(after).filter(|b| b.starts_with('{'))?;
    let start = text.len() - after.len();
    Some((condition, start..start + block.len()))
}

/// `text` up to the bracket that closes the one it starts with.
fn bracketed(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if depth == 0 {
            return (i > 0).then(|| &text[..=i]);
        }
    }
    None
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let is_free = |at: usize| {
        !(at > 0 && is_word(bytes[at - 1]))
            && !bytes.get(at + word.len()).is_some_and(|b| is_word(*b))
    };
    let mut found = text.match_indices(word).map(|(at, _)| at);
    found.find(|&at| is_free(at))
}

/// The value of an expression of numbers, comparisons and logic. HLSL evaluates all of `a && b`,
/// so what isn't a number must be free of calls and assignments to be passed over.
fn constant(text: &str) -> Option<f32> {
    let text = text.trim();
    if text.starts_with('(') && bracketed(text) == Some(text) {
        return constant(&text[1..text.len() - 1]);
    }
    for (operator, decisive) in [("||", 1.0), ("&&", 0.0)] {
        let parts = split_outer(text, operator);
        if parts.len() == 1 {
            continue;
        }
        let mut is_known = true;
        let mut is_decided = false;
        for part in parts {
            match constant(part) {
                Some(value) => is_decided |= (value != 0.0) == (decisive != 0.0),
                None if part.contains(['(', '=']) || part.contains("++") || part.contains("--") => {
                    return None;
                }
                None => is_known = false,
            }
        }
        return match (is_decided, is_known) {
            (true, _) => Some(decisive),
            (false, true) => Some(1.0 - decisive),
            (false, false) => None,
        };
    }
    for operator in ["==", "!=", "<=", ">=", "<", ">"] {
        let [left, right] = split_outer(text, operator)[..] else {
            continue;
        };
        let (left, right) = (constant(left)?, constant(right)?);
        let holds = match operator {
            "==" => left == right,
            "!=" => left != right,
            "<=" => left <= right,
            ">=" => left >= right,
            "<" => left < right,
            _ => left > right,
        };
        return Some(f32::from(u8::from(holds)));
    }
    if let Some(negated) = text.strip_prefix('!') {
        return constant(negated).map(|v| f32::from(u8::from(v == 0.0)));
    }
    match text {
        "true" => Some(1.0),
        "false" => Some(0.0),
        _ if text.starts_with(|c: char| c.is_ascii_digit() || c == '-') => {
            text.trim_end_matches('f').replace("- ", "-").parse().ok()
        }
        _ => None,
    }
}

/// Splits at each `operator` that is outside of brackets.
fn split_outer<'a>(text: &'a str, operator: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let (mut start, mut at, mut depth) = (0, 0, 0usize);
    while at < text.len() {
        match text.as_bytes()[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            _ if depth == 0 && text.as_bytes()[at..].starts_with(operator.as_bytes()) => {
                parts.push(&text[start..at]);
                at += operator.len();
                start = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&text[start..]);
    parts
}

fn without_unused_locals(mut text: String) -> String {
    loop {
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for word in words(&text) {
            *uses.entry(word).or_default() += 1;
        }
        let is_unused = |s: &&str| local_without_effects(s).is_some_and(|name| uses[name] == 1);
        let statements = statements(&text);
        if !statements.iter().any(is_unused) {
            return text;
        }
        // Without one, what only it used may be unused as well.
        text = statements.into_iter().filter(|s| !is_unused(s)).collect();
    }
}

/// Splits code after each `;`, `{` and `}` that is outside of parentheses.
fn statements(text: &str) -> Vec<&str> {
    let mut depth = 0usize;
    text.split_inclusive(|c: char| {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && matches!(c, ';' | '{' | '}')
    })
    .collect()
}

/// The variable a statement declares when it does nothing else.
fn local_without_effects(statement: &str) -> Option<&str> {
    let (declared, value) = statement.trim().strip_suffix(';')?.split_once('=')?;
    let mut declared = declared.split_ascii_whitespace();
    let (kind, name) = (declared.next()?, declared.next()?);
    let is_plain = declared.next().is_none() && is_number_type(kind) && name.bytes().all(is_word);
    let assigns = value.contains(['=', '{']) || value.contains("++") || value.contains("--");
    if !is_plain || assigns || outer(value, b",").is_some() {
        return None;
    }
    let mut calls = value.match_indices('(').filter_map(|(at, _)| {
        let before = value[..at].trim_end();
        before
            .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            .then(|| last_word(before))
    });
    calls
        .all(|called| called.is_some_and(|f| is_number_type(f) || WITHOUT_EFFECTS.contains(&f)))
        .then_some(name)
}

const WITHOUT_EFFECTS: [&str; 24] = [
    "abs",
    "ceil",
    "clamp",
    "cos",
    "cross",
    "distance",
    "dot",
    "exp",
    "exp2",
    "floor",
    "frac",
    "length",
    "lerp",
    "log2",
    "max",
    "min",
    "mul",
    "normalize",
    "pow",
    "saturate",
    "sin",
    "smoothstep",
    "sqrt",
    "step",
];

/// Such as `float`, `half3` or `float4x4`.
pub(crate) fn is_number_type(word: &str) -> bool {
    let scalar = word.trim_end_matches(|c: char| c.is_ascii_digit() || c == 'x');
    matches!(scalar, "float" | "half" | "fixed" | "int" | "uint" | "bool")
}

/// `None` for what isn't understood.
fn names_of(text: &str) -> Option<Vec<&str>> {
    if let Some(function) = function_name(text) {
        return Some(vec![function]);
    }
    let mut words = words(text);
    match words.next()? {
        "struct" => {
            let is_only_a_type = text.trim_end().trim_end_matches([';', ' ']).ends_with('}');
            words.next().filter(|_| is_only_a_type).map(|n| vec![n])
        }
        "cbuffer" | "tbuffer" => {
            let members = &text[text.find('{')? + 1..text.rfind('}')?];
            let members = members.split(';').filter(|m| !m.trim().is_empty());
            members
                .map(variables)
                .collect::<Option<Vec<_>>>()
                .map(|m| m.concat())
        }
        "class" | "interface" | "namespace" | "typedef" | "groupshared" => None,
        "static" => variables(text),
        _ => {
            let mut names = variables(text)?;
            let kind = &text[..text.find(names[0])?];
            if !self::words(kind).any(is_resource) {
                names.push(LOOSE_VARIABLES);
            }
            Some(names)
        }
    }
}

fn is_resource(word: &str) -> bool {
    [
        "Texture",
        "texture",
        "sampler",
        "Sampler",
        "RW",
        "Buffer",
        "StructuredBuffer",
        "ByteAddressBuffer",
    ]
    .iter()
    .any(|kind| word.starts_with(kind))
}

/// The variables that one declaration such as `float a[2] = {1, 2}, b;` declares.
fn variables(declaration: &str) -> Option<Vec<&str>> {
    let mut rest = declaration.trim_end().trim_end_matches(';');
    let mut names = Vec::new();
    loop {
        let end = outer(rest, b",");
        let one = &rest[..end.unwrap_or(rest.len())];
        let name = &one[..outer(one, b"=:").unwrap_or(one.len())];
        names.push(last_word(name.split('[').next()?)?);
        match end {
            Some(end) => rest = &rest[end + 1..],
            None => return Some(names),
        }
    }
}

/// The function a definition or prototype is of.
fn function_name(text: &str) -> Option<&str> {
    let first = words(text).next()?;
    if matches!(
        first,
        "struct" | "cbuffer" | "tbuffer" | "class" | "interface" | "namespace" | "typedef"
    ) {
        return None;
    }
    let bracket = outer(text, b"(=:{;")?;
    (text.as_bytes()[bracket] == b'(').then(|| last_word(&text[..bracket]))?
}

/// Where one of `wanted` first is outside of brackets.
fn outer(text: &str, wanted: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    text.bytes().position(|b| {
        if depth == 0 && wanted.contains(&b) {
            return true;
        }
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        false
    })
}

fn last_word(text: &str) -> Option<&str> {
    let text = text.trim_end();
    let start = text.bytes().rposition(|b| !is_word(b)).map_or(0, |i| i + 1);
    (start < text.len()).then(|| &text[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "#line 1 \"a.hlsl\"\nstatic const int OFF = 0;\nstatic float2 kept[2] = { {1, 2}, {3, 4} };\n\
        cbuffer Globals : register(b0) { float4 _Color; }\nTexture2D _Tex : register(t0);\nfloat _Loose, _Alone[2];\n\
        struct v2f { float4 pos : SV_POSITION; };\nstruct unused { float x; };\n\
        float helper(float x);\nfloat other(float x) { return x * 2; }\n\
        float helper(float x) { return x + kept[0].x; }\n#pragma pack_matrix(row_major)\n\
        [earlydepthstencil] float4 frag(v2f i) : SV_Target { return _Color * helper(1); }\n";

    #[test]
    fn keeps_what_the_entry_leads_to() {
        let kept = reachable(PROGRAM, "frag");
        for part in [
            "kept[2]",
            "cbuffer Globals",
            "struct v2f",
            "float helper(float x);",
            "float helper(float x) {",
            "#pragma pack_matrix(row_major)",
            "float4 frag(",
        ] {
            assert!(kept.contains(part), "{part}: {kept}");
        }
        for part in [
            "#line", "OFF", "unused", "other", "_Tex", "_Loose", "_Alone",
        ] {
            assert!(!kept.contains(part), "{part}: {kept}");
        }
    }

    #[test]
    fn differs_when_something_it_leads_to_does() {
        let same = PROGRAM.replace("OFF", "ON").replace("x * 2", "x * 3");
        assert_eq!(reachable(PROGRAM, "frag"), reachable(&same, "frag"));
        let other = PROGRAM.replace("kept[0].x", "kept[0].y");
        assert_ne!(reachable(PROGRAM, "frag"), reachable(&other, "frag"));
    }

    #[test]
    fn unused_locals_make_no_difference() {
        let with = |locals: &str| {
            let body = format!("frag(v2f i) : SV_Target {{ {locals}");
            reachable(&PROGRAM.replace("frag(v2f i) : SV_Target {", &body), "frag")
        };
        let plain = with("");
        assert_eq!(
            with("float3 a = 0; float3 b = float3(a.x, abs(a.y), _Loose);"),
            plain
        );
        for used in [
            "float a = helper(1);",
            "float a = 0; a = 1;",
            "float a = i.pos.x++;",
            "float a = 0, b = 1;",
            "for (int a = 0; true;) discard;",
            "if (true) float a = 0;",
        ] {
            assert_ne!(with(used), plain, "{used}");
        }
    }

    #[test]
    fn branches_that_never_run_make_no_difference() {
        let with = |statement: &str| {
            let body = format!("frag(v2f i) : SV_Target {{ {statement}");
            reachable(&PROGRAM.replace("frag(v2f i) : SV_Target {", &body), "frag")
        };
        let never = with("if ( 9.0 == 1 ) { discard; }");
        assert!(!never.contains("discard"));
        for same in [
            "if ( 0.0 ) { other(1); }",
            "if ( ( 2 != 2 || ! 1.0 ) && i.pos.x > 1 ) { if (1) { discard; } }",
        ] {
            assert_eq!(with(same), never, "{same}");
        }
        for dead in [
            "if ( 1 ) { helper(2); } else { other(1); }",
            "if ( 2 >= 1 ) { helper(2); } else if ( i.pos.x ) { other(1); } else { other(2); }",
        ] {
            let kept = with(dead);
            assert!(
                kept.contains("helper(2)") && !kept.contains("other"),
                "{kept}"
            );
        }
        for live in [
            "if ( i.pos.x == 1 ) { other(1); }",
            "if ( 0 && other(1) ) { }",
            "if ( 0 ) { } else { other(1); }",
            "if ( 1 && i.pos.x ) { other(1); }",
            "if ( 0 ) other(1);",
        ] {
            assert!(with(live).contains("other(1)"), "{live}");
        }
    }

    #[test]
    fn variables_outside_of_buffers_count_together() {
        let program = PROGRAM.replace("return x * 2", "return _Loose");
        assert!(!reachable(&program, "frag").contains("_Alone"));
        assert!(reachable(&program, "other").contains("_Alone"));
    }

    #[test]
    fn keeps_all_of_what_it_cannot_split() {
        assert_eq!(reachable("float f() { }\n}", "g"), "float f() { } } ");
    }
}
