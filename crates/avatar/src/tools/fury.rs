//! VRCFury's components: what they ask for, read from their serialized fields.

use std::collections::{HashMap, HashSet};

use import::avatar::{material_key, split_object_key};
use import::controller::{ExpressionParameter, expression_parameters};
use import::menu::{ControlType, MenuControl};
use import::project::Project;
use import::sdk::{SDK3A, script_ref};
use import::yaml::Node;
use import::yaml_edit::{float, map_of, text};

use super::animators::{
    ANIMATOR, Animators, KindOf, Merge, NewLayer, NewState, Work, curves_mut, motion_name,
};
use super::armature::{Align, Joined, Rule, join};
use super::clip_text;
use super::condition::Condition;
use super::docs::{
    Docs, asset, boolean, integer, items, local, material, number, reference, string,
};
use super::effects::{
    Binding, Effect, Reaction, Shapes, Value, append_curves, apply, clip, current, load_clip,
    material_value, renderer, resting_clip,
};
use super::menu::Menus;
use super::modular::{controller_parameters, join_paths};
use super::scene::Scene;
use super::{Avatar, Links, Package, parameter_names};

const FEATURE: &str = "d9e94e501a2d4c95bff3d5601013d923";
pub(super) const GLOBAL_COLLIDER: &str = "8028d33728ef49f5b9d44b564480aeff";
const NOT_HANDLED: [(&str, &str); 4] = [
    ("2d4cd252f8c146639507ecd55bc2b48a", "Haptic Plug"),
    ("703106f8586c4f64b5aa39b6b4676684", "Haptic Socket"),
    ("f70fb861c8004cd4b5af94fd3fd7da0e", "Haptic Touch Receiver"),
    ("26089cfa1cdd4901ad7650f312669353", "Haptic Touch Sender"),
];

/// Components that only matter inside Unity's editor.
const EDITOR_ONLY: [&str; 4] = [
    "973a3360b5c04a279549138b3d548290",
    "325fd324ef90492c8b08804b6f62cc0d",
    "87a8ddd6c72c4860af91d53d67f5955e",
    "a93df76833a04889b400fea362da558c",
];

/// Whether an object is the local player's own.
const IS_LOCAL: &str = "IsLocal";

pub(super) fn is_component(guid: &str) -> bool {
    [FEATURE, GLOBAL_COLLIDER].contains(&guid)
        || EDITOR_ONLY.contains(&guid)
        || label(guid).is_some()
}

/// The name of a component that isn't applied.
pub(super) fn label(guid: &str) -> Option<&'static str> {
    let found = NOT_HANDLED.iter().find(|(g, _)| *g == guid);
    found.map(|(_, l)| *l)
}

/// One feature of a VRCFury component.
pub(super) struct Feature {
    object: usize,
    class: String,
    data: Node,
    /// The component's `[SerializeReference]` objects: class and fields, by ID.
    shared: HashMap<i64, (String, Node)>,
}

pub(super) fn read(scene: &Scene) -> Vec<Feature> {
    let mut out = Vec::new();
    for (n, d) in scene.components() {
        if asset(&d.body, "m_Script").as_deref() != Some(FEATURE) {
            continue;
        }
        let table = d.body.get("references");
        let shared: HashMap<i64, (String, Node)> = table
            .map_or(&[][..], |t| items(t, "RefIds"))
            .iter()
            .filter_map(|r| {
                let class = string(r.get("type")?, "class").to_string();
                Some((integer(r, "rid"), (class, r.get("data")?.clone())))
            })
            .collect();
        let older = d.body.get("config");
        let older = older.map_or(&[][..], |c| items(c, "features"));
        for r in d.body.get("content").into_iter().chain(older) {
            if let Some((class, data)) = shared.get(&integer(r, "rid")) {
                out.push(Feature {
                    object: n,
                    class: class.clone(),
                    data: data.clone(),
                    shared: shared.clone(),
                });
            }
        }
    }
    out
}

/// The class of the feature a VRCFury component holds.
pub(super) fn feature_class(component: &Node) -> Option<String> {
    let id = integer(component.get("content")?, "rid");
    let mut table = items(component.get("references")?, "RefIds").iter();
    let feature = table.find(|r| integer(r, "rid") == id)?;
    Some(string(feature.get("type")?, "class").to_string())
}

/// The asset a `GuidWrapper` field names.
fn wrapped(n: &Node, field: &str) -> Option<String> {
    let w = n.get(field)?;
    asset(w, "objRef").or_else(|| {
        let id = string(w, "id").split(['|', ':']).next()?;
        (id.len() == 32).then(|| id.to_string())
    })
}

pub(super) fn delete_marked(scene: &mut Scene) {
    let marked: Vec<usize> = read(scene)
        .iter()
        .filter(|f| f.class == "DeleteDuringUpload" && f.object != scene.root)
        .map(|f| f.object)
        .collect();
    for n in marked {
        if !scene.objects[n].removed {
            scene.remove(n);
        }
    }
}

