//! Turns a prefab that is built from other prefabs and model files into a plain one: nested
//! instances are replaced by copies of their objects with the instance's changes applied, and
//! what comes out of a model file becomes assets of its own.
//!
//! Object IDs come out as Unity computes them, so references to objects inside an instance
//! keep pointing at them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use crate::model::assets::{self, Imported};
use crate::project::Project;
use crate::unitypackage::PackageAsset;
use crate::yaml::{Document, Node};
use crate::yaml_edit::{YamlFile, asset_ref, local_ref, map_of, text};

const GAME_OBJECT: i32 = 1;
const TRANSFORM: i32 = 4;
const RECT_TRANSFORM: i32 = 224;
const PREFAB_INSTANCE: i32 = 1001;

/// Replaces the prefab at `path` by its flat form, adding the assets it takes from model files.
/// Returns what could not be carried over; a prefab that is plain already stays as it is.
pub fn flatten(project: &mut Project, path: &str) -> Result<Vec<String>, String> {
    let guid = project
        .guid_of(path)
        .ok_or_else(|| format!("{path}: not in the package"))?
        .to_owned();
    let documents = project.documents(&guid)?.unwrap_or_default();
    let mut f = Flattener {
        project,
        prefabs: HashMap::new(),
        models: HashMap::new(),
        open: Vec::new(),
        warnings: Vec::new(),
    };
    let nested = |d: &Document| d.stripped || source_guid(d).is_some();
    if !documents.iter().any(nested) && !f.uses_models(&documents) {
        return Ok(Vec::new());
    }
    f.open.push(guid.clone());
    let mut flat = f.expand(documents);
    for d in &mut flat {
        f.point_at_converted(&mut d.body);
    }
    let Flattener {
        models, warnings, ..
    } = f;
    let mut file = YamlFile::new();
    for d in &flat {
        file.push(d.class_id, d.file_id, &d.type_name, &d.body)?;
    }
    for (guid, asset) in models.values().flatten().flat_map(|m| &m.assets) {
        project.assets.insert(guid.clone(), asset.clone());
    }
    let asset = project.assets.get_mut(&guid).expect("found above");
    asset.data = Some(file.to_bytes().into());
    Ok(warnings)
}

/// Whether a prefab holds an object for which `test` is true, in itself or in the prefabs it
/// is made of.
pub fn any_document(project: &Project, guid: &str, test: &dyn Fn(&Document) -> bool) -> bool {
    fn search(
        project: &Project,
        guid: &str,
        test: &dyn Fn(&Document) -> bool,
        seen: &mut HashSet<String>,
    ) -> bool {
        if !seen.insert(guid.to_owned()) || is_model(project, guid) {
            return false;
        }
        let documents = project.documents(guid).ok().flatten().unwrap_or_default();
        documents.iter().any(|d| !d.stripped && test(d))
            || documents
                .iter()
                .filter_map(source_guid)
                .any(|g| search(project, g, test, seen))
    }
    search(project, guid, test, &mut HashSet::new())
}

fn is_model(project: &Project, guid: &str) -> bool {
    let path = project.assets.get(guid).map_or("", |a| a.path.as_str());
    assets::is_model(path)
}

fn source_guid(instance: &Document) -> Option<&str> {
    if instance.class_id != PREFAB_INSTANCE {
        return None;
    }
    let source = instance.body.get("m_SourcePrefab");
    source
        .or_else(|| instance.body.get("m_ParentPrefab"))?
        .get("guid")?
        .as_str()
}

fn id_of(reference: Option<&Node>) -> Option<i64> {
    let id = reference?.get("fileID")?.as_i64()?;
    (id != 0).then_some(id)
}

struct Flattener<'a> {
    project: &'a Project,
    /// Flat prefabs by GUID.
    prefabs: HashMap<String, Rc<Vec<Document>>>,
    /// Model files by GUID; `None` for ones that can't be read.
    models: HashMap<String, Option<Imported>>,
    /// Prefabs being expanded, to stop at one that contains itself.
    open: Vec<String>,
    warnings: Vec<String>,
}

