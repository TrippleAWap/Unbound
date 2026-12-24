//! The part of a preprocessed program that decides what it compiles to: keywords change functions
//! and constants that many variants never use, and those variants needn't be compiled again.

use std::collections::{HashMap, HashSet};

/// A top-level declaration, which the compiler ignores unless something names it.
struct Item<'a> {
    text: &'a str,
    /// Empty: always counts.
    names: Vec<&'a str>,
}

/// What a constant buffer's name is to the variables outside of any: they share one, whose layout
/// covers all of them as soon as one is used.
const LOOSE_VARIABLES: &str = "$Globals";

/// `text` without `#line`s, extra whitespace and the functions, structs and static variables that
/// `entry` doesn't lead to.
pub(crate) fn reachable(text: &str, entry: &str) -> String {
    let text = normalized(text);
    let Some(items) = items(&text) else {
        return text;
    };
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
        wanted.extend(words(items[i].text).filter(|w| seen.insert(*w)));
    }
    let kept = items.iter().zip(&kept).filter(|(_, kept)| **kept);
    kept.map(|(i, _)| i.text).collect()
}

fn normalized(text: &str) -> String {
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

/// Splits a program into its top-level declarations; `None` when its brackets don't match.
fn items(text: &str) -> Option<Vec<Item<'_>>> {
    let bytes = text.as_bytes();
    let mut items = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' if depth == 0 && text[start..at].trim().is_empty() => {
                // A directive that is not about lines, on a line of its own.
                let end = text[at + 1..].find('\n')? + at + 2;
                items.push(Item {
                    text: &text[start..end],
                    names: Vec::new(),
                });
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
                    items.push(item(&text[start..=at]));
                    start = at + 1;
                }
            }
            b';' if depth == 0 => {
                items.push(item(&text[start..=at]));
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    (depth == 0 && text[start..].trim().is_empty()).then_some(items)
}

/// Unlike a struct or an initializer, which a `;` follows.
fn ends_with_its_body(text: &str) -> bool {
    let first = words(text).next().unwrap_or_default();
    matches!(first, "cbuffer" | "tbuffer") || function_name(text).is_some()
}

fn item(text: &str) -> Item<'_> {
    Item {
        text,
        names: names_of(text).unwrap_or_default(),
    }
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
