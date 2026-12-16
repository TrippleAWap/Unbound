//! Opening an avatar package on a background thread: read the package, import the avatar,
//! compile its shaders and upload it to the GPU, reporting progress to the UI.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use import::avatar::Avatar;
use import::controller::{
    Controller, Descriptor, ExpressionParameter, descriptor, expression_parameters,
};
use import::menu::{MenuTree, expressions_menu};
use import::pack_source::{ShaderDirs, ShaderJob, TextureJob, shader_jobs, texture_jobs};
use import::project::Project;
use renderer::animate::AnimState;
use renderer::animator::layer_type_name;
use renderer::assets::ShaderFiles;
use renderer::backend::Device;
use renderer::scene::{Scene, SceneOptions};
use renderer::shaders::ShaderCompiler;
use shader_compiler::unity::Environment;

/// A playable layer of the avatar descriptor.
pub struct LayerInfo {
    pub kind: &'static str,
    /// Controller name and its layer and state counts; `None` = VRChat's default controller.
    pub controller: Option<(String, usize, usize)>,
}

/// Counts shown in the status bar and the build page.
#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub triangles: usize,
    pub skinned_meshes: usize,
    pub material_slots: usize,
    pub bones: usize,
}

/// An opened avatar.
pub struct Loaded {
    pub path: PathBuf,
    /// The package's file name without extension.
    pub name: String,
    /// The avatar prefab shown.
    pub prefab: String,
    /// Every avatar prefab (with a VRCAvatarDescriptor) in the package.
    pub prefabs: Vec<String>,
    /// The package as read; a bundle build works on its own copy.
    pub project: Arc<Project>,
    pub avatar: Avatar,
    pub scene: Scene,
    pub descriptor: Option<Descriptor>,
    pub parameters: Vec<ExpressionParameter>,
    /// The action (Expressions) menu; an empty root when the avatar has none.
    pub menu: MenuTree,
    pub layers: Vec<LayerInfo>,
    pub stats: Stats,
    pub load_time: Duration,
    /// The package shaders a bundle of this avatar builds, for [`crate::prebuild`].
    pub shader_jobs: Vec<ShaderJob>,
    /// The textures it encodes (BC7/DXT for PC), likewise.
    pub texture_jobs: Vec<TextureJob>,
    /// Encoded textures for bundles (not the preview's, which are encoded differently).
    pub texture_cache: PathBuf,
    /// Converted large YAML objects (meshes) for bundles.
    pub object_cache: PathBuf,
    /// Where they build from: the preview's sources and its variant cache, which a pack uses
    /// too.
    pub shader_dirs: ShaderDirs,
}

pub enum Msg {
    Status(String),
    Done(Result<Box<Loaded>, String>),
}

/// Where the loader finds Unity's shader includes and keeps its caches.
pub struct Paths {
    pub builtin_shaders: PathBuf,
    pub cache: PathBuf,
}