/// The [`material_key`] a wrapped reference (`guid:file ID|…`) names.
fn wrapped_material(n: &Node, field: &str) -> Option<String> {
    let w = n.get(field)?;
    material(w.get("objRef")).or_else(|| {
        let id = string(w, "id").split('|').next()?;
        match split_object_key(id) {
            (guid, Some(id)) => Some(material_key(guid, id)),
            _ => wrapped(n, field),
        }
    })
}

/// A clip that can't be boiled down to effects.
struct WholeClip {
    /// The object its paths start at.
    object: usize,
    guid: String,
    only: Option<Condition>,
}

/// What a list of actions comes to.
#[derive(Default)]
struct Outcome {
    /// Effects, and when besides the toggle being on they apply.
    effects: Vec<(Option<Condition>, Effect)>,
    clips: Vec<WholeClip>,
}

struct Toggle {
    name: String,
    parameter: String,
    slider: bool,
    default: f32,
    outcome: Outcome,
    tags: Vec<String>,
    drives: Vec<String>,
}

/// A controller to merge, with its names settled.
struct Controller {
    object: usize,
    layer: i32,
    guid: String,
    renames: HashMap<String, String>,
    /// (from, to, delete) prefixes of its paths.
    rewrites: Vec<(String, String, bool)>,
    on_avatar: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    toggles: Vec<Toggle>,
    controllers: Vec<Controller>,
    reactions: Vec<Reaction>,
    pub on_head: Vec<usize>,
}

fn list(s: &str) -> Vec<String> {
    let parts = s.split(',').map(str::trim).filter(|p| !p.is_empty());
    parts.map(str::to_string).collect()
}

fn free_name(taken: &HashSet<String>, name: &str) -> String {
    let numbered = (2..).map(|n| format!("{name} {n}"));
    let mut names = std::iter::once(name.to_string()).chain(numbered);
    names.find(|n| !taken.contains(n)).expect("some is free")
}

fn bone_of(o: &Node, bones: &[Option<usize>], scene: &Scene) -> Option<usize> {
    let offset = string(o, "offset");
    let from = if boolean(o, "useBone") {
        (*bones.get(integer(o, "bone") as usize)?)?
    } else if boolean(o, "useObj") {
        scene.target(o, "obj")?
    } else {
        scene.root
    };
    scene.find(from, offset)
}

struct Reader<'a> {
    project: &'a Project,
    scene: &'a Scene,
    shapes: &'a Shapes,
    notes: &'a mut Vec<String>,
}

