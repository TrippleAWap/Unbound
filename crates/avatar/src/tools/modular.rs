//! Modular Avatar's components: what they ask for, read from their serialized fields.

use std::collections::{BTreeMap, HashMap, HashSet};

use import::controller::ExpressionParameter;
use import::menu::{ControlType, MenuControl, MenuLabel};
use import::yaml::Node;
use import::yaml_edit::local_ref;

use super::animators::{ANIMATOR, Animators, Merge, Work};
use super::armature::{Align, Joined, Rule, join};
use super::condition::Condition;
use super::cutting::{Sections, has_shape};
use super::docs::{asset, boolean, integer, items, local, material, menu_asset, number, string};
use super::effects::{Binding, Effect, Reaction, Shapes, Value, animated_objects, renderer};
use super::menu::{Menus, rename_control};
use super::scene::{Pose, Scene};
use super::{Avatar, Links, parameter_names};

const AVATAR_ROOT: &str = "$$$AVATAR_ROOT$$$";
const PC: &str = "VRChatAvatar30";

macro_rules! scripts {
    ($($name:ident = $guid:literal, $label:literal;)*) => {
        $(pub(super) const $name: &str = $guid;)*
        /// Script GUIDs and names of the components that are applied.
        const HANDLED: &[(&str, &str)] = &[$(($name, $label)),*];
    };
}

scripts! {
    MERGE_ARMATURE = "2df373bf91cf30b4bbd495e11cb1a2ec", "Merge Armature";
    BONE_PROXY = "42581d8044b64899834d3d515ab3a144", "Bone Proxy";
    MERGE_ANIMATOR = "1bb122659f724ebf85fe095ac02dc339", "Merge Animator";
    PARAMETERS = "71a96d4ea0c344f39e277d82035bf9bd", "Parameters";
    MENU_INSTALLER = "7ef83cb0c23d4d7c9d41021e544a1978", "Menu Installer";
    MENU_ITEM = "3b29d45007c5493d926d2cd45a489529", "Menu Item";
    MENU_GROUP = "97e46a47dd8a425eb4ce9411defe313d", "Menu Group";
    MENU_INSTALL_TARGET = "1fad1419b52a42ae89b0df52eb861e47", "Menu Install Target";
    OBJECT_TOGGLE = "a162bb8ec7e24a5abcf457887f1df3fa", "Object Toggle";
    SHAPE_CHANGER = "2db441f589c3407bb6fb5f02ff8ab541", "Shape Changer";
    MATERIAL_SETTER = "0adf335711644e34b6c635e94ae61fa7", "Material Setter";
    MATERIAL_SWAP = "b259b73280ead4e4fbbdafc5e29175d1", "Material Swap";
    BLENDSHAPE_SYNC = "6fd7cab7d93b403280f2f9da978d8a4f", "Blendshape Sync";
    MESH_SETTINGS = "560fdafd46c74b2db6422fdf0e7f2363", "Mesh Settings";
    PHYSBONE_BLOCKER = "a5bf908a199a4648845ebe2fd3b5a4bd", "PhysBone Blocker";
    HEAD_ACCESSORY = "33dac8cfeaeb4c399ddd90597f849f70", "Visible Head Accessory";
    MOVE_TO = "4e6bb6a99e499d2489ccf296662fa3cd", "Move To";
    PLATFORM_FILTER = "8c8a67d5c01849629fa90c3b2eded93f", "Platform Filter";
    OUTFIT_ROOT = "1895bf16884f4064f8e9550e7493c205", "Outfit Root";
    MOVE_INDEPENDENTLY = "a8d5b07828ba4eefb9acc305478369d0", "Move Independently";
    SCALE_ADJUSTER = "09a660aa9d4e47d992adcac5a05dd808", "Scale Adjuster";
    FLOOR_ADJUSTER = "ba18e6eae93342fd8774b3f3f132928a", "Floor Adjuster";
    WORLD_FIXED_OBJECT = "0e2d9f1d69e34b92a96e6cc162770fad", "World Fixed Object";
    WORLD_SCALE_OBJECT = "e113c01563a14226b5e863befe6fe769", "World Scale Object";
    REPLACE_OBJECT = "7e949680c0864ee7b441d9b2c93b890b", "Replace Object";
    MERGE_MOTION = "229dd561ca024a6588e388160921a70f", "Merge Motion";
    REMOVE_VERTEX_COLOR = "dc5f8bfae24244aeaedcd6c2bb7264f9", "Remove Vertex Color";
    MESH_CUTTER = "762726b8618cac7419e39bdc2b572b3d", "Mesh Cutter";
    REACTIVE_MOVE = "34bd6a44656b4f2aa58598c1d54e2454", "Reactive Move";
    VERTEX_FILTER_AXIS = "660848d04d7443b5b6fcfb627e6be5ea", "Vertex Filter (Axis)";
    VERTEX_FILTER_BONE = "f8e2c9a1b3d44c6d9a7e5f2c1b8d3e4f", "Vertex Filter (Bone)";
    VERTEX_FILTER_MASK = "96a7b00b1dae4a02b61b29bf02241063", "Vertex Filter (Mask)";
    VERTEX_FILTER_SHAPE = "da7788c69fae9ff4abae088a0dc92c5b", "Vertex Filter (Shape)";
    VERTEX_FILTER_UV_TILE = "8c38d6a064dbe9b91f24ee30e85c3c4f", "Vertex Filter (UV Tile)";
    GLOBAL_COLLIDER = "49bb23f95a7baca4186efa68bc5891b6", "Global Collider";
    RENAME_COLLISION_TAGS = "04802bf95b218724a9f4b97003067857", "Rename VRChat Collision Tags";
}

