//! The prefab's objects as a tree that can be rearranged.

use std::collections::{HashMap, HashSet};

use builder::typetrees::TypeTrees;
use import::math::{Quat, Vec3, add, qconj, qmul, qnorm, qrotate, sub};
use import::project::Project;
use import::yaml::{Document, Node};
use import::yaml_edit::{flag, local_ref, map_of, text, vector};

use super::docs::{self, Docs, items, local, string};
use crate::session::script_of;

const GAME_OBJECT: i32 = 1;
const TRANSFORM: i32 = 4;
const RECT_TRANSFORM: i32 = 224;
const MONO_BEHAVIOUR: i32 = 114;

/// Position, rotation and scale. Composing them leaves out shear, as Unity's `lossyScale` does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };

    /// `child`, given relative to `self`, in the space `self` is in.
    pub fn compose(&self, child: &Pose) -> Pose {
        let scaled = std::array::from_fn(|i| self.scale[i] * child.position[i]);
        Pose {
            position: add(self.position, qrotate(self.rotation, scaled)),
            rotation: qnorm(qmul(self.rotation, child.rotation)),
            scale: std::array::from_fn(|i| self.scale[i] * child.scale[i]),
        }
    }

    /// `world`, given in the space `self` is in, relative to `self`.
    pub fn relative(&self, world: &Pose) -> Pose {
        let over = |a: f32, b: f32| if b == 0.0 { 0.0 } else { a / b };
        let back = qconj(self.rotation);
        let offset = qrotate(back, sub(world.position, self.position));
        Pose {
            position: std::array::from_fn(|i| over(offset[i], self.scale[i])),
            rotation: qnorm(qmul(back, world.rotation)),
            scale: std::array::from_fn(|i| over(world.scale[i], self.scale[i])),
        }
    }

    /// Whether skinning to either gives the same mesh, to a hundredth of a millimetre.
    pub fn matches(&self, other: &Pose) -> bool {
        let close =
            |a: &[f32], b: &[f32], by: f32| a.iter().zip(b).all(|(a, b)| (a - b).abs() < by);
        let turned = self.rotation.map(|v| -v);
        close(&self.position, &other.position, 1e-5)
            && close(&self.scale, &other.scale, 1e-4)
            && (close(&self.rotation, &other.rotation, 1e-5)
                || close(&turned, &other.rotation, 1e-5))
    }
}

pub(super) struct Object {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub local: Pose,
    pub active: bool,
    pub components: Vec<i64>,
    pub game_object: i64,
    pub transform: i64,
    /// Path below the root before anything moved: what the avatar's animations call it.
    pub path: String,
    pub removed: bool,
}

pub(super) struct Scene {
    pub docs: Docs,
    pub objects: Vec<Object>,
    pub root: usize,
    /// Objects the tools made, which PhysBones must leave alone.
    pub made: Vec<usize>,
    of_id: HashMap<i64, usize>,
    scripts: HashMap<i64, String>,
}

fn triple(n: Option<&Node>, or: f32) -> Vec3 {
    let field = |k: &str| n.and_then(|n| string(n, k).parse().ok()).unwrap_or(or);
    [field("x"), field("y"), field("z")]
}

fn is_transform(d: &Document) -> bool {
    matches!(d.class_id, TRANSFORM | RECT_TRANSFORM)
}

impl Scene {
    pub fn load(project: &Project, prefab_guid: &str) -> Result<Scene, String> {
        Scene::new(Docs::load(project, prefab_guid)?, project.trees())
    }

    fn new(docs: Docs, trees: &TypeTrees) -> Result<Scene, String> {
        let mut objects = Vec::new();
        let mut of_id = HashMap::new();
        let mut fathers = Vec::new();
        let mut children = Vec::new();
        for t in docs.iter().filter(|d| is_transform(d)) {
            let Some(go) = local(&t.body, "m_GameObject").and_then(|id| docs.get(id)) else {
                continue;
            };
            let rotation = t.body.get("m_LocalRotation");
            let w = rotation.map_or(1.0, |r| docs::number(r, "w"));
            let [x, y, z] = triple(rotation, 0.0);
            of_id.insert(t.file_id, objects.len());
            of_id.insert(go.file_id, objects.len());
            fathers.push(local(&t.body, "m_Father"));
            children.push(items(&t.body, "m_Children"));
            objects.push(Object {
                name: string(&go.body, "m_Name").to_string(),
                parent: None,
                children: Vec::new(),
                local: Pose {
                    position: triple(t.body.get("m_LocalPosition"), 0.0),
                    rotation: [x, y, z, w],
                    scale: triple(t.body.get("m_LocalScale"), 1.0),
                },
                active: docs::boolean(&go.body, "m_IsActive"),
                components: items(&go.body, "m_Component")
                    .iter()
                    .filter_map(|c| local(c, "component"))
                    .filter(|&id| id != t.file_id)
                    .collect(),
                game_object: go.file_id,
                transform: t.file_id,
                path: String::new(),
                removed: false,
            });
        }
        for n in 0..objects.len() {
            objects[n].parent = fathers[n].and_then(|id| of_id.get(&id).copied());
            let ids = children[n].iter().filter_map(|c| docs::reference(Some(c)));
            objects[n].children = ids.filter_map(|(id, _)| of_id.get(&id).copied()).collect();
        }
        let root = objects
            .iter()
            .position(|o: &Object| o.parent.is_none())
            .ok_or("the prefab has no root object")?;
        let scripts = docs
            .iter()
            .filter(|d| d.class_id == MONO_BEHAVIOUR)
            .filter_map(|d| Some((d.file_id, script_of(trees, &d.body)?.class_name.clone())))
            .collect();
        let mut scene = Scene {
            docs,
            objects,
            root,
            made: Vec::new(),
            of_id,
            scripts,
        };
        for n in scene.subtree(root) {
            scene.objects[n].path = scene.path(n);
        }
        Ok(scene)
    }

