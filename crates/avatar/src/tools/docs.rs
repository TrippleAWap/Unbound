//! A YAML asset held as parsed documents, for passes that change many of them.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use import::project::Project;
use import::unitypackage::PackageAsset;
use import::yaml::{self, Document, Node};
use import::yaml_edit::{YamlFile, local_ref};

use crate::assets;

#[derive(Clone, Default)]
pub(super) struct Docs {
    list: Vec<Document>,
    index: HashMap<i64, usize>,
}

impl Docs {
    pub fn load(project: &Project, guid: &str) -> Result<Docs, String> {
        let list = project
            .documents(guid)?
            .ok_or_else(|| format!("{guid} is not a YAML asset"))?;
        Ok(Docs::from_list(list))
    }

    fn from_list(list: Vec<Document>) -> Docs {
        let index = list
            .iter()
            .enumerate()
            .map(|(i, d)| (d.file_id, i))
            .collect();
        Docs { list, index }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Document> {
        self.list.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.list.iter_mut()
    }

    pub fn get(&self, id: i64) -> Option<&Document> {
        self.index.get(&id).map(|&i| &self.list[i])
    }

    pub fn body_mut(&mut self, id: i64) -> Option<&mut Node> {
        self.index.get(&id).map(|&i| &mut self.list[i].body)
    }

    /// The first object of a class.
    pub fn first(&self, class_id: i32) -> Option<i64> {
        let d = self.list.iter().find(|d| d.class_id == class_id)?;
        Some(d.file_id)
    }

    pub fn free_id(&self, parts: &[&str]) -> i64 {
        assets::file_id(parts, |id| self.index.contains_key(&id))
    }

    pub fn push(&mut self, class_id: i32, file_id: i64, type_name: &str, body: Node) {
        self.index.insert(file_id, self.list.len());
        self.list.push(Document {
            class_id,
            file_id,
            stripped: false,
            type_name: type_name.to_string(),
            body,
        });
    }

    pub fn retain(&mut self, keep: impl Fn(i64) -> bool) {
        let mut list = std::mem::take(&mut self.list);
        list.retain(|d| keep(d.file_id));
        *self = Docs::from_list(list);
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut y = YamlFile::new();
        for d in &self.list {
            y.push(d.class_id, d.file_id, &d.type_name, &d.body)?;
        }
        Ok(y.to_bytes())
    }

    /// Writes the documents back to the asset they were loaded from.
    pub fn save(&self, project: &mut Project, guid: &str) -> Result<(), String> {
        let bytes = self.to_bytes()?;
        let a = project
            .assets
            .get_mut(guid)
            .ok_or_else(|| format!("no asset {guid}"))?;
        *a = PackageAsset {
            data: Some(bytes.into()),
            ..a.clone()
        };
        Ok(())
    }
}

/// The objects and properties a clip's curves name.
#[derive(Debug, Default, PartialEq)]
pub(super) struct ClipNames {
    pub paths: HashSet<String>,
    pub attributes: HashSet<String>,
}

impl ClipNames {
    /// Reads the names off the clip's lines: parsing takes seconds for a long dance, and most
    /// passes have nothing to change in one. `None` if it isn't YAML.
    pub fn of(project: &Project, guid: &str) -> Option<ClipNames> {
        let data = project.assets.get(guid)?.data.as_ref()?;
        ClipNames::read(std::str::from_utf8(data).ok()?)
    }

