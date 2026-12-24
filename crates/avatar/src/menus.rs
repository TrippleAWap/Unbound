//! Writing expression parameters and the expressions menu back to their assets.

use std::collections::HashSet;

use import::avatar::split_object_key;
use import::controller::ExpressionParameter;
use import::menu::{
    ControlType, MAX_CONTROLS, MENU_FILE_ID as MAIN, Menu, MenuControl, MenuLabel, MenuTree,
};
use import::sdk::{SDK3A, script_ref};
use import::yaml::Node;
use import::yaml_edit::{YamlFile, asset_ref, flag, float, local_ref, map_of, text};

use crate::assets::{self, template};
use crate::session::param_bits;
use crate::{MAX_PARAMETER_BITS, Session};

fn icon(guid: &Option<String>) -> Node {
    match guid {
        Some(g) => asset_ref(2_800_000, g, 3),
        None => local_ref(0),
    }
}

fn named(name: &str) -> Node {
    map_of([("name", text(name))])
}

/// Sets `key` unless it already reads as `v`: what the file says stays as written.
fn update(n: &mut Node, key: &str, same: bool, v: Node) {
    if !same || n.get(key).is_none() {
        n.set(key, v);
    }
}

impl Session {
    /// An object of an SDK ScriptableObject class with only its header.
    fn sdk_object(&self, class: &str, path: &str) -> Result<Node, String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let mut b = template(
            "m_ObjectHideFlags: 0
m_CorrespondingSourceObject: {fileID: 0}
m_PrefabInstance: {fileID: 0}
m_PrefabAsset: {fileID: 0}
m_GameObject: {fileID: 0}
m_Enabled: 1
m_EditorHideFlags: 0
",
        );
        b.set("m_Script", script_ref(self.project.trees(), class, SDK3A)?);
        b.set("m_Name", text(name.trim_end_matches(".asset")));
        b.set("m_EditorClassIdentifier", text(""));
        Ok(b)
    }

    /// Where a new asset of this avatar goes: an unused path and its GUID.
    pub(crate) fn new_asset(&self, name: &str, ext: &str) -> (String, String) {
        let stem = self.prefab().rsplit('/').next().unwrap_or("Avatar");
        let stem = assets::file_name(stem.trim_end_matches(".prefab"));
        let folder = format!("{}/{stem}", assets::FOLDER);
        assets::free_path(&self.project, &folder, name, ext)
    }

    /// The avatar's parameters asset, made and set on the descriptor if it has none.
    fn parameters_asset(&mut self) -> Result<String, String> {
        let d = self.descriptor.as_ref();
        if let Some(g) = d.and_then(|d| d.expression_parameters.clone()) {
            return Ok(g);
        }
        let (path, guid) = self.new_asset("Parameters", "asset");
        let mut b = self.sdk_object("VRCExpressionParameters", &path)?;
        b.set("isEmpty", text(0));
        b.set("parameters", Node::Seq(Vec::new()));
        let mut y = YamlFile::new();
        y.push(114, MAIN, "MonoBehaviour", &b)?;
        self.put(&guid, assets::native(&path, &guid, MAIN, y.to_bytes()));
        self.edit_descriptor(|b| {
            b.set("customExpressions", text(1));
            b.set("expressionParameters", asset_ref(MAIN, &guid, 2));
            Ok(())
        })?;
        Ok(guid)
    }

    pub(crate) fn set_parameters(&mut self, new: &[ExpressionParameter]) -> Result<(), String> {
        let mut seen = HashSet::new();
        for p in new {
            if p.name.is_empty() || p.name.trim() != p.name {
                return Err(format!("{:?} can't name a parameter", p.name));
            }
            if !seen.insert(&p.name) {
                return Err(format!("two parameters are called {}", p.name));
            }
            if !(0..=2).contains(&p.value_type) {
                return Err(format!("{}: unknown type {}", p.name, p.value_type));
            }
            if !p.default.is_finite() {
                return Err(format!("{}: the default must be finite", p.name));
            }
        }
        let bits = |p: &[ExpressionParameter]| p.iter().map(param_bits).sum::<u32>();
        let cost = bits(new);
        // An avatar already over the limit may still be brought down step by step.
        if cost > MAX_PARAMETER_BITS && cost > bits(&self.parameters) {
            return Err(format!(
                "synced parameters would take {cost} of VRChat's {MAX_PARAMETER_BITS} bits; make some local, or use bools"
            ));
        }
        let guid = self.parameters_asset()?;
        let old = self.parameters.clone();
        self.edit_asset(&guid, |y| {
            let id = object_with(y, "parameters")?;
            y.edit(id, |b| {
                let list = b.entry("parameters").items_mut();
                let was = std::mem::take(list);
                for p in new {
                    let mut n = was
                        .iter()
                        .find(|n| n.get("name").and_then(Node::as_str) == Some(&p.name))
                        .cloned()
                        .unwrap_or_else(|| named(&p.name));
                    let o = old.iter().find(|o| o.name == p.name);
                    let same = |f: &dyn Fn(&ExpressionParameter) -> bool| o.is_some_and(f);
                    let kept = same(&|o| o.value_type == p.value_type);
                    update(&mut n, "valueType", kept, text(p.value_type));
                    let kept = same(&|o| o.saved == p.saved);
                    update(&mut n, "saved", kept, flag(p.saved));
                    let kept = same(&|o| o.default == p.default);
                    update(&mut n, "defaultValue", kept, float(p.default));
                    let kept = same(&|o| o.synced == p.synced);
                    update(&mut n, "networkSynced", kept, flag(p.synced));
                    list.push(n);
                }
                Ok(())
            })
        })?;
        self.parameters = new.to_vec();
        self.mark_animation();
        Ok(())
    }

    /// Writes the menus reachable from the root. New menus (no GUID, or one not in the
    /// package) become assets; the tree comes back with their GUIDs, without unreachable new
    /// menus.
    pub(crate) fn set_menus(&mut self, new: MenuTree) -> Result<MenuTree, String> {
        let n = new.menus.len();
        let mut controls = new.menus.iter().flat_map(|m| &m.controls);
        if new.root >= n || controls.any(|c| c.sub_menu.is_some_and(|s| s >= n)) {
            return Err("a menu index is out of range".into());
        }
        let mut new = reachable(new);
        let mut guids = HashSet::new();
        for m in &new.menus {
            if m.controls.len() > MAX_CONTROLS {
                return Err(format!(
                    "menu {} has {} controls; VRChat shows {MAX_CONTROLS}",
                    m.name,
                    m.controls.len()
                ));
            }
            if m.controls.iter().any(|c| !c.value.is_finite()) {
                return Err(format!("menu {}: values must be finite", m.name));
            }
            if m.guid.as_ref().is_some_and(|g| !guids.insert(g.clone())) {
                return Err(format!("menu {} is listed twice", m.name));
            }
        }
        // Assets for the new menus first: controls refer to them.
        for i in 0..new.menus.len() {
            let m = &new.menus[i];
            let exists = |g: &String| self.project.assets.contains_key(split_object_key(g).0);
            if m.guid.as_ref().is_some_and(exists) {
                continue;
            }
            let name = if m.name.is_empty() { "Menu" } else { &m.name };
            let (path, free) = self.new_asset(name, "asset");
            let guid = (m.guid.as_deref()).map_or(free, |g| split_object_key(g).0.to_owned());
            let mut b = self.sdk_object("VRCExpressionsMenu", &path)?;
            b.set("controls", Node::Seq(Vec::new()));
            let mut y = YamlFile::new();
            y.push(114, MAIN, "MonoBehaviour", &b)?;
            self.put(&guid, assets::native(&path, &guid, MAIN, y.to_bytes()));
            new.menus[i].guid = Some(guid);
        }
        let old = self.menu.clone();
        for m in &new.menus {
            let key = m.guid.as_ref().expect("set above");
            let was = old.menus.iter().find(|o| o.guid.as_ref() == Some(key));
            let (guid, id) = split_object_key(key);
            let same_controls = was.is_some_and(|o| {
                o.controls.len() == m.controls.len()
                    && o.controls
                        .iter()
                        .zip(&m.controls)
                        .all(|(a, b)| unchanged((&old, a), (&new, b)))
            });
            let same_name = was.is_some_and(|o| o.name == m.name);
            if same_controls && same_name {
                continue;
            }
            let olds: &[MenuControl] = was.map_or(&[], |o| &o.controls);
            self.edit_asset(guid, |y| {
                let id = id.map_or_else(|| object_with(y, "controls"), Ok)?;
                y.edit(id, |b| {
                    if !same_name {
                        b.set("m_Name", text(&m.name));
                    }
                    if same_controls {
                        return Ok(());
                    }
                    let list = b.entry("controls").items_mut();
                    let nodes = std::mem::take(list);
                    if nodes.len() != olds.len() {
                        return Err(format!(
                            "menu {} has controls this editor can't read, so it won't rewrite it",
                            m.name
                        ));
                    }
                    for (c, from) in m.controls.iter().zip(origins((&old, olds), (&new, m))) {
                        let sub = opens(&new, c);
                        let Some(j) = from else {
                            let mut n = named(&c.name);
                            write_control(&mut n, c, (sub, guid), None);
                            list.push(n);
                            continue;
                        };
                        let mut n = nodes[j].clone();
                        if !unchanged((&old, &olds[j]), (&new, c)) {
                            let was = (&olds[j], opens(&old, &olds[j]));
                            write_control(&mut n, c, (sub, guid), Some(was));
                        }
                        list.push(n);
                    }
                    Ok(())
                })
            })?;
        }
        let root = new.menus[new.root].guid.clone().expect("set above");
        let d = self.descriptor.as_ref();
        if d.and_then(|d| d.expressions_menu.as_ref()) != Some(&root) {
            self.edit_descriptor(|b| {
                b.set("customExpressions", text(1));
                b.set("expressionsMenu", menu_ref(&root, None));
                Ok(())
            })?;
        }
        new.warnings = old.warnings;
        self.menu = new.clone();
        Ok(new)
    }
}