    /// Writes the tree back into the documents, which are then ready to save.
    pub fn finish(mut self) -> Docs {
        let removed: HashSet<i64> = self
            .objects
            .iter()
            .filter(|o| o.removed)
            .flat_map(|o| {
                o.components
                    .iter()
                    .copied()
                    .chain([o.game_object, o.transform])
            })
            .collect();
        for o in self.objects.iter().filter(|o| !o.removed) {
            let transform = |n: &usize| local_ref(self.objects[*n].transform);
            let father = o.parent.as_ref().map_or_else(|| local_ref(0), transform);
            let children = Node::Seq(o.children.iter().map(transform).collect());
            if let Some(b) = self.docs.body_mut(o.transform) {
                b.set("m_LocalPosition", vector(&o.local.position));
                b.set("m_LocalRotation", vector(&o.local.rotation));
                b.set("m_LocalScale", vector(&o.local.scale));
                b.set("m_Father", father);
                b.set("m_Children", children);
            }
            let component = |id: &i64| map_of([("component", local_ref(*id))]);
            let parts = std::iter::once(&o.transform).chain(&o.components);
            let parts = Node::Seq(parts.map(component).collect());
            if let Some(b) = self.docs.body_mut(o.game_object) {
                b.set("m_Name", text(&o.name));
                b.set("m_IsActive", flag(o.active));
                b.set("m_Component", parts);
            }
        }
        if !removed.is_empty() {
            self.docs.retain(|id| !removed.contains(&id));
            for d in self.docs.iter_mut() {
                docs::redirect(&mut d.body, &|id| removed.contains(&id).then_some(0));
            }
        }
        self.docs
    }

    // Unity finds children by name in order, so the first of several alike wins.
    fn child(&self, n: usize, name: &str) -> Option<usize> {
        let mut children = self.objects[n].children.iter().copied();
        children.find(|&c| self.objects[c].name == name)
    }

    pub fn find(&self, from: usize, path: &str) -> Option<usize> {
        let mut parts = path.split('/').filter(|p| !p.is_empty());
        parts.try_fold(from, |n, name| self.child(n, name))
    }

    /// Path of `n` below the root as it is now.
    pub fn path(&self, n: usize) -> String {
        let mut names = Vec::new();
        let mut at = n;
        while let Some(p) = self.objects[at].parent {
            names.push(self.objects[at].name.as_str());
            at = p;
        }
        names.reverse();
        names.join("/")
    }