impl Reader<'_> {
    fn renderers(&self, action: &Node, field: &str, all: bool) -> Vec<usize> {
        if all {
            let objects = self.scene.subtree(self.scene.root).into_iter();
            return objects
                .filter(|&n| renderer(self.scene, n).is_some())
                .collect();
        }
        self.scene.target(action, field).into_iter().collect()
    }

    fn outcome(&mut self, f: &Feature, state: Option<&Node>, what: &str) -> Outcome {
        let mut out = Outcome::default();
        for r in state.map_or(&[][..], |s| items(s, "actions")) {
            let Some((class, a)) = f.shared.get(&integer(r, "rid")) else {
                continue;
            };
            if boolean(a, "androidActive") && !boolean(a, "desktopActive") {
                continue;
            }
            let local = Condition::Is(IS_LOCAL.into(), 1.0);
            let only = match (boolean(a, "localOnly"), boolean(a, "remoteOnly")) {
                (true, false) => Some(local),
                (false, true) => Some(local.not()),
                _ => None,
            };
            if class == "AnimationClipAction" {
                self.clip(f, a, only, &mut out);
                continue;
            }
            match self.effects(class, a) {
                Some(effects) => out
                    .effects
                    .extend(effects.into_iter().map(|e| (only.clone(), e))),
                None => {
                    let name = class.trim_end_matches("Action");
                    let need = Package::VrcFury.needed_for(&format!("VRCFury's {name} action"));
                    self.notes.push(format!("{what}: {need}; it was left out"));
                }
            }
        }
        out
    }

    /// `None` for actions that aren't supported.
    fn effects(&self, class: &str, a: &Node) -> Option<Vec<Effect>> {
        let plain = |binding, value| Effect {
            binding,
            value,
            rest: None,
        };
        Some(match class {
            "ObjectToggleAction" => {
                let target = self.scene.target(a, "obj");
                let Some(n) = target.filter(|&n| n != self.scene.root) else {
                    return Some(Vec::new());
                };
                let is_active = self.scene.objects[n].active;
                let (on, off) = match integer(a, "mode") {
                    0 => (true, false),
                    1 => (false, true),
                    _ => (!is_active, is_active),
                };
                vec![Effect {
                    binding: Binding::active(n),
                    value: Value::on(on),
                    rest: Some(Value::on(off)),
                }]
            }
            "BlendShapeAction" => {
                let shape = string(a, "blendShape");
                let weight = Value::Number(number(a, "blendShapeValue"));
                let meshes = self.renderers(a, "renderer", boolean(a, "allRenderers"));
                let has = |n: &usize| {
                    self.shapes
                        .get(n)
                        .is_some_and(|s| s.iter().any(|x| x == shape))
                };
                let meshes = meshes.into_iter().filter(has);
                meshes
                    .map(|n| plain(Binding::shape(n, shape), weight.clone()))
                    .collect()
            }
            "MaterialAction" => {
                let n = self.scene.target(a, "renderer")?;
                let class_id = renderer(self.scene, n)?.class_id;
                let slot = integer(a, "materialIndex").max(0) as usize;
                let material = Value::material(&wrapped_material(a, "mat")?);
                vec![plain(Binding::material(n, class_id, slot), material)]
            }
            "MaterialPropertyAction" => self.material_property(a),
            "ScaleAction" => {
                let n = self.scene.target(a, "obj")?;
                let by = number(a, "scale");
                let scale = self.scene.objects[n].local.scale;
                let scaled = scale.map(|s| s * by).to_vec();
                vec![plain(Binding::scale(n), Value::Vector(scaled))]
            }
            "FxFloatAction" => vec![Effect {
                binding: Binding {
                    object: self.scene.root,
                    class_id: ANIMATOR,
                    attribute: string(a, "name").to_string(),
                    script: None,
                },
                value: Value::Number(number(a, "value")),
                rest: Some(Value::Number(0.0)),
            }],
            _ => return None,
        })
    }

    fn material_property(&self, a: &Node) -> Vec<Effect> {
        let name = string(a, "propertyName");
        let channels = |field: &str, axes: [&str; 4], suffix: &str| -> Vec<(String, f32)> {
            let v = a.get(field);
            let value = |axis| v.map_or(0.0, |v| number(v, axis));
            axes.map(|x| (format!("{name}{suffix}.{x}"), value(x)))
                .to_vec()
        };
        let values = match integer(a, "propertyType") {
            1 => channels("valueColor", ["r", "g", "b", "a"], ""),
            2 => channels("valueVector", ["x", "y", "z", "w"], ""),
            3 => channels("valueVector", ["x", "y", "z", "w"], "_ST"),
            _ => vec![(name.to_string(), number(a, "value"))],
        };
        let mut out = Vec::new();
        for n in self.renderers(a, "renderer2", boolean(a, "affectAllMeshes")) {
            let Some(class_id) = renderer(self.scene, n).map(|r| r.class_id) else {
                continue;
            };
            for (attribute, value) in &values {
                let rest = material_value(self.project, self.scene, n, attribute);
                // A mesh none of whose materials has the property isn't meant.
                let Some(rest) = rest else { continue };
                out.push(Effect {
                    binding: Binding {
                        object: n,
                        class_id,
                        attribute: format!("material.{attribute}"),
                        script: None,
                    },
                    value: Value::Number(*value),
                    rest: Some(Value::Number(rest)),
                });
            }
        }
        out
    }

    fn clip(&mut self, f: &Feature, a: &Node, only: Option<Condition>, out: &mut Outcome) {
        let Some(guid) = wrapped(a, "clip") else {
            return;
        };
        match self.held_values(f.object, &guid) {
            Some(effects) => out
                .effects
                .extend(effects.into_iter().map(|e| (only.clone(), e))),
            None => out.clips.push(WholeClip {
                object: f.object,
                guid,
                only,
            }),
        }
    }

    /// The effects of a clip that only holds values the avatar has too.
    fn held_values(&self, from: usize, guid: &str) -> Option<Vec<Effect>> {
        let docs = Docs::load(self.project, guid).ok()?;
        let clip = &docs.iter().find(|d| d.class_id == 74)?.body;
        let moving = ["Rotation", "Euler", "Position", "Scale"];
        if moving
            .iter()
            .any(|k| !items(clip, &format!("m_{k}Curves")).is_empty())
        {
            return None;
        }
        let mut out = Vec::new();
        let mut add = |c: &Node, value: Value| {
            let binding = Binding {
                object: resolve(self.scene, from, string(c, "path"))?,
                class_id: integer(c, "classID") as i32,
                attribute: string(c, "attribute").to_string(),
                script: None,
            };
            current(self.scene, self.shapes, &binding)?;
            out.push(Effect {
                binding,
                value,
                rest: None,
            });
            Some(())
        };
        for c in items(clip, "m_FloatCurves") {
            let keys = items(c.get("curve")?, "m_Curve");
            let value = string(keys.first()?, "value");
            if keys.iter().any(|k| string(k, "value") != value) {
                return None;
            }
            add(c, Value::Number(value.parse().ok()?))?;
        }
        for c in items(clip, "m_PPtrCurves") {
            let [key] = items(c, "curve") else {
                return None;
            };
            add(c, Value::Asset(key.get("value")?.clone()))?;
        }
        Some(out)
    }

    fn toggle(&mut self, f: &Feature, parameter: String) -> Toggle {
        let t = &f.data;
        let name = string(t, "name").to_string();
        let what = match name.is_empty() {
            true => self.scene.objects[f.object].name.clone(),
            false => name.clone(),
        };
        let mut outcome = self.outcome(f, t.get("state"), &what);
        if boolean(t, "separateLocal") {
            let local = Condition::Is(IS_LOCAL.into(), 1.0);
            let restrict = |o: &mut Outcome, by: Condition| {
                let both = |only: &mut Option<Condition>| {
                    let parts = [by.clone()].into_iter().chain(only.take());
                    *only = Some(Condition::all(parts));
                };
                o.effects.iter_mut().for_each(|(only, _)| both(only));
                o.clips.iter_mut().for_each(|c| both(&mut c.only));
            };
            restrict(&mut outcome, local.clone().not());
            let mut own = self.outcome(f, t.get("localState"), &what);
            restrict(&mut own, local);
            outcome.effects.extend(own.effects);
            outcome.clips.extend(own.clips);
        }
        for (field, lost) in [
            ("hasTransition", "transitions"),
            ("securityEnabled", "PIN lock"),
            ("exclusiveOffState", "exclusive off state"),
            ("hasExitTime", "exit time"),
        ] {
            if boolean(t, field) {
                let need = Package::VrcFury.needed_for(&format!("VRCFury's {lost} for toggles"));
                self.notes
                    .push(format!("{what}: {need}; it switches without"));
            }
        }
        let slider = boolean(t, "slider");
        let tags = boolean(t, "enableExclusiveTag").then(|| list(string(t, "exclusiveTag")));
        let drives =
            boolean(t, "enableDriveGlobalParam").then(|| list(string(t, "driveGlobalParam")));
        Toggle {
            default: match slider {
                true => number(t, "defaultSliderValue"),
                false => number(t, "defaultOn"),
            },
            name: what,
            parameter,
            slider,
            outcome,
            tags: tags.unwrap_or_default(),
            drives: drives.unwrap_or_default(),
        }
    }
}