/// Components with nothing to do: VRChat converts Unity's constraints when it loads an avatar,
/// and the other two only matter to other platforms and to the editor.
const NOTHING_TO_DO: [(&str, &str); 3] = [
    ("e362b3df8a3d478c82bf5ffe18f622e6", "Convert Constraints"),
    (
        "934543afe4744213b5621aa13a67e3b4",
        "Sync Parameter Sequence",
    ),
    ("89c938d7d8a741df99f2eda501b3a6fe", "VRChat Settings"),
];

const NOT_HANDLED: [(&str, &str); 2] = [
    ("d1d979d3cedd4ddd969f414e2ea04fb8", "MMD Layer Control"),
    ("cd2b9ca1994e4dfcb0745960305b0b5f", "Native Facial Tracking"),
];

pub(super) fn is_component(guid: &str) -> bool {
    label(guid).is_some()
}

/// A component's name, and whether it is applied.
pub(super) fn label(guid: &str) -> Option<(&'static str, bool)> {
    let find = |list: &[(&str, &'static str)]| {
        let mut list = list.iter();
        list.find(|(g, _)| *g == guid).map(|(_, l)| *l)
    };
    let handled = find(HANDLED).or_else(|| find(&NOTHING_TO_DO));
    let handled = handled.map(|l| (l, true));
    handled.or_else(|| find(&NOT_HANDLED).map(|l| (l, false)))
}

pub(super) fn components(scene: &Scene, script: &str) -> Vec<(usize, i64)> {
    scene
        .components()
        .filter(|(_, d)| asset(&d.body, "m_Script").as_deref() == Some(script))
        .map(|(n, d)| (n, d.file_id))
        .collect()
}

pub(super) fn component_of<'s>(scene: &'s Scene, n: usize, script: &str) -> Option<&'s Node> {
    let mut parts = scene.parts(n).map(|d| &d.body);
    parts.find(|b| asset(b, "m_Script").as_deref() == Some(script))
}

pub(super) fn body(scene: &Scene, id: i64) -> &Node {
    &scene.docs.get(id).expect("listed by the scene").body
}

/// The object an `AvatarObjectReference` field names.
pub(super) fn object(scene: &Scene, body: &Node, field: &str) -> Option<usize> {
    let r = body.get(field)?;
    if let Some(n) = scene.target(r, "targetObject") {
        return Some(n);
    }
    match string(r, "referencePath") {
        "" => None,
        AVATAR_ROOT => Some(scene.root),
        path => {
            let found = scene.find(scene.root, path)?;
            // Some avatars carry an empty "Armature" beside the real one.
            let o = &scene.objects[found];
            let beside = o.parent.map(|p| &scene.objects[p].children);
            let real = beside
                .into_iter()
                .flatten()
                .copied()
                .find(|&n| scene.objects[n].name == o.name && !scene.objects[n].children.is_empty())
                .filter(|_| o.name == "Armature" && o.children.is_empty());
            Some(real.unwrap_or(found))
        }
    }
}

/// Removes objects meant for other platforms.
pub(super) fn filter_platforms(scene: &mut Scene) {
    let mut by_object: BTreeMap<usize, Vec<(bool, bool)>> = BTreeMap::new();
    for (n, id) in components(scene, PLATFORM_FILTER) {
        let b = body(scene, id);
        let is_pc = string(b, "m_platform").ends_with(PC);
        let filter = (boolean(b, "m_excludePlatform"), is_pc);
        by_object.entry(n).or_default().push(filter);
    }
    for (n, filters) in by_object {
        let excluded = filters.contains(&(true, true));
        let only_others = filters.iter().any(|f| !f.0) && !filters.contains(&(false, true));
        if n != scene.root && (excluded || only_others) {
            scene.remove(n);
        }
    }
}

/// What a Parameters component calls the parameters of the objects below it.
#[derive(Default)]
struct Names {
    exact: HashMap<String, String>,
    prefixes: Vec<(String, String)>,
}

/// Suffixes a PhysBone puts behind its parameter's name.
const PHYSBONE_SUFFIXES: [&str; 5] = ["_IsGrabbed", "_IsPosed", "_Angle", "_Stretch", "_Squish"];

pub(super) struct Renames {
    of: HashMap<usize, Names>,
}

impl Renames {
    pub fn read(scene: &Scene) -> Renames {
        let mut of: HashMap<usize, Names> = HashMap::new();
        for (n, id) in components(scene, PARAMETERS) {
            let names = of.entry(n).or_default();
            for p in items(body(scene, id), "parameters") {
                let name = string(p, "nameOrPrefix");
                let to = string(p, "remapTo");
                let new = if boolean(p, "internalParameter") {
                    format!("{name}${}", scene.objects[n].game_object)
                } else if to.is_empty() {
                    continue;
                } else {
                    to.to_string()
                };
                if boolean(p, "isPrefix") {
                    names.prefixes.push((name.to_string(), new));
                } else {
                    names.exact.insert(name.to_string(), new);
                }
            }
        }
        Renames { of }
    }