impl Flattener<'_> {
    fn uses_models(&self, documents: &[Document]) -> bool {
        let mut found = false;
        for d in documents {
            visit_references(&d.body, &mut |r| {
                let guid = r.get("guid").and_then(Node::as_str);
                found |= guid.is_some_and(|g| is_model(self.project, g));
            });
        }
        found
    }

    fn name(&self, guid: &str) -> String {
        let asset = self.project.assets.get(guid);
        asset.map_or_else(|| format!("asset {guid}"), |a| a.path.clone())
    }

    fn model(&mut self, guid: &str) -> Option<&Imported> {
        if !self.models.contains_key(guid) {
            let imported = match assets::import(self.project, guid) {
                Ok(m) => {
                    self.warnings.extend(m.warnings.iter().cloned());
                    Some(m)
                }
                Err(e) => {
                    self.warnings.push(format!("{}: {e}", self.name(guid)));
                    None
                }
            };
            self.models.insert(guid.to_owned(), imported);
        }
        self.models[guid].as_ref()
    }

    /// The flat objects of the prefab or model `guid`.
    fn source(&mut self, guid: &str) -> Option<Rc<Vec<Document>>> {
        if let Some(p) = self.prefabs.get(guid) {
            return Some(p.clone());
        }
        let flat = if is_model(self.project, guid) {
            self.model(guid)?.objects.clone()
        } else {
            if self.open.iter().any(|g| g == guid) {
                let name = self.name(guid);
                self.warnings
                    .push(format!("{name}: the prefab contains itself"));
                return None;
            }
            let documents = match self.project.documents(guid) {
                Ok(d) => d.unwrap_or_default(),
                Err(_) => {
                    let name = self.name(guid);
                    self.warnings.push(format!(
                        "a nested prefab is not in the package and is left out: {name}"
                    ));
                    return None;
                }
            };
            self.open.push(guid.to_owned());
            let flat = self.expand(documents);
            self.open.pop();
            flat
        };
        let flat = Rc::new(flat);
        self.prefabs.insert(guid.to_owned(), flat.clone());
        Some(flat)
    }

    /// Replaces the instances among a prefab's objects by what they stand for.
    fn expand(&mut self, documents: Vec<Document>) -> Vec<Document> {
        let (instances, own): (Vec<_>, Vec<_>) = documents
            .into_iter()
            .partition(|d| d.class_id == PREFAB_INSTANCE);
        let (placeholders, own): (Vec<_>, Vec<_>) = own.into_iter().partition(|d| d.stripped);
        let mut out: Vec<Document> = own;
        let mut added = HashMap::new();
        for instance in &instances {
            let Some(guid) = source_guid(instance) else {
                continue;
            };
            let Some(source) = self.source(guid) else {
                continue;
            };
            let known = placeholders.iter().filter_map(|p| {
                let of = id_of(p.body.get("m_PrefabInstance"))
                    .or_else(|| id_of(p.body.get("m_PrefabInternal")))?;
                let object = id_of(p.body.get("m_CorrespondingSourceObject"))
                    .or_else(|| id_of(p.body.get("m_PrefabParentObject")))?;
                (of == instance.file_id).then_some((object, p.file_id))
            });
            let ids = instance_ids(&source, instance.file_id, known.collect());
            let mut copies = Copies::new(&source, &ids);
            let lost = copies.change(instance, &ids);
            if lost > 0 {
                let name = self.name(guid);
                self.warnings.push(format!(
                    "{name}: {lost} changes to it have nothing to change"
                ));
            }
            for a in modification(instance)
                .and_then(|m| m.get("m_AddedGameObjects"))
                .map_or(&[][..], Node::items)
            {
                let index = a.get("insertIndex").and_then(Node::as_i64);
                if let (Some(object), Some(index)) = (id_of(a.get("addedObject")), index) {
                    added.insert(object, index);
                }
            }
            out.extend(copies.documents.into_values());
        }
        drop_orphans(&mut out);
        connect(&mut out, &added);
        out
    }

    /// Makes references into model files point at the assets made of them.
    fn point_at_converted(&mut self, body: &mut Node) {
        change_references(body, &mut |r| {
            let guid = r.get("guid").and_then(Node::as_str)?;
            if !is_model(self.project, guid) {
                return None;
            }
            let id = id_of(Some(r))?;
            let converted = self.model(guid).and_then(|m| m.ids.get(&id));
            Some(converted.map_or_else(|| local_ref(0), |to| asset_ref(to.file_id, &to.guid, 2)))
        });
    }
}

fn modification(instance: &Document) -> Option<&Node> {
    instance.body.get("m_Modification")
}

