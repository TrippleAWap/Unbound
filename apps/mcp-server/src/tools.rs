//! What the tools do to the opened session.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use avatar::bundle::{self, BuildOptions, Compression, Packed};
use avatar::tools::{Built, OptimizeFor, as_built, as_built_by_tools, replace_built};
use avatar::upload::{self, Changes, Request, Steps};
use avatar::{Op, PropertyKind, PropertyValue, Session, Toggle, ToolHost};
use import::controller::ExpressionParameter;
use import::menu::{ControlType, Menu, MenuControl};
use import::project::Project;
use renderer::animate::AnimState;
use renderer::backend::{BackendKind, Device};
use renderer::preview::{Clips, Folders, Player};
use renderer::scene::Scene;
use renderer::uniforms::{Camera, Lighting, Shadows, euler_deg};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::view;

/// An MCP text content block.
pub fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

// ---- Arguments ----

fn args<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("arguments: {e}"))
}

#[derive(Deserialize)]
struct OpenArgs {
    path: PathBuf,
    prefab: Option<String>,
    #[serde(default)]
    discard_unsaved: bool,
}

#[derive(Deserialize)]
struct FileArgs {
    path: PathBuf,
    #[serde(default)]
    overwrite: bool,
}

#[derive(Deserialize)]
struct ListArgs {
    #[serde(default)]
    under: String,
    filter: Option<String>,
    depth: Option<usize>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct ObjectArgs {
    object: String,
}

#[derive(Deserialize)]
struct ComponentArgs {
    component: i64,
}

#[derive(Deserialize)]
struct MaterialArgs {
    material: String,
    #[serde(default)]
    filter: String,
    limit: Option<usize>,
}

#[derive(Default, Deserialize)]
struct RenderArgs {
    focus: Option<String>,
    #[serde(default)]
    yaw: f32,
    #[serde(default)]
    pitch: f32,
    zoom: Option<f32>,
    parameters: Option<Map<String, Value>>,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default)]
    unity_tools: bool,
}

#[derive(Deserialize)]
struct BuildArgs {
    #[serde(flatten)]
    file: FileArgs,
    optimize: Option<OptimizeFor>,
}

#[derive(Deserialize)]
struct UploadArgs {
    optimize: Option<OptimizeFor>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    new: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    public: bool,
    #[serde(default)]
    content_warnings: Vec<String>,
    thumbnail: Option<PathBuf>,
    thumbnail_view: Option<RenderArgs>,
}

#[derive(Deserialize)]
struct ChangeArgs {
    #[serde(default)]
    confirm: bool,
    public: Option<bool>,
    name: Option<String>,
    description: Option<String>,
    thumbnail: Option<PathBuf>,
    thumbnail_view: Option<RenderArgs>,
}

#[derive(Deserialize)]
struct SetObjectArgs {
    object: String,
    active: Option<bool>,
    position: Option<[f32; 3]>,
    rotation: Option<[f32; 3]>,
    scale: Option<[f32; 3]>,
    renderer_enabled: Option<bool>,
}

#[derive(Deserialize)]
struct ShapesArgs {
    object: String,
    weights: BTreeMap<String, f32>,
}

#[derive(Deserialize)]
struct SetMaterialArgs {
    material: String,
    #[serde(default)]
    properties: BTreeMap<String, PropertyValue>,
    #[serde(default)]
    textures: BTreeMap<String, Option<String>>,
    render_queue: Option<i32>,
}

#[derive(Deserialize)]
struct SlotArgs {
    object: String,
    slot: usize,
    material: String,
}

#[derive(Deserialize)]
struct FieldsArgs {
    component: i64,
    fields: Map<String, Value>,
}

#[derive(Deserialize)]
struct AddArgs {
    object: String,
    kind: String,
    #[serde(default)]
    fields: Map<String, Value>,
}

#[derive(Deserialize)]
struct ParameterArgs {
    name: String,
    #[serde(rename = "type")]
    ty: Option<String>,
    default: Option<f32>,
    saved: Option<bool>,
    synced: Option<bool>,
}

#[derive(Deserialize)]
struct ParametersArgs {
    #[serde(default)]
    set: Vec<ParameterArgs>,
    #[serde(default)]
    remove: Vec<String>,
}

#[derive(Deserialize)]
struct ControlArgs {
    menu: usize,
    position: Option<usize>,
    control: Option<MenuControl>,
}

