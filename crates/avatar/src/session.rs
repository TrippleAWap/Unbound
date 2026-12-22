use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use builder::typetrees::{Script, TypeTrees};
use import::avatar::{Avatar, MaterialAsset, Node as AvatarNode, Renderer};
use import::controller::{Descriptor, ExpressionParameter, descriptor, expression_parameters};
use import::flatten::any_document;
use import::menu::{MenuTree, expressions_menu};
use import::project::Project;
use import::unitypackage::PackageAsset;
use import::yaml::{Document, Node};
use import::yaml_edit::{YamlFile, asset_ref, color, flag, float, local_ref, map_of, text, vector};
use serde_json::{Value, json};
use shaderlab::{Property, PropertyKind};
use unity_assets::typehash::script_file_id;

use crate::assets;
use crate::fields::{Field, Schema};
use crate::op::{Op, PropertyValue};

/// Undo steps kept.
const MAX_UNDO: usize = 100;

/// GUIDs of the SDK's assemblies in every project (their `.meta` files ship with the SDK).
pub(crate) const SDK3A: &str = "67cc4cb7839cd3741b63733d5adf0442";
const PHYSBONE: &str = "2a2c05204084d904aa4945ccff20d8e5";
const CONTACT: &str = "80f1b8067b0760e4bb45023bc2e9de66";
const CONSTRAINT: &str = "58e2f01a24261a14cb82e6d3399e8b16";

/// Components that can be added, with their assembly's GUID.
pub const ADDABLE: [(&str, &str); 11] = [
    ("VRCPhysBone", PHYSBONE),
    ("VRCPhysBoneCollider", PHYSBONE),
    ("VRCContactReceiver", CONTACT),
    ("VRCContactSender", CONTACT),
    ("VRCParentConstraint", CONSTRAINT),
    ("VRCPositionConstraint", CONSTRAINT),
    ("VRCRotationConstraint", CONSTRAINT),
    ("VRCScaleConstraint", CONSTRAINT),
    ("VRCAimConstraint", CONSTRAINT),
    ("VRCLookAtConstraint", CONSTRAINT),
    ("VRCHeadChop", SDK3A),
];

/// Bits a parameter takes of VRChat's sync budget: bools 1, ints and floats 8, local
/// (unsynced) ones none.
pub fn param_bits(x: &ExpressionParameter) -> u32 {
    match (x.synced, x.value_type) {
        (false, _) => 0,
        (true, 2) => 1,
        (true, _) => 8,
    }
}

/// A component other than a Transform.
#[derive(Debug, Clone, PartialEq)]
pub struct Component {
    /// File ID in the prefab.
    pub id: i64,
    /// Its object, an index into [`Avatar::nodes`].
    pub node: usize,
    pub class_id: i32,
    /// Class name; for scripts the C# class (`VRCPhysBone`), or `Unknown script`.
    pub kind: String,
    pub enabled: bool,
    pub body: Node,
}

/// What edits changed since [`Session::take_changes`] was last called.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    /// Transforms, active states, blend shapes or renderer switches.
    pub pose: bool,
    /// Materials whose property values changed.
    pub materials: BTreeSet<String>,
    /// Something the preview compiles or uploads changed (textures, keywords, queues, slots,
    /// the object list): its scene has to be built again.
    pub rebuild: bool,
    /// Controllers, clips or the parameters they start with.
    pub animation: bool,
}

/// A material property as the shader declares it.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialProperty {
    pub name: String,
    pub label: String,
    pub kind: PropertyKind,
    /// `[HideInInspector]`.
    pub hidden: bool,
    /// Current value ([`PropertyKind::Texture`] uses `texture`).
    pub value: [f32; 4],
    pub texture: Option<String>,
}

/// State an undo step restores.
struct State {
    label: String,
    ops: Vec<Arc<Op>>,
    /// Assets the step touched, as they were (`None` = didn't exist).
    assets: BTreeMap<String, Option<PackageAsset>>,
    materials: BTreeMap<String, Option<MaterialAsset>>,
    nodes: Vec<AvatarNode>,
    renderers: Vec<Renderer>,
    components: Vec<Arc<Component>>,
    descriptor: Option<Descriptor>,
    parameters: Vec<ExpressionParameter>,
    menu: MenuTree,
}

/// An opened avatar being edited.
pub struct Session {
    pub(crate) project: Arc<Project>,
    package: PathBuf,
    prefab: String,
    pub(crate) prefab_guid: String,
    cache: Option<PathBuf>,
    pub(crate) avatar: Avatar,
    components: Vec<Arc<Component>>,
    pub(crate) descriptor: Option<Descriptor>,
    pub(crate) parameters: Vec<ExpressionParameter>,
    pub(crate) menu: MenuTree,
    /// Every edit in force, in order: the recipe.
    pub(crate) ops: Vec<Arc<Op>>,
    /// `ops` as last saved or loaded.
    pub(crate) saved: Vec<Arc<Op>>,
    /// The recipe file's bytes as last read or written.
    pub(crate) recipe_seen: Option<Vec<u8>>,
    /// The avatar ID its uploads go to, when it isn't the prefab's own.
    pub(crate) uploads_to: Option<String>,
    /// Takes back the edits older than the undo history.
    base: Option<State>,
    undo: VecDeque<State>,
    redo: Vec<State>,
    /// The last step still takes ops with the same target ([`Self::apply_live`]).
    open: bool,
    /// Assets and materials the running op replaced.
    touched: BTreeMap<String, Option<PackageAsset>>,
    touched_materials: BTreeMap<String, Option<MaterialAsset>>,
    changes: Changes,
    revision: u64,
    shaders: HashMap<String, Arc<Vec<Property>>>,
}

/// The script a `m_Script` reference names.
fn script_of<'t>(trees: &'t TypeTrees, body: &Node) -> Option<&'t Script> {
    let id = body.get("m_Script")?.get("fileID")?.as_i64()?;
    trees
        .scripts()
        .iter()
        .find(|s| i64::from(script_file_id(&s.namespace, &s.class_name)) == id)
}

/// The reference to an SDK script.
pub(crate) fn script_ref(trees: &TypeTrees, class: &str, assembly: &str) -> Result<Node, String> {
    let s = trees
        .script(class)
        .ok_or_else(|| format!("{class} is unknown"))?;
    Ok(asset_ref(
        i64::from(script_file_id(&s.namespace, &s.class_name)),
        assembly,
        3,
    ))
}

/// The value of `name` in a `m_SavedProperties` list of one-key mappings, added if missing.
fn saved_property<'n>(list: &'n mut Node, name: &str) -> &'n mut Node {
    let items = list.items_mut();
    let i = items
        .iter()
        .position(|n| n.get(name).is_some())
        .unwrap_or_else(|| {
            items.push(map_of([(name, text(""))]));
            items.len() - 1
        });
    items[i].entry(name)
}

