//! The names in a clip's curves, read and changed in its text. A dance is up to 140 MB of
//! keyframes and takes seconds to parse, but only the few names between them matter here.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use import::project::Project;
use import::yaml;
use import::yaml_edit::scalar_text;

use super::animators::{ANIMATOR, TRANSFORM};
use super::docs::string;

const PATH: &str = "path";
const ATTRIBUTE: &str = "attribute";
/// Lines a wrapped attribute can take.
const MAX_WRAPPED_LINES: usize = 8;

/// What a curve moves.
pub(super) struct Curve<'t> {
    pub path: Cow<'t, str>,
    /// `None` for the lists that hold only positions, rotations or scales.
    pub attribute: Option<Cow<'t, str>>,
    pub class_id: i32,
    path_at: Range<usize>,
    attribute_at: Range<usize>,
}

impl Curve<'_> {
    pub fn moves_transform(&self) -> bool {
        self.class_id == TRANSFORM
    }

    /// The keyframes in `text`, the clip this curve was read from: all between the start of its
    /// list entry and its attribute.
    pub fn keys<'t>(&self, text: &'t str) -> &'t str {
        let Some(end) = text[..self.attribute_at.start].rfind('\n').map(|i| i + 1) else {
            return "";
        };
        let depth = indent(line_at(text, end));
        let mut start = end;
        while let Some(before) = line_before(text, start) {
            start = before;
            if indent(line_at(text, start)) < depth {
                break;
            }
        }
        &text[start..end]
    }

    /// Whether it moves a value of the animator: a muscle or a parameter.
    pub fn is_animators(&self) -> bool {
        self.class_id == ANIMATOR && self.path.is_empty()
    }
}

/// The text of a clip kept as YAML.
pub(super) fn of<'p>(project: &'p Project, guid: &str) -> Option<&'p str> {
    let data = project.assets.get(guid)?.data.as_ref()?;
    let text = std::str::from_utf8(data).ok()?;
    text.starts_with("%YAML").then_some(text)
}

fn line_at(text: &str, start: usize) -> &str {
    let rest = &text[start..];
    rest.split('\n').next().unwrap_or(rest)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The value of the field on the line at `start`, where it is, and where the next line starts.
fn field<'t>(
    text: &'t str,
    start: usize,
    key: &str,
) -> Option<(Cow<'t, str>, Range<usize>, usize)> {
    let line = line_at(text, start);
    let depth = indent(line);
    let from = start + depth + key.len() + 1;
    let mut end = start + line.len();
    let mut next = (end + 1).min(text.len());
    let mut wrapped = false;
    while next < text.len() && indent(line_at(text, next)) > depth {
        wrapped = true;
        end = next + line_at(text, next).len();
        next = (end + 1).min(text.len());
    }
    let value = text[from..end].trim();
    let value = if wrapped || value.starts_with(['"', '\'']) {
        let map = yaml::parse_mapping(&text[start + depth..end]).ok()?;
        Cow::Owned(string(&map, key).to_string())
    } else {
        Cow::Borrowed(value)
    };
    Some((value, from..end, next))
}

/// Where the line before the one at `start` begins.
fn line_before(text: &str, start: usize) -> Option<usize> {
    let end = start.checked_sub(1)?;
    Some(text[..end].rfind('\n').map_or(0, |i| i + 1))
}

fn attribute_before(text: &str, path_line: usize) -> Option<(Cow<'_, str>, Range<usize>)> {
    let depth = indent(line_at(text, path_line));
    let mut start = path_line;
    for _ in 0..MAX_WRAPPED_LINES {
        start = line_before(text, start)?;
        let line = line_at(text, start);
        if indent(line) > depth {
            continue;
        }
        let is_attribute = line.trim_start().starts_with("attribute:");
        return is_attribute
            .then(|| field(text, start, ATTRIBUTE))
            .flatten()
            .map(|(value, at, _)| (value, at));
    }
    None
}