/// The object a path of a component's animations means: below the component's object, or
/// below one of those around it.
fn resolve(scene: &Scene, from: usize, path: &str) -> Option<usize> {
    let mut up = scene.ancestors(from);
    up.find_map(|a| scene.find(a, path))
}

fn resolve_path(scene: &Scene, from: usize, path: &str) -> String {
    match resolve(scene, from, path) {
        Some(n) => scene.objects[n].path.clone(),
        None => join_paths(&scene.objects[from].path, path),
    }
}

/// Reads every feature; adds the parameters and menus they bring.
pub(super) fn plan(
    features: &[Feature],
    w: &mut Work<'_>,
    shapes: &Shapes,
    avatar: &mut Avatar,
    menus: &mut Menus,
    links: &mut Links,
) -> Plan {
    let mut plan = Plan::default();
    let mut later = Vec::new();
    let mut unsupported: HashMap<&str, usize> = HashMap::new();
    for f in features {
        match f.class.as_str() {
            "Toggle" => add_toggle(f, w, shapes, avatar, menus, &mut plan),
            "FullController" => add_controllers(f, w, avatar, menus, &mut plan),
            "BlendShapeLink" => link_shapes(f, w, shapes, links),
            "ShowInFirstPerson" => plan.on_head.push(f.object),
            "SetIcon" | "MoveMenuItem" => later.push(f),
            "ApplyDuringUpload" => {
                let name = w.scene.objects[f.object].name.clone();
                let mut reader = Reader {
                    project: w.project,
                    scene: w.scene,
                    shapes,
                    notes: w.notes,
                };
                let done = reader.outcome(f, f.data.get("action"), &name);
                for (_, e) in done.effects {
                    apply(w.scene, shapes, &e.binding, &e.value);
                }
                if !done.clips.is_empty() {
                    w.notes.push(format!(
                        "{name}: Apply During Upload's animation moves, so it was left out"
                    ));
                }
            }
            "ArmatureLink" | "DeleteDuringUpload" => {}
            other => *unsupported.entry(other).or_default() += 1,
        }
    }
    for f in later {
        edit_menu(f, w, menus);
    }
    let mut unsupported: Vec<_> = unsupported.into_iter().collect();
    unsupported.sort_unstable();
    for (class, count) in unsupported {
        let need = Package::VrcFury.needed_for(&format!("VRCFury's {class}"));
        w.notes.push(format!("{need}; it was left out ({count})"));
    }
    plan
}

fn add_toggle(
    f: &Feature,
    w: &mut Work<'_>,
    shapes: &Shapes,
    avatar: &mut Avatar,
    menus: &mut Menus,
    plan: &mut Plan,
) {
    let t = &f.data;
    let path = string(t, "name");
    let global = string(t, "globalParam").trim();
    let parameter = match boolean(t, "useGlobalParam") && !global.is_empty() {
        true => global.to_string(),
        false => free_name(&parameter_names(avatar), &format!("VF/{path}")),
    };
    let mut reader = Reader {
        project: w.project,
        scene: w.scene,
        shapes,
        notes: w.notes,
    };
    let toggle = reader.toggle(f, parameter.clone());
    if !avatar.parameters.iter().any(|p| p.name == parameter) {
        avatar.parameters.push(ExpressionParameter {
            name: parameter.clone(),
            value_type: if toggle.slider { 1 } else { 2 },
            default: toggle.default,
            synced: true,
            saved: boolean(t, "saved"),
        });
    }
    if !path.is_empty() {
        let ty = match (toggle.slider, boolean(t, "holdButton")) {
            (true, _) => ControlType::RadialPuppet,
            (_, true) => ControlType::Button,
            _ => ControlType::Toggle,
        };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut control = MenuControl::new(ty, name.trim());
        if toggle.slider {
            control.sub_parameters[0] = parameter;
        } else {
            control.parameter = parameter;
        }
        if boolean(t, "enableIcon") {
            control.icon = wrapped(t, "icon");
        }
        let menu = menus.at_path(folder);
        menus.push(menu, control);
    }
    plan.toggles.push(toggle);
}