/// A property's label without rich text tags and Thry's `--{options}`.
fn plain_label(s: &str) -> String {
    let s = s.split("--{").next().unwrap_or(s);
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        let Some(len) = rest[i..].find('>') else {
            break;
        };
        out.push_str(&rest[..i]);
        rest = &rest[i + len + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The keyword a Unity shader attribute like `[Toggle(_EMISSION)]` ties to the property.
fn toggle_keyword(p: &Property) -> Option<String> {
    p.attributes.iter().find_map(|a| {
        let (name, arg) = match a.split_once('(') {
            Some((n, r)) => (n.trim(), Some(r.trim_end_matches(')'))),
            None => (a.trim(), None),
        };
        match (name, arg) {
            ("Toggle", None) => Some(format!("{}_ON", p.name.to_uppercase())),
            ("Toggle" | "ThryToggle", Some(k)) => {
                let k = k.split(',').next().unwrap_or("").trim();
                (!k.is_empty()).then(|| k.to_string())
            }
            _ => None,
        }
    })
}

fn components(trees: &TypeTrees, av: &Avatar, docs: &[Document]) -> Vec<Arc<Component>> {
    let node_of: HashMap<i64, usize> = av
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.game_object_id, i))
        .collect();
    docs.iter()
        .filter(|d| !d.stripped && !matches!(d.class_id, 1 | 4))
        .filter_map(|d| {
            let node = *node_of.get(&d.body.get("m_GameObject")?.get("fileID")?.as_i64()?)?;
            Some(Arc::new(component(trees, node, d)))
        })
        .collect()
}

fn component(trees: &TypeTrees, node: usize, d: &Document) -> Component {
    Component {
        id: d.file_id,
        node,
        class_id: d.class_id,
        kind: match d.class_id {
            114 => script_of(trees, &d.body)
                .map_or_else(|| "Unknown script".into(), |s| s.class_name.clone()),
            _ => d.type_name.clone(),
        },
        enabled: d
            .body
            .get("m_Enabled")
            .and_then(Node::as_i64)
            .is_none_or(|v| v != 0),
        body: d.body.clone(),
    }
}

/// Every avatar prefab of a package (with a VRCAvatarDescriptor, its own or one of a prefab it
/// is made of), by path.
pub fn avatar_prefabs(project: &Project) -> Vec<String> {
    let describes = |d: &Document| {
        d.class_id == 114
            && script_of(project.trees(), &d.body)
                .is_some_and(|s| s.class_name == "VRCAvatarDescriptor")
    };
    let mut all: Vec<String> = project
        .assets
        .iter()
        .filter(|(_, a)| a.path.ends_with(".prefab"))
        .filter(|(g, _)| any_document(project, g, &describes))
        .map(|(_, a)| a.path.clone())
        .collect();
    all.sort();
    all
}

impl Session {
    /// Opens `prefab` of an already read package without edits. `cache`: where decoded meshes
    /// are kept.
    pub fn new(
        mut project: Project,
        package: &Path,
        prefab: &str,
        cache: Option<&Path>,
    ) -> Result<Session, String> {
        let avatar = import::avatar::load_cached(&mut project, prefab, cache)?;
        let prefab_guid = project
            .guid_of(prefab)
            .ok_or("prefab not in package")?
            .to_string();
        let docs = project.documents(&prefab_guid)?.unwrap_or_default();
        let descriptor = descriptor(&project, &prefab_guid)?;
        let mut s = Session {
            components: components(project.trees(), &avatar, &docs),
            project: Arc::new(project),
            package: package.to_path_buf(),
            prefab: prefab.to_string(),
            prefab_guid,
            cache: cache.map(Path::to_path_buf),
            avatar,
            descriptor,
            parameters: Vec::new(),
            menu: MenuTree::empty(),
            ops: Vec::new(),
            saved: Vec::new(),
            recipe_seen: None,
            uploads_to: None,
            base: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: false,
            touched: BTreeMap::new(),
            touched_materials: BTreeMap::new(),
            changes: Changes::default(),
            revision: 0,
            shaders: HashMap::new(),
        };
        if let Some(d) = &s.descriptor {
            if let Some(g) = &d.expression_parameters {
                s.parameters = expression_parameters(&s.project, g).unwrap_or_default();
            }
            if let Some(g) = &d.expressions_menu {
                s.menu = expressions_menu(&s.project, g).unwrap_or_else(|e| {
                    let mut t = MenuTree::empty();
                    t.warnings.push(format!("expressions menu: {e}"));
                    t
                });
            }
        }
        Ok(s)
    }

    /// The package with every edit applied.
    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    /// The opened `.unitypackage`.
    pub fn package(&self) -> &Path {
        &self.package
    }

    pub fn prefab(&self) -> &str {
        &self.prefab
    }

    pub fn avatar(&self) -> &Avatar {
        &self.avatar
    }

    pub fn descriptor(&self) -> Option<&Descriptor> {
        self.descriptor.as_ref()
    }

    pub fn parameters(&self) -> &[ExpressionParameter] {
        &self.parameters
    }

    pub fn menu(&self) -> &MenuTree {
        &self.menu
    }

    pub fn components(&self) -> &[Arc<Component>] {
        &self.components
    }

    /// Edits in force, oldest first.
    pub fn ops(&self) -> &[Arc<Op>] {
        &self.ops
    }

    /// Whether there are edits the recipe file lacks.
    pub fn dirty(&self) -> bool {
        self.ops != self.saved
    }

    /// Goes up with every change to the avatar.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Loads materials animations swap in, so the preview can show them.
    pub fn add_materials(&mut self, guids: Vec<String>) {
        let project = Arc::make_mut(&mut self.project);
        import::avatar::add_materials(project, &mut self.avatar, guids);
    }

    // ---- Undo ----

    fn state(&self, label: String) -> State {
        State {
            label,
            ops: self.ops.clone(),
            assets: BTreeMap::new(),
            materials: BTreeMap::new(),
            nodes: self.avatar.nodes.clone(),
            renderers: self.avatar.renderers.clone(),
            components: self.components.clone(),
            descriptor: self.descriptor.clone(),
            parameters: self.parameters.clone(),
            menu: self.menu.clone(),
        }
    }

