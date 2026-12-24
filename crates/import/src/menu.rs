//! VRChat Expressions Menus (`VRCExpressionsMenu` MonoBehaviour assets): the radial
//! action menu, as a tree of menus linked by sub-menu controls.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::avatar::{object_key, split_object_key};
use crate::controller::{f32_of, i64_of, reference, str_of};
use crate::project::Project;
use crate::yaml::{Document, Node};

/// File ID of the menu of a file with one menu.
pub const MENU_FILE_ID: i64 = 11_400_000;

/// What [`Menu::guid`] calls a menu: its file's GUID, and `guid:file ID` for one that shares its
/// file with other objects.
pub fn menu_key(guid: &str, file_id: i64) -> String {
    object_key(guid, file_id, MENU_FILE_ID)
}

/// The [`menu_key`] of the menu a field of the file `within` names.
pub(crate) fn menu_reference(n: Option<&Node>, within: Option<&str>) -> Option<String> {
    let (id, guid) = reference(n)?;
    Some(menu_key(guid.as_deref().or(within)?, id))
}

/// VRChat shows at most this many controls in one menu.
pub const MAX_CONTROLS: usize = 8;

/// `VRCExpressionsMenu.Control.ControlType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlType {
    Button,
    Toggle,
    SubMenu,
    TwoAxisPuppet,
    FourAxisPuppet,
    RadialPuppet,
}

impl ControlType {
    pub const ALL: [ControlType; 6] = [
        ControlType::Button,
        ControlType::Toggle,
        ControlType::SubMenu,
        ControlType::TwoAxisPuppet,
        ControlType::FourAxisPuppet,
        ControlType::RadialPuppet,
    ];

    /// From the serialized `type` value.
    pub fn from_id(id: i64) -> Option<Self> {
        Some(match id {
            101 => ControlType::Button,
            102 => ControlType::Toggle,
            103 => ControlType::SubMenu,
            201 => ControlType::TwoAxisPuppet,
            202 => ControlType::FourAxisPuppet,
            203 => ControlType::RadialPuppet,
            _ => return None,
        })
    }

    /// The serialized `type` value.
    pub fn id(self) -> i64 {
        match self {
            ControlType::Button => 101,
            ControlType::Toggle => 102,
            ControlType::SubMenu => 103,
            ControlType::TwoAxisPuppet => 201,
            ControlType::FourAxisPuppet => 202,
            ControlType::RadialPuppet => 203,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ControlType::Button => "Button",
            ControlType::Toggle => "Toggle",
            ControlType::SubMenu => "Sub-menu",
            ControlType::TwoAxisPuppet => "Two-axis puppet",
            ControlType::FourAxisPuppet => "Four-axis puppet",
            ControlType::RadialPuppet => "Radial puppet",
        }
    }

    /// How many `subParameters` the control drives.
    pub fn sub_parameter_count(self) -> usize {
        match self {
            ControlType::RadialPuppet => 1,
            ControlType::TwoAxisPuppet => 2,
            ControlType::FourAxisPuppet => 4,
            _ => 0,
        }
    }

    /// Names of the sub-parameters, in order.
    pub fn sub_parameter_names(self) -> &'static [&'static str] {
        match self {
            ControlType::RadialPuppet => &["Rotation"],
            ControlType::TwoAxisPuppet => &["Horizontal", "Vertical"],
            ControlType::FourAxisPuppet => &["Up", "Right", "Down", "Left"],
            _ => &[],
        }
    }

    /// How many direction `labels` the control shows.
    pub fn label_count(self) -> usize {
        match self {
            ControlType::TwoAxisPuppet | ControlType::FourAxisPuppet => 4,
            _ => 0,
        }
    }
}

/// A puppet direction label.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MenuLabel {
    pub name: String,
    /// Texture GUID.
    pub icon: Option<String>,
}

/// One slice of a menu.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MenuControl {
    pub name: String,
    /// Texture GUID.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(rename = "type")]
    pub ty: ControlType,
    /// The parameter set while the control is active (may be empty).
    #[serde(default)]
    pub parameter: String,
    #[serde(default = "one")]
    pub value: f32,
    /// Index into [`MenuTree::menus`] for sub-menu controls.
    #[serde(default)]
    pub sub_menu: Option<usize>,
    #[serde(default)]
    pub sub_parameters: Vec<String>,
    #[serde(default)]
    pub labels: Vec<MenuLabel>,
}

fn one() -> f32 {
    1.0
}

impl MenuControl {
    pub fn new(ty: ControlType, name: impl Into<String>) -> Self {
        MenuControl {
            name: name.into(),
            icon: None,
            ty,
            parameter: String::new(),
            value: 1.0,
            sub_menu: None,
            sub_parameters: vec![String::new(); ty.sub_parameter_count()],
            labels: vec![MenuLabel::default(); ty.label_count()],
        }
    }

    /// Changes the type, resizing sub-parameters and labels to fit.
    pub fn set_type(&mut self, ty: ControlType) {
        self.ty = ty;
        self.sub_parameters
            .resize(ty.sub_parameter_count(), String::new());
        self.labels.resize(ty.label_count(), MenuLabel::default());
        if ty != ControlType::SubMenu {
            self.sub_menu = None;
        }
    }
}