    fn read(yaml: &str) -> Option<ClipNames> {
        if !yaml.starts_with("%YAML") {
            return None;
        }
        let mut names = ClipNames::default();
        let indent = |line: &str| line.len() - line.trim_start().len();
        let mut lines = yaml.lines().peekable();
        while let Some(line) = lines.next() {
            let field = line.trim_start();
            let is_path = field.starts_with("path:");
            if !is_path && !field.starts_with("attribute:") {
                continue;
            }
            let mut whole = Cow::Borrowed(field);
            while let Some(more) = lines.next_if(|next| indent(next) > indent(line)) {
                whole.to_mut().push('\n');
                whole.to_mut().push_str(more);
            }
            let next = lines.peek().map_or("", |next| next.trim());
            // Compiled bindings (`path`, then `attribute`) are hashes, and the animator's own
            // values aren't anywhere in the hierarchy.
            let names_object = !next.starts_with("attribute:") && next != "classID: 95";
            if is_path && !names_object {
                continue;
            }
            let set = if is_path {
                &mut names.paths
            } else {
                &mut names.attributes
            };
            let value = whole.split_once(':')?.1.trim();
            let plain = matches!(whole, Cow::Borrowed(_)) && !value.starts_with(['"', '\'']);
            if plain && set.contains(value) {
                continue;
            }
            set.insert(match plain {
                true => value.to_string(),
                false => {
                    let map = yaml::parse_mapping(&whole).ok()?;
                    let key = if is_path { "path" } else { "attribute" };
                    string(&map, key).to_string()
                }
            });
        }
        Some(names)
    }
}

/// The file ID and GUID of a reference that isn't empty.
pub(super) fn reference(n: Option<&Node>) -> Option<(i64, Option<&str>)> {
    let n = n?;
    let id = n.get("fileID")?.as_i64().filter(|&id| id != 0)?;
    let guid = n.get("guid").and_then(Node::as_str);
    Some((id, guid.filter(|g| !g.is_empty())))
}

/// The object of the same file a field refers to.
pub(super) fn local(body: &Node, field: &str) -> Option<i64> {
    match reference(body.get(field)) {
        Some((id, None)) => Some(id),
        _ => None,
    }
}

/// The asset a field refers to.
pub(super) fn asset(body: &Node, field: &str) -> Option<String> {
    reference(body.get(field))?.1.map(str::to_string)
}

pub(super) fn string<'n>(body: &'n Node, field: &str) -> &'n str {
    body.get(field).and_then(Node::as_str).unwrap_or("")
}

pub(super) fn integer(body: &Node, field: &str) -> i64 {
    body.get(field).and_then(Node::as_i64).unwrap_or(0)
}

pub(super) fn boolean(body: &Node, field: &str) -> bool {
    integer(body, field) != 0
}

pub(super) fn number(body: &Node, field: &str) -> f32 {
    string(body, field).parse().unwrap_or(0.0)
}

pub(super) fn items<'n>(body: &'n Node, field: &str) -> &'n [Node] {
    body.get(field).map_or(&[], Node::items)
}

/// Visits every reference in a node.
pub(super) fn references_mut(n: &mut Node, f: &mut dyn FnMut(&mut Node)) {
    match n {
        Node::Map(m) if m.iter().any(|(k, _)| k == "fileID") => f(n),
        Node::Map(m) => m.iter_mut().for_each(|(_, v)| references_mut(v, f)),
        Node::Seq(s) => s.iter_mut().for_each(|v| references_mut(v, f)),
        Node::Scalar(_) => {}
    }
}

/// Points references within the file elsewhere; `to` returns `None` for those that stay.
pub(super) fn redirect(n: &mut Node, to: &dyn Fn(i64) -> Option<i64>) {
    references_mut(n, &mut |r| {
        if let Some((id, None)) = reference(Some(r))
            && let Some(new) = to(id)
        {
            *r = local_ref(new);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::ClipNames;

    #[test]
    fn names_are_read_off_a_clips_lines() {
        let paths = |path: &str| {
            let clip = format!(
                "%YAML 1.1\nAnimationClip:\n  m_FloatCurves:\n  - curve:\n      m_Curve: []\n    attribute: \"blendShape.\\u3042\"\n    path: {path}\n    classID: 137\n  - curve:\n    attribute: Speed\n    path: \n    classID: 95\n  m_ClipBindingConstant:\n    genericBindings:\n    - serializedVersion: 2\n      path: 123\n      attribute: 4\n"
            );
            let names = ClipNames::read(&clip).unwrap();
            assert!(names.attributes.contains("blendShape.あ"));
            assert!(names.attributes.contains("Speed"));
            Vec::from_iter(names.paths)
        };
        assert_eq!(paths("Outfit/Left Sleeve"), ["Outfit/Left Sleeve"]);
        assert_eq!(paths("'Quoted: name'"), ["Quoted: name"]);
        assert_eq!(
            paths("A long name\n      that wraps"),
            ["A long name that wraps"]
        );
        assert_eq!(ClipNames::read("binary"), None);
    }
}
