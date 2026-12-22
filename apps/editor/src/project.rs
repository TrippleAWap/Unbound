//! Opening an avatar package on a background thread: read the package, import the avatar,
//! compile its shaders and upload it to the GPU, reporting progress to the UI.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use avatar::Session;
use avatar::perf::{self, Stat};
use import::avatar::Avatar;
use import::controller::Controller;
use import::pack_source::{ShaderJob, TextureJob, shader_jobs, texture_jobs};
use import::project::Project;
use renderer::animator::layer_type_name;
use renderer::backend::Device;
use renderer::preview::Folders;
use renderer::scene::Scene;

use crate::live::Live;
use crate::watch::Watch;

/// A playable layer of the avatar descriptor.
pub struct LayerInfo {
    pub kind: &'static str,
    /// Controller name and its layer and state counts; `None` = VRChat's default controller.
    pub controller: Option<(String, usize, usize)>,
}

/// An opened avatar.
pub struct Loaded {
    /// The package with its edits.
    pub session: Session,
    /// The package's file name without extension.
    pub name: String,
    /// Every avatar prefab (with a VRCAvatarDescriptor) in the package.
    pub prefabs: Vec<String>,
    pub scene: Scene,
    /// Keeps `scene` in step with `session`.
    pub live: Live,
    /// Tells when someone else saves edits.
    pub watch: Watch,
    /// See [`Self::layers`], with the session revision they were read at.
    layers: Option<(u64, Vec<LayerInfo>)>,
    /// Performance stats, and the session revision they were counted at.
    pub stats: Vec<Stat>,
    counted: u64,
    pub load_time: Duration,
    /// Saved edits that could not be replayed.
    pub problems: Vec<String>,
    /// The package shaders a bundle of this avatar builds, for [`crate::prebuild`].
    pub shader_jobs: Vec<ShaderJob>,
    /// The textures it encodes (BC7/DXT for PC), likewise.
    pub texture_jobs: Vec<TextureJob>,
    pub folders: Folders,
}

pub enum Msg {
    Status(String),
    Done(Result<Box<Loaded>, String>),
}

/// Starts opening `path` (its first avatar prefab unless `prefab` names one).
pub fn spawn(
    path: PathBuf,
    prefab: Option<String>,
    device: Device,
    folders: Folders,
    ctx: egui::Context,
) -> Receiver<Msg> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("open avatar".into())
        .spawn(move || {
            lower_priority();
            let status = |s: &str| {
                let _ = tx.send(Msg::Status(s.into()));
                ctx.request_repaint();
            };
            let r = load(&path, prefab, &device, folders, &ctx, &status).map(Box::new);
            let _ = tx.send(Msg::Done(r));
            ctx.request_repaint();
        })
        .expect("spawn loader thread");
    rx
}

/// Keeps the UI (and the rest of the PC) responsive while shaders compile (PLAN §8).
pub fn lower_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: changes only this thread's own priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn load(
    path: &Path,
    prefab: Option<String>,
    device: &Device,
    folders: Folders,
    ctx: &egui::Context,
    status: &dyn Fn(&str),
) -> Result<Loaded, String> {
    let t0 = Instant::now();
    status("Reading package");
    let project = Project::open_unitypackage(path)?;
    let prefabs = avatar::avatar_prefabs(&project);
    let prefab = match prefab {
        Some(p) => p,
        None => prefabs
            .first()
            .cloned()
            .ok_or("no avatar in this package (no prefab has a VRC Avatar Descriptor)")?,
    };

    status("Importing the avatar");
    let mut session = Session::new(project, path, &prefab, Some(&folders.meshes()))?;
    let watch = Watch::new(&session.recipe_path(), ctx.clone());
    // A recipe that can't be read must not keep the avatar from opening.
    let problems = session.load_recipe().unwrap_or_else(|e| vec![e]);

    status("Compiling shaders (the first open of an avatar can take a few minutes)");
    let avatar = session.avatar();
    let scene = folders.scene(device, avatar, session.project())?;
    let shader_jobs = shader_jobs(
        session.project(),
        avatar
            .materials
            .values()
            .filter_map(|m| Some((m.shader.as_deref()?, m.material.valid_keywords.as_slice()))),
    );
    let texture_jobs = texture_jobs(
        session.project(),
        avatar
            .materials
            .values()
            .flat_map(|m| m.textures.values().map(String::as_str)),
    );
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Loaded {
        name,
        prefabs,
        live: Live::new(avatar),
        watch,
        layers: None,
        stats: perf::stats(&session),
        counted: session.revision(),
        session,
        scene,
        load_time: t0.elapsed(),
        problems,
        shader_jobs,
        texture_jobs,
        folders,
    })
}

fn layers(s: &Session) -> Vec<LayerInfo> {
    s.descriptor()
        .iter()
        .flat_map(|d| &d.layers)
        .map(|l| LayerInfo {
            kind: layer_type_name(l.ty),
            controller: l
                .controller
                .as_ref()
                .and_then(|g| Controller::load(s.project(), g).ok())
                .map(|c| (c.name.clone(), c.layers.len(), c.states.len())),
        })
        .collect()
}

impl Loaded {
    pub fn avatar(&self) -> &Avatar {
        self.session.avatar()
    }

    /// Counts the stats again after an edit.
    pub fn recount(&mut self) {
        if self.counted != self.session.revision() {
            self.counted = self.session.revision();
            self.stats = perf::stats(&self.session);
        }
    }

    /// The playable layers; reading their controllers takes a moment, so only when asked.
    pub fn layers(&mut self) -> &[LayerInfo] {
        let revision = self.session.revision();
        if self.layers.as_ref().is_none_or(|(r, _)| *r != revision) {
            self.layers = Some((revision, layers(&self.session)));
        }
        &self.layers.as_ref().expect("just read").1
    }

    pub fn stat(&self, name: &str) -> usize {
        let s = self.stats.iter().find(|s| s.name == name);
        s.map_or(0, |s| s.value)
    }
}

/// Triangles of a node's renderer, if it has one.
pub fn node_triangles(av: &Avatar, node: usize) -> Option<usize> {
    av.renderers
        .iter()
        .find(|r| r.node == node)
        .and_then(|r| r.mesh.as_ref())
        .and_then(|(g, _)| av.meshes.get(g))
        .map(|m| m.indices.len() / 3)
}
