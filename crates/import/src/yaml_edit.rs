//! Writing Unity's YAML dialect: [`emit`] prints a [`Node`] the way Unity lays it out (and
//! [`crate::yaml`] reads it), and [`YamlFile`] edits one document of a file while every other
//! document keeps its exact bytes.

use crate::yaml::{self, Document, Node};

/// Keys Unity writes as a one-line flow mapping: vectors, quaternions, colors, references.
const FLOW_KEYS: [&str; 11] = [
    "x", "y", "z", "w", "r", "g", "b", "a", "fileID", "guid", "type",
];

fn is_flow(m: &[(String, Node)]) -> bool {
    m.is_empty()
        || (matches!(m[0].0.as_str(), "x" | "r" | "fileID")
            && m.iter()
                .all(|(k, v)| FLOW_KEYS.contains(&k.as_str()) && matches!(v, Node::Scalar(_))))
}

/// Appends a scalar, quoted when a plain one would read back differently. `flow`: inside `{}`.
fn scalar(out: &mut String, s: &str, flow: bool) {
    if s.chars().any(|c| c.is_control() || !c.is_ascii()) {
        out.push('"');
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c if c.is_ascii() && !c.is_control() => out.push(c),
                c if u32::from(c) <= 0xff => out.push_str(&format!("\\x{:02X}", u32::from(c))),
                c if u32::from(c) <= 0xffff => out.push_str(&format!("\\u{:04X}", u32::from(c))),
                c => out.push_str(&format!("\\U{:08X}", u32::from(c))),
            }
        }
        out.push('"');
        return;
    }
    let first = s.as_bytes().first().copied().unwrap_or(b'a');
    let quote = s.starts_with(' ')
        || s.ends_with(' ')
        || b"{}[]'\"&*!|>%@`#,?~".contains(&first)
        || s == "-"
        || s.starts_with("- ")
        || s.starts_with("--- ")
        || s.starts_with(':')
        || s.ends_with(':')
        || s.contains(": ")
        || s.contains(" #")
        || (flow && s.contains([',', '{', '}', '[', ']', ':']));
    if quote {
        out.push('\'');
        out.push_str(&s.replace('\'', "''"));
        out.push('\'');
    } else {
        out.push_str(s);
    }
}

/// A string as the value of a block mapping's field.
pub fn scalar_text(s: &str) -> String {
    let mut out = String::new();
    scalar(&mut out, s, false);
    out
}

fn pad(out: &mut String, indent: usize) {
    out.extend(std::iter::repeat_n(' ', indent));
}

fn flow_map(out: &mut String, m: &[(String, Node)]) {
    out.push('{');
    for (i, (k, v)) in m.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        scalar(out, k, true);
        out.push_str(": ");
        if let Node::Scalar(s) = v {
            scalar(out, s, true);
        }
    }
    out.push('}');
}

/// The value after `key:`, whose key sits at `indent`; ends with a line break.
fn value(out: &mut String, v: &Node, indent: usize) {
    match v {
        Node::Scalar(s) => {
            out.push(' ');
            scalar(out, s, false);
            out.push('\n');
        }
        Node::Seq(s) if s.is_empty() => out.push_str(" []\n"),
        Node::Map(m) if is_flow(m) => {
            out.push(' ');
            flow_map(out, m);
            out.push('\n');
        }
        // Unity puts sequence items at the key's own indent.
        Node::Seq(s) => {
            out.push('\n');
            seq(out, s, indent);
        }
        Node::Map(m) => {
            out.push('\n');
            pad(out, indent + 2);
            map(out, m, indent + 2);
        }
    }
}

/// Entries of a block mapping; the first line's indentation is already written.
fn map(out: &mut String, m: &[(String, Node)], indent: usize) {
    for (i, (k, v)) in m.iter().enumerate() {
        if i > 0 {
            pad(out, indent);
        }
        scalar(out, k, false);
        out.push(':');
        value(out, v, indent);
    }
}

