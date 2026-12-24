//! The avatar's animator controllers: merging others into them and adding layers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use import::controller::{Controller, LAYER_TYPES};
use import::project::Project;
use import::yaml::Node;
use import::yaml_edit::{asset_ref, flag, float, local_ref, map_of, text, vector};

use super::clip_text;
use super::condition::{Condition, Test};
use super::docs::{self, Docs, boolean, integer, items, reference, string};
use super::scene::Scene;
use crate::assets::{self, template};
use crate::toggle::{
    CLIP as CLIP_ID, CONTROLLER, CONTROLLER_BODY, MACHINE_BODY, STATE_BODY, TRANSITION_BODY, layer,
};

const CLIP: i32 = 74;
const CONTROLLER_CLASS: i32 = 91;
const STATE_TRANSITION: i32 = 1101;
const STATE: i32 = 1102;
const MACHINE: i32 = 1107;
const ENTRY_TRANSITION: i32 = 1109;
const BLEND_TREE: i32 = 206;
const BEHAVIOUR: i32 = 114;
pub(super) const TRANSFORM: i32 = 4;
/// The class an animation names when it drives a parameter of its own animator.
pub(super) const ANIMATOR: i32 = 95;

/// `AnimLayerType` values.
const ADDITIVE: i32 = 2;
const GESTURE: i32 = 3;
const ACTION: i32 = 4;
pub(super) const FX: i32 = 5;
const LAYER_LISTS: [&str; 2] = ["baseAnimationLayers", "specialAnimationLayers"];

/// A synced float counts as equal to a menu's value within its rounding.
const FLOAT_TOLERANCE: f32 = 0.01;

/// `AnimatorControllerParameterType` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Float = 1,
    Int = 3,
    Bool = 4,
}

impl Kind {
    /// From `VRCExpressionParameters.ValueType`.
    pub fn of_expression(value_type: i32) -> Kind {
        match value_type {
            0 => Kind::Int,
            1 => Kind::Float,
            _ => Kind::Bool,
        }
    }
}

/// `AnimatorConditionMode` values.
#[derive(Clone, Copy)]
enum Mode {
    If = 1,
    IfNot = 2,
    Greater = 3,
    Less = 4,
    Equals = 6,
    NotEqual = 7,
}

struct Loaded {
    guid: String,
    main: i64,
    docs: Docs,
}

impl Loaded {
    fn layer_count(&self) -> usize {
        let main = self.docs.get(self.main);
        main.map_or(0, |d| items(&d.body, "m_AnimatorLayers").len())
    }

    fn body(&mut self) -> Result<&mut Node, String> {
        self.docs.body_mut(self.main).ok_or("no controller".into())
    }

    /// Makes sure the controller knows a parameter; returns the type it has there.
    fn declare(&mut self, name: &str, kind: Kind, default: f32) -> Result<Kind, String> {
        let list = self.body()?.entry("m_AnimatorParameters").items_mut();
        if let Some(p) = list.iter().find(|p| string(p, "m_Name") == name) {
            return Ok(match integer(p, "m_Type") {
                1 => Kind::Float,
                3 => Kind::Int,
                _ => Kind::Bool,
            });
        }
        list.push(map_of([
            ("m_Name", text(name)),
            ("m_Type", text(kind as i32)),
            ("m_DefaultFloat", float(default)),
            ("m_DefaultInt", text(default as i64)),
            ("m_DefaultBool", flag(default != 0.0)),
            ("m_Controller", local_ref(0)),
        ]));
        Ok(kind)
    }
}

/// A controller to add to one of the avatar's.
pub(super) struct Merge<'a> {
    pub layer: i32,
    pub controller: &'a str,
    /// The avatar's name for a path of the controller's animations.
    pub path: &'a dyn Fn(&str) -> String,
    pub rename: &'a dyn Fn(&str) -> String,
    /// Gives its states the avatar's Write Defaults setting.
    pub match_write_defaults: bool,
    /// Takes the place of everything the avatar has there.
    pub replace: bool,
    /// Puts its layers below the avatar's own.
    pub below: bool,
}

/// A state of an added layer. States of one layer must exclude each other.
#[derive(Default)]
pub(super) struct NewState {
    pub name: String,
    pub clip: Option<String>,
    pub when: Option<Condition>,
    pub behaviours: Vec<Node>,
    /// The float parameter that picks the moment of the clip.
    pub time: Option<String>,
}

/// A layer to add to FX.
pub(super) struct NewLayer {
    pub name: String,
    pub states: Vec<NewState>,
    pub starts_in: usize,
}

/// The type and default of a parameter a controller doesn't know yet.
pub(super) type KindOf<'a> = &'a dyn Fn(&str) -> (Kind, f32);

/// What the passes change: the package's assets, the prefab's objects, and notes for the user.
pub(super) struct Work<'a> {
    pub project: &'a mut Project,
    pub scene: &'a mut Scene,
    pub notes: &'a mut Vec<String>,
}