#[derive(Deserialize)]
struct AddMenuArgs {
    parent: usize,
    name: String,
}

#[derive(Deserialize)]
struct StepsArgs {
    steps: Option<usize>,
}

// ---- Running ----

struct Open {
    session: Session,
    /// The avatar with its tools applied, if it has any.
    built: Option<Built>,
    /// The session revision `built` was made at, and whether the user's Unity tools ran on it.
    built_at: Option<(u64, bool)>,
    folders: Folders,
    scene: Option<Scene>,
    clips: Clips,
}

#[derive(Default)]
pub struct Server {
    open: Option<Open>,
    device: Option<Device>,
}

type Reply = Result<Vec<Value>, String>;

fn json_reply(v: &Value) -> Reply {
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    Ok(vec![text(s)])
}

/// Refuses to write over a file unless asked to, and to write anything but `ext` files.
fn writable(a: &FileArgs, ext: &str) -> Result<(), String> {
    let p = &a.path;
    if p.extension().is_none_or(|e| !e.eq_ignore_ascii_case(ext)) {
        return Err(format!("{}: the file must end in .{ext}", p.display()));
    }
    if p.exists() && !a.overwrite {
        return Err(format!(
            "{} exists; pass overwrite to replace it",
            p.display()
        ));
    }
    Ok(())
}

/// Picks up edits the editor saved since the last call, under the unsaved ones here.
fn sync(s: &mut Session) -> Option<String> {
    match s.sync_recipe() {
        Ok(None) => None,
        Ok(Some(notes)) => {
            let mut out = "Edits saved elsewhere since the last call were picked up.".to_string();
            for n in notes {
                out.push_str(&format!("\nNote: {n}"));
            }
            Some(out)
        }
        Err(e) => Some(format!("Edits saved elsewhere can't be read: {e}")),
    }
}

impl Server {
    pub fn call(&mut self, name: &str, mut a: Value) -> Reply {
        view::ids_to_numbers(&mut a);
        if name == "open_project" {
            return self.open(args(a)?);
        }
        let news = self.open.as_mut().and_then(|o| sync(&mut o.session));
        match (self.run(name, a), news) {
            (Ok(mut content), Some(n)) => {
                content.push(text(n));
                Ok(content)
            }
            (Err(e), Some(n)) => Err(format!("{e}\n{n}")),
            (r, None) => r,
        }
    }

    fn run(&mut self, name: &str, a: Value) -> Reply {
        let device = &mut self.device;
        let o = self
            .open
            .as_mut()
            .ok_or("no avatar is open: call open_project first")?;
        let s = &mut o.session;
        match name {
            "get_project" => json_reply(&view::summary(s)),
            "save_project" => {
                let (path, notes) = s.save_recipe()?;
                let mut out = format!("Saved {} edits to {}", s.ops().len(), path.display());
                for n in notes {
                    out.push_str(&format!("\nNote: {n}"));
                }
                Ok(vec![text(out)])
            }
            "export_package" => {
                let a: FileArgs = args(a)?;
                writable(&a, "unitypackage")?;
                s.export(&a.path)?;
                Ok(vec![text(format!("Wrote {}", a.path.display()))])
            }
            "build_avatar" => o.build(&args(a)?),
            "upload_avatar" => o.upload(device, args(a)?),
            "edit_uploaded_avatar" => o.change(device, args(a)?),
            "list_objects" => {
                let a: ListArgs = args(a)?;
                let limit = a.limit.unwrap_or(200);
                Ok(vec![text(match a.filter {
                    Some(f) => view::matches(s, &f, limit),
                    None => {
                        let root = s.find_object(&a.under)?;
                        view::tree(s, root, a.depth.unwrap_or(2), limit)
                    }
                })])
            }
            "inspect_object" => {
                let a: ObjectArgs = args(a)?;
                json_reply(&view::object(s, s.find_object(&a.object)?))
            }
            "inspect_component" => {
                let a: ComponentArgs = args(a)?;
                json_reply(&view::component(s, a.component)?)
            }
            "list_materials" => json_reply(&view::materials(s)),
            "inspect_material" => o.material(&args(a)?),
            "list_assets" => {
                let a: ListArgs = args(a)?;
                Ok(vec![text(view::assets(
                    s,
                    &a.filter.unwrap_or_default(),
                    a.limit.unwrap_or(100),
                ))])
            }
            "get_parameters" => json_reply(&view::parameters(s.parameters())),
            "get_menu" => {
                let m = s.menu();
                let mut v = serde_json::to_value(m).map_err(|e| e.to_string())?;
                v["warnings"] = json!(m.warnings);
                json_reply(&v)
            }
            "avatar_performance" => json_reply(&view::performance(s)),
            "render_avatar" => o.render(device, args(a)?),
            "undo" | "redo" => {
                let steps = args::<StepsArgs>(a)?.steps.unwrap_or(1);
                let done = (0..steps)
                    .take_while(|_| if name == "undo" { s.undo() } else { s.redo() })
                    .count();
                Ok(vec![text(format!(
                    "{name}: {done} edits; {} in force",
                    s.ops().len()
                ))])
            }
            _ => {
                let ops = edits(s, name, a)?;
                edit(s, ops)
            }
        }
    }