fn seq(out: &mut String, items: &[Node], indent: usize) {
    for item in items {
        pad(out, indent);
        out.push('-');
        match item {
            Node::Map(m) if !is_flow(m) => {
                out.push(' ');
                map(out, m, indent + 2);
            }
            // A nested sequence goes on its own, deeper lines.
            Node::Seq(s) if !s.is_empty() => {
                out.push('\n');
                seq(out, s, indent + 2);
            }
            v => value(out, v, indent),
        }
    }
}

/// A document's text below its `---` line, `\n` line breaks.
pub fn emit(type_name: &str, body: &Node) -> String {
    let mut out = String::new();
    scalar(&mut out, type_name, false);
    out.push(':');
    value(&mut out, body, 0);
    out
}

/// A scalar node.
pub fn text(s: impl ToString) -> Node {
    Node::Scalar(s.to_string())
}

/// A float as Unity writes it: the shortest text that reads back as the same `f32`.
pub fn float(v: f32) -> Node {
    Node::Scalar(if v.is_infinite() {
        if v > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        v.to_string()
    })
}

/// A bool as 0 or 1.
pub fn flag(v: bool) -> Node {
    text(u8::from(v))
}

/// An array of integers as Unity packs it: the hex digits of its little-endian bytes.
pub fn packed(values: impl IntoIterator<Item = u32>) -> Node {
    use std::fmt::Write;
    let mut out = String::new();
    for v in values {
        write!(out, "{:08x}", v.swap_bytes()).expect("writing to a string");
    }
    Node::Scalar(out)
}

/// A mapping.
pub fn map_of<const N: usize>(fields: [(&str, Node); N]) -> Node {
    Node::Map(fields.map(|(k, v)| (k.to_string(), v)).into())
}

/// A vector (`{x, y, z}`, `{x, y, z, w}`).
pub fn vector(v: &[f32]) -> Node {
    named(&["x", "y", "z", "w"], v)
}

/// A color (`{r, g, b, a}`).
pub fn color(v: &[f32; 4]) -> Node {
    named(&["r", "g", "b", "a"], v)
}

fn named(names: &[&str], v: &[f32]) -> Node {
    Node::Map(
        names
            .iter()
            .zip(v)
            .map(|(k, x)| (k.to_string(), float(*x)))
            .collect(),
    )
}

/// A reference to an object in the same file (0 = none).
pub fn local_ref(file_id: i64) -> Node {
    map_of([("fileID", text(file_id))])
}

/// A reference to an object of another asset. `kind`: 2 for native (YAML) assets, 3 for
/// imported ones (textures, shaders, scripts).
pub fn asset_ref(file_id: i64, guid: &str, kind: i32) -> Node {
    map_of([
        ("fileID", text(file_id)),
        ("guid", text(guid)),
        ("type", text(kind)),
    ])
}

impl Node {
    /// The value of `key`, to change in place.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Node> {
        match self {
            Node::Map(m) => m.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The items of a sequence, to change. An empty scalar or mapping becomes a sequence.
    pub fn items_mut(&mut self) -> &mut Vec<Node> {
        if !matches!(self, Node::Seq(_)) {
            *self = Node::Seq(Vec::new());
        }
        match self {
            Node::Seq(s) => s,
            _ => unreachable!("made a sequence above"),
        }
    }

    /// Sets `key`, appending it if it is new. A non-mapping becomes a mapping.
    pub fn set(&mut self, key: &str, v: Node) {
        *self.entry(key) = v;
    }

    /// The value of `key`, added as an empty scalar if missing.
    pub fn entry(&mut self, key: &str) -> &mut Node {
        if !matches!(self, Node::Map(_)) {
            *self = Node::Map(Vec::new());
        }
        let Node::Map(m) = self else {
            unreachable!("made a mapping above")
        };
        let i = m.iter().position(|(k, _)| k == key).unwrap_or_else(|| {
            m.push((key.to_string(), text("")));
            m.len() - 1
        });
        &mut m[i].1
    }
}

struct RawDoc {
    class_id: i32,
    file_id: i64,
    /// The `---` line and everything up to the next one, with the file's own line breaks.
    text: String,
}

/// A Unity YAML file split into documents, for editing single documents.
pub struct YamlFile {
    head: String,
    docs: Vec<RawDoc>,
    crlf: bool,
}

impl YamlFile {
    /// Splits a file; documents are not parsed yet.
    pub fn split(data: &[u8]) -> Result<Self, String> {
        let src = std::str::from_utf8(data).map_err(|e| e.to_string())?;
        if !src.trim_start_matches('\u{feff}').starts_with("%YAML") {
            return Err("not a YAML asset".into());
        }
        let mut f = YamlFile {
            head: String::new(),
            docs: Vec::new(),
            crlf: src.contains("\r\n"),
        };
        for line in src.split_inclusive('\n') {
            if let Some(h) = line.strip_prefix("--- ") {
                let mut parts = h.split_whitespace();
                let mut num =
                    |p: &str| -> Option<i64> { parts.next()?.strip_prefix(p)?.parse().ok() };
                let (Some(class_id), Some(file_id)) = (num("!u!"), num("&")) else {
                    return Err(format!("bad document header {:?}", line.trim_end()));
                };
                f.docs.push(RawDoc {
                    class_id: class_id as i32,
                    file_id,
                    text: String::new(),
                });
            }
            f.docs
                .last_mut()
                .map_or(&mut f.head, |d| &mut d.text)
                .push_str(line);
        }
        Ok(f)
    }