pub(super) struct Animators {
    loaded: BTreeMap<i32, Loaded>,
    /// Where new assets go.
    folder: String,
    merges: usize,
}

impl Animators {
    /// Reads every controller the avatar has of its own.
    pub fn load(w: &mut Work<'_>, folder: String) -> Result<Animators, String> {
        let mut all = Animators {
            loaded: BTreeMap::new(),
            folder,
            merges: 0,
        };
        for (layer, guid) in own_controllers(w.scene) {
            if !w.project.assets.contains_key(&guid) {
                continue;
            }
            let docs = Docs::load(w.project, &guid)?;
            let main = docs.first(CONTROLLER_CLASS);
            let main = main.ok_or_else(|| format!("{guid} holds no AnimatorController"))?;
            // Each layer gets a file of its own to change.
            let shared = all.loaded.values().any(|l| l.guid == guid);
            let guid = if shared {
                let copy = all.put(
                    w.project,
                    "Controller",
                    "controller",
                    main,
                    docs.to_bytes()?,
                )?;
                assign(w.scene, layer, main, &copy)?;
                copy
            } else {
                guid
            };
            all.loaded.insert(layer, Loaded { guid, main, docs });
        }
        Ok(all)
    }

    fn put(
        &self,
        project: &mut Project,
        name: &str,
        ext: &str,
        main: i64,
        data: Vec<u8>,
    ) -> Result<String, String> {
        let (path, guid) = assets::free_path(project, &self.folder, name, ext);
        let asset = assets::native(&path, &guid, main, data);
        project.assets.insert(guid.clone(), asset);
        Ok(guid)
    }

    pub fn put_clip(
        &self,
        project: &mut Project,
        name: &str,
        mut body: Node,
    ) -> Result<String, String> {
        body.set("m_Name", text(name));
        let mut docs = Docs::default();
        docs.push(CLIP, CLIP_ID, "AnimationClip", body);
        self.put(project, name, "anim", CLIP_ID, docs.to_bytes()?)
    }

    /// The avatar's controller for a playable layer, made if it uses VRChat's default.
    fn open(&mut self, w: &mut Work<'_>, layer: i32) -> Result<&mut Loaded, String> {
        if !self.loaded.contains_key(&layer) {
            let mut docs = Docs::default();
            let mut body = template(CONTROLLER_BODY);
            body.set("m_Name", text(layer_name(layer)));
            docs.push(CONTROLLER_CLASS, CONTROLLER, "AnimatorController", body);
            let name = layer_name(layer);
            let guid = self.put(w.project, name, "controller", CONTROLLER, docs.to_bytes()?)?;
            assign(w.scene, layer, CONTROLLER, &guid)?;
            if layer != FX {
                w.notes.push(format!(
                    "The {name} layer used VRChat's default, which isn't in the package: only what was merged into it plays there"
                ));
            }
            let main = CONTROLLER;
            self.loaded.insert(layer, Loaded { guid, main, docs });
        }
        Ok(self.loaded.get_mut(&layer).expect("inserted above"))
    }

    pub fn merge(&mut self, w: &mut Work<'_>, m: &Merge<'_>) -> Result<(), String> {
        let asset = w.project.assets.get(m.controller);
        let path = asset.map(|a| a.path.clone());
        let path = path.ok_or("its animator controller isn't in the package")?;
        let mut source = Docs::load(w.project, m.controller).map_err(|e| format!("{path}: {e}"))?;
        let main = source
            .first(CONTROLLER_CLASS)
            .ok_or_else(|| format!("{path} is not an animator controller"))?;
        self.merges += 1;
        let seed = self.merges.to_string();
        self.import_motions(w.project, &mut source, m)?;

        let target = self.open(w, m.layer)?;
        if m.replace {
            let body = target.body()?;
            body.set("m_AnimatorLayers", Node::Seq(Vec::new()));
            body.set("m_AnimatorParameters", Node::Seq(Vec::new()));
        }
        let match_to = m
            .match_write_defaults
            .then(|| write_defaults(&target.docs))
            .flatten();
        let existing = target.layer_count();
        shift_layers(&mut source, m.layer, existing);
        let ids: HashMap<i64, i64> = source
            .iter()
            .map(|d| match d.file_id {
                id if id == main => (id, target.main),
                id => {
                    let parts = ["merge", &seed, &id.to_string()];
                    (id, target.docs.free_id(&parts))
                }
            })
            .collect();

        let mut layers = Vec::new();
        let mut parameters = Vec::new();
        let needs_defaults = states_needing_defaults(&source);
        for d in source.iter() {
            let mut body = d.body.clone();
            rename_parameters(d.class_id, &mut body, m.rename);
            docs::redirect(&mut body, &|id| ids.get(&id).copied());
            if d.file_id == main {
                layers = std::mem::take(body.entry("m_AnimatorLayers").items_mut());
                parameters = std::mem::take(body.entry("m_AnimatorParameters").items_mut());
                continue;
            }
            if d.class_id == STATE {
                let on = match needs_defaults.contains(&d.file_id) {
                    true => Some(true),
                    false => match_to,
                };
                if let Some(on) = on {
                    body.set("m_WriteDefaultValues", flag(on));
                }
            }
            let id = ids[&d.file_id];
            target.docs.push(d.class_id, id, &d.type_name, body);
        }
        // Unity ignores the first layer's weight: it always plays fully.
        if let Some(first) = layers.first_mut() {
            first.set("m_DefaultWeight", text(1));
        }
        let added = layers.len();
        let own = target.body()?.entry("m_AnimatorLayers").items_mut();
        if let Some(first) = own.first_mut() {
            first.set("m_DefaultWeight", text(1));
        }
        own.extend(layers);
        add_parameters(target, parameters)?;
        if m.below && existing > 0 {
            let to = |n: i64| match n as usize {
                n if n < existing => (n + added) as i64,
                n => (n - existing) as i64,
            };
            for l in self.loaded.values_mut() {
                renumber_controls(&mut l.docs, m.layer, &to);
            }
            let target = self.loaded.get_mut(&m.layer).expect("opened above");
            renumber_synced(&mut target.docs, &to);
            let own = target.body()?.entry("m_AnimatorLayers").items_mut();
            own.rotate_left(existing);
        }
        Ok(())
    }

