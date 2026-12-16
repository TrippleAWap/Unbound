//! Builds an opened avatar's shaders for upload in the background, at low priority, into the
//! variant cache the bundle build reads: locked Poiyomi takes FXC minutes per shader, so this
//! runs while the creator works and the build itself then takes seconds.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use import::pack_source::{ShaderDirs, ShaderJob, build_shader_job};

pub enum Msg {
    /// Started shader `index` (0-based) of the jobs.
    Started(usize),
    /// A shader that won't build (the bundle will leave it out).
    Failed(String),
    /// Every shader done.
    Done(Duration),
}

/// A running prebuild. Dropping it stops it after the shader in progress.
pub struct Prebuild {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// Index of the shader being built.
    pub current: usize,
}

pub fn spawn(jobs: Vec<ShaderJob>, dirs: ShaderDirs, ctx: egui::Context) -> Prebuild {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let total = jobs.len();
    std::thread::Builder::new()
        .name("prebuild shaders".into())
        .spawn(move || {
            crate::project::lower_priority();
            let t0 = Instant::now();
            for (i, job) in jobs.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let _ = tx.send(Msg::Started(i));
                ctx.request_repaint();
                if let Err(e) = build_shader_job(&dirs, job) {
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