/// Parameters VRChat itself sets or reads.
fn is_vrchat_parameter(name: &str) -> bool {
    name.starts_with("VRC")
}

/// Whether a list of global parameters, which may end in `*`, names this one.
fn is_global(globals: &[&str], name: &str) -> bool {
    globals.iter().any(|g| match g.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => *g == name,
    })
}

fn add_controllers(
    f: &Feature,
    w: &mut Work<'_>,
    avatar: &mut Avatar,
    menus: &mut Menus,
    plan: &mut Plan,
) {
    let c = &f.data;
    let object = w.scene.target(c, "rootObjOverride").unwrap_or(f.object);
    let name = w.scene.objects[object].name.clone();
    let globals: Vec<&str> = items(c, "globalParams")
        .iter()
        .filter_map(Node::as_str)
        .collect();
    let mut brought = Vec::new();
    for p in items(c, "prms") {
        let Some(guid) = wrapped(p, "parameters") else {
            continue;
        };
        match expression_parameters(w.project, &guid) {
            Ok(list) => brought.extend(list),
            Err(e) => w
                .notes
                .push(format!("{name}: its parameters were left out: {e}")),
        }
    }
    let controllers: Vec<(String, i32)> = items(c, "controllers")
        .iter()
        .filter_map(|e| Some((wrapped(e, "controller")?, integer(e, "type") as i32)))
        .collect();
    let mut used: Vec<String> = brought.iter().map(|p| p.name.clone()).collect();
    for (guid, _) in &controllers {
        used.extend(controller_parameters(w, guid));
    }
    // What it doesn't share must not meet a parameter of the same name.
    let mut taken = parameter_names(avatar);
    let mut renames = HashMap::new();
    for p in used {
        let shared = is_global(&globals, &p) || is_vrchat_parameter(&p);
        if !shared && taken.contains(&p) && !renames.contains_key(&p) {
            let new = free_name(&taken, &p);
            taken.insert(new.clone());
            renames.insert(p, new);
        }
    }
    let rename = |p: &str| renames.get(p).cloned().unwrap_or_else(|| p.to_string());
    for mut p in brought {
        p.name = rename(&p.name);
        p.saved &= !boolean(c, "ignoreSaved");
        if !p.name.is_empty() && !avatar.parameters.iter().any(|x| x.name == p.name) {
            avatar.parameters.push(p);
        }
    }
    for m in items(c, "menus") {
        let Some(guid) = wrapped(m, "menu") else {
            continue;
        };
        let at = menus.at_path(string(m, "prefix"));
        if let Err(e) = menus.append_asset(w.project, &guid, at, &rename) {
            w.notes.push(format!("{name}: its menu was left out: {e}"));
        }
    }
    for class in ["VRCPhysBone", "VRCContactReceiver"] {
        for (n, id) in w.scene.of_class(class) {
            if !w.scene.is_inside(n, object) {
                continue;
            }
            if let Some(b) = w.scene.docs.body_mut(id)
                && let Some(new) = renames.get(string(b, "parameter"))
            {
                b.set("parameter", text(new));
            }
        }
    }
    let toggle = string(c, "toggleParam");
    if !toggle.is_empty() && object != w.scene.root {
        let on = Effect {
            binding: Binding::active(object),
            value: Value::on(true),
            rest: Some(Value::on(false)),
        };
        plan.reactions.push(Reaction {
            name: name.clone(),
            when: Condition::Is(rename(toggle), 1.0),
            effects: vec![on],
        });
    }
    if !items(c, "smoothedPrms").is_empty() {
        w.notes.push(format!(
            "{name}: VRCFury's smoothed parameters aren't supported; they change at once"
        ));
    }
    let rewrites: Vec<(String, String, bool)> = items(c, "rewriteBindings")
        .iter()
        .map(|r| {
            let part = |f| string(r, f).trim_end_matches('/').to_string();
            (part("from"), part("to"), boolean(r, "delete"))
        })
        .collect();
    for (guid, layer) in controllers {
        plan.controllers.push(Controller {
            object,
            layer,
            guid,
            renames: renames.clone(),
            rewrites: rewrites.clone(),
            on_avatar: boolean(c, "rootBindingsApplyToAvatar"),
        });
    }
}

/// `path` after the user's prefix rewrites; `None` if they delete it.
fn rewrite(rewrites: &[(String, String, bool)], path: &str) -> Option<String> {
    let mut path = path.to_string();
    for (from, to, delete) in rewrites {
        let rest = match from.as_str() {
            "" => Some(path.as_str()),
            f => path
                .strip_prefix(f)
                .filter(|r| r.is_empty() || r.starts_with('/')),
        };
        let Some(rest) = rest else { continue };
        if *delete {
            return None;
        }
        path = join_paths(to, rest.trim_start_matches('/'));
    }
    Some(path)
}