    /// What the avatar calls a parameter an object below Parameters components uses.
    pub fn at(&self, scene: &Scene, n: usize, name: &str) -> String {
        let mut name = name.to_string();
        for names in scene.ancestors(n).filter_map(|a| self.of.get(&a)) {
            if let Some(new) = names.exact.get(&name) {
                name.clone_from(new);
                continue;
            }
            let of_physbone = names.prefixes.iter().find_map(|(from, to)| {
                let suffix = name.strip_prefix(from)?;
                let known = suffix.is_empty() || PHYSBONE_SUFFIXES.contains(&suffix);
                known.then(|| format!("{to}{suffix}"))
            });
            name = of_physbone.unwrap_or(name);
        }
        name
    }
}

/// Adds the parameters of Parameters components to the avatar's, and renames those its
/// PhysBones and contacts report to.
pub(super) fn add_parameters(scene: &mut Scene, renames: &Renames, avatar: &mut Avatar) {
    for (n, id) in components(scene, PARAMETERS) {
        for p in items(body(scene, id), "parameters") {
            let value_type = match integer(p, "syncType") {
                1 => 0,
                2 => 1,
                3 => 2,
                _ => -1,
            };
            if boolean(p, "isPrefix") {
                continue;
            }
            let name = renames.at(scene, n, string(p, "nameOrPrefix"));
            let default = number(p, "defaultValue");
            if value_type < 0 {
                if default != 0.0 {
                    avatar.animator_defaults.insert(name, default);
                }
                continue;
            }
            let known = avatar.parameters.iter_mut().find(|x| x.name == name);
            if let Some(x) = known {
                x.synced |= !boolean(p, "localOnly");
                if boolean(p, "hasExplicitDefaultValue") || default != 0.0 {
                    x.default = default;
                }
                continue;
            }
            avatar.parameters.push(ExpressionParameter {
                name,
                value_type,
                default,
                synced: !boolean(p, "localOnly"),
                saved: boolean(p, "saved"),
            });
        }
    }
    for class in ["VRCPhysBone", "VRCContactReceiver"] {
        for (n, id) in scene.of_class(class) {
            let name = string(body(scene, id), "parameter").to_string();
            let new = renames.at(scene, n, &name);
            if !name.is_empty()
                && new != name
                && let Some(b) = scene.docs.body_mut(id)
            {
                b.set("parameter", import::yaml_edit::text(new));
            }
        }
    }
}

/// A menu item's control once its parameter and value are settled.
struct Item {
    object: usize,
    control: MenuControl,
    automatic: bool,
    is_default: bool,
    synced: bool,
    saved: bool,
}

pub(super) struct Items {
    by_object: BTreeMap<usize, Item>,
}

fn control(scene: &Scene, n: usize, b: &Node) -> Option<MenuControl> {
    let c = b.get("Control")?;
    let ty = ControlType::from_id(integer(c, "type"))?;
    let label = string(b, "label");
    let name = match label.is_empty() {
        true => &scene.objects[n].name,
        false => label,
    };
    let mut control = MenuControl::new(ty, name);
    control.icon = asset(c, "icon");
    control.value = number(c, "value");
    let parameter = |n: &Node| string(n, "name").trim().to_string();
    control.parameter = c.get("parameter").map(parameter).unwrap_or_default();
    let subs = items(c, "subParameters").iter().map(parameter);
    for (to, from) in control.sub_parameters.iter_mut().zip(subs) {
        *to = from;
    }
    for (to, from) in control.labels.iter_mut().zip(items(c, "labels")) {
        *to = MenuLabel {
            name: string(from, "name").to_string(),
            icon: asset(from, "icon"),
        };
    }
    Some(control)
}

const REACTIVE: [&str; 6] = [
    OBJECT_TOGGLE,
    SHAPE_CHANGER,
    MATERIAL_SETTER,
    MATERIAL_SWAP,
    MESH_CUTTER,
    REACTIVE_MOVE,
];

fn is_switch(c: &MenuControl) -> bool {
    matches!(c.ty, ControlType::Toggle | ControlType::Button)
}

/// The nearest menu item at or above an object.
fn item_above(scene: &Scene, n: usize) -> Option<usize> {
    let mut up = scene.ancestors(n);
    up.find(|&a| component_of(scene, a, MENU_ITEM).is_some())
}

