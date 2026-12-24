//! A YAML asset held as parsed documents, for passes that change many of them.

use std::collections::HashMap;

use import::avatar::material_key;
use import::menu::menu_key;
use import::project::Project;
use import::unitypackage::PackageAsset;
use import::yaml::{Document, Node};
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
        save_bytes(project, guid, self.to_bytes()?)
    }
}

/// Replaces an asset's contents.
pub(super) fn save_bytes(project: &mut Project, guid: &str, data: Vec<u8>) -> Result<(), String> {
    let a = project
        .assets
        .get_mut(guid)
        .ok_or_else(|| format!("no asset {guid}"))?;
    *a = PackageAsset {
        data: Some(data.into()),
        ..a.clone()
    };
    Ok(())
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

/// The [`material_key`] of the material a reference names.
pub(super) fn material(field: Option<&Node>) -> Option<String> {
    let (id, guid) = reference(field)?;
    Some(material_key(guid?, id))
}

/// The [`menu_key`] of the menu asset a field names.
pub(super) fn menu_asset(body: &Node, field: &str) -> Option<String> {
    let (id, guid) = reference(body.get(field))?;
    Some(menu_key(guid?, id))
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
