//! Watching the recipe file for edits another program saved.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Notices when a file changes, to pick up edits an MCP client saved.
pub struct Watch(Arc<AtomicBool>);

impl Watch {
    pub fn new(path: &Path, ctx: egui::Context) -> Watch {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = Arc::downgrade(&changed);
        let path = path.to_path_buf();
        let stamp = move || {
            let m = std::fs::metadata(&path).ok()?;
            Some((m.modified().ok()?, m.len()))
        };
        std::thread::Builder::new()
            .name("watch recipe".into())
            .spawn(move || {
                let mut last = stamp();
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    // The avatar was closed.
                    let Some(flag) = flag.upgrade() else { return };
                    let now = stamp();
                    if now != last {
                        last = now;
                        flag.store(true, Ordering::Release);
                        ctx.request_repaint();
                    }
                }
            })
            .expect("spawn watch thread");
        Watch(changed)
    }

    /// Whether it changed since the last call.
    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}