impl Items {
    /// Reads every menu item, naming the parameters of those that drive something unnamed.
    pub fn read(scene: &Scene, renames: &Renames, avatar: &mut Avatar) -> Items {
        let driving: HashSet<usize> = REACTIVE
            .iter()
            .flat_map(|script| components(scene, script))
            .filter_map(|(n, _)| item_above(scene, n))
            .collect();
        let mut taken: HashSet<String> = parameter_names(avatar);
        let mut by_object = BTreeMap::new();
        for (n, id) in components(scene, MENU_ITEM) {
            let b = body(scene, id);
            let Some(mut control) = control(scene, n, b) else {
                continue;
            };
            rename_control(&mut control, &|p| renames.at(scene, n, p));
            if control.parameter.is_empty() && is_switch(&control) && driving.contains(&n) {
                let base = format!("MA/{}", scene.objects[n].name);
                let numbered = (2..).map(|i| format!("{base} {i}"));
                let mut names = std::iter::once(base.clone()).chain(numbered);
                let free = names.find(|name| !taken.contains(name));
                control.parameter = free.expect("some name is free");
                taken.insert(control.parameter.clone());
            }
            let item = Item {
                object: n,
                automatic: boolean(b, "automaticValue"),
                is_default: boolean(b, "isDefault"),
                synced: boolean(b, "isSynced"),
                saved: boolean(b, "isSaved"),
                control,
            };
            by_object.insert(n, item);
        }
        let mut items = Items { by_object };
        items.settle_values(avatar);
        items
    }

    /// Gives items that share a parameter distinct values, and declares the parameter.
    fn settle_values(&mut self, avatar: &mut Avatar) {
        let mut by_parameter: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for i in self.by_object.values().filter(|i| is_switch(&i.control)) {
            let p = &i.control.parameter;
            if !p.is_empty() {
                by_parameter.entry(p.clone()).or_default().push(i.object);
            }
        }
        for (parameter, objects) in by_parameter {
            let known = avatar.parameters.iter_mut().find(|p| p.name == parameter);
            let mut members: Vec<&mut Item> = self
                .by_object
                .values_mut()
                .filter(|i| objects.contains(&i.object))
                .collect();
            if let Some(p) = &known
                && p.value_type == 2
            {
                for i in members.iter_mut().filter(|i| i.automatic) {
                    i.control.value = 1.0;
                }
                continue;
            }
            let default = settle(&mut members, known.as_ref().map_or(0.0, |p| p.default));
            if let Some(p) = known {
                p.default = default;
                continue;
            }
            let fractional = |v: f32| v < 0.0 || (v - v.round()).abs() > 0.01;
            let value_type = if members.iter().any(|i| fractional(i.control.value)) {
                1
            } else if members.iter().any(|i| i.control.value > 1.0) {
                0
            } else {
                2
            };
            avatar.parameters.push(ExpressionParameter {
                name: parameter,
                value_type,
                default,
                synced: members.iter().any(|i| i.synced),
                saved: members.iter().any(|i| i.saved),
            });
        }
    }

    /// When an item's switch is on.
    fn condition(&self, n: usize) -> Option<Condition> {
        let c = &self.by_object.get(&n)?.control;
        (is_switch(c) && !c.parameter.is_empty())
            .then(|| Condition::Is(c.parameter.clone(), c.value))
    }
}

/// Picks the values of automatic items; returns the parameter's default.
fn settle(members: &mut [&mut Item], declared_default: f32) -> f32 {
    let alone = members.len() == 1;
    let chosen = members.iter().find(|i| i.is_default && !i.automatic);
    let selected = match chosen {
        _ if declared_default != 0.0 => Some(declared_default),
        Some(i) => Some(i.control.value),
        None => (alone && members[0].is_default).then_some(1.0),
    };
    let fixed = members.iter().filter(|i| !i.automatic);
    let mut used: HashSet<i64> = fixed.map(|i| i.control.value as i64).collect();
    let next = |used: &mut HashSet<i64>, from: i64| {
        let free = (from..).find(|v| !used.contains(v)).expect("some is free");
        used.insert(free);
        free as f32
    };
    let selected = selected.unwrap_or_else(|| next(&mut used, 0));
    used.insert(selected as i64);
    for i in members.iter_mut().filter(|i| i.automatic) {
        i.control.value = match i.is_default {
            true => selected,
            false => next(&mut used, 1),
        };
    }
    selected
}

struct Installing<'a, 'w> {
    w: &'a mut Work<'w>,
    menus: &'a mut Menus,
    items: &'a Items,
    renames: &'a Renames,
    /// Objects being added, which can't contain themselves.
    open: HashSet<usize>,
}

impl Installing<'_, '_> {
    fn is_source(&self, n: usize) -> bool {
        [MENU_ITEM, MENU_GROUP, MENU_INSTALL_TARGET]
            .iter()
            .any(|s| component_of(self.w.scene, n, s).is_some())
    }

    /// Adds what the menu component of an object stands for.
    fn add_source(&mut self, n: usize, menu: usize) {
        if !self.open.insert(n) {
            return;
        }
        let scene = &*self.w.scene;
        if let Some(b) = component_of(scene, n, MENU_ITEM) {
            let sub = menu_asset(b.get("Control").unwrap_or(b), "subMenu");
            let from_asset = !boolean(b, "MenuSource");
            let folder = scene.target(b, "menuSource_otherObjectChildren");
            let folder = folder.unwrap_or(n);
            if let Some(item) = self.items.by_object.get(&n) {
                let mut control = item.control.clone();
                if control.ty == ControlType::SubMenu && from_asset {
                    control.sub_menu = sub.and_then(|g| self.copy(&g, n));
                } else if control.ty == ControlType::SubMenu {
                    let inner = self.menus.add_menu(&control.name);
                    self.add_children(folder, inner);
                    control.sub_menu = Some(inner);
                }
                self.menus.push(menu, control);
            }
        } else if let Some(b) = component_of(scene, n, MENU_GROUP) {
            let folder = scene.target(b, "targetObject").unwrap_or(n);
            self.add_children(folder, menu);
        } else if let Some(b) = component_of(scene, n, MENU_INSTALL_TARGET)
            && let Some(installer) = local(b, "installer")
        {
            self.install(installer, menu);
        }
        self.open.remove(&n);
    }