    fn open(&mut self, a: OpenArgs) -> Reply {
        if let Some(o) = &self.open
            && o.session.dirty()
            && !a.discard_unsaved
        {
            return Err(
                "the opened avatar has unsaved edits: call save_project, or pass discard_unsaved"
                    .into(),
            );
        }
        let folders = Folders::from_settings()?;
        let project = Project::open_indexed(&a.path, Some(&folders.packages()))?;
        let prefab = match a.prefab {
            Some(p) => p,
            None => avatar::avatar_prefabs(&project)
                .first()
                .cloned()
                .ok_or("no avatar in this package (no prefab has a VRC Avatar Descriptor)")?,
        };
        let mut session = Session::new(project, &a.path, &prefab, Some(&folders.meshes()))?;
        let problems = session.load_recipe()?;
        let mut v = view::summary(&session);
        if !problems.is_empty() {
            v["saved_edits_not_replayed"] = json!(problems);
        }
        self.open = Some(Open {
            session,
            folders,
            built: None,
            built_at: None,
            scene: None,
            clips: Clips::default(),
        });
        json_reply(&v)
    }
}

/// Applies edits together: all of them or none.
fn edit(s: &mut Session, ops: Vec<Op>) -> Reply {
    if ops.is_empty() {
        return Err("nothing to change".into());
    }
    let mut notes = Vec::new();
    let known: BTreeSet<i64> = s.components().iter().map(|c| c.id).collect();
    let n = ops.len();
    for (done, op) in ops.into_iter().enumerate() {
        match s.apply(op) {
            Ok(more) => notes.extend(more),
            Err(e) => {
                for _ in 0..done {
                    s.undo();
                }
                return Err(e);
            }
        }
    }
    let mut out = format!("Done ({n} undo step{})", if n == 1 { "" } else { "s" });
    for c in s.components().iter().filter(|c| !known.contains(&c.id)) {
        out.push_str(&format!("\nNew component {} {}", c.kind, c.id));
    }
    for n in notes {
        out.push_str(&format!("\nNote: {n}"));
    }
    Ok(vec![text(out)])
}

