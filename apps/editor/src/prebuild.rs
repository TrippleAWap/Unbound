//! Prepares an opened avatar's upload in the background, at low priority: encodes its textures
//! (BC7 takes seconds per large texture) and builds its shaders (locked Poiyomi takes FXC
//! minutes each) into the caches the bundle build reads, so the build itself is quick.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use builder::work;
use import::pack_source::{ShaderDirs, ShaderJob, TextureJob, build_shader_job, build_texture_job};

/// Items built at a time: most have stretches that use one core. Their heavy parts share the
/// threads of [`work::threads`].
const SIDE_BY_SIDE: usize = 4;

pub enum Msg {
    /// Started another item; so many were by now.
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

/// A running prebuild. Dropping it stops it after the textures and shader variants in progress.
pub struct Prebuild {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// Items started so far.
    pub started: usize,
}

pub fn spawn(jobs: Jobs, ctx: egui::Context) -> Prebuild {
    let (tx, rx) = channel();
    let cancel = jobs.shader_dirs.stop.clone();
    let stop = cancel.clone();
    let total = jobs.textures.len() + jobs.shaders.len();
    std::thread::Builder::new()
        .name("prebuild".into())
        .spawn(move || {
            crate::project::lower_priority();
            let t0 = Instant::now();
            let textures = jobs.textures.iter().map(Item::Texture);
            let shaders = jobs.shaders.iter().map(Item::Shader);
            let items: Vec<Item<'_>> = textures.chain(shaders).collect();
            let started = AtomicUsize::new(0);
            work::map_on(SIDE_BY_SIDE, &items, |item| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(Msg::Started(started.fetch_add(1, Ordering::Relaxed) + 1));
                ctx.request_repaint();
                let r = match item {
                    Item::Texture(j) => build_texture_job(j, &jobs.texture_cache),
                    Item::Shader(j) => build_shader_job(&jobs.shader_dirs, j).map(|_| ()),
                };
                if let Err(e) = r {
                    let _ = tx.send(Msg::Failed(e));
                }
            });
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(Msg::Done(t0.elapsed()));
            ctx.request_repaint();
        })
        .expect("spawn prebuild thread");
    Prebuild {
        rx,
        cancel,
        total,
        started: 0,
    }
}

impl Prebuild {
    /// Messages since the last poll; `None` once the thread has ended.
    pub fn poll(&mut self) -> Option<Vec<Msg>> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(m) => {
                    if let Msg::Started(n) = m {
                        self.started = self.started.max(n);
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