/// One menu asset.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Menu {
    /// [`menu_key`]; `None` for menus created in the editor.
    pub guid: Option<String>,
    pub name: String,
    pub controls: Vec<MenuControl>,
}

/// Every menu reachable from the avatar's root menu.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct MenuTree {
    pub menus: Vec<Menu>,
    pub root: usize,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

impl MenuTree {
    /// A tree with one empty root menu.
    pub fn empty() -> Self {
        MenuTree {
            menus: vec![Menu {
                guid: None,
                name: "Root".into(),
                controls: Vec::new(),
            }],
            root: 0,
            warnings: Vec::new(),
        }
    }

    /// The menu indices from the root to `target` (inclusive), if reachable.
    pub fn path_to(&self, target: usize) -> Option<Vec<usize>> {
        let mut prev = vec![None; self.menus.len()];
        let mut seen = vec![false; self.menus.len()];
        let mut queue = std::collections::VecDeque::from([self.root]);
        seen[self.root] = true;
        while let Some(m) = queue.pop_front() {
            if m == target {
                let mut path = vec![m];
                let mut at = m;
                while let Some(p) = prev[at] {
                    path.push(p);
                    at = p;
                }
                path.reverse();
                return Some(path);
            }
            for c in &self.menus[m].controls {
                if let Some(s) = c.sub_menu.filter(|&s| s < self.menus.len() && !seen[s]) {
                    seen[s] = true;
                    prev[s] = Some(m);
                    queue.push_back(s);
                }
            }
        }
        None
    }
}

/// A parsed menu whose sub-menus are still keys.
struct RawMenu {
    name: String,
    controls: Vec<(MenuControl, Option<String>)>,
    warnings: Vec<String>,
}

fn guid(n: Option<&Node>) -> Option<String> {
    reference(n).and_then(|r| r.1)
}

fn parse_menu(body: &Node, file: &str) -> RawMenu {
    let mut warnings = Vec::new();
    let name = str_of(body, "m_Name");
    let mut controls = Vec::new();
    for c in body.get("controls").map(Node::items).unwrap_or(&[]) {
        let cname = str_of(c, "name");
        let id = i64_of(c, "type");
        let Some(ty) = ControlType::from_id(id) else {
            warnings.push(format!("{name}: control \"{cname}\" has unknown type {id}"));
            continue;
        };
        let param = |n: &Node| {
            n.get("name")
                .and_then(Node::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let mut control = MenuControl {
            name: cname,
            icon: guid(c.get("icon")),
            ty,
            parameter: c.get("parameter").map(param).unwrap_or_default(),
            value: f32_of(c, "value"),
            sub_menu: None,
            sub_parameters: c
                .get("subParameters")
                .map(Node::items)
                .unwrap_or(&[])
                .iter()
                .map(param)
                .collect(),
            labels: c
                .get("labels")
                .map(Node::items)
                .unwrap_or(&[])
                .iter()
                .map(|l| MenuLabel {
                    name: str_of(l, "name"),
                    icon: guid(l.get("icon")),
                })
                .collect(),
        };
        control.sub_parameters.resize(
            ty.sub_parameter_count().max(control.sub_parameters.len()),
            String::new(),
        );
        control.labels.resize(
            ty.label_count().max(control.labels.len()),
            MenuLabel::default(),
        );
        let sub = (ty == ControlType::SubMenu)
            .then(|| menu_reference(c.get("subMenu"), Some(file)))
            .flatten();
        controls.push((control, sub));
    }
    RawMenu {
        name,
        controls,
        warnings,
    }
}

/// Loads the menu tree rooted at the menu `root` (a [`menu_key`]), following sub-menus.
/// Missing or unreadable sub-menus become warnings and leave the control unlinked.
pub fn expressions_menu(project: &Project, root: &str) -> Result<MenuTree, String> {
    let mut files: HashMap<String, Vec<Document>> = HashMap::new();
    load(root, |key| {
        let (g, id) = split_object_key(key);
        let docs = match files.entry(g.to_owned()) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(
                project
                    .documents(g)?
                    .ok_or_else(|| format!("{g} has no data"))?,
            ),
        };
        let doc = menu_document(docs, id).ok_or_else(|| format!("{key} is not a menu"))?;
        let mut raw = parse_menu(&doc.body, g);
        if raw.name.is_empty() {
            raw.name = project
                .assets
                .get(g)
                .map(|a| {
                    a.path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&a.path)
                        .trim_end_matches(".asset")
                        .to_string()
                })
                .unwrap_or_default();
        }
        Ok(raw)
    })
}

/// The document of a file's menu `id`, or of its first one.
fn menu_document(docs: &[Document], id: Option<i64>) -> Option<&Document> {
    docs.iter()
        .filter(|d| d.class_id == 114 && d.body.get("controls").is_some())
        .find(|d| id.is_none_or(|id| d.file_id == id))
}