    fn add_children(&mut self, folder: usize, menu: usize) {
        for c in self.w.scene.objects[folder].children.clone() {
            if self.is_source(c) {
                self.add_source(c, menu);
            }
        }
    }

    fn copy(&mut self, guid: &str, n: usize) -> Option<usize> {
        let rename = |p: &str| self.renames.at(self.w.scene, n, p);
        let copy = self.menus.add_asset(self.w.project, guid, &rename);
        copy.map_err(|e| self.w.notes.push(format!("Sub-menu left out: {e}")))
            .ok()
    }

    fn install(&mut self, installer: i64, menu: usize) {
        let Some(n) = self.w.scene.object_of(installer) else {
            return;
        };
        let has_items = [MENU_ITEM, MENU_GROUP]
            .iter()
            .any(|s| component_of(self.w.scene, n, s).is_some());
        if has_items {
            self.add_source(n, menu);
            return;
        }
        let Some(guid) = menu_asset(body(self.w.scene, installer), "menuToAppend") else {
            return;
        };
        let rename = |p: &str| self.renames.at(self.w.scene, n, p);
        let added = self
            .menus
            .append_asset(self.w.project, &guid, menu, &rename);
        if let Err(e) = added {
            let name = &self.w.scene.objects[n].name;
            self.w
                .notes
                .push(format!("{name}: its menu was left out: {e}"));
        }
    }
}

pub(super) fn install_menus(w: &mut Work<'_>, menus: &mut Menus, items: &Items, renames: &Renames) {
    let placed: HashSet<i64> = components(w.scene, MENU_INSTALL_TARGET)
        .into_iter()
        .filter_map(|(_, id)| local(body(w.scene, id), "installer"))
        .collect();
    let mut waiting: Vec<i64> = components(w.scene, MENU_INSTALLER)
        .into_iter()
        .map(|(_, id)| id)
        .filter(|id| !placed.contains(id) && boolean(body(w.scene, *id), "m_Enabled"))
        .collect();
    let mut i = Installing {
        w,
        menus,
        items,
        renames,
        open: HashSet::new(),
    };
    // An installer may go into a menu another one brings.
    loop {
        let before = waiting.len();
        let mut later = Vec::new();
        for id in waiting {
            let target = menu_asset(body(i.w.scene, id), "installTargetMenu");
            let into = match &target {
                None => vec![i.menus.tree.root],
                Some(g) => i.menus.copies(g).to_vec(),
            };
            if into.is_empty() {
                later.push(id);
            }
            for menu in into {
                i.install(id, menu);
            }
        }
        waiting = later;
        if waiting.is_empty() || waiting.len() == before {
            break;
        }
    }
    for id in waiting {
        let n =
            i.w.scene
                .object_of(id)
                .map_or("?".into(), |n| i.w.scene.objects[n].name.clone());
        i.w.notes.push(format!(
            "{n}: its menu goes into one the avatar doesn't show, so it was left out"
        ));
    }
}

pub(super) fn merge_animators(
    animators: &mut Animators,
    w: &mut Work<'_>,
    renames: &Renames,
) -> Result<(), String> {
    let mut all = components(w.scene, MERGE_ANIMATOR);
    let priority = |id: i64| integer(body(w.scene, id), "layerPriority");
    let replaces = |id: i64| boolean(body(w.scene, id), "mergeAnimatorMode");
    // Lowest priority last below the avatar's layers puts it at the very bottom.
    all.sort_by_key(|&(_, id)| {
        let p = priority(id);
        (!replaces(id), if p < 0 { -p } else { p })
    });
    for (n, id) in all {
        let b = body(w.scene, id).clone();
        let Some(controller) = asset(&b, "animator") else {
            continue;
        };
        let base = match boolean(&b, "pathMode") {
            true => String::new(),
            false => {
                let root = object(w.scene, &b, "relativePathRoot").unwrap_or(n);
                w.scene.objects[root].path.clone()
            }
        };
        let names: HashMap<String, String> = controller_parameters(w, &controller)
            .into_iter()
            .map(|p| (p.clone(), renames.at(w.scene, n, &p)))
            .collect();
        let merge = Merge {
            layer: integer(&b, "layerType") as i32,
            controller: &controller,
            path: &|p| join_paths(&base, p),
            rename: &|p| names.get(p).cloned().unwrap_or_else(|| p.to_string()),
            match_write_defaults: boolean(&b, "matchAvatarWriteDefaults"),
            replace: boolean(&b, "mergeAnimatorMode"),
            below: integer(&b, "layerPriority") < 0,
        };
        let name = w.scene.objects[n].name.clone();
        if let Err(e) = animators.merge(w, &merge) {
            return Err(format!("{name}: Merge Animator: {e}"));
        }
        if boolean(&b, "deleteAttachedAnimator") {
            let animator = w.scene.parts(n).find(|d| d.class_id == ANIMATOR);
            if let Some(id) = animator.map(|d| d.file_id).filter(|_| n != w.scene.root) {
                w.scene.remove_component(id);
            }
        }
    }
    Ok(())
}