/// The ID each object of `source` has in an instance. `known`: those its prefab spells out.
fn instance_ids(
    source: &[Document],
    instance: i64,
    mut known: HashMap<i64, i64>,
) -> HashMap<i64, i64> {
    let mut taken: HashSet<i64> = known.values().copied().collect();
    for d in source {
        known.entry(d.file_id).or_insert_with(|| {
            let mut id = (instance ^ d.file_id) & i64::MAX;
            while id == 0 || !taken.insert(id) {
                id = (id + 1) & i64::MAX;
            }
            id
        });
    }
    known
}

/// An instance's own copies of the objects of its source.
struct Copies {
    documents: BTreeMap<i64, Document>,
}

impl Copies {
    fn new(source: &[Document], ids: &HashMap<i64, i64>) -> Self {
        let copy = |d: &Document| {
            let mut d = d.clone();
            d.file_id = ids[&d.file_id];
            change_references(&mut d.body, &mut |r| {
                if r.get("guid").is_some() {
                    return None;
                }
                let id = id_of(Some(r))?;
                Some(local_ref(ids.get(&id).copied().unwrap_or(0)))
            });
            (d.file_id, d)
        };
        Copies {
            documents: source.iter().map(copy).collect(),
        }
    }

    /// Applies what the instance changes; returns how many changes found no object or field.
    fn change(&mut self, instance: &Document, ids: &HashMap<i64, i64>) -> usize {
        let Some(m) = modification(instance) else {
            return 0;
        };
        let list = |key: &str| m.get(key).map_or(&[][..], Node::items);
        let mut lost = 0;
        for change in list("m_Modifications") {
            let target = id_of(change.get("target")).and_then(|t| ids.get(&t));
            let object = target.and_then(|id| self.documents.get_mut(id));
            let path = change.get("propertyPath").and_then(Node::as_str);
            let (Some(object), Some(path)) = (object, path) else {
                lost += 1;
                continue;
            };
            let value = change.get("value").cloned().unwrap_or_else(|| text(""));
            let reference = change.get("objectReference").cloned();
            if set_property(&mut object.body, path, value, reference).is_none() {
                lost += 1;
            }
        }
        let removed = |key: &str| -> Vec<i64> {
            let objects = list(key).iter().filter_map(|r| id_of(Some(r)));
            objects.filter_map(|id| ids.get(&id).copied()).collect()
        };
        let mut gone: HashSet<i64> = removed("m_RemovedComponents").into_iter().collect();
        let mut below = removed("m_RemovedGameObjects");
        while let Some(object) = below.pop() {
            if !gone.insert(object) {
                continue;
            }
            for c in components(self.documents.get(&object)) {
                gone.insert(c);
                let children = self
                    .documents
                    .get(&c)
                    .and_then(|t| t.body.get("m_Children"));
                let transforms = children.map_or(&[][..], Node::items).iter();
                below.extend(transforms.filter_map(|t| {
                    let transform = self.documents.get(&id_of(Some(t))?)?;
                    id_of(transform.body.get("m_GameObject"))
                }));
            }
        }
        if !gone.is_empty() {
            self.documents.retain(|id, _| !gone.contains(id));
        }

        let parent = id_of(m.get("m_TransformParent"));
        for d in self.documents.values_mut() {
            if is_transform(d) && id_of(d.body.get("m_Father")).is_none() {
                d.body.set("m_Father", local_ref(parent.unwrap_or(0)));
            }
        }
        lost
    }
}

fn is_transform(d: &Document) -> bool {
    matches!(d.class_id, TRANSFORM | RECT_TRANSFORM)
}

fn components(game_object: Option<&Document>) -> Vec<i64> {
    let list = game_object.and_then(|g| g.body.get("m_Component"));
    let entries = list.map_or(&[][..], Node::items).iter();
    // Old files write `- 4: {fileID: …}` with the class as the key.
    let reference = |e: &Node| match e {
        Node::Map(m) => id_of(m.first().map(|(_, r)| r)),
        _ => None,
    };
    entries.filter_map(reference).collect()
}

/// Removes what hangs from objects that aren't there (parts of a prefab that is missing).
fn drop_orphans(documents: &mut Vec<Document>) {
    let mut present: HashSet<i64> = documents.iter().map(|d| d.file_id).collect();
    loop {
        let before = documents.len();
        documents.retain(|d| {
            let owner = ["m_Father", "m_GameObject"].map(|k| id_of(d.body.get(k)));
            let mut lost = owner.iter().flatten().any(|o| !present.contains(o));
            if d.class_id == GAME_OBJECT {
                lost = !components(Some(d)).iter().any(|c| present.contains(c));
            }
            if lost {
                present.remove(&d.file_id);
            }
            !lost
        });
        if documents.len() == before {
            return;
        }
    }
}