/// The edits an editing tool stands for.
fn edits(s: &Session, name: &str, a: Value) -> Result<Vec<Op>, String> {
    Ok(match name {
        "set_object" => {
            let a: SetObjectArgs = args(a)?;
            let object = a.object;
            let mut ops = Vec::new();
            if let Some(active) = a.active {
                ops.push(Op::SetActive {
                    object: object.clone(),
                    active,
                });
            }
            if a.position.is_some() || a.rotation.is_some() || a.scale.is_some() {
                ops.push(Op::SetTransform {
                    object: object.clone(),
                    position: a.position,
                    rotation: a.rotation.map(euler_deg),
                    scale: a.scale,
                });
            }
            if let Some(enabled) = a.renderer_enabled {
                ops.push(Op::SetRendererEnabled { object, enabled });
            }
            ops
        }
        "set_blend_shapes" => {
            let a: ShapesArgs = args(a)?;
            a.weights
                .into_iter()
                .map(|(shape, weight)| Op::SetBlendShape {
                    object: a.object.clone(),
                    shape,
                    weight,
                })
                .collect()
        }
        "set_material" => {
            let a: SetMaterialArgs = args(a)?;
            let material = a.material;
            let mut ops: Vec<Op> = a
                .properties
                .into_iter()
                .map(|(property, value)| Op::SetMaterialProperty {
                    material: material.clone(),
                    property,
                    value,
                })
                .collect();
            for (property, texture) in a.textures {
                ops.push(Op::SetMaterialTexture {
                    material: material.clone(),
                    property,
                    texture,
                });
            }
            if let Some(queue) = a.render_queue {
                ops.push(Op::SetRenderQueue { material, queue });
            }
            ops
        }
        "assign_material" => {
            let a: SlotArgs = args(a)?;
            vec![Op::SetMaterialSlot {
                object: a.object,
                slot: a.slot,
                material: a.material,
            }]
        }
        "set_component" => {
            let a: FieldsArgs = args(a)?;
            let component = a.component;
            a.fields
                .into_iter()
                .map(|(field, value)| Op::SetField {
                    component,
                    field,
                    value,
                })
                .collect()
        }
        "add_component" => {
            let a: AddArgs = args(a)?;
            vec![Op::AddComponent {
                object: a.object,
                kind: a.kind,
                fields: a.fields,
                id: None,
            }]
        }
        "remove_component" => {
            let a: ComponentArgs = args(a)?;
            vec![Op::RemoveComponent {
                component: a.component,
            }]
        }
        "remove_object" => {
            let a: ObjectArgs = args(a)?;
            vec![Op::RemoveObject { object: a.object }]
        }
        "add_toggle" => vec![Op::AddToggle(args::<Toggle>(a)?)],
        "edit_parameters" => vec![Op::SetParameters {
            parameters: parameters(s.parameters().to_vec(), args(a)?)?,
        }],
        "set_menu_control" => vec![set_control(s, args(a)?)?],
        "add_menu" => {
            let a: AddMenuArgs = args(a)?;
            let mut menus = s.menu().clone();
            let new = menus.menus.len();
            let parent = menus
                .menus
                .get_mut(a.parent)
                .ok_or_else(|| format!("no menu {}", a.parent))?;
            let mut c = MenuControl::new(ControlType::SubMenu, a.name.clone());
            c.sub_menu = Some(new);
            parent.controls.push(c);
            menus.menus.push(Menu {
                guid: None,
                name: a.name,
                controls: Vec::new(),
            });
            vec![Op::SetMenus { menus }]
        }
        _ => return Err(format!("no tool {name}")),
    })
}

fn set_control(s: &Session, a: ControlArgs) -> Result<Op, String> {
    let mut menus = s.menu().clone();
    let count = menus.menus.len();
    let menu = menus
        .menus
        .get_mut(a.menu)
        .ok_or_else(|| format!("no menu {}", a.menu))?;
    let there = menu.controls.len();
    if a.position.is_some_and(|i| i >= there) {
        return Err(format!("the menu has {there} controls"));
    }
    match (a.position, a.control) {
        (None, None) => return Err("give a control, a position or both".into()),
        (Some(i), None) => {
            menu.controls.remove(i);
        }
        (at, Some(mut c)) => {
            if c.sub_menu.is_some_and(|m| m >= count) {
                return Err("sub_menu is not a menu index".into());
            }
            if let Some(i) = &c.icon {
                c.icon = Some(avatar::assets::find(s.project(), i)?);
            }
            // What the type needs (sub-parameters, labels) is filled up.
            c.set_type(c.ty);
            match at {
                Some(i) => menu.controls[i] = c,
                None => menu.controls.push(c),
            }
        }
    }
    Ok(Op::SetMenus { menus })
}

fn parameters(
    mut list: Vec<ExpressionParameter>,
    a: ParametersArgs,
) -> Result<Vec<ExpressionParameter>, String> {
    for name in a.remove {
        let i = list.iter().position(|p| p.name == name);
        list.remove(i.ok_or_else(|| format!("no parameter {name:?}"))?);
    }
    for p in a.set {
        let ty = match &p.ty {
            Some(t) => Some(
                view::TYPES
                    .iter()
                    .position(|x| x == t)
                    .ok_or_else(|| format!("no parameter type {t:?}"))? as i32,
            ),
            None => None,
        };
        let i = match list.iter().position(|x| x.name == p.name) {
            Some(i) => i,
            None => {
                list.push(ExpressionParameter {
                    name: p.name,
                    value_type: ty.ok_or("a new parameter needs a type")?,
                    default: 0.0,
                    synced: true,
                    saved: true,
                });
                list.len() - 1
            }
        };
        let x = &mut list[i];
        x.value_type = ty.unwrap_or(x.value_type);
        x.default = p.default.unwrap_or(x.default);
        x.saved = p.saved.unwrap_or(x.saved);
        x.synced = p.synced.unwrap_or(x.synced);
    }
    Ok(list)
}