fn link_shapes(f: &Feature, w: &mut Work<'_>, shapes: &Shapes, links: &mut Links) {
    let base = string(&f.data, "baseObj");
    let scene = &*w.scene;
    let named = || {
        let all = scene.subtree(scene.root).into_iter();
        let mut meshes = all.filter(|n| shapes.contains_key(n));
        meshes.find(|&n| scene.objects[n].name == base)
    };
    let found = scene
        .find(scene.root, base)
        .filter(|n| shapes.contains_key(n));
    let Some(source) = found.or_else(named) else {
        w.notes.push(format!(
            "{}: BlendShape Link's base mesh {base:?} isn't on the avatar",
            scene.objects[f.object].name
        ));
        return;
    };
    let exact = boolean(&f.data, "exactMatch");
    let plain = |s: &str| match exact {
        true => s.to_string(),
        false => {
            let letters = s.chars().filter(|c| c.is_alphanumeric());
            letters.collect::<String>().to_lowercase()
        }
    };
    let skipped: HashSet<&str> = items(&f.data, "excludes")
        .iter()
        .map(|e| string(e, "name"))
        .collect();
    for skin in items(&f.data, "linkSkins") {
        let Some(n) = scene.target(skin, "renderer") else {
            continue;
        };
        let Some(own) = shapes.get(&n).filter(|_| n != source) else {
            continue;
        };
        if boolean(&f.data, "includeAll") {
            let by_name: HashMap<String, &String> = own.iter().map(|s| (plain(s), s)).collect();
            for s in shapes[&source]
                .iter()
                .filter(|s| !skipped.contains(s.as_str()))
            {
                if let Some(linked) = by_name.get(&plain(s)) {
                    links.follow_shape(scene, (source, s), (n, linked));
                }
            }
        }
        for i in items(&f.data, "includes") {
            let from = string(i, "nameOnBase");
            let to = match string(i, "nameOnLinked") {
                "" => from,
                to => to,
            };
            if own.iter().any(|s| s == to) {
                links.follow_shape(scene, (source, from), (n, to));
            }
        }
    }
}

fn edit_menu(f: &Feature, w: &mut Work<'_>, menus: &mut Menus) {
    let moves = f.class == "MoveMenuItem";
    let path = string(&f.data, if moves { "fromPath" } else { "path" });
    let Some((menu, at)) = menus.control_at(path) else {
        w.notes
            .push(format!("VRCFury's {}: no menu item {path:?}", f.class));
        return;
    };
    if !moves {
        menus.tree.menus[menu].controls[at].icon = wrapped(&f.data, "icon");
        return;
    }
    let mut control = menus.tree.menus[menu].controls.remove(at);
    let to = string(&f.data, "toPath");
    let (folder, name) = to.rsplit_once('/').unwrap_or(("", to));
    if !name.is_empty() {
        control.name = name.to_string();
    }
    let menu = menus.at_path(folder);
    menus.push(menu, control);
}

/// A behaviour that sets parameters when its state is entered.
fn driver(project: &Project, values: &[(String, f32)]) -> Result<Node, String> {
    let set = |(name, value): &(String, f32)| {
        map_of([
            ("type", text(0)),
            ("name", text(name)),
            ("source", text("")),
            ("value", float(*value)),
            ("valueMin", text(0)),
            ("valueMax", text(1)),
            ("chance", text(1)),
        ])
    };
    let script = script_ref(project.trees(), "VRCAvatarParameterDriver", SDK3A)?;
    Ok(map_of([
        ("m_ObjectHideFlags", text(1)),
        ("m_Enabled", text(1)),
        ("m_EditorHideFlags", text(0)),
        ("m_Script", script),
        ("m_Name", text("")),
        ("parameters", Node::Seq(values.iter().map(set).collect())),
        ("localOnly", text(1)),
    ]))
}

impl Plan {
    pub fn merge_controllers(
        &self,
        animators: &mut Animators,
        w: &mut Work<'_>,
    ) -> Result<(), String> {
        for c in &self.controllers {
            // Paths are looked up in the scene while the merge changes it.
            let paths: HashMap<String, String> = clip_paths(w.project, &c.guid)?
                .into_iter()
                .map(|p| {
                    let to = match rewrite(&c.rewrites, &p) {
                        // A path nothing has plays nowhere.
                        None => format!("deleted/{p}"),
                        Some(r) if r.is_empty() && c.on_avatar => String::new(),
                        Some(r) => resolve_path(w.scene, c.object, &r),
                    };
                    (p, to)
                })
                .collect();
            let merge = Merge {
                layer: c.layer,
                controller: &c.guid,
                path: &|p| paths.get(p).cloned().unwrap_or_else(|| p.to_string()),
                rename: &|p| c.renames.get(p).cloned().unwrap_or_else(|| p.to_string()),
                match_write_defaults: true,
                replace: false,
                below: false,
            };
            let name = w.scene.objects[c.object].name.clone();
            animators
                .merge(w, &merge)
                .map_err(|e| format!("{name}: Full Controller: {e}"))?;
        }
        Ok(())
    }