pub(super) fn join_paths(base: &str, path: &str) -> String {
    match (base, path) {
        ("", p) => p.to_string(),
        (b, "") => b.to_string(),
        (b, p) => format!("{b}/{p}"),
    }
}

/// Every parameter a controller declares.
pub(super) fn controller_parameters(w: &Work<'_>, guid: &str) -> Vec<String> {
    let c = import::controller::Controller::load(w.project, guid);
    let parameters = c.map(|c| c.parameters).unwrap_or_default();
    parameters.into_iter().map(|p| p.name).collect()
}

struct Pending {
    object: usize,
    inverted: bool,
    effects: Vec<Effect>,
}

fn effect(binding: Binding, value: Value) -> Effect {
    Effect {
        binding,
        value,
        rest: None,
    }
}

/// `n`: the object the component is on.
fn effects(
    scene: &Scene,
    shapes: &Shapes,
    (n, script, b): (usize, &str, &Node),
    sections: &mut Sections,
) -> Vec<Effect> {
    let mut out = Vec::new();
    match script {
        OBJECT_TOGGLE => {
            for t in items(b, "m_objects") {
                if let Some(n) = object(scene, t, "Object").filter(|&n| n != scene.root) {
                    out.push(effect(Binding::active(n), Value::on(boolean(t, "Active"))));
                }
            }
        }
        MESH_CUTTER => out.extend(sections.of_cutter(scene, n, b)),
        SHAPE_CHANGER => {
            let own = b.get("m_threshold").and_then(Node::as_str);
            let threshold = own.and_then(|t| t.parse().ok()).unwrap_or(0.01);
            for s in items(b, "m_shapes") {
                let Some(n) = object(scene, s, "Object") else {
                    continue;
                };
                let shape = string(s, "ShapeName");
                if !has_shape(shapes, n, shape) {
                    continue;
                }
                let deletes = !boolean(s, "ChangeType");
                out.push(sections.of_shape(n, shape, threshold, deletes));
                if !deletes {
                    let weight = Value::Number(number(s, "Value"));
                    out.push(effect(Binding::shape(n, shape), weight));
                }
            }
        }
        MATERIAL_SETTER => {
            for m in items(b, "m_objects") {
                let n = object(scene, m, "Object");
                let r = n.and_then(|n| Some((n, renderer(scene, n)?.class_id)));
                if let (Some((n, class_id)), Some(g)) = (r, material(m.get("Material"))) {
                    let slot = integer(m, "MaterialIndex").max(0) as usize;
                    let binding = Binding::material(n, class_id, slot);
                    out.push(effect(binding, Value::material(&g)));
                }
            }
        }
        MATERIAL_SWAP => {
            let top = object(scene, b, "m_root").unwrap_or(scene.root);
            let swaps: HashMap<String, String> = items(b, "m_swaps")
                .iter()
                .filter_map(|s| Some((material(s.get("From"))?, material(s.get("To"))?)))
                .collect();
            for n in scene.subtree(top) {
                let Some(r) = renderer(scene, n) else {
                    continue;
                };
                for (slot, m) in items(&r.body, "m_Materials").iter().enumerate() {
                    if let Some(to) = material(Some(m)).and_then(|from| swaps.get(&from)) {
                        let binding = Binding::material(n, r.class_id, slot);
                        out.push(effect(binding, Value::material(to)));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Works out when each reactive component applies: while its menu item is on and everything
/// from it up is shown.
struct Visibility<'a> {
    scene: &'a Scene,
    items: &'a Items,
    pending: &'a [Pending],
    /// Objects other animations show and hide, with the parameter that tells.
    watched: &'a HashMap<usize, String>,
    /// Objects being worked out: one that hides itself counts as it is.
    open: HashSet<usize>,
}

impl Visibility<'_> {
    fn applies(&mut self, p: &Pending) -> Condition {
        let item = item_above(self.scene, p.object);
        let mut parts: Vec<Condition> = item
            .and_then(|n| self.items.condition(n))
            .into_iter()
            .collect();
        let up: Vec<usize> = self.scene.ancestors(p.object).collect();
        for n in up {
            let shown = self.shown(n);
            parts.push(shown);
        }
        let when = Condition::all(parts);
        if p.inverted { when.not() } else { when }
    }

    fn shown(&mut self, n: usize) -> Condition {
        if let Some(p) = self.watched.get(&n) {
            return Condition::Is(p.clone(), 1.0);
        }
        let is_active = match self.scene.objects[n].active || n == self.scene.root {
            true => Condition::Always,
            false => Condition::Never,
        };
        if !self.open.insert(n) {
            return is_active;
        }
        let mut shown = is_active;
        for p in self.pending {
            for e in p.effects.iter().filter(|e| e.binding == Binding::active(n)) {
                let when = self.applies(p);
                shown = match e.value == Value::on(true) {
                    true => Condition::any([when, shown]),
                    false => Condition::all([when.not(), shown]),
                };
            }
        }
        self.open.remove(&n);
        shown
    }
}

pub(super) fn reactions(
    animators: &mut Animators,
    w: &mut Work<'_>,
    items: &Items,
    shapes: &Shapes,
    sections: &mut Sections,
    links: &mut Links,
) -> Result<Vec<Reaction>, String> {
    let mut moves = super::moves::add_constraints(w)?;
    let mut pending = Vec::new();
    let scripts: HashSet<&str> = REACTIVE.into_iter().collect();
    for (n, d) in w.scene.components() {
        let script = asset(&d.body, "m_Script").unwrap_or_default();
        if scripts.contains(script.as_str()) {
            let part = (n, script.as_str(), &d.body);
            let effects = match moves.remove(&d.file_id) {
                Some(moves) => moves,
                None => effects(w.scene, shapes, part, sections),
            };
            pending.push(Pending {
                object: n,
                inverted: boolean(&d.body, "m_inverted"),
                effects,
            });
        }
    }
    let above: HashSet<usize> = pending
        .iter()
        .flat_map(|p| w.scene.ancestors(p.object))
        .collect();
    let mut watched = HashMap::new();
    for n in animated_objects(animators, w.project, w.scene, &above)? {
        let parameter = format!("Shown/{}", w.scene.objects[n].path);
        let starts = f32::from(u8::from(w.scene.objects[n].active));
        animators.declare_driven(w, &parameter, starts)?;
        links.follow_active(w.scene, n, &parameter);
        watched.insert(n, parameter);
    }
    let mut v = Visibility {
        scene: w.scene,
        items,
        pending: &pending,
        watched: &watched,
        open: HashSet::new(),
    };
    let whens: Vec<Condition> = pending.iter().map(|p| v.applies(p)).collect();
    let reactions = pending.into_iter().zip(whens);
    Ok(reactions
        .map(|(p, when)| Reaction {
            name: w.scene.objects[p.object].name.clone(),
            when,
            effects: p.effects,
        })
        .collect())
}

/// Blend shapes that follow another mesh's.
pub(super) fn link_shapes(w: &mut Work<'_>, links: &mut Links) {
    for (n, id) in components(w.scene, BLENDSHAPE_SYNC) {
        for b in items(body(w.scene, id), "Bindings") {
            let Some(source) = object(w.scene, b, "ReferenceMesh") else {
                continue;
            };
            let shape = string(b, "Blendshape");
            let own = match string(b, "LocalBlendshape") {
                "" => shape,
                own => own,
            };
            if boolean(b, "RemapCurveIsValid") {
                w.notes.push(format!(
                    "{}: Blendshape Sync's curve for {shape} is ignored; the shapes move together",
                    w.scene.objects[n].name
                ));
            }
            links.follow_shape(w.scene, (source, shape), (n, own));
        }
    }
}

/// Whether a setting is set here (`Some`), and to use it.
fn inherit(mode: i64) -> Option<bool> {
    match mode {
        0 => None,
        2 => Some(false),
        _ => Some(true),
    }
}

pub(super) fn mesh_settings(scene: &mut Scene) {
    if components(scene, MESH_SETTINGS).is_empty() {
        return;
    }
    let meshes: Vec<(usize, i64)> = (0..scene.objects.len())
        .filter(|&n| !scene.objects[n].removed)
        .filter_map(|n| Some((n, renderer(scene, n)?.file_id)))
        .collect();
    for (n, id) in meshes {
        let setting = |mode: &str| {
            let above = scene.ancestors(n);
            // A mesh takes the nearest setting; "set or inherit" yields to those above.
            let mut found = None;
            for b in above.filter_map(|a| component_of(scene, a, MESH_SETTINGS)) {
                let m = integer(b, mode);
                if let Some(used) = inherit(m) {
                    found = used.then(|| b.clone());
                    if m != 3 {
                        break;
                    }
                }
            }
            found
        };
        let transform = |b: &Node, field: &str| {
            let target = object(scene, b, field);
            target.map(|t| scene.objects[t].transform)
        };
        let anchor = setting("InheritProbeAnchor");
        let anchor = anchor.map(|b| transform(&b, "ProbeAnchor").unwrap_or(0));
        let is_skinned = !items(body(scene, id), "m_Bones").is_empty();
        let bounds = setting("InheritBounds").filter(|_| is_skinned);
        let bounds = bounds.map(|b| {
            let root = transform(&b, "RootBone");
            (root.unwrap_or(0), b.get("Bounds").cloned())
        });
        let Some(r) = scene.docs.body_mut(id) else {
            continue;
        };
        if let Some(t) = anchor {
            r.set("m_ProbeAnchor", local_ref(t));
        }
        if let Some((root, bounds)) = bounds {
            r.set("m_RootBone", local_ref(root));
            if let Some(b) = bounds {
                r.set("m_AABB", b);
            }
        }
    }
}

pub(super) fn move_to(scene: &mut Scene) {
    for (n, id) in components(scene, MOVE_TO) {
        let b = body(scene, id);
        let flags = ["matchPosition", "matchRotation", "matchScale"].map(|f| boolean(b, f));
        let Some(target) = object(scene, b, "target") else {
            continue;
        };
        let to = scene.world(target);
        let mut world = scene.world(n);
        if flags[0] {
            world.position = to.position;
        }
        if flags[1] {
            world.rotation = to.rotation;
        }
        if flags[2] {
            world.scale = to.scale;
        }
        scene.set_world(n, &world);
    }
}

/// `HumanBodyBones.LastBone`: no bone.
const NO_BONE: i64 = 55;

fn proxy_target(scene: &Scene, b: &Node, bones: &[Option<usize>]) -> Option<usize> {
    let path = string(b, "subPath");
    if path == "$$AVATAR" {
        return Some(scene.root);
    }
    let bone = integer(b, "boneReference");
    let from = match bone {
        NO_BONE if path.trim().is_empty() => return None,
        NO_BONE => scene.root,
        b => (*bones.get(b as usize)?)?,
    };
    scene.find(from, path)
}

/// Joins every outfit's armature and moves proxied objects to their bones.
pub(super) fn move_bones(
    w: &mut Work<'_>,
    joined: &mut Joined,
    bones: &[Option<usize>],
) -> Result<(), String> {
    // Before anything moves, so paths still mean what the author saw.
    let mut proxies = Vec::new();
    for (n, id) in components(w.scene, BONE_PROXY) {
        let b = body(w.scene, id).clone();
        match proxy_target(w.scene, &b, bones) {
            Some(target) if !w.scene.is_inside(target, n) => proxies.push((n, target, b)),
            _ => w.notes.push(format!(
                "{}: Bone Proxy's target isn't on the avatar, so it stays where it is",
                w.scene.objects[n].name
            )),
        }
    }
    let mut merges = Vec::new();
    for (n, id) in components(w.scene, MERGE_ARMATURE) {
        let b = body(w.scene, id).clone();
        match object(w.scene, &b, "mergeTarget") {
            Some(target) => merges.push((n, target, b)),
            None => w.notes.push(format!(
                "{}: Merge Armature's target isn't on the avatar, so it stays apart",
                w.scene.objects[n].name
            )),
        }
    }
    // An armature that joins another outfit's goes first: that outfit then takes it along.
    let depth = |scene: &Scene, target: usize| {
        let inside = |(top, _, _): &&(usize, usize, Node)| scene.is_inside(target, *top);
        merges.iter().filter(inside).count()
    };
    let depths: HashMap<usize, usize> = merges
        .iter()
        .map(|(n, target, _)| (*n, depth(w.scene, *target)))
        .collect();
    merges.sort_by_key(|(n, _, _)| std::cmp::Reverse(depths[n]));
    let apart: HashSet<usize> = merges.iter().map(|m| m.0).collect();
    for (n, target, b) in &merges {
        let (prefix, suffix) = (string(b, "prefix"), string(b, "suffix"));
        let rule = Rule {
            name: &|name| {
                let name = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
                (!name.is_empty()).then(|| name.to_string())
            },
            recursive: true,
            apart: &apart,
            align: Align::default(),
        };
        let target = joined.target(*target);
        join(w.scene, joined, *n, target, &rule)?;
    }
    for (n, target, b) in proxies {
        let target = joined.target(target);
        w.scene.attach(n, target);
        let keeps_position = matches!(integer(&b, "attachmentMode"), 2 | 4);
        let keeps_rotation = matches!(integer(&b, "attachmentMode"), 2 | 3);
        let local = &mut w.scene.objects[n].local;
        if !keeps_position {
            local.position = Pose::IDENTITY.position;
        }
        if !keeps_rotation {
            local.rotation = Pose::IDENTITY.rotation;
        }
        if boolean(&b, "matchScale") {
            local.scale = Pose::IDENTITY.scale;
        }
    }
    Ok(())
}

/// Objects that stay visible in first person although they are on the head.
pub(super) fn head_accessories(scene: &Scene) -> Vec<usize> {
    let all = components(scene, HEAD_ACCESSORY).into_iter();
    all.map(|(n, _)| n).collect()
}

/// Keeps the PhysBones above a blocker from moving it.
pub(super) fn block_physbones(scene: &mut Scene) {
    let blockers = components(scene, PHYSBONE_BLOCKER).into_iter();
    let blocked: Vec<usize> = blockers
        .map(|(n, _)| n)
        .chain(scene.made.iter().copied())
        .collect();
    for (n, id) in scene.of_class("VRCPhysBone") {
        let root = scene.moving_root(n, id);
        let transforms: Vec<Node> = blocked
            .iter()
            .filter(|&&b| b != root && scene.is_inside(b, root))
            .map(|&b| local_ref(scene.objects[b].transform))
            .collect();
        if let Some(b) = scene.docs.body_mut(id).filter(|_| !transforms.is_empty()) {
            b.entry("ignoreTransforms").items_mut().extend(transforms);
        }
    }
}
