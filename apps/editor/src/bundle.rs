//! Builds the opened avatar's bundle (`.vrca`) on a background thread at low priority: copies
//! the package the UI read (packing converts objects, which changes the copy's file-index
//! table) and packs the prefab with
//! [`builder::pack`], building shaders through the same variant cache as the preview and
//! [`crate::prebuild`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use builder::pack::{PackOptions, pack};
use import::pack_source::{PackageSource, ShaderDirs};
use import::project::Project;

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
    /// The opened package.
    pub project: Arc<Project>,
    pub prefab: String,
    pub shaders: ShaderDirs,
    pub texture_cache: PathBuf,
    pub object_cache: PathBuf,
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

fn build(job: &Job, status: &dyn Fn(&str)) -> Result<Built, String> {
    let t0 = Instant::now();
    status("Copying the package");
    let mut project = Project::clone(&job.project);
    let trees = project.trees().clone();
    status("Building textures, shaders and objects");
    let mut source = PackageSource::new(&mut project)
        .with_shaders(job.shaders.clone())?
        .with_texture_cache(&job.texture_cache)
        .with_object_cache(&job.object_cache);
    let (guid, root) = source.prefab_root(&job.prefab)?;
    // The prefab's own blueprint ID; the upload step will set the one it reserves.
    let packed = pack(&trees, &mut source, (&guid, root), &PackOptions::default())?;
    status("Saving");
    std::fs::write(&job.out, &packed.bytes).map_err(|e| format!("{}: {e}", job.out.display()))?;
    Ok(Built {
        path: job.out.clone(),
        bytes: packed.bytes.len(),
        objects: packed.objects,
        warnings: packed.warnings,
        time: t0.elapsed(),
    })
}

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