/// Keeps the ID an upload reserves, and builds for it.
struct Uploading<'a> {
    session: &'a mut Session,
    folders: &'a Folders,
    optimize: Option<OptimizeFor>,
}

impl Steps for Uploading<'_> {
    fn reserved(&mut self, id: &str) -> Result<(), String> {
        self.session.set_blueprint(id)
    }

    fn build(&mut self, id: &str) -> Result<Packed, String> {
        let s = &self.session;
        let options = BuildOptions {
            blueprint_id: Some(id.to_string()),
            compression: Compression::Lzma,
            optimize: self.optimize,
        };
        let dirs = dirs(self.folders, s)?;
        bundle::build(s.project(), s.prefab(), &dirs, &options)
    }

    fn progress(&mut self, _: &str, _: f32) {}
}

fn dirs(folders: &Folders, s: &Session) -> Result<bundle::Dirs, String> {
    folders.write_shaders(s.project())?;
    Ok(bundle::Dirs {
        shaders: folders.shaders(s.project()),
        textures: folders.cache.join("bundle-textures"),
        objects: folders.cache.join("bundle-objects"),
        meshes: folders.meshes(),
        tools: ToolHost::new(folders.tools.clone(), folders.compiled_tools()),
    })
}

impl Open {
    /// The picture from a PNG file, or else rendered from `view`.
    fn thumbnail(
        &mut self,
        device: &mut Option<Device>,
        file: Option<&Path>,
        view: Option<RenderArgs>,
    ) -> Result<Option<Vec<u8>>, String> {
        if let Some(p) = file {
            let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            if !b.starts_with(b"\x89PNG") {
                return Err(format!("{}: not a PNG", p.display()));
            }
            return Ok(Some(b));
        }
        let Some(view) = view else { return Ok(None) };
        let view = RenderArgs {
            width: Some(1200),
            height: Some(900),
            ..view
        };
        let (size, px) = self.picture(device, view, &mut Vec::new())?;
        Ok(Some(png(size, &px)?))
    }

    fn change(&mut self, device: &mut Option<Device>, a: ChangeArgs) -> Reply {
        let id = self
            .session
            .blueprint()
            .ok_or("this avatar hasn't been uploaded: use upload_avatar")?
            .to_string();
        if !a.confirm {
            let mut what = Vec::new();
            if let Some(p) = a.public {
                what.push(format!("make it {}", if p { "public" } else { "private" }));
            }
            if let Some(n) = &a.name {
                what.push(format!("name it {n:?}"));
            }
            if let Some(d) = &a.description {
                what.push(format!("describe it as {d:?}"));
            }
            if a.thumbnail.is_some() || a.thumbnail_view.is_some() {
                what.push("replace its thumbnail".into());
            }
            if what.is_empty() {
                return Err("nothing to change".into());
            }
            return Err(format!(
                "Nothing was changed. For the avatar {id} on the user's VRChat account, this \
                 would {}. Ask them whether to do that, then pass confirm.",
                what.join(", ")
            ));
        }
        let changes = Changes {
            image: self.thumbnail(device, a.thumbnail.as_deref(), a.thumbnail_view)?,
            name: a.name,
            description: a.description,
            public: a.public,
        };
        let now = upload::change_live(&id, &changes)?;
        Ok(vec![text(format!(
            "Changed {} ({id}), which is {} now",
            now["name"], now["releaseStatus"]
        ))])
    }

    fn upload(&mut self, device: &mut Option<Device>, a: UploadArgs) -> Reply {
        let id = match a.new {
            true => None,
            false => self.session.blueprint().map(str::to_string),
        };
        if !a.confirm {
            let what = match &id {
                Some(id) => format!("replace the build of the avatar {id}"),
                None => format!(
                    "make a new {} avatar {:?}",
                    if a.public { "public" } else { "private" },
                    a.name
                ),
            };
            return Err(format!(
                "Nothing was uploaded. This would {what} on the user's VRChat account. Ask them \
                 whether to do that and whether they have the rights to everything in it, then \
                 pass confirm."
            ));
        }
        // An update keeps its picture unless asked.
        let view = a
            .thumbnail_view
            .or_else(|| id.is_none().then(RenderArgs::default));
        let image = self.thumbnail(device, a.thumbnail.as_deref(), view)?;
        let request = Request {
            id,
            name: a.name,
            description: a.description,
            public: a.public,
            warnings: a.content_warnings,
            image,
        };
        let mut steps = Uploading {
            session: &mut self.session,
            folders: &self.folders,
            optimize: a.optimize,
        };
        let done = upload::upload_live(&request, &mut steps)?;
        self.session.set_blueprint(&done.id)?;
        let mut out = format!(
            "{} {:?} ({}, {:.1} MB)",
            if done.new { "Uploaded" } else { "Updated" },
            done.name,
            done.id,
            done.bytes as f64 / 1e6
        );
        for w in &done.warnings {
            out.push_str(&format!("\nLeft out: {w}"));
        }
        Ok(vec![text(out)])
    }