/// Starts opening `path` (its first avatar prefab unless `prefab` names one).
pub fn spawn(
    path: PathBuf,
    prefab: Option<String>,
    device: Device,
    paths: Paths,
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
            let r = load(&path, prefab, &device, &paths, &status).map(Box::new);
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
    paths: &Paths,
    status: &dyn Fn(&str),
) -> Result<Loaded, String> {
    let t0 = Instant::now();
    status("Reading package");
    let mut project = Project::open_unitypackage(path)?;
    let mut all: Vec<(String, String)> = project
        .assets
        .iter()
        .filter(|(_, a)| a.path.ends_with(".prefab"))
        .map(|(g, a)| (a.path.clone(), g.clone()))
        .collect();
    all.sort();
    let prefabs: Vec<String> = all
        .iter()
        .filter(|(_, g)| matches!(descriptor(&project, g), Ok(Some(_))))
        .map(|(p, _)| p.clone())
        .collect();
    let prefab = match prefab {
        Some(p) => p,
        None => prefabs
            .first()
            .cloned()
            .ok_or("no avatar in this package (no prefab has a VRC Avatar Descriptor)")?,
    };

    status("Importing the avatar");
    let avatar =
        import::avatar::load_cached(&mut project, &prefab, Some(&paths.cache.join("meshes")))?;
    let guid = project
        .guid_of(&prefab)
        .ok_or("prefab not in package")?
        .to_string();
    let descriptor = descriptor(&project, &guid)?;
    let parameters = descriptor
        .as_ref()
        .and_then(|d| d.expression_parameters.as_ref())
        .and_then(|g| expression_parameters(&project, g).ok())
        .unwrap_or_default();
    let menu = match descriptor
        .as_ref()
        .and_then(|d| d.expressions_menu.as_ref())
    {
        Some(g) => expressions_menu(&project, g).unwrap_or_else(|e| {
            let mut t = MenuTree::empty();
            t.warnings.push(format!("expressions menu: {e}"));
            t
        }),
        None => MenuTree::empty(),
    };
    let layers = descriptor
        .iter()
        .flat_map(|d| &d.layers)
        .map(|l| LayerInfo {
            kind: layer_type_name(l.ty),
            controller: l
                .controller
                .as_ref()
                .and_then(|g| Controller::load(&project, g).ok())
                .map(|c| (c.name.clone(), c.layers.len(), c.states.len())),
        })
        .collect();

    status("Compiling shaders (the first open of an avatar can take a few minutes)");
    let builtin = &paths.builtin_shaders;
    std::fs::create_dir_all(&paths.cache).map_err(|e| format!("{}: {e}", paths.cache.display()))?;
    let mut files = ShaderFiles::new(&project, &paths.cache.join("renderer-project"), builtin)?;
    let compiler = ShaderCompiler {
        env: Environment {
            cg_includes: builtin.join("CGIncludes"),
            project_root: Some(files.project_root.clone()),
            linear: true,
        },
        cache_dir: paths.cache.join("shader-cache"),
    };
    let mut scene = Scene::new(
        device,
        &avatar,
        &project,
        &mut files,
        &compiler,
        &SceneOptions {
            // A quarter to an eighth of the GPU memory, as Unity's default PC import.
            compress_textures: true,
            texture_cache: Some(paths.cache.join("textures")),
            ..SceneOptions::default()
        },
    )?;
    status("Uploading");
    scene.update(&avatar, &AnimState::rest(&avatar));
    let shader_jobs = shader_jobs(
        &project,
        avatar
            .materials
            .values()
            .filter_map(|m| Some((m.shader.as_deref()?, m.material.valid_keywords.as_slice()))),
    );
    let texture_jobs = texture_jobs(
        &project,
        avatar
            .materials
            .values()
            .flat_map(|m| m.textures.values().map(String::as_str)),
    );
    let shader_dirs = ShaderDirs {
        project_root: files.project_root.clone(),
        cg_includes: compiler.env.cg_includes.clone(),
        // `ShaderCompiler` keeps its per-variant cache here.
        cache_dir: Some(compiler.cache_dir.join("variants")),
    };

    let stats = stats(&avatar);
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Loaded {
        path: path.to_path_buf(),
        name,
        prefab,
        prefabs,
        project: Arc::new(project),
        avatar,
        scene,
        descriptor,
        parameters,
        menu,
        layers,
        stats,
        load_time: t0.elapsed(),
        shader_jobs,
        shader_dirs,
        texture_jobs,
        texture_cache: paths.cache.join("bundle-textures"),
        object_cache: paths.cache.join("bundle-objects"),
    })
}

fn stats(av: &Avatar) -> Stats {
    let mut s = Stats::default();
    let mut bones: BTreeSet<usize> = BTreeSet::new();
    // VRChat counts disabled objects too.
    for r in &av.renderers {
        s.skinned_meshes += 1;
        s.material_slots += r.materials.len();
        if let Some(m) = r.mesh.as_ref().and_then(|(g, _)| av.meshes.get(g)) {
            s.triangles += m.indices.len() / 3;
        }
        bones.extend(r.bones.iter().flatten());
    }
    s.bones = bones.len();
    s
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