    /// Puts `s` in force and returns what it replaced.
    fn swap(&mut self, mut s: State) -> State {
        let project = Arc::make_mut(&mut self.project);
        for (g, a) in &mut s.assets {
            *a = match a.take() {
                Some(a) => project.assets.insert(g.clone(), a),
                None => project.assets.remove(g),
            };
        }
        for (g, m) in &mut s.materials {
            *m = match m.take() {
                Some(m) => self.avatar.materials.insert(g.clone(), m),
                None => self.avatar.materials.remove(g),
            };
            self.changes.materials.insert(g.clone());
            let same = match (m.as_ref(), self.avatar.materials.get(g)) {
                (Some(a), Some(b)) => {
                    a.textures == b.textures
                        && a.shader == b.shader
                        && a.material.valid_keywords == b.material.valid_keywords
                        && a.material.custom_render_queue == b.material.custom_render_queue
                }
                _ => false,
            };
            self.changes.rebuild |= !same;
        }
        use std::mem::swap;
        swap(&mut self.ops, &mut s.ops);
        swap(&mut self.avatar.nodes, &mut s.nodes);
        swap(&mut self.avatar.renderers, &mut s.renderers);
        swap(&mut self.components, &mut s.components);
        swap(&mut self.descriptor, &mut s.descriptor);
        swap(&mut self.parameters, &mut s.parameters);
        swap(&mut self.menu, &mut s.menu);
        let shape = |r: &[Renderer]| -> Vec<(i64, Vec<Option<String>>)> {
            r.iter()
                .map(|r| (r.component_id, r.materials.clone()))
                .collect()
        };
        self.changes.rebuild |= self.avatar.nodes.len() != s.nodes.len()
            || shape(&self.avatar.renderers) != shape(&s.renderers);
        self.changes.pose |= self.avatar.nodes != s.nodes || self.avatar.renderers != s.renderers;
        self.changes.animation |= s.assets.keys().any(|g| self.animates(g))
            || self.parameters != s.parameters
            || self.descriptor != s.descriptor;
        self.revision += 1;
        s
    }

    /// Whether an asset is (or, if gone, may have been) a controller or clip.
    fn animates(&self, guid: &str) -> bool {
        self.project
            .assets
            .get(guid)
            .is_none_or(|a| a.path.ends_with(".controller") || a.path.ends_with(".anim"))
    }