/// Makes the lists of children and components agree with what the objects say they belong to,
/// and drops references to objects that are gone. `inserted`: the place of transforms among
/// their siblings.
fn connect(documents: &mut [Document], inserted: &HashMap<i64, i64>) {
    let present: HashSet<i64> = documents.iter().map(|d| d.file_id).collect();
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut parts: HashMap<i64, Vec<i64>> = HashMap::new();
    for d in documents.iter_mut() {
        change_references(&mut d.body, &mut |r| {
            let gone = r.get("guid").is_none() && !present.contains(&id_of(Some(r))?);
            gone.then(|| local_ref(0))
        });
        for key in [
            "m_PrefabInstance",
            "m_CorrespondingSourceObject",
            "m_PrefabAsset",
        ] {
            if d.body.get(key).is_some() {
                d.body.set(key, local_ref(0));
            }
        }
        if let Some(object) = id_of(d.body.get("m_GameObject")) {
            parts.entry(object).or_default().push(d.file_id);
        }
        if is_transform(d)
            && let Some(parent) = id_of(d.body.get("m_Father"))
        {
            children.entry(parent).or_default().push(d.file_id);
        }
    }
    for d in documents.iter_mut() {
        if is_transform(d) {
            let mine = children.remove(&d.file_id).unwrap_or_default();
            let expected: HashSet<i64> = mine.iter().copied().collect();
            let listed = d.body.get("m_Children").map_or(&[][..], Node::items).iter();
            let mut order: Vec<i64> = Vec::with_capacity(mine.len());
            let mut placed = HashSet::with_capacity(mine.len());
            for id in listed.filter_map(|c| id_of(Some(c))) {
                if expected.contains(&id) && placed.insert(id) {
                    order.push(id);
                }
            }
            for id in mine.into_iter().filter(|id| !placed.contains(id)) {
                let place = inserted.get(&id).and_then(|i| usize::try_from(*i).ok());
                order.insert(place.unwrap_or(order.len()).min(order.len()), id);
            }
            let list = order.into_iter().map(local_ref).collect();
            d.body.set("m_Children", Node::Seq(list));
        } else if d.class_id == GAME_OBJECT {
            let mine = parts.remove(&d.file_id).unwrap_or_default();
            let expected: HashSet<i64> = mine.iter().copied().collect();
            let mut order = components(Some(d));
            order.retain(|c| expected.contains(c));
            let placed: HashSet<i64> = order.iter().copied().collect();
            order.extend(mine.into_iter().filter(|c| !placed.contains(c)));
            let entry = |c| map_of([("component", local_ref(c))]);
            let list = order.into_iter().map(entry).collect();
            d.body.set("m_Component", Node::Seq(list));
        }
    }
}

fn is_reference(n: &Node) -> bool {
    matches!(n, Node::Map(m) if m.first().is_some_and(|(k, _)| k == "fileID"))
}

fn visit_references(n: &Node, f: &mut dyn FnMut(&Node)) {
    match n {
        _ if is_reference(n) => f(n),
        Node::Map(m) => m.iter().for_each(|(_, v)| visit_references(v, f)),
        Node::Seq(s) => s.iter().for_each(|v| visit_references(v, f)),
        Node::Scalar(_) => {}
    }
}

/// Replaces every reference for which `f` returns another one.
fn change_references(n: &mut Node, f: &mut dyn FnMut(&Node) -> Option<Node>) {
    match n {
        _ if is_reference(n) => {
            if let Some(new) = f(n) {
                *n = new;
            }
        }
        Node::Map(m) => m.iter_mut().for_each(|(_, v)| change_references(v, f)),
        Node::Seq(s) => s.iter_mut().for_each(|v| change_references(v, f)),
        Node::Scalar(_) => {}
    }
}

