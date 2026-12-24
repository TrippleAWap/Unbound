//! Things a toggle changes on the avatar, and the FX layers that change them.

use std::collections::{HashMap, HashSet};

use import::project::Project;
use import::yaml::{Document, Node};
use import::yaml_edit::{float, local_ref, map_of, text, vector};

use super::animators::{ANIMATOR, Animators, Kind, NewLayer, NewState, Work};
use super::condition::Condition;
use super::docs::{self, Docs, items, number, string};
use super::scene::Scene;
use crate::assets::{material_reference, template};
use crate::toggle::{CLIP_BODY, Curve};

const GAME_OBJECT: i32 = 1;
const TRANSFORM: i32 = 4;
const MONO_BEHAVIOUR: i32 = 114;
const SKINNED_MESH: i32 = 137;
const RENDERERS: [i32; 2] = [23, SKINNED_MESH];
const SHAPE: &str = "blendShape.";
const MATERIAL_SLOT: &str = "m_Materials.Array.data[";
const MATERIAL_PROPERTY: &str = "material.";
const POSITION: &str = "m_LocalPosition";
const ROTATION: &str = "m_LocalRotation";
const SCALE: &str = "m_LocalScale";
/// The lists clips keep each part of a transform in; the first is where it is written.
const TRANSFORM_CURVES: [(&str, &str); 4] = [
    ("m_PositionCurves", POSITION),
    ("m_RotationCurves", ROTATION),
    ("m_ScaleCurves", SCALE),
    ("m_EulerCurves", ROTATION),
];

/// An animatable property of an object, as clips name it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Binding {
    pub object: usize,
    pub class_id: i32,
    pub attribute: String,
    /// The SDK class of the script component it belongs to.
    pub script: Option<&'static str>,
}

impl Binding {
    /// A field of one of the SDK's components.
    pub fn field(object: usize, class: &'static str, attribute: String) -> Binding {
        Binding {
            object,
            class_id: MONO_BEHAVIOUR,
            attribute,
            script: Some(class),
        }
    }

    pub fn active(object: usize) -> Binding {
        Binding {
            object,
            class_id: GAME_OBJECT,
            attribute: "m_IsActive".into(),
            script: None,
        }
    }

    pub fn shape(object: usize, shape: &str) -> Binding {
        Binding {
            object,
            class_id: SKINNED_MESH,
            attribute: format!("{SHAPE}{shape}"),
            script: None,
        }
    }

    pub fn material(object: usize, class_id: i32, slot: usize) -> Binding {
        Binding {
            object,
            class_id,
            attribute: format!("{MATERIAL_SLOT}{slot}]"),
            script: None,
        }
    }