    pub fn subtree(&self, top: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![top];
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.objects[n].children.iter().rev());
        }
        out
    }

    /// `n`, its parent, and so on up to the root.
    pub fn ancestors(&self, n: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(n), |&n| self.objects[n].parent)
    }

    pub fn is_inside(&self, n: usize, top: usize) -> bool {
        self.ancestors(n).any(|a| a == top)
    }

    /// The object a GameObject's, Transform's or component's file ID belongs to.
    pub fn object_of(&self, id: i64) -> Option<usize> {
        let found = self.of_id.get(&id).copied().or_else(|| {
            let owner = local(&self.docs.get(id)?.body, "m_GameObject")?;
            self.of_id.get(&owner).copied()
        });
        found.filter(|&n| !self.objects[n].removed)
    }

    /// The object a component's field refers to.
    pub fn target(&self, body: &Node, field: &str) -> Option<usize> {
        self.object_of(local(body, field)?)
    }

    pub fn world(&self, n: usize) -> Pose {
        let own = self.objects[n].local;
        let above = self.ancestors(n).skip(1);
        above.fold(own, |pose, a| self.objects[a].local.compose(&pose))
    }

    pub fn set_world(&mut self, n: usize, world: &Pose) {
        let parent = self.objects[n].parent;
        let parent = parent.map_or(Pose::IDENTITY, |p| self.world(p));
        self.objects[n].local = parent.relative(world);
    }

    fn free_name(&self, parent: usize, name: &str) -> String {
        let numbered = (1..).map(|copy| format!("{name}${copy}"));
        let mut names = std::iter::once(name.to_string()).chain(numbered);
        let free = names.find(|name| self.child(parent, name).is_none());
        free.expect("some name is free")
    }

    /// Makes an empty object under `parent`.
    pub fn add_object(&mut self, parent: usize, name: &str, local: Pose) -> usize {
        let n = self.objects.len();
        let name = self.free_name(parent, name);
        let above = &self.objects[parent];
        let path = match above.path.as_str() {
            "" => name.clone(),
            path => format!("{path}/{name}"),
        };
        let layer = self.docs.get(above.game_object);
        let layer = layer.map_or(0, |d| docs::integer(&d.body, "m_Layer"));
        let game_object = self.docs.free_id(&["tool object", &path]);
        let body = map_of([
            ("m_ObjectHideFlags", text(0)),
            ("serializedVersion", text(6)),
            ("m_Layer", text(layer)),
            ("m_TagString", text("Untagged")),
        ]);
        self.docs.push(GAME_OBJECT, game_object, "GameObject", body);
        let transform = self.docs.free_id(&["tool transform", &path]);
        let body = map_of([
            ("m_ObjectHideFlags", text(0)),
            ("m_GameObject", local_ref(game_object)),
        ]);
        self.docs.push(TRANSFORM, transform, "Transform", body);
        self.of_id.extend([(game_object, n), (transform, n)]);
        self.objects.push(Object {
            name,
            parent: Some(parent),
            children: Vec::new(),
            local,
            active: true,
            components: Vec::new(),
            game_object,
            transform,
            path,
            removed: false,
        });
        self.objects[parent].children.push(n);
        self.made.push(n);
        n
    }

    pub fn is_shown(&self, n: usize) -> bool {
        self.ancestors(n).all(|a| self.objects[a].active)
    }

    /// Moves `n` under `parent`, where it stays in the world. An animation couldn't tell two
    /// children of one name apart, so the newcomer is renamed.
    pub fn attach(&mut self, n: usize, parent: usize) {
        let world = self.world(n);
        if let Some(old) = self.objects[n].parent {
            self.objects[old].children.retain(|&c| c != n);
        }
        self.objects[n].name = self.free_name(parent, &self.objects[n].name);
        self.objects[n].parent = Some(parent);
        self.objects[parent].children.push(n);
        self.set_world(n, &world);
    }

    pub fn remove(&mut self, top: usize) {
        if let Some(p) = self.objects[top].parent {
            self.objects[p].children.retain(|&c| c != top);
        }
        for n in self.subtree(top) {
            self.objects[n].removed = true;
        }
    }

    pub fn add_component(&mut self, n: usize, kind: &str, body: Node) -> i64 {
        let owner = self.objects[n].game_object.to_string();
        let id = self.docs.free_id(&["tool component", kind, &owner]);
        self.docs.push(MONO_BEHAVIOUR, id, "MonoBehaviour", body);
        self.objects[n].components.push(id);
        self.scripts.insert(id, kind.to_string());
        id
    }

    pub fn remove_component(&mut self, id: i64) {
        if let Some(n) = self.object_of(id) {
            self.objects[n].components.retain(|&c| c != id);
        }
        self.docs.retain(|d| d != id);
    }

    /// Every component of the objects in place, top to bottom.
    pub fn components(&self) -> impl Iterator<Item = (usize, &Document)> {
        let all = self.subtree(self.root).into_iter();
        all.flat_map(|n| self.parts(n).map(move |d| (n, d)))
    }

    pub fn parts(&self, n: usize) -> impl Iterator<Item = &Document> {
        let ids = self.objects[n].components.iter();
        ids.filter_map(|&id| self.docs.get(id))
    }

    /// The SDK class of a script component.
    pub fn class(&self, id: i64) -> Option<&str> {
        self.scripts.get(&id).map(String::as_str)
    }

    pub fn of_class(&self, class: &str) -> Vec<(usize, i64)> {
        self.components()
            .filter(|(_, d)| self.class(d.file_id) == Some(class))
            .map(|(n, d)| (n, d.file_id))
            .collect()
    }

    /// The bone or object a PhysBone, collider or contact moves with.
    pub fn moving_root(&self, owner: usize, id: i64) -> usize {
        let body = self.docs.get(id).map(|d| &d.body);
        let set = body.and_then(|b| self.target(b, "rootTransform"));
        set.unwrap_or(owner)
    }
}