fn load(
    root_guid: &str,
    mut read: impl FnMut(&str) -> Result<RawMenu, String>,
) -> Result<MenuTree, String> {
    let mut tree = MenuTree::default();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut pending: Vec<(usize, Vec<Option<String>>)> = Vec::new();
    let root = read(root_guid)?;
    let mut queue = vec![(root_guid.to_string(), root)];
    index.insert(root_guid.to_string(), 0);
    while let Some((g, raw)) = queue.pop() {
        let at = index[&g];
        if tree.menus.len() <= at {
            tree.menus.resize_with(at + 1, Menu::default);
        }
        tree.warnings.extend(raw.warnings);
        let mut subs = Vec::new();
        let mut controls = Vec::new();
        for (c, sub) in raw.controls {
            if let Some(s) = &sub
                && !index.contains_key(s)
            {
                match read(s) {
                    Ok(m) => {
                        let i = index.len();
                        index.insert(s.clone(), i);
                        queue.push((s.clone(), m));
                    }
                    Err(e) => tree
                        .warnings
                        .push(format!("{}: sub-menu \"{}\": {e}", raw.name, c.name)),
                }
            }
            subs.push(sub);
            controls.push(c);
        }
        tree.menus[at] = Menu {
            guid: Some(g),
            name: raw.name,
            controls,
        };
        pending.push((at, subs));
    }
    for (at, subs) in pending {
        for (c, sub) in tree.menus[at].controls.iter_mut().zip(subs) {
            c.sub_menu = sub.and_then(|s| index.get(&s).copied());
        }
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "%YAML 1.1
--- !u!114 &11400000
MonoBehaviour:
  m_Name: Root
  controls:
  - name: Hat
    icon: {fileID: 2800000, guid: aaaa, type: 3}
    type: 102
    parameter:
      name: HatOn
    value: 1
    style: 0
    subMenu: {fileID: 0}
    subParameters: []
    labels: []
  - name: Closet
    icon: {fileID: 0}
    type: 103
    parameter:
      name:
    value: 1
    style: 0
    subMenu: {fileID: 11400000, guid: sub1, type: 2}
    subParameters: []
    labels: []
  - name: Lost
    icon: {fileID: 0}
    type: 103
    parameter:
      name:
    value: 1
    style: 0
    subMenu: {fileID: 11400000, guid: missing, type: 2}
    subParameters: []
    labels: []
";

    const SUB: &str = "%YAML 1.1
--- !u!114 &11400000
MonoBehaviour:
  m_Name: Closet
  controls:
  - name: Look
    icon: {fileID: 0}
    type: 201
    parameter:
      name:
    value: 1
    style: 0
    subMenu: {fileID: 0}
    subParameters:
    - name: LookX
    - name: LookY
    labels:
    - name: Up
      icon: {fileID: 0}
  - name: Back
    icon: {fileID: 0}
    type: 103
    parameter:
      name:
    value: 1
    style: 0
    subMenu: {fileID: 11400000, guid: root, type: 2}
    subParameters: []
    labels: []
  - name: Odd
    type: 999
";

    fn read(g: &str) -> Result<RawMenu, String> {
        let text = match g {
            "root" => ROOT,
            "sub1" => SUB,
            _ => return Err("missing".into()),
        };
        let docs = crate::yaml::parse(text).map_err(|e| e.to_string())?;
        Ok(parse_menu(&docs[0].body, g))
    }

    #[test]
    fn loads_tree_with_cycles_and_missing() {
        let t = load("root", read).unwrap();
        assert_eq!(t.menus.len(), 2);
        let root = &t.menus[t.root];
        assert_eq!(root.name, "Root");
        assert_eq!(root.controls.len(), 3);
        assert_eq!(root.controls[0].ty, ControlType::Toggle);
        assert_eq!(root.controls[0].parameter, "HatOn");
        assert_eq!(root.controls[0].value, 1.0);
        assert_eq!(root.controls[0].icon.as_deref(), Some("aaaa"));
        assert_eq!(root.controls[1].sub_menu, Some(1));
        assert_eq!(root.controls[2].sub_menu, None);
        let sub = &t.menus[1];
        assert_eq!(sub.controls.len(), 2, "unknown type skipped");
        assert_eq!(sub.controls[0].sub_parameters, ["LookX", "LookY"]);
        assert_eq!(sub.controls[0].labels.len(), 4);
        assert_eq!(sub.controls[0].labels[0].name, "Up");
        assert_eq!(sub.controls[1].sub_menu, Some(0), "cycle back to root");
        assert_eq!(t.warnings.len(), 2, "{:?}", t.warnings);
        assert_eq!(t.path_to(1), Some(vec![0, 1]));
    }

    #[test]
    fn set_type_resizes() {
        let mut c = MenuControl::new(ControlType::FourAxisPuppet, "x");
        assert_eq!(c.sub_parameters.len(), 4);
        c.set_type(ControlType::RadialPuppet);
        assert_eq!(c.sub_parameters.len(), 1);
        assert!(c.labels.is_empty());
        for t in ControlType::ALL {
            assert_eq!(ControlType::from_id(t.id()), Some(t));
        }
    }
}