    pub fn scale(object: usize) -> Binding {
        Binding {
            object,
            class_id: TRANSFORM,
            attribute: SCALE.into(),
            script: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Number(f32),
    /// A position, rotation or scale.
    Vector(Vec<f32>),
    /// A reference to an asset.
    Asset(Node),
}

impl Value {
    pub fn on(on: bool) -> Value {
        Value::Number(f32::from(u8::from(on)))
    }

    pub fn material(key: &str) -> Value {
        Value::Asset(material_reference(key))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Effect {
    pub binding: Binding,
    pub value: Value,
    /// Its value while nothing applies; `None` keeps the avatar's own.
    pub rest: Option<Value>,
}

/// Effects in force while a condition holds. Later reactions win over earlier ones.
pub(super) struct Reaction {
    pub name: String,
    pub when: Condition,
    pub effects: Vec<Effect>,
}

/// Blend shape names of each skinned object, by index.
pub(super) type Shapes = HashMap<usize, Vec<String>>;

pub(super) fn renderer(scene: &Scene, n: usize) -> Option<&Document> {
    let mut parts = scene.parts(n);
    parts.find(|d| RENDERERS.contains(&d.class_id))
}

fn shape_index(shapes: &Shapes, b: &Binding) -> Option<usize> {
    let name = b.attribute.strip_prefix(SHAPE)?;
    shapes.get(&b.object)?.iter().position(|s| s == name)
}

fn material_slot(b: &Binding) -> Option<usize> {
    let slot = b.attribute.strip_prefix(MATERIAL_SLOT)?;
    slot.strip_suffix(']')?.parse().ok()
}

/// The component a field of a script belongs to.
fn component(scene: &Scene, b: &Binding) -> Option<i64> {
    let class = b.script?;
    let mut parts = scene.parts(b.object);
    let part = parts.find(|d| scene.class(d.file_id) == Some(class))?;
    Some(part.file_id)
}

/// The avatar's own value of a property; `None` if it isn't one that can be read.
pub(super) fn current(scene: &Scene, shapes: &Shapes, b: &Binding) -> Option<Value> {
    let o = &scene.objects[b.object];
    if b.class_id == GAME_OBJECT {
        return Some(Value::on(o.active));
    }
    if b.class_id == TRANSFORM {
        return match b.attribute.as_str() {
            POSITION => Some(Value::Vector(o.local.position.to_vec())),
            ROTATION => Some(Value::Vector(o.local.rotation.to_vec())),
            SCALE => Some(Value::Vector(o.local.scale.to_vec())),
            _ => None,
        };
    }
    if let Some(id) = component(scene, b) {
        let body = &scene.docs.get(id)?.body;
        let field = b.attribute.split('.').try_fold(body, |n, f| n.get(f))?;
        return Some(Value::Number(field.as_str()?.parse().ok()?));
    }
    if b.attribute == "m_Enabled" {
        let part = scene.parts(b.object).find(|d| d.class_id == b.class_id)?;
        return Some(Value::on(docs::boolean(&part.body, "m_Enabled")));
    }
    let body = &renderer(scene, b.object)?.body;
    if let Some(slot) = material_slot(b) {
        return items(body, "m_Materials")
            .get(slot)
            .cloned()
            .map(Value::Asset);
    }
    if let Some(shape) = shape_index(shapes, b) {
        let weight = items(body, "m_BlendShapeWeights").get(shape);
        let weight = weight.and_then(Node::as_str).and_then(|s| s.parse().ok());
        return Some(Value::Number(weight.unwrap_or(0.0)));
    }
    None
}

/// A number the renderer's materials set, by its animatable name.
pub(super) fn material_value(
    project: &Project,
    scene: &Scene,
    n: usize,
    name: &str,
) -> Option<f32> {
    let (property, channel) = match name.rsplit_once('.') {
        Some((p, c)) => (p, Some(c)),
        None => (name, None),
    };
    let r = renderer(scene, n)?;
    items(&r.body, "m_Materials").iter().find_map(|m| {
        let docs = Docs::load(project, string(m, "guid")).ok()?;
        let saved = docs
            .iter()
            .find(|d| d.class_id == 21)?
            .body
            .get("m_SavedProperties")?;
        let entry = |list: &str, key: &str| -> Option<Node> {
            items(saved, list).iter().find_map(|p| p.get(key)).cloned()
        };
        let Some(channel) = channel else {
            return entry("m_Floats", property)?.as_str()?.parse().ok();
        };
        if let Some(texture) = property.strip_suffix("_ST") {
            let t = entry("m_TexEnvs", texture)?;
            let (part, axis) = match channel {
                "x" | "y" => ("m_Scale", channel),
                "z" => ("m_Offset", "x"),
                _ => ("m_Offset", "y"),
            };
            return Some(number(t.get(part)?, axis));
        }
        let color = match channel {
            "x" => "r",
            "y" => "g",
            "z" => "b",
            "w" => "a",
            c => c,
        };
        Some(number(&entry("m_Colors", property)?, color))
    })
}

/// Gives the avatar itself a value, for before animations run.
pub(super) fn apply(scene: &mut Scene, shapes: &Shapes, b: &Binding, value: &Value) {
    if let (GAME_OBJECT, Value::Number(v)) = (b.class_id, value) {
        scene.objects[b.object].active = *v != 0.0;
        return;
    }
    if let Value::Vector(v) = value {
        let scale = <[f32; 3]>::try_from(&v[..]).ok();
        // A bone that is hidden by a scale of NaN only gets it from animations.
        let scale = scale.filter(|s| s.iter().all(|v| v.is_finite()));
        if let Some(scale) = scale.filter(|_| b.attribute == SCALE) {
            scene.objects[b.object].local.scale = scale;
        }
        return;
    }
    if let (Some(id), Value::Number(v)) = (component(scene, b), value) {
        if let Some(body) = scene.docs.body_mut(id) {
            let mut fields = b.attribute.split('.');
            let last = fields.next_back().expect("split gives a part");
            fields.fold(body, |n, f| n.entry(f)).set(last, float(*v));
        }
        return;
    }
    let Some(id) = renderer(scene, b.object).map(|d| d.file_id) else {
        return;
    };
    let Some(body) = scene.docs.body_mut(id) else {
        return;
    };
    match value {
        Value::Asset(asset) => {
            let slot = material_slot(b);
            let list = body.entry("m_Materials").items_mut();
            if let Some(m) = slot.and_then(|s| list.get_mut(s)) {
                *m = asset.clone();
            }
        }
        Value::Number(v) => {
            if let Some(shape) = shape_index(shapes, b) {
                let list = body.entry("m_BlendShapeWeights").items_mut();
                if list.len() <= shape {
                    list.resize(shape + 1, text(0));
                }
                list[shape] = float(*v);
            }
        }
        Value::Vector(_) => {}
    }
}

/// Runs a transform's part from one value to another over a frame.
fn vector_curve(path: &str, from: &[f32], to: &[f32]) -> Node {
    let changes: Vec<f32> = from
        .iter()
        .zip(to)
        .map(|(from, to)| (to - from) * 60.0)
        .map(|slope| if slope.is_nan() { 0.0 } else { slope })
        .collect();
    let slope = || vector(&changes);
    let weight = || vector(&vec![1.0 / 3.0; from.len()]);
    let key = |time: f32, value: &[f32]| {
        map_of([
            ("serializedVersion", text(3)),
            ("time", float(time)),
            ("value", vector(value)),
            ("inSlope", slope()),
            ("outSlope", slope()),
            ("tangentMode", text(0)),
            ("weightedMode", text(0)),
            ("inWeight", weight()),
            ("outWeight", weight()),
        ])
    };
    let curve = map_of([
        ("serializedVersion", text(2)),
        (
            "m_Curve",
            Node::Seq(vec![key(0.0, from), key(1.0 / 60.0, to)]),
        ),
        ("m_PreInfinity", text(2)),
        ("m_PostInfinity", text(2)),
        ("m_RotationOrder", text(4)),
    ]);
    map_of([("curve", curve), ("path", text(path))])
}

/// A clip that takes properties from one value to another, or holds one.
pub(super) fn clip(scene: &Scene, values: &[(&Binding, &Value, &Value)]) -> Node {
    let mut body = template(CLIP_BODY);
    let mut numbers = Vec::new();
    let mut assets = Vec::new();
    for (b, from, to) in values {
        let on_animator = b.class_id == ANIMATOR;
        let path = match on_animator {
            true => String::new(),
            false => scene.objects[b.object].path.clone(),
        };
        match (from, to) {
            (Value::Number(from), Value::Number(to)) => {
                let mut curve = Curve {
                    path,
                    class_id: b.class_id,
                    attribute: b.attribute.clone(),
                    value: *from,
                    end: *to,
                }
                .node();
                let part = component(scene, b).and_then(|id| scene.docs.get(id));
                if let Some(script) = part.and_then(|d| d.body.get("m_Script")) {
                    curve.set("script", script.clone());
                }
                numbers.push(curve);
            }
            (_, Value::Asset(asset)) => {
                let key = map_of([("time", text(0)), ("value", asset.clone())]);
                assets.push(map_of([
                    ("serializedVersion", text(2)),
                    ("curve", Node::Seq(vec![key])),
                    ("attribute", text(&b.attribute)),
                    ("path", text(path)),
                    ("classID", text(b.class_id)),
                    ("script", local_ref(0)),
                    ("flags", text(2)),
                ]));
            }
            (Value::Vector(from), Value::Vector(to)) => {
                let mut lists = TRANSFORM_CURVES.iter();
                if let Some((list, _)) = lists.find(|(_, part)| *part == b.attribute) {
                    let curve = vector_curve(&path, from, to);
                    body.entry(list).items_mut().push(curve);
                }
            }
            _ => {}
        }
    }
    body.set("m_FloatCurves", Node::Seq(numbers));
    body.set("m_PPtrCurves", Node::Seq(assets));
    body
}

fn held_clip<'v>(scene: &Scene, values: impl Iterator<Item = (&'v Binding, &'v Value)>) -> Node {
    let values: Vec<_> = values.map(|(b, v)| (b, v, v)).collect();
    clip(scene, &values)
}

/// A clip that holds everything another moves as the avatar has it, where that can be read.
pub(super) fn resting_clip(
    project: &Project,
    scene: &Scene,
    shapes: &Shapes,
    playing: &Node,
) -> Node {
    let mut moved = Vec::new();
    let mut add = |path: &str, class_id: i32, attribute: &str| {
        if let Some(object) = scene.find(scene.root, path) {
            moved.push(Binding {
                object,
                class_id,
                attribute: attribute.to_string(),
                script: None,
            });
        }
    };
    for (list, part) in TRANSFORM_CURVES {
        for c in items(playing, list) {
            add(string(c, "path"), TRANSFORM, part);
        }
    }
    for list in ["m_FloatCurves", "m_PPtrCurves"] {
        for c in items(playing, list) {
            let class_id = docs::integer(c, "classID") as i32;
            add(string(c, "path"), class_id, string(c, "attribute"));
        }
    }
    let rest = |b: &Binding| {
        let of_material = || {
            let name = b.attribute.strip_prefix(MATERIAL_PROPERTY)?;
            material_value(project, scene, b.object, name).map(Value::Number)
        };
        current(scene, shapes, b).or_else(of_material)
    };
    let values: Vec<(Binding, Value)> = moved
        .into_iter()
        .filter_map(|b| rest(&b).map(|v| (b, v)))
        .collect();
    held_clip(scene, values.iter().map(|(b, v)| (b, v)))
}

/// Properties the same reactions change, and so one layer.
struct Group {
    /// The reactions, weakest first.
    reactions: Vec<usize>,
    bindings: Vec<Binding>,
    rests: Vec<Value>,
    /// Per reaction, the value of each binding.
    values: Vec<Vec<Value>>,
}

/// Sorts effects by what governs them. Those that always or never apply are settled on the
/// avatar right away.
fn group(w: &mut Work<'_>, shapes: &Shapes, reactions: &[Reaction]) -> Vec<Group> {
    let mut order = Vec::new();
    let mut by_binding: HashMap<&Binding, Vec<(usize, &Effect)>> = HashMap::new();
    for (i, r) in reactions.iter().enumerate() {
        for e in r.effects.iter().filter(|_| r.when != Condition::Never) {
            let list = by_binding.entry(&e.binding).or_insert_with(|| {
                order.push(&e.binding);
                Vec::new()
            });
            // Within one reaction the last word counts too.
            list.retain(|(other, _)| *other != i);
            list.push((i, e));
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut index: HashMap<Vec<usize>, usize> = HashMap::new();
    for b in order {
        let mut list = &by_binding[b][..];
        let set = list.iter().rev().find_map(|(_, e)| e.rest.clone());
        let mut rest = set.or_else(|| current(w.scene, shapes, b));
        let always = |(i, _): &(usize, &Effect)| reactions[*i].when == Condition::Always;
        if let Some(at) = list.iter().rposition(always) {
            rest = Some(list[at].1.value.clone());
            list = &list[at + 1..];
        }
        let Some(rest) = rest else { continue };
        apply(w.scene, shapes, b, &rest);
        if list.is_empty() {
            continue;
        }
        let key: Vec<usize> = list.iter().map(|(i, _)| *i).collect();
        let at = *index.entry(key.clone()).or_insert_with(|| {
            groups.push(Group {
                values: vec![Vec::new(); key.len()],
                reactions: key,
                bindings: Vec::new(),
                rests: Vec::new(),
            });
            groups.len() - 1
        });
        let g = &mut groups[at];
        g.bindings.push(b.clone());
        g.rests.push(rest);
        for (values, (_, e)) in g.values.iter_mut().zip(list) {
            values.push(e.value.clone());
        }
    }
    groups
}

/// Adds the FX layers for a list of reactions and starts the avatar in the state its
/// parameters' defaults give.
pub(super) fn add_reactions(
    animators: &mut Animators,
    w: &mut Work<'_>,
    shapes: &Shapes,
    reactions: &[Reaction],
    kind_of: &dyn Fn(&str) -> (Kind, f32),
) -> Result<(), String> {
    for g in group(w, shapes, reactions) {
        let whens: Vec<&Condition> = g.reactions.iter().map(|&i| &reactions[i].when).collect();
        let stronger = |i: usize| whens[i..].iter().map(|c| (*c).clone().not());
        let last = *g.reactions.last().expect("groups have a reaction");
        let name = reactions[last].name.clone();
        let rest = held_clip(w.scene, g.bindings.iter().zip(&g.rests));
        let mut states = vec![NewState {
            name: "Rest".into(),
            clip: Some(animators.put_clip(w.project, &format!("{name} Rest"), rest)?),
            when: Some(Condition::all(stronger(0))),
            ..NewState::default()
        }];
        for (i, &r) in g.reactions.iter().enumerate() {
            let name = &reactions[r].name;
            let body = held_clip(w.scene, g.bindings.iter().zip(&g.values[i]));
            let own = [whens[i].clone()].into_iter();
            states.push(NewState {
                name: name.clone(),
                clip: Some(animators.put_clip(w.project, name, body)?),
                when: Some(Condition::all(own.chain(stronger(i + 1)))),
                ..NewState::default()
            });
        }
        let default = |p: &str| kind_of(p).1;
        let starts_in = whens.iter().rposition(|c| c.holds(&default));
        let starts_in = starts_in.map_or(0, |i| i + 1);
        if let Some(i) = starts_in.checked_sub(1) {
            for (b, v) in g.bindings.iter().zip(&g.values[i]) {
                apply(w.scene, shapes, b, v);
            }
        }
        let layer = NewLayer {
            name,
            states,
            starts_in,
        };
        animators.add_layer(w, layer, kind_of)?;
    }
    Ok(())
}

/// Objects among `of` that the avatar's clips show and hide.
pub(super) fn animated_objects(
    animators: &mut Animators,
    project: &Project,
    scene: &Scene,
    of: &HashSet<usize>,
) -> Result<HashSet<usize>, String> {
    if of.is_empty() {
        return Ok(HashSet::new());
    }
    let switched = animators.switched_paths(project)?;
    let is_switched = |n: &&usize| switched.contains(&scene.objects[**n].path);
    Ok(of.iter().filter(is_switched).copied().collect())
}

/// A curve to add beside another: `path`, class and attribute it moves instead.
#[derive(Clone)]
pub(super) struct Follower {
    pub path: String,
    pub class_id: i32,
    pub attribute: String,
}

/// (path, attribute) of a curve and the curves that should move with it.
pub(super) type Followers = HashMap<(String, String), Vec<Follower>>;

pub(super) fn follow(clip: &mut Node, followers: &Followers) {
    let Some(Node::Seq(curves)) = clip.get_mut("m_FloatCurves") else {
        return;
    };
    let key = |c: &Node| {
        (
            string(c, "path").to_string(),
            string(c, "attribute").to_string(),
        )
    };
    let mut present: HashSet<(String, String)> = curves.iter().map(key).collect();
    // Followers may have followers of their own.
    let mut at = 0;
    while at < curves.len() {
        for f in followers.get(&key(&curves[at])).into_iter().flatten() {
            if !present.insert((f.path.clone(), f.attribute.clone())) {
                continue;
            }
            let mut c = curves[at].clone();
            c.set("path", text(&f.path));
            c.set("attribute", text(&f.attribute));
            c.set("classID", text(f.class_id));
            if f.class_id == ANIMATOR {
                c.set("flags", text(0));
            }
            curves.push(c);
        }
        at += 1;
    }
}

/// The clip in an asset, if it is one in YAML.
pub(super) fn load_clip(project: &Project, guid: &str) -> Option<Node> {
    let docs = Docs::load(project, guid).ok()?;
    let clip = docs.iter().find(|d| d.class_id == 74)?;
    Some(clip.body.clone())
}

/// Adds a clip's curves to another's.
pub(super) fn append_curves(into: &mut Node, from: &Node) {
    const LISTS: [&str; 7] = [
        "m_RotationCurves",
        "m_CompressedRotationCurves",
        "m_EulerCurves",
        "m_PositionCurves",
        "m_ScaleCurves",
        "m_FloatCurves",
        "m_PPtrCurves",
    ];
    for list in LISTS {
        let curves = items(from, list).iter().cloned();
        into.entry(list).items_mut().extend(curves);
    }
    if let Some(from) = from.get("m_AnimationClipSettings") {
        let to = into.entry("m_AnimationClipSettings");
        if docs::number(from, "m_StopTime") > docs::number(to, "m_StopTime") {
            to.set("m_StopTime", text(string(from, "m_StopTime")));
        }
        if docs::boolean(from, "m_LoopTime") {
            to.set("m_LoopTime", text(1));
        }
    }
}