    /// What [`Self::undo`] would undo.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    /// Takes back the last edit.
    pub fn undo(&mut self) -> bool {
        self.open = false;
        let Some(s) = self.undo.pop_back() else {
            return false;
        };
        let s = self.swap(s);
        self.redo.push(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.open = false;
        let Some(s) = self.redo.pop() else {
            return false;
        };
        let s = self.swap(s);
        self.undo.push_back(s);
        true
    }

    /// Forgets the undo history (after a recipe was replayed: opening isn't an edit).
    pub(crate) fn forget_history(&mut self) {
        while let Some(s) = self.undo.pop_front() {
            self.keep(s);
        }
        self.redo.clear();
        self.open = false;
    }

    /// Folds a step that can't be undone any more into [`Self::base`].
    fn keep(&mut self, step: State) {
        let Some(base) = &mut self.base else {
            self.base = Some(step);
            return;
        };
        for (g, a) in step.assets {
            base.assets.entry(g).or_insert(a);
        }
        for (g, m) in step.materials {
            base.materials.entry(g).or_insert(m);
        }
    }

    /// Takes edits back, past the undo history if need be, until the ones left in force begin
    /// `ops`.
    pub(crate) fn rewind_to(&mut self, ops: &[Arc<Op>]) {
        self.open = false;
        self.redo.clear();
        while !ops.starts_with(&self.ops) {
            let Some(s) = self.undo.pop_back().or_else(|| self.base.take()) else {
                break;
            };
            self.swap(s);
        }
    }

    // ---- Applying ----

    /// Applies an edit as one undo step. Returns remarks worth showing (what it had to change
    /// or could not guarantee). A failed edit changes nothing.
    pub fn apply(&mut self, op: Op) -> Result<Vec<String>, String> {
        self.open = false;
        let r = self.apply_live(op);
        self.open = false;
        r
    }

    /// Applies an edit of a gesture in progress (a slider or gizmo being dragged): repeats
    /// for the same target join one undo step until [`Self::seal`].
    pub fn apply_live(&mut self, op: Op) -> Result<Vec<String>, String> {
        let join = self.open
            && op.target().is_some()
            && self.ops.last().is_some_and(|l| l.target() == op.target());
        let mut before = self.state(op.label());
        let changes = self.changes.clone();
        let mut notes = Vec::new();
        let r = self.run(op, &mut notes);
        before.assets = std::mem::take(&mut self.touched);
        before.materials = std::mem::take(&mut self.touched_materials);
        let op = match r {
            Ok(op) => op,
            Err(e) => {
                self.swap(before);
                self.changes = changes;
                return Err(e);
            }
        };
        if join {
            self.ops.pop();
            let step = self.undo.back_mut().expect("an open step");
            for (g, a) in before.assets {
                step.assets.entry(g).or_insert(a);
            }
            for (g, m) in before.materials {
                step.materials.entry(g).or_insert(m);
            }
        } else {
            self.undo.push_back(before);
            if self.undo.len() > MAX_UNDO {
                let old = self.undo.pop_front().expect("over the limit");
                self.keep(old);
            }
        }
        self.ops.push(Arc::new(op));
        self.redo.clear();
        self.open = true;
        self.revision += 1;
        Ok(notes)
    }

    /// Ends the gesture [`Self::apply_live`] was following.
    pub fn seal(&mut self) {
        self.open = false;
    }

    /// Writes an asset, remembering what it replaces.
    pub(crate) fn put(&mut self, guid: &str, asset: PackageAsset) {
        let old = Arc::make_mut(&mut self.project)
            .assets
            .insert(guid.to_string(), asset);
        self.touched.entry(guid.to_string()).or_insert(old);
    }

    /// Changes a YAML asset.
    pub(crate) fn edit_asset<R>(
        &mut self,
        guid: &str,
        f: impl FnOnce(&mut YamlFile) -> Result<R, String>,
    ) -> Result<R, String> {
        let a = self
            .project
            .assets
            .get(guid)
            .ok_or_else(|| format!("no asset {guid} in the package"))?;
        let mut file = a
            .data
            .as_deref()
            .ok_or("empty asset".to_string())
            .and_then(YamlFile::split)
            .map_err(|e| format!("{}: {e}", a.path))?;
        let r = f(&mut file).map_err(|e| format!("{}: {e}", a.path))?;
        let a = PackageAsset {
            data: Some(file.to_bytes().into()),
            ..a.clone()
        };
        self.put(guid, a);
        Ok(r)
    }

    pub(crate) fn edit_prefab(
        &mut self,
        id: i64,
        f: impl FnOnce(&mut Node) -> Result<(), String>,
    ) -> Result<(), String> {
        let g = self.prefab_guid.clone();
        self.edit_asset(&g, |y| y.edit(id, f))
    }

    /// Applies `op`; returns it as the recipe should hold it.
    fn run(&mut self, op: Op, notes: &mut Vec<String>) -> Result<Op, String> {
        match &op {
            Op::SetActive { object, active } => {
                let n = self.find_object(object)?;
                self.set_active(n, *active)?;
            }
            Op::SetTransform {
                object,
                position,
                rotation,
                scale,
            } => self.set_transform(object, *position, *rotation, *scale)?,
            Op::SetRendererEnabled { object, enabled } => {
                let r = self.find_renderer(object)?;
                let id = self.avatar.renderers[r].component_id;
                self.edit_prefab(id, |b| {
                    b.set("m_Enabled", flag(*enabled));
                    Ok(())
                })?;
                self.avatar.renderers[r].enabled = *enabled;
                self.refresh_component(id)?;
                self.changes.pose = true;
            }
            Op::SetBlendShape {
                object,
                shape,
                weight,
            } => self.set_blend_shape(object, shape, *weight)?,
            Op::SetMaterialSlot {
                object,
                slot,
                material,
            } => self.set_material_slot(object, *slot, material)?,
            Op::SetMaterialProperty {
                material,
                property,
                value,
            } => self.set_property(material, property, *value, notes)?,
            Op::SetMaterialTexture {
                material,
                property,
                texture,
            } => self.set_texture(material, property, texture.as_deref())?,
            Op::SetRenderQueue { material, queue } => {
                let guid = assets::find(&self.project, material)?;
                if !(-1..=5000).contains(queue) {
                    return Err("render queues go from 0 to 5000 (−1: the shader's)".into());
                }
                self.edit_material(&guid, |b| {
                    b.set("m_CustomRenderQueue", text(queue));
                    Ok(())
                })?;
                self.changes.rebuild = true;
            }
            Op::SetField {
                component,
                field,
                value,
            } => self.set_fields(*component, [(field.as_str(), value)])?,
            Op::AddComponent {
                object,
                kind,
                fields,
                id,
            } => {
                let id = Some(self.add_component(object, kind, fields, *id)?);
                return Ok(Op::AddComponent {
                    object: object.clone(),
                    kind: kind.clone(),
                    fields: fields.clone(),
                    id,
                });
            }
            Op::RemoveComponent { component } => self.remove_component(*component)?,
            Op::RemoveObject { object } => self.remove_object(object, notes)?,
            Op::SetParameters { parameters } => self.set_parameters(parameters)?,
            Op::SetMenus { menus } => {
                let menus = self.set_menus(menus.clone())?;
                return Ok(Op::SetMenus { menus });
            }
            Op::AddToggle(t) => {
                let t = self.add_toggle(t, notes)?;
                return Ok(Op::AddToggle(t));
            }
        }
        Ok(op)
    }

    // ---- Objects ----

    /// The object at an address: its path below the root (`Armature/Hips`, "" = the root), a
    /// name no other object has, or `#` and the file ID of its GameObject.
    pub fn find_object(&self, address: &str) -> Result<usize, String> {
        let av = &self.avatar;
        if let Some(id) = address.strip_prefix('#') {
            return id
                .parse::<i64>()
                .ok()
                .and_then(|id| av.nodes.iter().position(|n| n.game_object_id == id))
                .ok_or_else(|| format!("no object {address}"));
        }
        let address = address.trim_matches('/');
        let one = |hits: Vec<usize>| match hits[..] {
            [n] => Some(Ok(n)),
            [] => None,
            _ => Some(Err(format!(
                "{} objects are called {address:?}; name one by path or as {}",
                hits.len(),
                hits.iter()
                    .take(5)
                    .map(|&n| format!("#{}", av.nodes[n].game_object_id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        };
        let by_path = (0..av.nodes.len())
            .filter(|&n| address.ends_with(&av.nodes[n].name) || n == 0)
            .filter(|&n| av.path(n) == address)
            .collect();
        one(by_path)
            .or_else(|| {
                one((0..av.nodes.len())
                    .filter(|&n| av.nodes[n].name == address)
                    .collect())
            })
            .unwrap_or_else(|| Err(format!("no object {address:?}")))
    }

    /// An address for an object: its path, or `#fileID` when siblings share it.
    pub fn address(&self, n: usize) -> String {
        let path = self.avatar.path(n);
        match self.find_object(&path) {
            Ok(m) if m == n => path,
            _ => format!("#{}", self.avatar.nodes[n].game_object_id),
        }
    }

    pub(crate) fn find_renderer(&self, address: &str) -> Result<usize, String> {
        let n = self.find_object(address)?;
        self.avatar
            .renderers
            .iter()
            .position(|r| r.node == n)
            .ok_or_else(|| format!("{address} has no mesh"))
    }

    /// Blend shape names of a renderer, by channel.
    pub fn blend_shapes(&self, renderer: usize) -> Vec<String> {
        self.avatar.renderers[renderer]
            .mesh
            .as_ref()
            .and_then(|(g, _)| self.avatar.meshes.get(g))
            .map(|m| {
                m.blend_shapes
                    .channels
                    .iter()
                    .map(|c| c.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn set_active(&mut self, n: usize, active: bool) -> Result<(), String> {
        self.edit_prefab(self.avatar.nodes[n].game_object_id, |b| {
            b.set("m_IsActive", flag(active));
            Ok(())
        })?;
        self.avatar.nodes[n].active = active;
        self.changes.pose = true;
        Ok(())
    }

    fn set_transform(
        &mut self,
        object: &str,
        position: Option<[f32; 3]>,
        rotation: Option<[f32; 4]>,
        scale: Option<[f32; 3]>,
    ) -> Result<(), String> {
        let n = self.find_object(object)?;
        let mut values = position.iter().chain(&scale).flatten();
        if !values.all(|v| v.is_finite()) || rotation.iter().flatten().any(|v| !v.is_finite()) {
            return Err("transform values must be finite".into());
        }
        let rotation = match rotation {
            Some(q) => {
                let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
                if len < 1e-6 {
                    return Err("the rotation quaternion is zero".into());
                }
                Some(q.map(|x| x / len))
            }
            None => None,
        };
        self.edit_prefab(self.avatar.nodes[n].transform_id, |b| {
            if let Some(p) = &position {
                b.set("m_LocalPosition", vector(p));
            }
            if let Some(q) = &rotation {
                b.set("m_LocalRotation", vector(q));
            }
            if let Some(s) = &scale {
                b.set("m_LocalScale", vector(s));
            }
            Ok(())
        })?;
        let node = &mut self.avatar.nodes[n];
        node.position = position.unwrap_or(node.position);
        node.rotation = rotation.unwrap_or(node.rotation);
        node.scale = scale.unwrap_or(node.scale);
        self.changes.pose = true;
        Ok(())
    }

    fn set_blend_shape(&mut self, object: &str, shape: &str, weight: f32) -> Result<(), String> {
        let r = self.find_renderer(object)?;
        if !weight.is_finite() {
            return Err("the weight must be finite".into());
        }
        let names = self.blend_shapes(r);
        let i = names
            .iter()
            .position(|n| n == shape)
            .ok_or_else(|| format!("{object} has no blend shape {shape:?}"))?;
        let mut weights = self.avatar.renderers[r].blend_shape_weights.clone();
        weights.resize(names.len().max(weights.len()), 0.0);
        weights[i] = weight;
        let id = self.avatar.renderers[r].component_id;
        self.edit_prefab(id, |b| {
            let list = weights.iter().map(|w| float(*w)).collect();
            b.set("m_BlendShapeWeights", Node::Seq(list));
            Ok(())
        })?;
        self.avatar.renderers[r].blend_shape_weights = weights;
        self.refresh_component(id)?;
        self.changes.pose = true;
        Ok(())
    }

    fn set_material_slot(
        &mut self,
        object: &str,
        slot: usize,
        material: &str,
    ) -> Result<(), String> {
        let r = self.find_renderer(object)?;
        let guid = assets::find(&self.project, material)?;
        if !self.project.assets[&guid].path.ends_with(".mat") {
            return Err(format!("{material} is not a material"));
        }
        let count = self.avatar.renderers[r].materials.len();
        if slot >= count {
            return Err(format!("{object} has {count} material slots"));
        }
        if !self.avatar.materials.contains_key(&guid) {
            let m = import::avatar::load_material(Arc::make_mut(&mut self.project), &guid)?;
            // Stays loaded after an undo; nothing uses it then.
            self.avatar.materials.insert(guid.clone(), m);
        }
        let id = self.avatar.renderers[r].component_id;
        self.edit_prefab(id, |b| {
            *b.entry("m_Materials")
                .items_mut()
                .get_mut(slot)
                .ok_or("no such material slot")? = asset_ref(2_100_000, &guid, 2);
            Ok(())
        })?;
        self.avatar.renderers[r].materials[slot] = Some(guid);
        self.refresh_component(id)?;
        self.changes.rebuild = true;
        Ok(())
    }

    /// An object and everything below it.
    fn subtree(&self, top: usize) -> Vec<usize> {
        let mut out = vec![top];
        let mut at = 0;
        while at < out.len() {
            out.extend(&self.avatar.nodes[out[at]].children);
            at += 1;
        }
        out
    }

    fn remove_object(&mut self, address: &str, notes: &mut Vec<String>) -> Result<(), String> {
        let top = self.find_object(address)?;
        let av = &self.avatar;
        let Some(parent) = av.nodes[top].parent else {
            return Err("the avatar's root can't be deleted".into());
        };
        let gone: HashSet<usize> = self.subtree(top).into_iter().collect();
        for r in av.renderers.iter().filter(|r| !gone.contains(&r.node)) {
            let mut bones = r.bones.iter().chain([&r.root_bone]).flatten();
            if bones.any(|b| gone.contains(b)) {
                return Err(format!(
                    "{} is skinned to bones inside {address}; delete it first",
                    av.nodes[r.node].name
                ));
            }
        }
        let inside = |c: &&Arc<Component>| gone.contains(&c.node);
        if let Some(c) = self
            .components
            .iter()
            .filter(inside)
            .find(|c| c.kind == "VRCAvatarDescriptor")
        {
            return Err(format!("{address} holds the avatar's {}", c.kind));
        }
        let parent_id = av.nodes[parent].transform_id;
        let top_id = av.nodes[top].transform_id;
        let mut ids: HashSet<i64> = gone
            .iter()
            .flat_map(|&n| [av.nodes[n].transform_id, av.nodes[n].game_object_id])
            .collect();
        ids.extend(self.components.iter().filter(inside).map(|c| c.id));
        let guid = self.prefab_guid.clone();
        let cleared = self.edit_asset(&guid, |y| {
            y.edit(parent_id, |b| {
                b.entry("m_Children")
                    .items_mut()
                    .retain(|c| c.get("fileID").and_then(Node::as_i64) != Some(top_id));
                Ok(())
            })?;
            remove_objects(y, &ids)
        })?;
        if cleared > 0 {
            notes.push(format!(
                "{cleared} components referred to {address}; those references are now empty"
            ));
        }
        self.reload()
    }

    /// Reads the avatar's structure again after the prefab's object list changed.
    fn reload(&mut self) -> Result<(), String> {
        let old = std::mem::take(&mut self.avatar);
        let warnings = old.warnings.clone();
        let project = Arc::make_mut(&mut self.project);
        self.avatar = import::avatar::reload(project, &self.prefab, self.cache.as_deref(), old)
            .map_err(|e| format!("the edited avatar doesn't load: {e}"))?;
        self.avatar.warnings = warnings;
        self.reload_components()?;
        self.changes.rebuild = true;
        self.changes.pose = true;
        Ok(())
    }

    fn reload_components(&mut self) -> Result<(), String> {
        let docs = self
            .project
            .documents(&self.prefab_guid)?
            .unwrap_or_default();
        self.components = components(self.project.trees(), &self.avatar, &docs);
        Ok(())
    }

    // ---- Components ----

    pub fn component(&self, id: i64) -> Result<&Component, String> {
        self.components
            .iter()
            .find(|c| c.id == id)
            .map(Arc::as_ref)
            .ok_or_else(|| format!("no component {id}"))
    }

    /// Reads one component again after its document changed.
    pub(crate) fn refresh_component(&mut self, id: i64) -> Result<(), String> {
        let data = self.project.assets[&self.prefab_guid]
            .data
            .as_deref()
            .ok_or("empty prefab")?;
        let doc = YamlFile::split(data)?.document(id)?;
        if let Some(c) = self.components.iter_mut().find(|c| c.id == id) {
            *c = Arc::new(component(self.project.trees(), c.node, &doc));
        }
        Ok(())
    }

    fn schema(&self, c: &Component) -> Result<Schema<'_>, String> {
        let trees = self.project.trees();
        if c.class_id == 114 {
            let s = script_of(trees, &c.body)
                .ok_or("this script is not part of the VRChat SDK, so its fields are unknown")?;
            return Ok(Schema {
                tree: &s.tree,
                defaults: Some(&s.defaults),
            });
        }
        let tree = trees
            .class(c.class_id)
            .ok_or_else(|| format!("{}: fields are unknown", c.kind))?;
        Ok(Schema {
            tree,
            defaults: None,
        })
    }

    /// A component's settings.
    pub fn component_fields(&self, id: i64) -> Result<Vec<Field>, String> {
        let c = self.component(id)?;
        let refs = |id: i64, guid: Option<&str>| self.reference_json(id, guid);
        Ok(self.schema(c)?.fields(&c.kind, &c.body, &refs))
    }

    fn reference_json(&self, id: i64, guid: Option<&str>) -> Value {
        if let Some(g) = guid {
            return match self.project.assets.get(g) {
                Some(a) => json!({ "asset": a.path }),
                None => json!({ "asset": g, "missing": true }),
            };
        }
        if let Some(n) = self
            .avatar
            .nodes
            .iter()
            .position(|n| n.transform_id == id || n.game_object_id == id)
        {
            return json!({ "object": self.address(n) });
        }
        match self.component(id) {
            Ok(c) => json!({ "object": self.address(c.node), "component": id }),
            Err(_) => json!({ "component": id, "missing": true }),
        }
    }

    /// The reference JSON stands for: `null`, an object address or asset path as text, or
    /// what [`Self::component_fields`] returns.
    fn write_reference(&self, class: &str, v: &Value) -> Result<Node, String> {
        if v.is_null() {
            return Ok(local_ref(0));
        }
        if let Some(id) = v.get("component").and_then(Value::as_i64) {
            let c = self.component(id)?;
            if !accepts(class, &c.kind) {
                return Err(format!("takes a {class}, not a {}", c.kind));
            }
            return Ok(local_ref(id));
        }
        let in_avatar = in_avatar(class);
        let address = v
            .get(if in_avatar { "object" } else { "asset" })
            .unwrap_or(v)
            .as_str()
            .ok_or_else(|| format!("takes a {class}, not {v}"))?;
        if !in_avatar {
            return assets::reference(&self.project, address);
        }
        let n = self.find_object(address)?;
        let node = &self.avatar.nodes[n];
        match class {
            "Transform" => return Ok(local_ref(node.transform_id)),
            "GameObject" => return Ok(local_ref(node.game_object_id)),
            _ => {}
        }
        let hits: Vec<i64> = self
            .components
            .iter()
            .filter(|c| c.node == n && accepts(class, &c.kind))
            .map(|c| c.id)
            .collect();
        match hits[..] {
            [id] => Ok(local_ref(id)),
            [] => Err(format!("{address} has no {class}")),
            _ => Err(format!(
                "{address} has several {class}; pick one by component ID"
            )),
        }
    }

    /// What a reference field of class `class` can hold, with labels: values for
    /// [`Op::SetField`].
    pub fn reference_options(&self, class: &str) -> Vec<(String, Value)> {
        if matches!(class, "Transform" | "GameObject") {
            return (0..self.avatar.nodes.len())
                .map(|n| {
                    let a = self.address(n);
                    (a.clone(), json!({ "object": a }))
                })
                .collect();
        }
        if in_avatar(class) {
            return self
                .components
                .iter()
                .filter(|c| accepts(class, &c.kind))
                .map(|c| {
                    let a = self.address(c.node);
                    let v = json!({ "object": a, "component": c.id });
                    (format!("{a} ({})", c.kind), v)
                })
                .collect();
        }
        let mut out: Vec<(String, Value)> = self
            .project
            .assets
            .values()
            .filter(|a| a.data.is_some() && assets::holds(class, &a.path))
            .map(|a| (a.path.clone(), json!({ "asset": a.path })))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn set_fields<'v>(
        &mut self,
        id: i64,
        fields: impl IntoIterator<Item = (&'v str, &'v Value)>,
    ) -> Result<(), String> {
        let c = self.component(id)?;
        if c.kind == "PipelineManager" {
            return Err("the avatar's blueprint ID is set by uploading".into());
        }
        let class = c.class_id;
        let kind = c.kind.clone();
        let mut body = c.body.clone();
        let schema = self.schema(c)?;
        for (field, v) in fields {
            schema
                .set(&mut body, field, v, &|class, v| {
                    self.write_reference(class, v)
                })
                .map_err(|e| format!("{kind}: {e}"))?;
        }
        self.edit_prefab(id, |b| {
            *b = body;
            Ok(())
        })?;
        if matches!(class, 23 | 33 | 95 | 137) {
            return self.reload();
        }
        self.refresh_component(id)?;
        if kind == "VRCAvatarDescriptor" {
            self.reload_descriptor()?;
        }
        Ok(())
    }

    /// Reads the descriptor, and the parameters and menu it names, again.
    pub(crate) fn reload_descriptor(&mut self) -> Result<(), String> {
        let old = self.descriptor.take().unwrap_or_default();
        let new = descriptor(&self.project, &self.prefab_guid)?.unwrap_or_default();
        if new.expression_parameters != old.expression_parameters {
            self.parameters = match &new.expression_parameters {
                Some(g) => expression_parameters(&self.project, g)?,
                None => Vec::new(),
            };
        }
        if new.expressions_menu != old.expressions_menu {
            self.menu = match &new.expressions_menu {
                Some(g) => expressions_menu(&self.project, g)?,
                None => MenuTree::empty(),
            };
        }
        self.descriptor = Some(new);
        self.changes.animation = true;
        Ok(())
    }

    /// Changes the avatar descriptor's component.
    pub(crate) fn edit_descriptor(
        &mut self,
        f: impl FnOnce(&mut Node) -> Result<(), String>,
    ) -> Result<(), String> {
        let id = self
            .components
            .iter()
            .find(|c| c.kind == "VRCAvatarDescriptor")
            .map(|c| c.id)
            .ok_or("the avatar has no VRC Avatar Descriptor")?;
        self.edit_prefab(id, f)?;
        self.refresh_component(id)?;
        self.reload_descriptor()
    }

    fn add_component(
        &mut self,
        object: &str,
        kind: &str,
        fields: &serde_json::Map<String, Value>,
        id: Option<i64>,
    ) -> Result<i64, String> {
        let n = self.find_object(object)?;
        let Some((class, assembly)) = ADDABLE.iter().find(|(k, _)| *k == kind) else {
            return Err(format!(
                "{kind:?} can't be added; pick one of {}",
                ADDABLE.map(|(k, _)| k).join(", ")
            ));
        };
        let script = script_ref(self.project.trees(), class, assembly)?;
        let go = self.avatar.nodes[n].game_object_id;
        let mut body = map_of([
            ("m_ObjectHideFlags", text(0)),
            ("m_CorrespondingSourceObject", local_ref(0)),
            ("m_PrefabInstance", local_ref(0)),
            ("m_PrefabAsset", local_ref(0)),
            ("m_GameObject", local_ref(go)),
            ("m_Enabled", text(1)),
            ("m_EditorHideFlags", text(0)),
            ("m_Script", script),
            ("m_Name", text("")),
            ("m_EditorClassIdentifier", text("")),
        ]);
        // Fields left out keep the script's own defaults, in Unity too. A PhysBone's default is
        // the old integration (1.0); new ones should use the current one.
        if kind == "VRCPhysBone" {
            body.set("version", text(1));
        }
        let guid = self.prefab_guid.clone();
        let id = self.edit_asset(&guid, |y| {
            let id = id
                .filter(|&id| id != 0 && !y.contains(id))
                .unwrap_or_else(|| {
                    assets::file_id(&["component", kind, &go.to_string()], |id| y.contains(id))
                });
            y.push(114, id, "MonoBehaviour", &body)?;
            y.edit(go, |b| {
                b.entry("m_Component")
                    .items_mut()
                    .push(map_of([("component", local_ref(id))]));
                Ok(())
            })?;
            Ok(id)
        })?;
        self.components.push(Arc::new(Component {
            id,
            node: n,
            class_id: 114,
            kind: kind.to_string(),
            enabled: true,
            body,
        }));
        if !fields.is_empty() {
            self.set_fields(id, fields.iter().map(|(k, v)| (k.as_str(), v)))?;
        }
        Ok(id)
    }

    fn remove_component(&mut self, id: i64) -> Result<(), String> {
        let c = self.component(id)?;
        if matches!(
            c.kind.as_str(),
            "Animator" | "VRCAvatarDescriptor" | "PipelineManager"
        ) {
            return Err(format!("the avatar needs its {}", c.kind));
        }
        let class = c.class_id;
        let go = self.avatar.nodes[c.node].game_object_id;
        let guid = self.prefab_guid.clone();
        self.edit_asset(&guid, |y| {
            y.edit(go, |b| {
                b.entry("m_Component").items_mut().retain(|c| {
                    let r = c.get("component").and_then(|r| r.get("fileID"));
                    r.and_then(Node::as_i64) != Some(id)
                });
                Ok(())
            })?;
            remove_objects(y, &HashSet::from([id]))
        })?;
        if matches!(class, 23 | 33 | 137) {
            return self.reload();
        }
        self.reload_components()
    }

    // ---- Materials ----

    fn material(&mut self, guid: &str) -> Result<MaterialAsset, String> {
        match self.avatar.materials.get(guid) {
            Some(m) => Ok(m.clone()),
            None => import::avatar::load_material(Arc::make_mut(&mut self.project), guid),
        }
    }

    /// The properties a shader of the package declares (empty for Unity's own shaders).
    fn shader_properties(&mut self, shader: Option<&str>) -> Arc<Vec<Property>> {
        let Some(shader) = shader else {
            return Arc::default();
        };
        if let Some(p) = self.shaders.get(shader) {
            return p.clone();
        }
        let properties = self
            .project
            .assets
            .get(shader)
            .and_then(|a| a.data.as_deref())
            .and_then(|d| shaderlab::parse(&String::from_utf8_lossy(d)).ok())
            .map(|s| s.properties)
            .unwrap_or_default();
        let p = Arc::new(properties);
        self.shaders.insert(shader.to_string(), p.clone());
        p
    }

    /// A material's properties in its shader's order; what the material itself holds when the
    /// shader is not in the package.
    pub fn material_properties(&mut self, material: &str) -> Result<Vec<MaterialProperty>, String> {
        let guid = assets::find(&self.project, material)?;
        let m = self.material(&guid)?;
        let declared = self.shader_properties(m.shader.as_deref());
        let mat = &m.material;
        if declared.is_empty() {
            let own = |name: &String, kind, value| MaterialProperty {
                name: name.clone(),
                label: name.trim_start_matches('_').to_string(),
                kind,
                hidden: false,
                value,
                texture: m.textures.get(name).cloned(),
            };
            let colors = mat.colors.iter();
            let floats = mat.floats.iter();
            let textures = mat.textures.iter();
            return Ok(colors
                .map(|(n, v)| own(n, PropertyKind::Color, *v))
                .chain(floats.map(|(n, v)| own(n, PropertyKind::Float, [*v, 0.0, 0.0, 0.0])))
                .chain(
                    textures.map(|(n, _)| {
                        own(n, PropertyKind::Texture(shaderlab::TexDim::Any), [0.0; 4])
                    }),
                )
                .collect());
        }
        let floats: HashMap<&str, f32> = mat
            .ints
            .iter()
            .map(|(k, v)| (k.as_str(), *v as f32))
            .chain(mat.floats.iter().map(|(k, v)| (k.as_str(), *v)))
            .collect();
        let vectors: HashMap<&str, [f32; 4]> =
            mat.colors.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        // Thry's editor (Poiyomi) lays its sections out with dummy properties, which have no
        // leading underscore.
        let thry = declared
            .iter()
            .any(|p| p.name.starts_with("shader_master_label"));
        Ok(declared
            .iter()
            .map(|p| MaterialProperty {
                name: p.name.clone(),
                label: plain_label(&p.description),
                kind: p.kind,
                hidden: p
                    .attributes
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case("HideInInspector"))
                    || (thry && !p.name.starts_with('_')),
                value: match p.kind {
                    PropertyKind::Color | PropertyKind::Vector => {
                        vectors.get(p.name.as_str()).copied().unwrap_or(p.default)
                    }
                    _ => floats
                        .get(p.name.as_str())
                        .map_or(p.default, |v| [*v, 0.0, 0.0, 0.0]),
                },
                texture: m.textures.get(&p.name).cloned(),
            })
            .collect())
    }

    fn property(&mut self, guid: &str, name: &str) -> Result<MaterialProperty, String> {
        self.material_properties(guid)?
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("the material's shader has no property {name}"))
    }

    fn set_property(
        &mut self,
        material: &str,
        name: &str,
        value: PropertyValue,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let guid = assets::find(&self.project, material)?;
        let p = self.property(&guid, name)?;
        let finite = match value {
            PropertyValue::Number(x) => x.is_finite(),
            PropertyValue::Vector(v) => v.iter().all(|x| x.is_finite()),
        };
        if !finite {
            return Err(format!("{name}: values must be finite"));
        }
        let (list, node, on) = match (p.kind, value) {
            (PropertyKind::Texture(_), _) => return Err(format!("{name} is a texture")),
            (PropertyKind::Color | PropertyKind::Vector, PropertyValue::Vector(v)) => {
                ("m_Colors", color(&v), false)
            }
            (PropertyKind::Color | PropertyKind::Vector, _) => {
                return Err(format!("{name} takes four numbers"));
            }
            (PropertyKind::Integer, PropertyValue::Number(x)) if x.fract() == 0.0 => {
                ("m_Ints", text(x as i64), x != 0.0)
            }
            (PropertyKind::Integer, _) => return Err(format!("{name} takes a whole number")),
            (_, PropertyValue::Number(x)) => ("m_Floats", float(x), x != 0.0),
            _ => return Err(format!("{name} takes one number")),
        };
        // `[Toggle(KEYWORD)]`: Unity's inspector switches the shader keyword with the value.
        let shader = self.material(&guid)?.shader;
        let keyword = self
            .shader_properties(shader.as_deref())
            .iter()
            .find(|d| d.name == name)
            .and_then(toggle_keyword);
        let mut rebuild = false;
        let mut unlisted = false;
        self.edit_material(&guid, |b| {
            *saved_property(b.entry("m_SavedProperties").entry(list), name) = node;
            let Some(k) = &keyword else { return Ok(()) };
            if b.get("m_ValidKeywords").is_none() {
                unlisted = true;
                return Ok(());
            }
            let list = b.entry("m_ValidKeywords").items_mut();
            let has = list.iter().any(|n| n.as_str() == Some(k));
            if has != on {
                rebuild = true;
                if on {
                    list.push(text(k));
                    // Unity keeps them sorted.
                    list.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                } else {
                    list.retain(|n| n.as_str() != Some(k));
                }
            }
            Ok(())
        })?;
        if unlisted {
            notes.push(format!(
                "{name} also switches a shader keyword, which this material's old format doesn't list: the keyword is unchanged"
            ));
        }
        self.changes.rebuild |= rebuild;
        Ok(())
    }

    fn set_texture(
        &mut self,
        material: &str,
        name: &str,
        texture: Option<&str>,
    ) -> Result<(), String> {
        let guid = assets::find(&self.project, material)?;
        let p = self.property(&guid, name)?;
        if !matches!(p.kind, PropertyKind::Texture(_)) {
            return Err(format!("{name} is not a texture"));
        }
        let r = match texture {
            Some(t) => {
                let g = assets::find(&self.project, t)?;
                if !assets::is_texture(&self.project.assets[&g].path) {
                    return Err(format!("{t} is not a texture"));
                }
                assets::reference(&self.project, &g)?
            }
            None => local_ref(0),
        };
        self.edit_material(&guid, |b| {
            let t = saved_property(b.entry("m_SavedProperties").entry("m_TexEnvs"), name);
            if t.get("m_Scale").is_none() {
                *t = map_of([
                    ("m_Texture", local_ref(0)),
                    ("m_Scale", vector(&[1.0, 1.0])),
                    ("m_Offset", vector(&[0.0, 0.0])),
                ]);
            }
            t.set("m_Texture", r);
            Ok(())
        })?;
        self.changes.rebuild = true;
        Ok(())
    }

    /// Changes a material's document and reads the material again.
    fn edit_material(
        &mut self,
        guid: &str,
        f: impl FnOnce(&mut Node) -> Result<(), String>,
    ) -> Result<(), String> {
        self.edit_asset(guid, |y| {
            let (_, id) = y.ids().find(|(c, _)| *c == 21).ok_or("not a material")?;
            y.edit(id, f)
        })?;
        let m = import::avatar::load_material(Arc::make_mut(&mut self.project), guid)?;
        if self.avatar.materials.contains_key(guid) {
            let old = self.avatar.materials.insert(guid.to_string(), m);
            self.touched_materials
                .entry(guid.to_string())
                .or_insert(old);
            self.changes.materials.insert(guid.to_string());
        }
        Ok(())
    }

    pub(crate) fn mark_animation(&mut self) {
        self.changes.animation = true;
    }

    /// Writes the edited package as a `.unitypackage`.
    pub fn export(&self, out: &Path) -> Result<(), String> {
        export(&self.project, &self.package, out)
    }
}

/// Writes `project`, opened from `package`, as a `.unitypackage`: to a temporary file first, so
/// a failed write leaves nothing broken behind.
pub fn export(project: &Project, package: &Path, out: &Path) -> Result<(), String> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    if real(out).is_some_and(|o| Some(o) == real(package)) {
        return Err("choose another file: the opened package is never overwritten".into());
    }
    let tmp = out.with_extension("unitypackage.tmp");
    let f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    import::unitypackage::write(&project.assets, std::io::BufWriter::new(f))
        .and_then(|()| std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display())))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// Whether a reference to a `class` points into the avatar. Everything else a component can
/// hold is an asset.
fn in_avatar(class: &str) -> bool {
    matches!(
        class,
        "Transform"
            | "GameObject"
            | "Component"
            | "Renderer"
            | "SkinnedMeshRenderer"
            | "AudioSource"
    ) || class.starts_with("VRCPhysBone")
}

/// Whether a field of class `class` can hold a component of class `kind`.
fn accepts(class: &str, kind: &str) -> bool {
    class == kind
        || class == "Component"
        || class.strip_suffix("Base") == Some(kind)
        || (class == "Renderer" && kind.ends_with("Renderer"))
}

/// Removes objects and empties the references to them; returns how many objects referred.
fn remove_objects(y: &mut YamlFile, ids: &HashSet<i64>) -> Result<usize, String> {
    let users: BTreeSet<i64> = ids
        .iter()
        .flat_map(|&id| y.users(id))
        .filter(|u| !ids.contains(u))
        .collect();
    for &id in ids {
        y.remove(id)?;
    }
    for &u in &users {
        y.edit(u, |b| {
            clear_references(b, ids);
            Ok(())
        })?;
    }
    Ok(users.len())
}

fn clear_references(n: &mut Node, ids: &HashSet<i64>) {
    match n {
        Node::Map(m) => {
            if let [(k, v)] = &mut m[..]
                && k == "fileID"
            {
                if v.as_i64().is_some_and(|id| ids.contains(&id)) {
                    *v = text(0);
                }
                return;
            }
            m.iter_mut().for_each(|(_, v)| clear_references(v, ids));
        }
        Node::Seq(s) => s.iter_mut().for_each(|v| clear_references(v, ids)),
        Node::Scalar(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_their_markup() {
        assert_eq!(
            plain_label("Color & Alpha--{reference_property:_X}"),
            "Color & Alpha"
        );
        assert_eq!(
            plain_label("<color=#E75898ff>Poiyomi 9</color>"),
            "Poiyomi 9"
        );
        assert_eq!(plain_label("Fade < 1"), "Fade < 1");
    }
}
