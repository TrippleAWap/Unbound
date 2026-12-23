//! Builds the opened avatar's bundle (`.vrca`), edits included, on a background thread at low
//! priority, through the same shader variant cache as the preview and [`crate::prebuild`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use avatar::ToolHost;
use avatar::bundle::{Dirs, save};
use import::project::Project;
use renderer::preview::Folders;

/// A finished bundle.
pub struct Built {
    pub path: PathBuf,
    pub bytes: usize,
    pub objects: usize,
    /// What the bundle leaves out and why.
    pub warnings: Vec<String>,
    pub time: Duration,
}

pub enum Msg {
    Status(String),
    Done(Result<Built, String>),
}

/// A bundle build in progress.
pub struct BundleBuild {
    rx: Receiver<Msg>,
    pub status: String,
    pub started: Instant,
}

/// What to build: the package, its avatar prefab, and where.
pub struct Job {
    /// The opened package as edited so far.
    pub project: Arc<Project>,
    pub prefab: String,
    pub folders: Folders,
    /// The avatar ID it carries, when not the prefab's own.
    pub blueprint: Option<String>,
    pub out: PathBuf,
}

pub fn spawn(job: Job, ctx: egui::Context) -> BundleBuild {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("build bundle".into())
        .spawn(move || {
            crate::project::lower_priority();
            let status = |s: &str| {
                let _ = tx.send(Msg::Status(s.into()));
                ctx.request_repaint();
            };
            let r = build(&job, &status);
            let _ = tx.send(Msg::Done(r));
            ctx.request_repaint();
        })
        .expect("spawn bundle thread");
    BundleBuild {
        rx,
        status: "Starting".into(),
        started: Instant::now(),
    }
}

/// Writes the package's shader sources, and says where a build finds things.
pub fn dirs(folders: &Folders, project: &Project) -> Result<Dirs, String> {
    folders.write_shaders(project)?;
    Ok(Dirs {
        shaders: folders.shaders(project),
        textures: folders.cache.join(TEXTURES),
        objects: folders.cache.join("bundle-objects"),
        meshes: folders.meshes(),
        tools: ToolHost::new(folders.tools.clone(), folders.compiled_tools()),
    })
}

fn build(job: &Job, status: &dyn Fn(&str)) -> Result<Built, String> {
    let t0 = Instant::now();
    status("Building textures, shaders and objects");
    let dirs = dirs(&job.folders, &job.project)?;
    let id = job.blueprint.as_deref();
    let packed = save(&job.project, &job.prefab, &dirs, id, &job.out)?;
    Ok(Built {
        path: job.out.clone(),
        bytes: packed.bytes.len(),
        objects: packed.objects,
        warnings: packed.warnings,
        time: t0.elapsed(),
    })
}

/// Encoded textures for bundles, in the cache folder (not the preview's, which are encoded
/// differently).
pub const TEXTURES: &str = "bundle-textures";

impl BundleBuild {
    /// The result once the build has ended.
    pub fn poll(&mut self) -> Option<Result<Built, String>> {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Status(s)) => self.status = s,
                Ok(Msg::Done(r)) => return Some(r),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err("the bundle build stopped unexpectedly".into()));
                }
            }
        }
    }
}