    /// An empty file with Unity's header.
    pub fn new() -> Self {
        YamlFile {
            head: "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n".into(),
            docs: Vec::new(),
            crlf: false,
        }
    }

    /// (class ID, file ID) of every document, in order.
    pub fn ids(&self) -> impl Iterator<Item = (i32, i64)> {
        self.docs.iter().map(|d| (d.class_id, d.file_id))
    }

    /// Whether an object has this file ID.
    pub fn contains(&self, file_id: i64) -> bool {
        self.docs.iter().any(|d| d.file_id == file_id)
    }

    /// File IDs of the objects that refer to object `file_id` of the same file.
    pub fn users(&self, file_id: i64) -> Vec<i64> {
        let r = format!("{{fileID: {file_id}}}");
        self.docs
            .iter()
            .filter(|d| d.text.contains(&r))
            .map(|d| d.file_id)
            .collect()
    }

    fn raw(&mut self, file_id: i64) -> Result<&mut RawDoc, String> {
        self.docs
            .iter_mut()
            .find(|d| d.file_id == file_id)
            .ok_or_else(|| format!("no object {file_id} in the file"))
    }

    /// Parses one document.
    pub fn document(&self, file_id: i64) -> Result<Document, String> {
        let d = self
            .docs
            .iter()
            .find(|d| d.file_id == file_id)
            .ok_or_else(|| format!("no object {file_id} in the file"))?;
        yaml::parse(&d.text)
            .map_err(|e| e.to_string())?
            .pop()
            .ok_or_else(|| format!("object {file_id} is empty"))
    }

    /// The text of `body` under `header`, checked to read back as `body`.
    fn render(&self, header: &str, type_name: &str, body: &Node) -> Result<String, String> {
        let t = format!("{header}\n{}", emit(type_name, body));
        let back = yaml::parse(&t).map_err(|e| format!("written YAML is unreadable: {e}"))?;
        if back.len() != 1 || back[0].body != *body {
            return Err(format!("{type_name} doesn't survive being written as YAML"));
        }
        Ok(if self.crlf {
            t.replace('\n', "\r\n")
        } else {
            t
        })
    }

    /// Rewrites a document's body through `change`.
    pub fn edit(
        &mut self,
        file_id: i64,
        change: impl FnOnce(&mut Node) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut doc = self.document(file_id)?;
        change(&mut doc.body)?;
        let header = self
            .raw(file_id)?
            .text
            .lines()
            .next()
            .unwrap_or("")
            .trim_end()
            .to_string();
        let t = self.render(&header, &doc.type_name, &doc.body)?;
        self.raw(file_id)?.text = t;
        Ok(())
    }

    /// Appends an object.
    pub fn push(
        &mut self,
        class_id: i32,
        file_id: i64,
        type_name: &str,
        body: &Node,
    ) -> Result<(), String> {
        if file_id == 0 || self.contains(file_id) {
            return Err(format!("file ID {file_id} is taken"));
        }
        let t = self.render(&format!("--- !u!{class_id} &{file_id}"), type_name, body)?;
        // The last line of a file may lack its line break.
        let nl = if self.crlf { "\r\n" } else { "\n" };
        if let Some(last) = self.docs.last_mut()
            && !last.text.ends_with('\n')
        {
            last.text.push_str(nl);
        }
        self.docs.push(RawDoc {
            class_id,
            file_id,
            text: t,
        });
        Ok(())
    }