    /// Swaps the clips and masks a controller uses for copies that name the avatar's objects
    /// and parameters.
    fn import_motions(
        &self,
        project: &mut Project,
        source: &mut Docs,
        m: &Merge<'_>,
    ) -> Result<(), String> {
        let mut used = HashSet::new();
        for d in source.iter_mut() {
            if d.class_id == CLIP {
                rename_clip(&mut d.body, m);
            }
            docs::references_mut(&mut d.body, &mut |r| {
                if let Some((_, Some(guid))) = reference(Some(r)) {
                    used.insert(guid.to_string());
                }
            });
        }
        let mut copies = HashMap::new();
        for guid in used {
            if let Some(copy) = self.copy_motion(project, &guid, m)? {
                copies.insert(guid, copy);
            }
        }
        for d in source.iter_mut() {
            docs::references_mut(&mut d.body, &mut |r| {
                if let Some((_, Some(guid))) = reference(Some(r))
                    && let Some(copy) = copies.get(guid)
                {
                    r.set("guid", text(copy));
                }
            });
        }
        Ok(())
    }

    /// `None` if the motion can be used as it is.
    fn copy_motion(
        &self,
        project: &mut Project,
        guid: &str,
        m: &Merge<'_>,
    ) -> Result<Option<String>, String> {
        let Some((name, ext)) = motion_name(project, guid) else {
            return Ok(None);
        };
        if let Some(clip) = clip_text::of(project, guid).filter(|_| ext == "anim") {
            let rename = |c: &clip_text::Curve<'_>| match c.is_animators() {
                true => c.attribute.as_deref().map(m.rename),
                false => Some((m.path)(&c.path)),
            };
            let Some(copy) = clip_text::renamed(clip, &rename) else {
                return Ok(None);
            };
            return self
                .put(project, &name, &ext, CLIP_ID, copy.into_bytes())
                .map(Some);
        }
        let original = Docs::load(project, guid)?;
        let mut copy = original.clone();
        for d in copy.iter_mut() {
            match d.class_id {
                CLIP => rename_clip(&mut d.body, m),
                _ => rename_mask(&mut d.body, m.path),
            }
        }
        if original.iter().eq(copy.iter()) {
            return Ok(None);
        }
        let main = copy.iter().next().map_or(0, |d| d.file_id);
        self.put(project, &name, &ext, main, copy.to_bytes()?)
            .map(Some)
    }

    pub fn add_layer(
        &mut self,
        w: &mut Work<'_>,
        l: NewLayer,
        kind_of: KindOf<'_>,
    ) -> Result<(), String> {
        let fx = self.open(w, FX)?;
        let on = write_defaults(&fx.docs).unwrap_or(true);
        let seed = format!("{} {}", l.name, fx.layer_count());
        let mut any_state = Vec::new();
        let mut children = Vec::new();
        for (i, s) in l.states.into_iter().enumerate() {
            let id = fx.docs.free_id(&["state", &seed, &i.to_string()]);
            let mut body = template(STATE_BODY);
            body.set("m_Name", text(&s.name));
            body.set("m_WriteDefaultValues", flag(on));
            if let Some(clip) = &s.clip {
                body.set("m_Motion", asset_ref(CLIP_ID, clip, 2));
            }
            if let Some(p) = &s.time {
                let (kind, default) = kind_of(p);
                fx.declare(p, kind, default)?;
                body.set("m_TimeParameterActive", text(1));
                body.set("m_TimeParameter", text(p));
            }
            let mut behaviours = Vec::new();
            for (n, b) in s.behaviours.into_iter().enumerate() {
                let parts = ["behaviour", &seed, &format!("{i} {n}")];
                let id = fx.docs.free_id(&parts);
                fx.docs.push(BEHAVIOUR, id, "MonoBehaviour", b);
                behaviours.push(local_ref(id));
            }
            body.set("m_StateMachineBehaviours", Node::Seq(behaviours));
            fx.docs.push(STATE, id, "AnimatorState", body);
            children.push(map_of([
                ("serializedVersion", text(1)),
                ("m_State", local_ref(id)),
                ("m_Position", vector(&[300.0, 70.0 * i as f32, 0.0])),
            ]));
            let Some(when) = &s.when else { continue };
            let alternatives = when
                .alternatives()
                .map_err(|e| format!("{}: {e}", l.name))?;
            let mut lists = Vec::new();
            for tests in alternatives {
                lists.extend(conditions(fx, &tests, kind_of)?);
            }
            for (n, conditions) in lists.into_iter().enumerate() {
                let parts = ["transition", &seed, &format!("{i} {n}")];
                let transition = fx.docs.free_id(&parts);
                let mut body = template(TRANSITION_BODY);
                body.set("m_Conditions", Node::Seq(conditions));
                body.set("m_DstState", local_ref(id));
                let type_name = "AnimatorStateTransition";
                fx.docs.push(STATE_TRANSITION, transition, type_name, body);
                any_state.push(local_ref(transition));
            }
        }
        let start = children[l.starts_in].entry("m_State").clone();
        let mut body = template(MACHINE_BODY);
        body.set("m_Name", text(&l.name));
        body.set("m_ChildStates", Node::Seq(children));
        body.set("m_AnyStateTransitions", Node::Seq(any_state));
        body.set("m_DefaultState", start);
        let machine = fx.docs.free_id(&["layer", &seed]);
        fx.docs.push(MACHINE, machine, "AnimatorStateMachine", body);
        let entry = layer(&l.name, machine, fx.main);
        let layers = fx.body()?.entry("m_AnimatorLayers").items_mut();
        layers.push(entry);
        Ok(())
    }

    /// Declares a float FX parameter that animations set.
    pub fn declare_driven(
        &mut self,
        w: &mut Work<'_>,
        name: &str,
        default: f32,
    ) -> Result<(), String> {
        self.open(w, FX)?.declare(name, Kind::Float, default)?;
        Ok(())
    }

    /// Makes sure FX knows a parameter.
    pub fn declare(
        &mut self,
        w: &mut Work<'_>,
        name: &str,
        kind_of: KindOf<'_>,
    ) -> Result<(), String> {
        let (kind, default) = kind_of(name);
        self.open(w, FX)?.declare(name, kind, default)?;
        Ok(())
    }

    /// Gives parameters the values they start with.
    pub fn set_defaults(&mut self, defaults: &BTreeMap<String, f32>) {
        for l in self.loaded.values_mut() {
            let Some(body) = l.docs.body_mut(l.main) else {
                continue;
            };
            for p in body.entry("m_AnimatorParameters").items_mut() {
                if let Some(&v) = defaults.get(string(p, "m_Name")) {
                    p.set("m_DefaultFloat", float(v));
                    p.set("m_DefaultInt", text(v as i64));
                    p.set("m_DefaultBool", flag(v != 0.0));
                }
            }
        }
    }

    /// Edits every clip and mask the avatar's controllers use. Clips that `needs_parsing` turns
    /// down only have their curves' paths changed, by `rename`.
    pub fn edit_motions(
        &mut self,
        project: &mut Project,
        needs_parsing: &dyn Fn(&str) -> bool,
        rename: &dyn Fn(&clip_text::Curve<'_>) -> Option<String>,
        edit_clip: &dyn Fn(&mut Node),
        edit_mask: &dyn Fn(&mut Node),
    ) -> Result<(), String> {
        for d in self.loaded.values_mut().flat_map(|l| l.docs.iter_mut()) {
            if d.class_id == CLIP {
                edit_clip(&mut d.body);
            }
        }
        for (guid, ext) in self.motions(project) {
            let clip = clip_text::of(project, &guid).filter(|_| ext == "anim");
            if let Some(clip) = clip.filter(|c| !needs_parsing(c)) {
                if let Some(new) = clip_text::renamed(clip, rename) {
                    docs::save_bytes(project, &guid, new.into_bytes())?;
                }
                continue;
            }
            let mut docs = Docs::load(project, &guid)?;
            let mut changed = false;
            for d in docs.iter_mut() {
                let was = d.body.clone();
                match d.class_id {
                    CLIP => edit_clip(&mut d.body),
                    _ => edit_mask(&mut d.body),
                }
                changed |= was != d.body;
            }
            if changed {
                docs.save(project, &guid)?;
            }
        }
        Ok(())
    }

    /// The clip and mask assets the avatar's controllers use, with their extensions.
    fn motions(&mut self, project: &Project) -> Vec<(String, String)> {
        self.used()
            .into_iter()
            .filter_map(|g| motion_name(project, &g).map(|(_, ext)| (g, ext)))
            .collect()
    }

    /// The files the avatar's controllers use that have clips or blend trees among other things.
    /// Nothing here sees or changes those.
    pub fn unread_motions(&mut self, project: &Project) -> Vec<String> {
        const MODELS: [&str; 6] = [".fbx", ".glb", ".gltf", ".dae", ".obj", ".blend"];
        const OBJECTS: [&str; 2] = ["--- !u!74 ", "--- !u!206 "];
        let used = self.used();
        let assets = used
            .iter()
            .filter_map(|g| Some((g, project.assets.get(g)?)));
        let unread = assets.filter(|(g, a)| {
            let path = a.path.to_ascii_lowercase();
            let holds_motions = |text: &str| OBJECTS.iter().any(|object| text.contains(object));
            motion_name(project, g).is_none()
                && (MODELS.iter().any(|ext| path.ends_with(ext))
                    || clip_text::of(project, g).is_some_and(holds_motions))
        });
        unread.map(|(_, a)| a.path.clone()).collect()
    }

    /// Every asset the avatar's controllers refer to.
    fn used(&mut self) -> HashSet<String> {
        let mut used = HashSet::new();
        for d in self.loaded.values_mut().flat_map(|l| l.docs.iter_mut()) {
            docs::references_mut(&mut d.body, &mut |r| {
                if let Some((_, Some(guid))) = reference(Some(r)) {
                    used.insert(guid.to_string());
                }
            });
        }
        used
    }

    /// Shows `look` every curve of the avatar's clips but the transforms'.
    pub fn visit_curves(
        &mut self,
        project: &Project,
        look: &mut dyn FnMut(Animation<'_>),
    ) -> Result<(), String> {
        for l in self.loaded.values_mut() {
            visit_parsed(&l.guid, &mut l.docs, look);
        }
        for (guid, ext) in self.motions(project) {
            if ext != "anim" {
                continue;
            }
            let Some(clip) = clip_text::of(project, &guid) else {
                visit_parsed(&guid, &mut Docs::load(project, &guid)?, look);
                continue;
            };
            for c in clip_text::curves(clip).filter(|c| !c.moves_transform()) {
                if let Some(attribute) = &c.attribute {
                    look(Animation {
                        clip: &guid,
                        path: &c.path,
                        class_id: c.class_id,
                        attribute,
                        keys: hash(c.keys(clip)),
                    });
                }
            }
        }
        Ok(())
    }

    /// The paths of objects that the avatar's clips show and hide.
    pub fn switched_paths(&mut self, project: &Project) -> Result<HashSet<String>, String> {
        const ACTIVE: &str = "m_IsActive";
        let mut out = HashSet::new();
        let look = |docs: &mut Docs, out: &mut HashSet<String>| {
            for d in docs.iter_mut() {
                curves_mut(&mut d.body, &mut |c, _| {
                    if string(c, "attribute") == ACTIVE {
                        out.insert(string(c, "path").to_string());
                    }
                });
            }
        };
        for l in self.loaded.values_mut() {
            look(&mut l.docs, &mut out);
        }
        for (guid, ext) in self.motions(project) {
            if ext != "anim" {
                continue;
            }
            let Some(clip) = clip_text::of(project, &guid) else {
                look(&mut Docs::load(project, &guid)?, &mut out);
                continue;
            };
            let switches = |c: &clip_text::Curve<'_>| c.attribute.as_deref() == Some(ACTIVE);
            let paths = clip_text::curves(clip).filter(switches);
            out.extend(paths.map(|c| c.path.into_owned()));
        }
        Ok(out)
    }

    pub fn save(self, project: &mut Project) -> Result<(), String> {
        for l in self.loaded.values() {
            l.docs.save(project, &l.guid)?;
            Controller::load(project, &l.guid)
                .map_err(|e| format!("the merged controller is broken: {e}"))?;
        }
        Ok(())
    }
}

/// A curve of one of the avatar's clips.
pub(super) struct Animation<'a> {
    /// A name for the clip.
    pub clip: &'a str,
    pub path: &'a str,
    pub class_id: i32,
    pub attribute: &'a str,
    /// Tells keyframes of the same clip apart.
    pub keys: u64,
}