    fn build(&self, a: &BuildArgs) -> Reply {
        let path = &a.file.path;
        writable(&a.file, "vrca")?;
        let s = &self.session;
        let dirs = dirs(&self.folders, s)?;
        let options = BuildOptions {
            blueprint_id: s.blueprint().map(str::to_string),
            optimize: a.optimize,
            ..BuildOptions::default()
        };
        let packed = bundle::save(s.project(), s.prefab(), &dirs, &options, path)?;
        let mut out = format!(
            "Wrote {} ({:.1} MB, {} objects)",
            path.display(),
            packed.bytes.len() as f64 / 1e6,
            packed.objects
        );
        for w in &packed.warnings {
            out.push_str(&format!("\nLeft out: {w}"));
        }
        Ok(vec![text(out)])
    }

    fn material(&mut self, a: &MaterialArgs) -> Reply {
        let s = &mut self.session;
        let guid = avatar::assets::find(s.project(), &a.material)?;
        let f = a.filter.to_lowercase();
        let reads = self.scene.as_ref().and_then(|x| x.material_reads(&guid));
        let mut all: Vec<_> = s
            .material_properties(&guid)?
            .into_iter()
            .filter(|p| {
                if f.is_empty() {
                    !p.hidden
                } else {
                    p.name.to_lowercase().contains(&f) || p.label.to_lowercase().contains(&f)
                }
            })
            .collect();
        // What does something first; the shader's order otherwise.
        all.sort_by_key(|p| reads.as_ref().is_some_and(|r| !r.contains(&p.name)));
        let shown = all.iter().take(a.limit.unwrap_or(80)).map(|p| {
            let (ty, value) = match p.kind {
                PropertyKind::Texture(_) => {
                    let path = p.texture.as_ref().map(|g| view::asset_path(s, g));
                    ("texture", json!(path))
                }
                PropertyKind::Color => ("color", json!(p.value)),
                PropertyKind::Vector => ("vector", json!(p.value)),
                _ => ("number", json!(p.value[0])),
            };
            let mut v = json!({ "name": p.name, "label": p.label, "type": ty, "value": value });
            if reads.as_ref().is_some_and(|r| !r.contains(&p.name)) {
                v["baked"] = json!(true);
            }
            v
        });
        let shown: Vec<Value> = shown.collect();
        json_reply(&json!({ "matching": all.len(), "shown": shown.len(), "properties": shown }))
    }

    /// Applies the avatar's tools again if it was edited since.
    fn refresh_built(
        &mut self,
        unity_tools: bool,
        remarks: &mut Vec<String>,
    ) -> Result<(), String> {
        let wanted = (self.session.revision(), unity_tools);
        if self.built_at != Some(wanted) {
            let s = &self.session;
            let (project, package, prefab) = (s.project(), s.package(), s.prefab());
            let built = if unity_tools {
                let dirs = dirs(&self.folders, s)?;
                as_built_by_tools(project, package, prefab, &dirs).map(Some)
            } else {
                as_built(project, package, prefab, Some(&self.folders.meshes()))
            };
            let built = built.map_err(|e| format!("applying the avatar's tools: {e}"))?;
            replace_built(&mut self.session, &mut self.built, built);
            self.built_at = Some(wanted);
        }
        if let Some(b) = &self.built {
            remarks.extend(b.notes.iter().map(|n| format!("Left out: {n}")));
        }
        Ok(())
    }

    /// Brings the scene up to the session's edits.
    fn sync(&mut self, device: &mut Option<Device>) -> Result<(), String> {
        let shown = shown(&mut self.built, &mut self.session);
        let changes = shown.take_changes();
        let av = shown.avatar();
        let current = self.scene.as_mut().is_some_and(|scene| {
            !changes.rebuild
                && (changes.materials.iter())
                    .filter_map(|g| Some((g, av.materials.get(g)?)))
                    .all(|(g, m)| scene.set_material(g, m))
        });
        if !current {
            // Frees the old one's GPU memory first.
            self.scene = None;
            if device.is_none() {
                *device = Some(Device::open(BackendKind::from_env(), None)?);
            }
            let device = device.as_ref().expect("opened above");
            self.scene = Some(self.folders.scene(device, av, shown.project())?);
        }
        Ok(())
    }