    /// Removes an object.
    pub fn remove(&mut self, file_id: i64) -> Result<(), String> {
        let n = self.docs.len();
        self.docs.retain(|d| d.file_id != file_id);
        if self.docs.len() == n {
            return Err(format!("no object {file_id} in the file"));
        }
        Ok(())
    }

    /// The file's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        for d in &self.docs {
            out.push_str(&d.text);
        }
        out.into_bytes()
    }
}

impl Default for YamlFile {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(n: &Node) {
        let t = format!("--- !u!1 &1\n{}", emit("T", n));
        let d = yaml::parse(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert_eq!(&d[0].body, n, "{t}");
    }

    #[test]
    fn awkward_scalars_survive() {
        for s in [
            "",
            " lead",
            "trail ",
            "a: b",
            "a:",
            "it's",
            "'q'",
            "\"q\"",
            "-",
            "- x",
            "-5",
            "{x}",
            "[x]",
            "a #b",
            "#b",
            "日本語",
            "tab\there",
            "line\nbreak",
            "back\\slash é",
            "%x",
            "a, b",
            "( 3-4 pt ).VRCEmote",
            "&a",
            "*",
            "--- x",
        ] {
            round_trip(&map_of([
                ("k", text(s)),
                ("list", Node::Seq(vec![text(s), text("z")])),
                (
                    "maps",
                    Node::Seq(vec![map_of([("n", text(s)), ("m", text(1))])]),
                ),
                ("ref", map_of([("fileID", text(s)), ("guid", text(s))])),
            ]));
        }
        // Names used as keys (material properties, tag maps).
        round_trip(&map_of([
            ("a: b", text(1)),
            ("日本", text(2)),
            ("- k", text(3)),
        ]));
    }

    #[test]
    fn nested_layouts_survive() {
        round_trip(&map_of([
            ("empty_seq", Node::Seq(vec![])),
            ("empty_map", Node::Map(vec![])),
            ("v", vector(&[1.0, -0.5, 1e-9])),
            (
                "envs",
                Node::Seq(vec![map_of([(
                    "_MainTex",
                    map_of([
                        ("m_Texture", local_ref(0)),
                        ("m_Scale", vector(&[1.0, 1.0])),
                    ]),
                )])]),
            ),
            (
                "deep",
                Node::Seq(vec![
                    map_of([("first", Node::Seq(vec![text(1)])), ("second", text(2))]),
                    Node::Seq(vec![text(1), text(2)]),
                    local_ref(7),
                ]),
            ),
        ]));
    }

    const FILE: &str = "%YAML 1.1\r\n%TAG !u! tag:unity3d.com,2011:\r\n--- !u!1 &10\r\nGameObject:\r\n  m_Name: 'A '\r\n  m_IsActive: 1\r\n--- !u!4 &-20 stripped\r\nTransform:\r\n  m_LocalPosition: {x: 0,   y: 0, z: 0}\r\n";

    #[test]
    fn editing_keeps_other_documents_byte_for_byte() {
        let mut f = YamlFile::split(FILE.as_bytes()).unwrap();
        assert_eq!(f.to_bytes(), FILE.as_bytes());
        f.edit(10, |n| {
            n.set("m_IsActive", flag(false));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            String::from_utf8(f.to_bytes()).unwrap(),
            FILE.replace("m_IsActive: 1", "m_IsActive: 0")
        );
        assert!(
            f.push(1, 10, "GameObject", &map_of([("a", text(1))]))
                .is_err()
        );
        f.push(1, 11, "GameObject", &map_of([("a", text(1))]))
            .unwrap();
        f.remove(10).unwrap();
        assert_eq!(f.ids().collect::<Vec<_>>(), [(4, -20), (1, 11)]);
        assert!(f.document(-20).unwrap().stripped);
        assert!(f.edit(10, |_| Ok(())).is_err());
    }
}