    /// The reactions of toggles that switch values; the others get layers of their own.
    pub fn reactions(
        &mut self,
        animators: &mut Animators,
        w: &mut Work<'_>,
        shapes: &Shapes,
        kind_of: KindOf<'_>,
    ) -> Result<Vec<Reaction>, String> {
        let mut out = std::mem::take(&mut self.reactions);
        for t in &self.toggles {
            self.add_driver(t, animators, w, kind_of)?;
            for (_, e) in &t.outcome.effects {
                if e.binding.class_id == ANIMATOR {
                    animators.declare_driven(w, &e.binding.attribute, 0.0)?;
                }
            }
            if t.slider {
                slider_layer(t, animators, w, shapes, kind_of)?;
                continue;
            }
            let on = Condition::Is(t.parameter.clone(), 1.0);
            let mut by_when: Vec<(Option<Condition>, Vec<Effect>)> = Vec::new();
            for (only, e) in &t.outcome.effects {
                match by_when.iter_mut().find(|(o, _)| o == only) {
                    Some((_, list)) => list.push(e.clone()),
                    None => by_when.push((only.clone(), vec![e.clone()])),
                }
            }
            for (only, effects) in by_when {
                out.push(Reaction {
                    name: t.name.clone(),
                    when: Condition::all([on.clone()].into_iter().chain(only)),
                    effects,
                });
            }
            for c in &t.outcome.clips {
                clip_layer(t, c, animators, w, shapes, kind_of)?;
            }
        }
        Ok(out)
    }

    /// Lets a toggle turn off those sharing its tags, and set the parameters it drives.
    fn add_driver(
        &self,
        t: &Toggle,
        animators: &mut Animators,
        w: &mut Work<'_>,
        kind_of: KindOf<'_>,
    ) -> Result<(), String> {
        let rivals = self
            .toggles
            .iter()
            .filter(|o| o.parameter != t.parameter && o.tags.iter().any(|g| t.tags.contains(g)))
            .map(|o| (o.parameter.clone(), 0.0));
        let driven = |to: f32| t.drives.iter().map(move |p| (p.clone(), to));
        let on: Vec<(String, f32)> = rivals.chain(driven(1.0)).collect();
        let off: Vec<(String, f32)> = driven(0.0).collect();
        if on.is_empty() {
            return Ok(());
        }
        for (p, _) in &on {
            animators.declare(w, p, kind_of)?;
        }
        let is_off = match t.slider {
            true => Condition::Is(t.parameter.clone(), 0.0),
            false => Condition::Is(t.parameter.clone(), 1.0).not(),
        };
        let state = |name: &str, when, values: &[(String, f32)]| {
            let behaviours = match values.is_empty() {
                true => Vec::new(),
                false => vec![driver(w.project, values)?],
            };
            Ok::<_, String>(NewState {
                name: name.into(),
                when: Some(when),
                behaviours,
                ..NewState::default()
            })
        };
        let states = vec![
            state("Off", is_off.clone(), &off)?,
            state("On", is_off.not(), &on)?,
        ];
        let layer = NewLayer {
            name: format!("{} Drives", t.name),
            states,
            starts_in: 0,
        };
        animators.add_layer(w, layer, kind_of)
    }
}

/// Every path the clips and masks of a controller name.
fn clip_paths(project: &Project, controller: &str) -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    let mut used = HashSet::new();
    let mut docs = Docs::load(project, controller)?;
    let look = |docs: &mut Docs, out: &mut HashSet<String>| {
        for d in docs.iter_mut() {
            curves_mut(&mut d.body, &mut |c, _| {
                out.insert(string(c, "path").to_string());
            });
            for e in items(&d.body, "m_Elements") {
                out.insert(string(e, "m_Path").to_string());
            }
        }
    };
    look(&mut docs, &mut out);
    for d in docs.iter_mut() {
        super::docs::references_mut(&mut d.body, &mut |r| {
            if let Some((_, Some(g))) = reference(Some(r)) {
                used.insert(g.to_string());
            }
        });
    }
    for guid in used {
        let Some((_, ext)) = motion_name(project, &guid) else {
            continue;
        };
        match clip_text::of(project, &guid).filter(|_| ext == "anim") {
            Some(clip) => out.extend(clip_text::paths(clip)),
            None => look(&mut Docs::load(project, &guid)?, &mut out),
        }
    }
    Ok(out)
}

/// Plays a clip while a toggle is on, and holds what it moves as the avatar has it while off.
fn clip_layer(
    t: &Toggle,
    c: &WholeClip,
    animators: &mut Animators,
    w: &mut Work<'_>,
    shapes: &Shapes,
    kind_of: KindOf<'_>,
) -> Result<(), String> {
    let on = [Condition::Is(t.parameter.clone(), 1.0)];
    let when = Condition::all(on.into_iter().chain(c.only.clone()));
    let mut body = clip(w.scene, &[]);
    add_clip(&mut body, t, c, w);
    let rest = resting_clip(w.project, w.scene, shapes, &body);
    let playing = animators.put_clip(w.project, &t.name, body)?;
    let resting = animators.put_clip(w.project, &format!("{} Rest", t.name), rest)?;
    let state = |name: &str, clip, when| NewState {
        name: name.into(),
        clip: Some(clip),
        when: Some(when),
        ..NewState::default()
    };
    let layer = NewLayer {
        name: t.name.clone(),
        starts_in: usize::from(when.holds(&|p| kind_of(p).1)),
        states: vec![
            state("Off", resting, when.clone().not()),
            state("On", playing, when),
        ],
    };
    animators.add_layer(w, layer, kind_of)
}