/// The file's object with this field.
fn object_with(y: &YamlFile, field: &str) -> Result<i64, String> {
    y.ids()
        .filter(|(c, _)| *c == 114)
        .find(|(_, id)| y.document(*id).is_ok_and(|d| d.body.get(field).is_some()))
        .map(|(_, id)| id)
        .ok_or_else(|| format!("no object with {field}"))
}

/// A reference to the menu `key` from a field of the file `within`.
fn menu_ref(key: &str, within: Option<&str>) -> Node {
    let (guid, id) = split_object_key(key);
    let id = id.unwrap_or(MAIN);
    if within == Some(guid) {
        local_ref(id)
    } else {
        asset_ref(id, guid, 2)
    }
}

/// The key of the sub-menu a control opens.
fn opens<'t>(t: &'t MenuTree, c: &MenuControl) -> Option<&'t String> {
    c.sub_menu.and_then(|s| t.menus[s].guid.as_ref())
}

/// Whether a control is the same in both trees (whose sub-menu indices differ).
fn unchanged((ta, a): (&MenuTree, &MenuControl), (tb, b): (&MenuTree, &MenuControl)) -> bool {
    let bare = |c: &MenuControl| MenuControl {
        sub_menu: None,
        ..c.clone()
    };
    bare(a) == bare(b) && opens(ta, a) == opens(tb, b)
}