/// Sets the field at a Unity property path (`m_Materials.Array.data[2]`, `m_LocalPosition.x`).
fn set_property(body: &mut Node, path: &str, value: Node, reference: Option<Node>) -> Option<()> {
    /// Largest list a change may grow a field to.
    const MAX_ITEMS: usize = 1 << 20;
    let mut at = body;
    let mut steps = path.split('.').peekable();
    while let Some(step) = steps.next() {
        if step == "Array"
            && let Some(next) = steps.peek()
        {
            if *next == "size" {
                let size: usize = value.as_str()?.parse().ok().filter(|n| *n <= MAX_ITEMS)?;
                resize(at.items_mut(), size);
                return Some(());
            }
            if let Some(i) = next.strip_prefix("data[").and_then(|i| i.strip_suffix(']')) {
                let i: usize = i.parse().ok().filter(|i| *i < MAX_ITEMS)?;
                steps.next();
                let items = at.items_mut();
                if i >= items.len() {
                    resize(items, i + 1);
                }
                at = &mut items[i];
                continue;
            }
        }
        if matches!(at, Node::Scalar(s) if !s.is_empty()) || matches!(at, Node::Seq(_)) {
            return None;
        }
        at = at.entry(step);
    }
    let points_somewhere = id_of(reference.as_ref()).is_some();
    *at = match reference {
        Some(r) if points_somewhere || is_reference(at) => r,
        _ => value,
    };
    Some(())
}

/// Like Unity, new items start out as copies of the last one.
fn resize(items: &mut Vec<Node>, size: usize) {
    let last = items.last().cloned().unwrap_or_else(|| text(""));
    items.resize(size, last);
}