    fn render(&mut self, device: &mut Option<Device>, a: RenderArgs) -> Reply {
        let mut remarks = Vec::new();
        let (size, px) = self.picture(device, a, &mut remarks)?;
        let data = base64(&png(size, &px)?);
        let image = json!({ "type": "image", "mimeType": "image/png", "data": data });
        Ok(vec![image, text(remarks.join("\n"))])
    }

    /// Renders the avatar as `a` asks: size and RGBA pixels.
    fn picture(
        &mut self,
        device: &mut Option<Device>,
        a: RenderArgs,
        remarks: &mut Vec<String>,
    ) -> Result<((u32, u32), Vec<u8>), String> {
        self.refresh_built(a.unity_tools, remarks)?;
        let state = match &a.parameters {
            None => AnimState::rest(shown(&mut self.built, &mut self.session).avatar()),
            Some(values) => self.play(values, remarks)?,
        };
        let focus = match &a.focus {
            Some(f) => Some(self.find_shown(f)?),
            None => None,
        };
        self.sync(device)?;
        let av = shown(&mut self.built, &mut self.session).avatar();
        let scene = self.scene.as_mut().expect("synced");
        scene.update(av, &state);
        let (lo, hi) = match focus {
            Some(n) => framed(av, scene, &state, n),
            None => scene.bounds(),
        };
        if lo[0] > hi[0] {
            return Err("nothing is visible: every mesh is hidden".into());
        }
        let size = (
            a.width.unwrap_or(768).clamp(64, 2048),
            a.height.unwrap_or(1024).clamp(64, 2048),
        );
        let camera = frame(lo, hi, size, a.yaw, a.pitch, a.zoom.unwrap_or(1.0));
        let light = Lighting {
            shadows: Some(Shadows::default()),
            ..Lighting::default()
        };
        scene.background = [0.05, 0.05, 0.06, 1.0];
        let px = scene.render(&camera, &light, 1.0, size);
        let mb = scene.memory.textures as f64 / f64::from(1 << 20);
        remarks.push(format!("Texture memory: {mb:.0} MB"));
        remarks.extend(scene.warnings.iter().take(10).cloned());
        Ok((size, px))
    }

    /// An object by its address in the prefab, or in the avatar the tools made of it.
    fn find_shown(&mut self, address: &str) -> Result<usize, String> {
        let edited = self.session.find_object(address);
        let id = edited.map(|n| self.session.avatar().nodes[n].game_object_id);
        let shown = shown(&mut self.built, &mut self.session);
        match id {
            Ok(id) => (shown.avatar().nodes.iter())
                .position(|n| n.game_object_id == id)
                .ok_or_else(|| format!("{address} is not in the built avatar")),
            Err(e) => shown.find_object(address).map_err(|_| e),
        }
    }

    /// The avatar's look after its animators ran on these parameter values.
    fn play(
        &mut self,
        values: &Map<String, Value>,
        remarks: &mut Vec<String>,
    ) -> Result<AnimState, String> {
        let s = shown(&mut self.built, &mut self.session);
        let descriptor = s
            .descriptor()
            .ok_or("the avatar has no VRC Avatar Descriptor")?;
        let mut project = Project::clone(s.project());
        let mut player = Player::load(
            &mut project,
            s.avatar(),
            descriptor,
            s.parameters(),
            &mut self.clips,
        );
        remarks.append(&mut player.warnings);
        for (k, v) in values {
            if !s.parameters().iter().any(|p| p.name == *k) {
                remarks.push(format!("{k} is not one of the avatar's parameters"));
            }
            let v = match v {
                Value::Bool(b) => f32::from(u8::from(*b)),
                v => v.as_f64().ok_or_else(|| format!("{k}: not a number"))? as f32,
            };
            player.set(k, v);
        }
        let mut state = AnimState::rest(s.avatar());
        for _ in 0..90 {
            state = player
                .step(s.avatar(), 1.0 / 30.0)
                .expect("just loaded for this avatar");
        }
        let missing: BTreeSet<String> = state
            .materials
            .iter()
            .flatten()
            .flatten()
            .filter(|g| !s.avatar().materials.contains_key(*g))
            .cloned()
            .collect();
        if !missing.is_empty() {
            s.add_materials(missing.into_iter().collect());
            self.scene = None;
        }
        Ok(state)
    }
}

