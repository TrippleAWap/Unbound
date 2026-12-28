//! Uploads the opened avatar to VRChat, edits included, on a background thread at low priority.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Instant;

use avatar::bundle::{BuildOptions, Compression, Packed};
use avatar::tools::OptimizeFor;
use avatar::upload::{Request, Steps, Uploaded, upload_live};
use import::project::Project;
use renderer::preview::Folders;

pub enum Msg {
    Status(String, f32),
    /// The ID a new avatar got; see [`Steps::reserved`].
    Reserved(String),
    Done(Result<Uploaded, String>),
}

/// An upload in progress.
pub struct Upload {
    rx: Receiver<Msg>,
    pub status: String,
    /// How much of the transfer is done, 0 to 1.
    pub done: f32,
    pub started: Instant,
    /// The window was asked to close; the next time it does.
    pub leaving: bool,
}

/// The avatar to build and where it goes.
pub struct Job {
    /// The opened package as edited so far.
    pub project: Arc<Project>,
    pub prefab: String,
    pub folders: Folders,
    pub request: Request,
    /// See [`BuildOptions::optimize`].
    pub optimize: Option<OptimizeFor>,
}

struct Running<'a> {
    job: &'a Job,
    tx: &'a Sender<Msg>,
    ctx: &'a egui::Context,
}

impl Running<'_> {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ctx.request_repaint();
    }
}

impl Steps for Running<'_> {
    fn reserved(&mut self, id: &str) -> Result<(), String> {
        self.send(Msg::Reserved(id.into()));
        Ok(())
    }

    fn build(&mut self, id: &str) -> Result<Packed, String> {
        let options = BuildOptions {
            blueprint_id: Some(id.into()),
            compression: Compression::Lzma,
            optimize: self.job.optimize,
        };
        let dirs = crate::bundle::dirs(&self.job.folders, &self.job.project)?;
        avatar::bundle::build(&self.job.project, &self.job.prefab, &dirs, &options)
    }

    fn progress(&mut self, status: &str, done: f32) {
        self.send(Msg::Status(status.into(), done));
    }
}

pub fn spawn(job: Job, ctx: egui::Context) -> Upload {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("upload avatar".into())
        .spawn(move || {
            crate::project::lower_priority();
            let mut steps = Running {
                job: &job,
                tx: &tx,
                ctx: &ctx,
            };
            let r = upload_live(&job.request, &mut steps);
            steps.send(Msg::Done(r));
        })
        .expect("spawn upload thread");
    Upload {
        rx,
        status: "Starting".into(),
        done: 0.0,
        started: Instant::now(),
        leaving: false,
    }
}

impl Upload {
    /// What needs handling since the last call; statuses are kept here.
    pub fn poll(&mut self) -> Option<Msg> {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Status(s, done)) => (self.status, self.done) = (s, done),
                Ok(m) => return Some(m),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Msg::Done(Err("it stopped unexpectedly".into())));
                }
            }
        }
    }
}