fn add_clip(body: &mut Node, t: &Toggle, c: &WholeClip, w: &mut Work<'_>) {
    let Some(mut added) = load_clip(w.project, &c.guid) else {
        w.notes.push(format!(
            "{}: its animation can't be read and was left out",
            t.name
        ));
        return;
    };
    curves_mut(&mut added, &mut |curve, _| {
        let path = string(curve, "path");
        if integer(curve, "classID") != i64::from(ANIMATOR) || !path.is_empty() {
            let new = resolve_path(w.scene, c.object, path);
            curve.set("path", text(new));
        }
    });
    append_curves(body, &added);
}

/// Blends from rest to the toggle's effects as its float goes from 0 to 1.
fn slider_layer(
    t: &Toggle,
    animators: &mut Animators,
    w: &mut Work<'_>,
    shapes: &Shapes,
    kind_of: KindOf<'_>,
) -> Result<(), String> {
    let mut values = Vec::new();
    for (_, e) in &t.outcome.effects {
        let rest = e
            .rest
            .clone()
            .or_else(|| current(w.scene, shapes, &e.binding));
        if let Some(rest) = rest {
            values.push((&e.binding, rest, &e.value));
        }
    }
    let ends: Vec<_> = values.iter().map(|(b, r, v)| (*b, r, *v)).collect();
    let mut body = clip(w.scene, &ends);
    for c in &t.outcome.clips {
        add_clip(&mut body, t, c, w);
    }
    for (b, rest, value) in &values {
        let start = match (rest, value) {
            (Value::Number(r), Value::Number(v)) => Value::Number(r + (v - r) * t.default),
            (Value::Vector(r), Value::Vector(v)) => {
                let ends = r.iter().zip(v);
                Value::Vector(ends.map(|(r, v)| r + (v - r) * t.default).collect())
            }
            _ => rest.clone(),
        };
        apply(w.scene, shapes, b, &start);
    }
    let playing = NewState {
        name: t.name.clone(),
        clip: Some(animators.put_clip(w.project, &t.name, body)?),
        time: Some(t.parameter.clone()),
        ..NewState::default()
    };
    let layer = NewLayer {
        name: t.name.clone(),
        states: vec![playing],
        starts_in: 0,
    };
    animators.add_layer(w, layer, kind_of)
}

/// Version of Armature Link's fields read here; VRCFury upgrades older ones when Unity opens
/// the avatar.
const ARMATURE_LINK_VERSION: i64 = 7;

pub(super) fn link_armatures(
    features: &[Feature],
    w: &mut Work<'_>,
    joined: &mut Joined,
    bones: &[Option<usize>],
) -> Result<(), String> {
    for f in features.iter().filter(|f| f.class == "ArmatureLink") {
        let a = &f.data;
        let what = w.scene.objects[f.object].name.clone();
        if integer(a, "version") < ARMATURE_LINK_VERSION {
            w.notes.push(format!(
                "{what}: its Armature Link was made with an old VRCFury; open it in Unity once to update it"
            ));
            continue;
        }
        let source = local(a, "propBone").and_then(|id| w.scene.object_of(id));
        let mut links = items(a, "linkTo").iter();
        let target = links.find_map(|o| bone_of(o, bones, w.scene));
        let (Some(source), Some(target)) = (source, target) else {
            w.notes.push(format!(
                "{what}: Armature Link's bones aren't on the avatar, so it stays apart"
            ));
            continue;
        };
        if joined.contains(source) {
            continue;
        }
        let target = joined.target(target);
        let drop = list(string(a, "removeBoneSuffix"));
        let scale = scale_factor(w.scene, a, source, target);
        let rule = Rule {
            name: &|name| {
                let shorter = drop.iter().fold(name.to_string(), |n, s| n.replace(s, ""));
                (!shorter.is_empty()).then_some(shorter)
            },
            recursive: boolean(a, "recursive"),
            apart: &HashSet::new(),
            align: Align {
                position: boolean(a, "alignPosition"),
                rotation: boolean(a, "alignRotation"),
                scale: boolean(a, "alignScale").then_some(scale),
            },
        };
        join(w.scene, joined, source, target, &rule)?;
    }
    Ok(())
}

/// How much larger the outfit's bones are than the avatar's, which their weights rely on.
fn scale_factor(scene: &Scene, a: &Node, source: usize, target: usize) -> f32 {
    if !boolean(a, "autoScaleFactor") {
        return number(a, "skinRewriteScalingFactor");
    }
    let ratio = scene.world(source).scale[0] / scene.world(target).scale[0];
    if !ratio.is_finite() || ratio <= 0.0 {
        return 1.0;
    }
    match boolean(a, "scalingFactorPowersOf10Only") {
        true => 10f32.powf(ratio.log10().round()),
        false => ratio,
    }
}