fn visit_parsed(file: &str, docs: &mut Docs, look: &mut dyn FnMut(Animation<'_>)) {
    for d in docs.iter_mut().filter(|d| d.class_id == CLIP) {
        let clip = format!("{file}/{}", d.file_id);
        curves_mut(&mut d.body, &mut |c, moves_transform| {
            if !moves_transform {
                look(Animation {
                    clip: &clip,
                    path: string(c, "path"),
                    class_id: integer(c, "classID") as i32,
                    attribute: string(c, "attribute"),
                    keys: hash(&format!("{:?}", c.get("curve"))),
                });
            }
        });
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The name and extension of an asset that is a clip or a mask.
pub(super) fn motion_name(project: &Project, guid: &str) -> Option<(String, String)> {
    let path = &project.assets.get(guid)?.path;
    let (name, ext) = path.rsplit('/').next()?.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    matches!(ext.as_str(), "anim" | "mask").then(|| (name.to_string(), ext))
}

fn layer_name(layer: i32) -> &'static str {
    let mut names = LAYER_TYPES.iter();
    names.find(|(n, _)| *n == layer).map_or("?", |(_, n)| n)
}

fn own_controllers(scene: &Scene) -> Vec<(i32, String)> {
    let descriptor = scene.of_class("VRCAvatarDescriptor").first().copied();
    let Some(d) = descriptor.and_then(|(_, id)| scene.docs.get(id)) else {
        return Vec::new();
    };
    LAYER_LISTS
        .iter()
        .flat_map(|list| items(&d.body, list))
        .filter(|l| !boolean(l, "isDefault"))
        .filter_map(|l| {
            let guid = docs::asset(l, "animatorController")?;
            Some((integer(l, "type") as i32, guid))
        })
        .collect()
}

/// Sets the controller of a playable layer on the descriptor.
fn assign(scene: &mut Scene, layer: i32, main: i64, guid: &str) -> Result<(), String> {
    let descriptor = scene.of_class("VRCAvatarDescriptor").first().copied();
    let body = descriptor
        .and_then(|(_, id)| scene.docs.body_mut(id))
        .ok_or("the avatar has no VRC Avatar Descriptor")?;
    body.set("customizeAnimationLayers", text(1));
    for list in LAYER_LISTS {
        let mut entries = body.entry(list).items_mut().iter_mut();
        if let Some(l) = entries.find(|l| integer(l, "type") == i64::from(layer)) {
            l.set("isDefault", text(0));
            l.set("animatorController", asset_ref(main, guid, 2));
            return Ok(());
        }
    }
    Err(format!(
        "the avatar descriptor lists no {} layer",
        layer_name(layer)
    ))
}

fn add_parameters(target: &mut Loaded, parameters: Vec<Node>) -> Result<(), String> {
    let mut clashes = Vec::new();
    let known = target.body()?.entry("m_AnimatorParameters").items_mut();
    for p in parameters {
        let name = string(&p, "m_Name");
        match known.iter().find(|k| string(k, "m_Name") == name) {
            None => known.push(p),
            Some(k) if integer(k, "m_Type") != integer(&p, "m_Type") => {
                clashes.push(name.to_string());
            }
            Some(_) => {}
        }
    }
    clashes.iter().try_for_each(|p| make_float(target, p))
}

/// The setting all states share, leaving out those that need it on whatever the avatar uses.
fn write_defaults(docs: &Docs) -> Option<bool> {
    let exempt = states_needing_defaults(docs);
    let mut found = docs
        .iter()
        .filter(|d| d.class_id == STATE && !exempt.contains(&d.file_id))
        .map(|d| boolean(&d.body, "m_WriteDefaultValues"));
    let first = found.next()?;
    found.all(|on| on == first).then_some(first)
}

/// States of additive layers, and those playing a direct blend tree: with Write Defaults off
/// their values pile up.
fn states_needing_defaults(docs: &Docs) -> HashSet<i64> {
    const DIRECT: i64 = 4;
    let is_direct = |id: i64| {
        let tree = docs.get(id).filter(|d| d.class_id == BLEND_TREE);
        tree.is_some_and(|d| integer(&d.body, "m_BlendType") == DIRECT)
    };
    let mut out: HashSet<i64> = docs
        .iter()
        .filter(|d| d.class_id == STATE)
        .filter(|d| docs::local(&d.body, "m_Motion").is_some_and(is_direct))
        .map(|d| d.file_id)
        .collect();
    let controllers = docs.iter().filter(|d| d.class_id == CONTROLLER_CLASS);
    let mut machines: Vec<i64> = controllers
        .flat_map(|d| items(&d.body, "m_AnimatorLayers"))
        .filter(|l| boolean(l, "m_BlendingMode"))
        .filter_map(|l| docs::local(l, "m_StateMachine"))
        .collect();
    let mut seen = HashSet::new();
    while let Some(id) = machines.pop() {
        let Some(d) = docs.get(id).filter(|_| seen.insert(id)) else {
            continue;
        };
        let states = items(&d.body, "m_ChildStates").iter();
        out.extend(states.filter_map(|s| docs::local(s, "m_State")));
        let inner = items(&d.body, "m_ChildStateMachines").iter();
        machines.extend(inner.filter_map(|s| docs::local(s, "m_StateMachine")));
    }
    out
}

/// Renumbers the layers of one playable layer wherever behaviours name them.
fn renumber_controls(docs: &mut Docs, layer: i32, to: &dyn Fn(i64) -> i64) {
    // `VRC_AnimatorLayerControl.BlendableLayer`.
    let playable = match layer {
        ACTION => 0,
        FX => 1,
        GESTURE => 2,
        ADDITIVE => 3,
        _ => return,
    };
    for d in docs.iter_mut().filter(|d| d.class_id == BEHAVIOUR) {
        let b = &mut d.body;
        let is_control = b.get("goalWeight").is_some() && b.get("layer").is_some();
        if is_control && integer(b, "playable") == playable {
            let n = to(integer(b, "layer"));
            b.set("layer", text(n));
        }
    }
}

fn renumber_synced(docs: &mut Docs, to: &dyn Fn(i64) -> i64) {
    for d in docs.iter_mut().filter(|d| d.class_id == CONTROLLER_CLASS) {
        for l in d.body.entry("m_AnimatorLayers").items_mut() {
            let synced = integer(l, "m_SyncedLayerIndex");
            if synced >= 0 {
                l.set("m_SyncedLayerIndex", text(to(synced)));
            }
        }
    }
}

/// Every layer number in a controller to be appended goes up by `by`.
fn shift_layers(docs: &mut Docs, layer: i32, by: usize) {
    let to = |n: i64| n + by as i64;
    renumber_controls(docs, layer, &to);
    renumber_synced(docs, &to);
}

fn rename_field(n: &mut Node, field: &str, rename: &dyn Fn(&str) -> String) {
    if let Some(v) = n.get_mut(field)
        && let Some(name) = v.as_str().filter(|s| !s.is_empty())
    {
        *v = text(rename(name));
    }
}

fn rename_parameters(class_id: i32, body: &mut Node, rename: &dyn Fn(&str) -> String) {
    let mut each = |list: &str, fields: &[&str]| {
        if let Some(Node::Seq(list)) = body.get_mut(list) {
            for n in list {
                fields.iter().for_each(|f| rename_field(n, f, rename));
            }
        }
    };
    match class_id {
        CONTROLLER_CLASS => each("m_AnimatorParameters", &["m_Name"]),
        STATE_TRANSITION | ENTRY_TRANSITION => each("m_Conditions", &["m_ConditionEvent"]),
        BLEND_TREE => {
            each("m_Childs", &["m_DirectBlendParameter"]);
            rename_field(body, "m_BlendParameter", rename);
            rename_field(body, "m_BlendParameterY", rename);
        }
        STATE => {
            for f in ["Speed", "Mirror", "CycleOffset", "Time"] {
                rename_field(body, &format!("m_{f}Parameter"), rename);
            }
        }
        BEHAVIOUR => {
            each("parameters", &["name", "source"]);
            rename_field(body, "ParameterName", rename);
        }
        _ => {}
    }
}

/// Visits every curve of a clip, told whether it moves a transform.
pub(super) fn curves_mut(clip: &mut Node, f: &mut dyn FnMut(&mut Node, bool)) {
    const OF_TRANSFORMS: [&str; 6] = [
        "m_RotationCurves",
        "m_CompressedRotationCurves",
        "m_EulerCurves",
        "m_PositionCurves",
        "m_ScaleCurves",
        "m_EulerEditorCurves",
    ];
    for list in OF_TRANSFORMS {
        if let Some(Node::Seq(s)) = clip.get_mut(list) {
            s.iter_mut().for_each(|c| f(c, true));
        }
    }
    for list in ["m_FloatCurves", "m_PPtrCurves", "m_EditorCurves"] {
        if let Some(Node::Seq(s)) = clip.get_mut(list) {
            for c in s {
                let moves = integer(c, "classID") == i64::from(TRANSFORM);
                f(c, moves);
            }
        }
    }
}

fn rename_clip(clip: &mut Node, m: &Merge<'_>) {
    curves_mut(clip, &mut |c, _| {
        let on_animator = integer(c, "classID") == i64::from(ANIMATOR);
        if on_animator && string(c, "path").is_empty() {
            rename_field(c, "attribute", m.rename);
            return;
        }
        let path = (m.path)(string(c, "path"));
        c.set("path", text(path));
    });
}

pub(super) fn rename_mask(mask: &mut Node, path: &dyn Fn(&str) -> String) {
    if let Some(Node::Seq(elements)) = mask.get_mut("m_Elements") {
        for e in elements {
            // The empty path stands for the root itself.
            if !string(e, "m_Path").is_empty() {
                let new = path(string(e, "m_Path"));
                e.set("m_Path", text(new));
            }
        }
    }
}

fn condition(parameter: &str, mode: Mode, threshold: f32) -> Node {
    map_of([
        ("m_ConditionMode", text(mode as i32)),
        ("m_ConditionEvent", text(parameter)),
        ("m_EventTreshold", float(threshold)),
    ])
}

/// Every list in `lists` followed by every one in `choices`.
fn combine(lists: &[Vec<Node>], choices: &[Vec<Node>]) -> Vec<Vec<Node>> {
    let with_each = |l: &Vec<Node>| -> Vec<Vec<Node>> {
        choices.iter().map(|c| [&l[..], &c[..]].concat()).collect()
    };
    lists.iter().flat_map(with_each).collect()
}

/// The condition lists that together mean `tests`; more than one where a float must differ.
fn conditions(
    fx: &mut Loaded,
    tests: &[Test],
    kind_of: KindOf<'_>,
) -> Result<Vec<Vec<Node>>, String> {
    let mut out = vec![Vec::new()];
    for t in tests {
        let (kind, default) = kind_of(&t.parameter);
        let kind = fx.declare(&t.parameter, kind, default)?;
        let one = |mode, threshold| condition(&t.parameter, mode, threshold);
        let (low, high) = (t.value - FLOAT_TOLERANCE, t.value + FLOAT_TOLERANCE);
        let choices = match (kind, t.holds) {
            (Kind::Bool, holds) if holds == (t.value != 0.0) => vec![vec![one(Mode::If, 0.0)]],
            (Kind::Bool, _) => vec![vec![one(Mode::IfNot, 0.0)]],
            (Kind::Int, true) => vec![vec![one(Mode::Equals, t.value)]],
            (Kind::Int, false) => vec![vec![one(Mode::NotEqual, t.value)]],
            (Kind::Float, true) => vec![vec![one(Mode::Greater, low), one(Mode::Less, high)]],
            (Kind::Float, false) => {
                vec![vec![one(Mode::Less, low)], vec![one(Mode::Greater, high)]]
            }
        };
        out = combine(&out, &choices);
    }
    Ok(out)
}

/// Makes a parameter two controllers disagree about a float, which can stand for both.
fn make_float(target: &mut Loaded, name: &str) -> Result<(), String> {
    let list = target.body()?.entry("m_AnimatorParameters").items_mut();
    let known = list.iter_mut().find(|p| string(p, "m_Name") == name);
    let Some(p) = known else { return Ok(()) };
    let default = match integer(p, "m_Type") {
        1 => docs::number(p, "m_DefaultFloat"),
        3 => integer(p, "m_DefaultInt") as f32,
        _ => integer(p, "m_DefaultBool") as f32,
    };
    p.set("m_Type", text(Kind::Float as i32));
    p.set("m_DefaultFloat", float(default));

    let mut copies = Vec::new();
    for d in target.docs.iter_mut() {
        if !matches!(d.class_id, STATE_TRANSITION | ENTRY_TRANSITION) {
            continue;
        }
        let lists = as_float_conditions(items(&d.body, "m_Conditions"), name);
        let mut lists = lists.into_iter().map(Node::Seq);
        d.body
            .set("m_Conditions", lists.next().expect("at least one"));
        for conditions in lists {
            let mut copy = d.clone();
            copy.body.set("m_Conditions", conditions);
            copies.push(copy);
        }
    }
    let mut after: HashMap<i64, Vec<i64>> = HashMap::new();
    for (n, c) in copies.into_iter().enumerate() {
        let id = target.docs.free_id(&["either", name, &n.to_string()]);
        target.docs.push(c.class_id, id, &c.type_name, c.body);
        after.entry(c.file_id).or_default().push(id);
    }
    if !after.is_empty() {
        for d in target.docs.iter_mut() {
            list_copies(&mut d.body, &after);
        }
    }
    Ok(())
}

fn as_float_conditions(conditions: &[Node], name: &str) -> Vec<Vec<Node>> {
    let mut out = vec![Vec::new()];
    for c in conditions {
        let value = docs::number(c, "m_EventTreshold");
        let one = |mode, threshold| condition(name, mode, threshold);
        let (low, high) = (value - 0.5, value + 0.5);
        let choices = match integer(c, "m_ConditionMode") {
            _ if string(c, "m_ConditionEvent") != name => vec![vec![c.clone()]],
            1 => vec![vec![one(Mode::Greater, 0.5)]],
            2 => vec![vec![one(Mode::Less, 0.5)]],
            6 => vec![vec![one(Mode::Greater, low), one(Mode::Less, high)]],
            7 => vec![vec![one(Mode::Less, low)], vec![one(Mode::Greater, high)]],
            _ => vec![vec![c.clone()]],
        };
        out = combine(&out, &choices);
    }
    out
}

/// Lists each transition's copies wherever it is listed, right behind it.
fn list_copies(n: &mut Node, after: &HashMap<i64, Vec<i64>>) {
    let copies = |v: &Node| match reference(Some(v)) {
        Some((id, None)) => after.get(&id),
        _ => None,
    };
    match n {
        Node::Map(m) => m.iter_mut().for_each(|(_, v)| list_copies(v, after)),
        Node::Seq(s) if s.iter().any(|v| copies(v).is_some()) => {
            *s = s
                .iter()
                .flat_map(|v| {
                    let more = copies(v).into_iter().flatten();
                    std::iter::once(v.clone()).chain(more.map(|&id| local_ref(id)))
                })
                .collect();
        }
        Node::Seq(s) => s.iter_mut().for_each(|v| list_copies(v, after)),
        Node::Scalar(_) => {}
    }
}