/// Every curve of a clip, in order.
pub(super) fn curves(text: &str) -> impl Iterator<Item = Curve<'_>> {
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let found = from + text[from..].find("path:")?;
            let start = text[..found].rfind('\n').map_or(0, |i| i + 1);
            from = found + PATH.len();
            if !text[start..found].trim().is_empty() {
                continue;
            }
            let Some((path, path_at, next)) = field(text, start, PATH) else {
                continue;
            };
            from = next;
            let after = line_at(text, next).trim();
            // Compiled bindings (`path`, then `attribute`) are hashes.
            if after.starts_with("attribute:") {
                continue;
            }
            let class_id = after.strip_prefix("classID:");
            let class_id = class_id.and_then(|c| c.trim().parse().ok());
            let attribute = class_id.and_then(|_| attribute_before(text, start));
            let (attribute, attribute_at) = attribute.map_or((None, 0..0), |(a, at)| (Some(a), at));
            return Some(Curve {
                path,
                attribute,
                class_id: class_id.unwrap_or(TRANSFORM),
                path_at,
                attribute_at,
            });
        }
    })
}

/// The clip with other names: `rename` gives a curve's new path, or for the animator's own
/// curves the new attribute. `None` if nothing changes.
pub(super) fn renamed(text: &str, rename: &dyn Fn(&Curve<'_>) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut copied = 0;
    for c in curves(text) {
        let (at, old) = match c.is_animators() {
            true => (&c.attribute_at, c.attribute.as_deref().unwrap_or("")),
            false => (&c.path_at, &*c.path),
        };
        let Some(new) = rename(&c).filter(|n| n != old) else {
            continue;
        };
        if at.is_empty() && at.start == 0 {
            continue;
        }
        if out.is_empty() {
            out.reserve(text.len() + text.len() / 64);
        }
        out.push_str(&text[copied..at.start]);
        out.push(' ');
        out.push_str(&scalar_text(&new));
        copied = at.end;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&text[copied..]);
    Some(out)
}

/// The paths a clip's curves name. The animator's own values aren't anywhere in the hierarchy.
pub(super) fn paths(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for c in curves(text).filter(|c| !c.is_animators()) {
        if !out.contains(&*c.path) {
            out.insert(c.path.into_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(path: &str) -> String {
        format!(
            "%YAML 1.1\n--- !u!74 &7400000\nAnimationClip:\n  m_PositionCurves:\n  - curve:\n      m_Curve: []\n    path: {path}\n  m_FloatCurves:\n  - curve:\n      m_Curve: []\n    attribute: \"blendShape.\\u3042\"\n    path: {path}\n    classID: 137\n  - curve:\n    attribute: Speed\n    path: \n    classID: 95\n  m_ClipBindingConstant:\n    genericBindings:\n    - serializedVersion: 2\n      path: 123\n      attribute: 4\n"
        )
    }

    #[test]
    fn curves_are_read_off_a_clips_text() {
        let text = clip("Outfit/Left Sleeve");
        let all: Vec<_> = curves(&text)
            .map(|c| {
                (
                    c.path.into_owned(),
                    c.attribute.map(String::from),
                    c.class_id,
                )
            })
            .collect();
        let named = |s: &str| Some(s.to_string());
        assert_eq!(
            all,
            [
                ("Outfit/Left Sleeve".into(), None, 4),
                ("Outfit/Left Sleeve".into(), named("blendShape.あ"), 137),
                (String::new(), named("Speed"), 95),
            ]
        );
        let one = |path: &str| Vec::from_iter(paths(&clip(path)));
        assert_eq!(one("'Quoted: name'"), ["Quoted: name"]);
        assert_eq!(
            one("A long name\n      that wraps"),
            ["A long name that wraps"]
        );
    }

    #[test]
    fn renaming_in_the_text_is_renaming_in_the_document() {
        for old in ["Hat", "'Quoted: name'", "A long name\n      that wraps"] {
            let text = clip(old);
            let new = |c: &Curve<'_>| {
                Some(match c.is_animators() {
                    true => "Outfit/Speed".to_string(),
                    false => "Armature/腰: hips".to_string(),
                })
            };
            let out = renamed(&text, &new).unwrap();
            let expected = clip("\"Armature/\\u8170: hips\"").replace(" Speed", " Outfit/Speed");
            assert_eq!(yaml::parse(&out).unwrap(), yaml::parse(&expected).unwrap());
        }
        assert_eq!(renamed(&clip("Hat"), &|_| None), None);
    }
}
