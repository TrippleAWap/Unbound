//! Prepares an opened avatar's upload in the background, at low priority: encodes its textures
//! (BC7 takes seconds per large texture) and builds its shaders (locked Poiyomi takes FXC
//! minutes each) into the caches the bundle build reads, so the build itself is quick.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use import::pack_source::{ShaderDirs, ShaderJob, TextureJob, build_shader_job, build_texture_job};

pub enum Msg {
    /// Started item `index` (0-based; textures first, then shaders).
    Started(usize),
    /// An item that won't build (the bundle will leave it out).
    Failed(String),
    /// Everything done.
    Done(Duration),
}

/// What to prepare.
pub struct Jobs {
    pub textures: Vec<TextureJob>,
    pub texture_cache: PathBuf,
    pub shaders: Vec<ShaderJob>,
    pub shader_dirs: ShaderDirs,
}

enum Item<'a> {
    Texture(&'a TextureJob),
    Shader(&'a ShaderJob),
}

/// A running prebuild. Dropping it stops it after the item in progress.
pub struct Prebuild {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// Index of the item being built.
    pub current: usize,
}

pub fn spawn(jobs: Jobs, ctx: egui::Context) -> Prebuild {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let total = jobs.textures.len() + jobs.shaders.len();
    std::thread::Builder::new()
        .name("prebuild".into())
        .spawn(move || {
            crate::project::lower_priority();
            let t0 = Instant::now();
            let items = jobs
                .textures
                .iter()
                .map(Item::Texture)
                .chain(jobs.shaders.iter().map(Item::Shader));
            for (i, item) in items.enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(Msg::Started(i));
                ctx.request_repaint();
                let r = match item {
                    Item::Texture(j) => build_texture_job(j, &jobs.texture_cache),
                    Item::Shader(j) => build_shader_job(&jobs.shader_dirs, j).map(|_| ()),
                };
                if let Err(e) = r {
                    let _ = tx.send(Msg::Failed(e));
                }
            }
            let _ = tx.send(Msg::Done(t0.elapsed()));
            ctx.request_repaint();
        })
        .expect("spawn prebuild thread");
    Prebuild {
        rx,
        cancel,
        total,
        current: 0,
    }
}

impl Prebuild {
    /// Messages since the last poll; `None` once the thread has ended.
    pub fn poll(&mut self) -> Option<Vec<Msg>> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(m) => {
                    if let Msg::Started(i) = m {
                        self.current = i;
                    }
                    out.push(m);
                }
                Err(TryRecvError::Empty) => return Some(out),
                Err(TryRecvError::Disconnected) => return (!out.is_empty()).then_some(out),
            }
        }
    }
}

impl Drop for Prebuild {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
