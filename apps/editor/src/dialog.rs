//! Windows' own file dialogs (IFileOpenDialog, IFileSaveDialog), owned by the editor window.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, w};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Asks for a `.unitypackage` or a model file to open.
pub fn open_package(owner: &Window) -> Option<PathBuf> {
    let spec = [
        COMDLG_FILTERSPEC {
            pszName: w!("Avatars (*.unitypackage, *.vrm, *.fbx, *.glb, *.gltf, *.pmx)"),
            pszSpec: w!("*.unitypackage;*.vrm;*.fbx;*.glb;*.gltf;*.pmx"),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("All files"),
            pszSpec: w!("*.*"),
        },
    ];
    show(owner, Some(&spec))
}

/// Asks for a folder.
pub fn pick_folder(owner: &Window) -> Option<PathBuf> {
    show(owner, None)
}

/// Asks for a PNG.
pub fn open_png(owner: &Window) -> Option<PathBuf> {
    let spec = COMDLG_FILTERSPEC {
        pszName: w!("PNG picture (*.png)"),
        pszSpec: w!("*.png"),
    };
    show(owner, Some(&[spec]))
}

/// Asks where to save an avatar bundle, suggesting `name`.vrca.
pub fn save_vrca(owner: &Window, name: &str) -> Option<PathBuf> {
    let spec = COMDLG_FILTERSPEC {
        pszName: w!("VRChat avatar bundle (*.vrca)"),
        pszSpec: w!("*.vrca"),
    };
    save(owner, name, "vrca", spec)
}

/// Asks where to export the avatar for Unity, suggesting `name`.unitypackage.
pub fn save_package(owner: &Window, name: &str) -> Option<PathBuf> {
    let spec = COMDLG_FILTERSPEC {
        pszName: w!("Unity package (*.unitypackage)"),
        pszSpec: w!("*.unitypackage"),
    };
    save(owner, name, "unitypackage", spec)
}

fn save(owner: &Window, name: &str, ext: &str, spec: COMDLG_FILTERSPEC) -> Option<PathBuf> {
    // SAFETY: as in `show`.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        d.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)
            .ok()?;
        d.SetFileTypes(&[spec]).ok()?;
        d.SetDefaultExtension(&HSTRING::from(ext)).ok()?;
        d.SetFileName(&HSTRING::from(format!("{name}.{ext}")))
            .ok()?;
        // Err when cancelled.
        d.Show(hwnd(owner)).ok()?;
        let item = d.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

fn hwnd(w: &Window) -> Option<HWND> {
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Asks for a file of these types, or for a folder without them.
fn show(owner: &Window, files: Option<&[COMDLG_FILTERSPEC]>) -> Option<PathBuf> {
    // SAFETY: plain COM calls on this (the UI) thread; every out-pointer is owned here and the
    // returned string is freed with CoTaskMemFree as the API requires.
    unsafe {
        // Already initialized (winit sets up OLE for drag and drop) is fine.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut opts = d.GetOptions().ok()?;
        opts |= FOS_FORCEFILESYSTEM;
        match files {
            Some(spec) => d.SetFileTypes(spec).ok()?,
            None => opts |= FOS_PICKFOLDERS,
        }
        d.SetOptions(opts).ok()?;
        // Err when cancelled.
        d.Show(hwnd(owner)).ok()?;
        let item = d.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}