/// The old control each of `m`'s controls continues, so its unknown fields are kept: the same
/// one if it only moved, else one of the same name, else the one at its place.
fn origins(
    (old, olds): (&MenuTree, &[MenuControl]),
    (new, m): (&MenuTree, &Menu),
) -> Vec<Option<usize>> {
    let mut free = vec![true; olds.len()];
    let mut from = vec![None; m.controls.len()];
    for round in 0..3 {
        for (i, c) in m.controls.iter().enumerate() {
            if from[i].is_some() {
                continue;
            }
            from[i] = (0..olds.len()).find(|&j| {
                free[j]
                    && match round {
                        0 => unchanged((old, &olds[j]), (new, c)),
                        1 => olds[j].name == c.name,
                        _ => i == j && olds.len() == m.controls.len(),
                    }
            });
            if let Some(j) = from[i] {
                free[j] = false;
            }
        }
    }
    from
}

/// The tree without new menus nothing opens (made in the editor and left unused).
fn reachable(t: MenuTree) -> MenuTree {
    let keep: Vec<usize> = (0..t.menus.len())
        .filter(|&i| t.menus[i].guid.is_some() || t.path_to(i).is_some())
        .collect();
    let at = |i: usize| keep.iter().position(|&k| k == i);
    let root = at(t.root).expect("the root is reachable");
    let mut menus: Vec<Menu> = keep.iter().map(|&k| t.menus[k].clone()).collect();
    for c in menus.iter_mut().flat_map(|m| &mut m.controls) {
        c.sub_menu = c.sub_menu.and_then(at);
    }
    MenuTree {
        menus,
        root,
        warnings: t.warnings,
    }
}

/// Writes a control's fields over `n`; `sub`: the sub-menu it opens and the file it is in. `old`: what `n` read as, and the sub-menu it opened.
fn write_control(
    n: &mut Node,
    c: &MenuControl,
    (sub, file): (Option<&String>, &str),
    old: Option<(&MenuControl, Option<&String>)>,
) {
    let is = |f: &dyn Fn(&MenuControl) -> bool| old.is_some_and(|(o, _)| f(o));
    n.set("name", text(&c.name));
    update(n, "icon", is(&|o| o.icon == c.icon), icon(&c.icon));
    n.set("type", text(c.ty.id()));
    let kept = is(&|o| o.parameter == c.parameter);
    update(n, "parameter", kept, named(&c.parameter));
    update(n, "value", is(&|o| o.value == c.value), float(c.value));
    if n.get("style").is_none() {
        n.set("style", text(0));
    }
    // A sub-menu that isn't in the package reads as none; its reference stays unless the
    // control became something else.
    let kept = old.is_some_and(|(o, s)| s == sub && o.ty == c.ty) && c.ty == ControlType::SubMenu;
    let r = sub.map_or_else(|| local_ref(0), |key| menu_ref(key, Some(file)));
    update(n, "subMenu", kept, r);
    let kept = is(&|o| o.sub_parameters == c.sub_parameters);
    let list = c.sub_parameters.iter().map(|p| named(p)).collect();
    update(n, "subParameters", kept, Node::Seq(list));
    let label = |l: &MenuLabel| map_of([("name", text(&l.name)), ("icon", icon(&l.icon))]);
    let list = c.labels.iter().map(label).collect();
    update(n, "labels", is(&|o| o.labels == c.labels), Node::Seq(list));
}