/// The avatar renders show: with its tools applied, if it has any.
fn shown<'a>(built: &'a mut Option<Built>, session: &'a mut Session) -> &'a mut Session {
    match built {
        Some(b) => &mut b.session,
        None => session,
    }
}

/// World bounds of the meshes on or below an object; around its origin when it has none.
fn framed(
    av: &import::avatar::Avatar,
    scene: &Scene,
    state: &AnimState,
    n: usize,
) -> ([f32; 3], [f32; 3]) {
    let below = |m: usize| std::iter::successors(Some(m), |&m| av.nodes[m].parent).any(|m| m == n);
    let mut out = ([f32::MAX; 3], [f32::MIN; 3]);
    for (r, lo, hi) in scene.renderer_bounds() {
        if below(av.renderers[r].node) {
            for k in 0..3 {
                out.0[k] = out.0[k].min(lo[k]);
                out.1[k] = out.1[k].max(hi[k]);
            }
        }
    }
    if out.0[0] > out.1[0] {
        let m = state.pose.world_matrices(av)[n];
        let at = [m[0][3], m[1][3], m[2][3]];
        return (at.map(|x| x - 0.15), at.map(|x| x + 0.15));
    }
    out
}

fn frame(lo: [f32; 3], hi: [f32; 3], size: (u32, u32), yaw: f32, pitch: f32, zoom: f32) -> Camera {
    let fov = 30.0f32;
    let target: [f32; 3] = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let height = (hi[1] - lo[1]).max(0.05);
    let width = (hi[0] - lo[0]).max(hi[2] - lo[2]);
    let fit = height.max(width * size.1 as f32 / size.0 as f32);
    let distance = fit * 0.55 / (fov.to_radians() / 2.0).tan() / zoom.clamp(0.05, 50.0);
    // The avatar faces +Z: its front is seen looking along −Z.
    let (yaw, pitch) = (180.0 + yaw, pitch.clamp(-89.0, 89.0));
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    let forward = [sy * cp, -sp, cy * cp];
    Camera {
        position: std::array::from_fn(|k| target[k] - forward[k] * distance),
        rotation: euler_deg([pitch, yaw, 0.0]),
        fov_y: fov,
        near: (distance * 0.01).clamp(0.001, 0.05),
        far: 100.0,
        depth_texture: false,
    }
}

fn png((w, h): (u32, u32), rgba: &[u8]) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&rgb))
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (0..3).fold(0u32, |n, i| (n << 8) | u32::from(*c.get(i).unwrap_or(&0)));
        for i in 0..4 {
            if i <= c.len() {
                out.push(DIGITS[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn merges_parameters() {
        let have = vec![ExpressionParameter {
            name: "Hat".into(),
            value_type: 2,
            default: 1.0,
            synced: true,
            saved: false,
        }];
        let a = |v| serde_json::from_value::<ParametersArgs>(v).unwrap();
        let set = json!([{ "name": "Hat", "synced": false }, { "name": "Hue", "type": "float" }]);
        let out = parameters(have.clone(), a(json!({ "set": set }))).unwrap();
        assert_eq!(
            (out[0].default, out[0].synced, out[0].saved),
            (1.0, false, false)
        );
        assert_eq!((out[1].value_type, out[1].synced), (1, true));
        assert!(parameters(have.clone(), a(json!({ "set": [{ "name": "New" }] }))).is_err());
        assert!(parameters(have.clone(), a(json!({ "remove": ["New"] }))).is_err());
        let none = parameters(have, a(json!({ "remove": ["Hat"] }))).unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn asks_for_an_avatar_first() {
        let e = Server::default().call("undo", json!({})).unwrap_err();
        assert!(e.contains("open_project"));
    }

    #[test]
    fn ids_survive_javascript() {
        let id = 8_123_456_789_012_345_678i64;
        let mut v = json!({ "component": id, "fields": { "list": [{ "component": id }] } });
        view::ids_to_text(&mut v);
        assert_eq!(v["fields"]["list"][0]["component"], id.to_string());
        view::ids_to_numbers(&mut v);
        assert_eq!(v["component"], id);
    }
}