/// An asset Unity writes as YAML, whose main object is `main`.
pub(crate) fn native_asset(path: String, guid: &str, main: i64, data: Vec<u8>) -> PackageAsset {
    let meta = format!(
        "fileFormatVersion: 2\nguid: {guid}\nNativeFormatImporter:\n  externalObjects: {{}}\n  \
         mainObjectFileID: {main}\n  userData: \n  assetBundleName: \n  assetBundleVariant: \n"
    );
    PackageAsset {
        path,
        data: Some(data.into()),
        meta: Some(meta.into_bytes().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INNER: &str = "11111111111111111111111111111111";
    const OUTER: &str = "22222222222222222222222222222222";

    const INNER_PREFAB: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!1 &100
GameObject:
  m_Component:
  - component: {fileID: 400}
  m_Name: Hat
  m_IsActive: 1
--- !u!4 &400
Transform:
  m_GameObject: {fileID: 100}
  m_LocalPosition: {x: 1, y: 2, z: 3}
  m_Children:
  - {fileID: 401}
  m_Father: {fileID: 0}
--- !u!1 &101
GameObject:
  m_Component:
  - component: {fileID: 401}
  - component: {fileID: 1370}
  m_Name: Brim
  m_IsActive: 1
--- !u!4 &401
Transform:
  m_GameObject: {fileID: 101}
  m_LocalPosition: {x: 0, y: 0, z: 0}
  m_Children: []
  m_Father: {fileID: 400}
--- !u!137 &1370
SkinnedMeshRenderer:
  m_GameObject: {fileID: 101}
  m_Materials:
  - {fileID: 2100000, guid: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa, type: 2}
  m_RootBone: {fileID: 400}
";

    /// Holds the hat, moved, with another material, a second one, and a child on its brim.
    const OUTER_PREFAB: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!1 &1
GameObject:
  m_Component:
  - component: {fileID: 4}
  m_Name: Avatar
--- !u!4 &4
Transform:
  m_GameObject: {fileID: 1}
  m_Children:
  - {fileID: 9400}
  m_Father: {fileID: 0}
--- !u!1 &7
GameObject:
  m_Component:
  - component: {fileID: 8}
  m_Name: Feather
--- !u!4 &8
Transform:
  m_GameObject: {fileID: 7}
  m_Children: []
  m_Father: {fileID: 9401}
--- !u!1001 &5000
PrefabInstance:
  m_Modification:
    m_TransformParent: {fileID: 4}
    m_Modifications:
    - target: {fileID: 400, guid: 11111111111111111111111111111111, type: 3}
      propertyPath: m_LocalPosition.y
      value: 9
      objectReference: {fileID: 0}
    - target: {fileID: 1370, guid: 11111111111111111111111111111111, type: 3}
      propertyPath: m_Materials.Array.size
      value: 2
      objectReference: {fileID: 0}
    - target: {fileID: 1370, guid: 11111111111111111111111111111111, type: 3}
      propertyPath: m_Materials.Array.data[1]
      value:
      objectReference: {fileID: 2100000, guid: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb, type: 2}
    - target: {fileID: 77, guid: 11111111111111111111111111111111, type: 3}
      propertyPath: m_Name
      value: gone
      objectReference: {fileID: 0}
    m_RemovedComponents: []
  m_SourcePrefab: {fileID: 100100000, guid: 11111111111111111111111111111111, type: 3}
--- !u!4 &9400 stripped
Transform:
  m_CorrespondingSourceObject: {fileID: 400, guid: 11111111111111111111111111111111, type: 3}
  m_PrefabInstance: {fileID: 5000}
--- !u!4 &9401 stripped
Transform:
  m_CorrespondingSourceObject: {fileID: 401, guid: 11111111111111111111111111111111, type: 3}
  m_PrefabInstance: {fileID: 5000}
";

    fn project(outer: &str) -> Project {
        let asset = |path: &str, text: &str| PackageAsset {
            path: path.into(),
            data: Some(text.as_bytes().into()),
            meta: None,
        };
        let assets = [
            (INNER.into(), asset("Assets/Hat.prefab", INNER_PREFAB)),
            (OUTER.into(), asset("Assets/Avatar.prefab", outer)),
        ];
        Project::from_assets(assets.into())
    }

    fn flat(outer: &str) -> (HashMap<i64, Document>, Vec<String>) {
        let mut p = project(outer);
        let warnings = flatten(&mut p, "Assets/Avatar.prefab").unwrap();
        let documents = p.documents(OUTER).unwrap().unwrap();
        (
            documents.into_iter().map(|d| (d.file_id, d)).collect(),
            warnings,
        )
    }

    fn ids(n: Option<&Node>) -> Vec<i64> {
        let items = n.map_or(&[][..], Node::items).iter();
        items.filter_map(|c| id_of(Some(c))).collect()
    }

    #[test]
    fn instances_become_objects() {
        let (d, warnings) = flat(OUTER_PREFAB);
        assert!(
            d.values()
                .all(|d| !d.stripped && d.class_id != PREFAB_INSTANCE)
        );
        assert_eq!(ids(d[&4].body.get("m_Children")), [9400]);
        let hat = &d[&9400].body;
        assert_eq!(id_of(hat.get("m_Father")), Some(4));
        assert_eq!(hat.get("m_LocalPosition").unwrap().get("y"), Some(&text(9)));
        assert_eq!(ids(hat.get("m_Children")), [9401]);
        assert_eq!(ids(d[&9401].body.get("m_Children")), [8]);
        let renderer = &d[&(5000 ^ 1370)].body;
        assert_eq!(id_of(renderer.get("m_RootBone")), Some(9400));
        assert_eq!(id_of(renderer.get("m_GameObject")), Some(5000 ^ 101));
        let materials = renderer.get("m_Materials").unwrap().items();
        let guids: Vec<_> = materials
            .iter()
            .map(|m| m.get("guid").and_then(Node::as_str))
            .collect();
        assert_eq!(guids, [Some(&*"a".repeat(32)), Some(&*"b".repeat(32))]);
        assert_eq!(
            warnings,
            ["Assets/Hat.prefab: 1 changes to it have nothing to change"]
        );
    }

    #[test]
    fn removed_objects_take_what_is_below_them_along() {
        let brim = "{fileID: 101, guid: 11111111111111111111111111111111, type: 3}";
        let outer = OUTER_PREFAB.replace(
            "    m_RemovedComponents: []\n",
            &format!("    m_RemovedComponents: []\n    m_RemovedGameObjects:\n    - {brim}\n"),
        );
        let (d, _) = flat(&outer);
        assert!(!d.contains_key(&9401) && !d.contains_key(&(5000 ^ 1370)));
        assert!(ids(d[&9400].body.get("m_Children")).is_empty());
    }

    #[test]
    fn a_missing_prefab_is_reported_and_left_out() {
        let outer = OUTER_PREFAB.replace(INNER, &"9".repeat(32));
        let (d, warnings) = flat(&outer);
        assert!(ids(d[&4].body.get("m_Children")).is_empty());
        assert!(!d.contains_key(&7) && !d.contains_key(&8));
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_plain_prefab_keeps_its_bytes() {
        let mut p = project(OUTER_PREFAB);
        assert!(flatten(&mut p, "Assets/Hat.prefab").unwrap().is_empty());
        assert_eq!(
            p.assets[INNER].data.as_deref(),
            Some(INNER_PREFAB.as_bytes())
        );
    }
}
