//! Unbound: the avatar editor (PLAN Phase 4). egui on wgpu, on the preview renderer's own
//! D3D12 device, in an undecorated window with the title bar drawn by the editor
//! (design: `docs/design/editor-mockups/A-final`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("unbound: the editor runs on Windows only for now (D3D12 preview, PLAN §1)");
}

/// Windows' own is slow when many threads take and free memory at once, as they do here.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(windows)]
mod account;
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod bundle;
#[cfg(windows)]
mod dialog;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod download;
#[cfg(windows)]
mod gizmo;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod installed;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod painter;
#[cfg(windows)]
mod prebuild;
#[cfg(windows)]
mod project;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod unity_shaders;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod upload;
#[cfg(windows)]
mod viewport;
#[cfg(windows)]
mod watch;

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("unbound: {e}");
        std::process::exit(1);
    }
}
