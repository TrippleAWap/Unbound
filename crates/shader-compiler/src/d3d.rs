//! Windows' `d3dcompiler_47.dll` (System32), loaded at runtime: `D3DCompile` with our own
//! include handler, and `D3DStripShader`.
//!
//! Unity 2022.3 compiles d3d11 programs with FXC (it ships its own copy of this DLL); the
//! system copy produces byte-identical stripped DXBC for the reference shaders (see
//! docs/formats/unity-shader.md).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `D3DCOMPILE_ENABLE_BACKWARDS_COMPATIBILITY`: lets `half` globals compile on SM4+.
pub const COMPILE_BACKWARDS_COMPATIBILITY: u32 = 1 << 12;

/// `D3DCOMPILER_STRIP_REFLECTION_DATA | DEBUG_INFO | TEST_BLOBS | PRIVATE_DATA`.
pub const STRIP_ALL: u32 = 0x1 | 0x2 | 0x4 | 0x8;

type Hresult = i32;

#[repr(C)]
struct Macro {
    name: *const c_char,
    definition: *const c_char,
}

#[repr(C)]
struct BlobVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut Blob) -> u32,
    get_buffer_pointer: unsafe extern "system" fn(*mut Blob) -> *const u8,
    get_buffer_size: unsafe extern "system" fn(*mut Blob) -> usize,
}

#[repr(C)]
struct Blob {
    vtbl: *const BlobVtbl,
}

/// Copies an `ID3DBlob` out and releases it. Null gives an empty vector.
unsafe fn take_blob(b: *mut Blob) -> Vec<u8> {
    if b.is_null() {
        return Vec::new();
    }
    // SAFETY: `b` is a live ID3DBlob returned by d3dcompiler; we release it exactly once.
    unsafe {
        let v = &*(*b).vtbl;
        let ptr = (v.get_buffer_pointer)(b);
        let len = (v.get_buffer_size)(b);
        let out = std::slice::from_raw_parts(ptr, len).to_vec();
        (v.release)(b);
        out
    }
}

type D3DCompileFn = unsafe extern "system" fn(
    src: *const c_void,
    len: usize,
    source_name: *const c_char,
    defines: *const Macro,
    include: *mut Include,
    entry: *const c_char,
    target: *const c_char,
    flags1: u32,
    flags2: u32,
    code: *mut *mut Blob,
    errors: *mut *mut Blob,
) -> Hresult;

type D3DPreprocessFn = unsafe extern "system" fn(
    src: *const c_void,
    len: usize,
    source_name: *const c_char,
    defines: *const Macro,
    include: *mut Include,
    code: *mut *mut Blob,
    errors: *mut *mut Blob,
) -> Hresult;

type D3DStripShaderFn = unsafe extern "system" fn(
    data: *const c_void,
    len: usize,
    flags: u32,
    out: *mut *mut Blob,
) -> Hresult;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn GetCurrentThread() -> *mut c_void;
    fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
}

struct Api {
    compile: D3DCompileFn,
    preprocess: D3DPreprocessFn,
    strip: D3DStripShaderFn,
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| {
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
        let name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
        // SAFETY: plain Win32 calls with valid NUL-terminated arguments; the module is never
        // unloaded, so the function pointers stay valid for the process lifetime.
        unsafe {
            let m = LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if m.is_null() {
                return Err("d3dcompiler_47.dll not found in System32".into());
            }
            let c = GetProcAddress(m, c"D3DCompile".as_ptr());
            let s = GetProcAddress(m, c"D3DStripShader".as_ptr());
            let p = GetProcAddress(m, c"D3DPreprocess".as_ptr());
            if c.is_null() || s.is_null() || p.is_null() {
                return Err(
                    "d3dcompiler_47.dll lacks D3DCompile/D3DPreprocess/D3DStripShader".into(),
                );
            }
            Ok(Api {
                compile: std::mem::transmute::<*mut c_void, D3DCompileFn>(c),
                preprocess: std::mem::transmute::<*mut c_void, D3DPreprocessFn>(p),
                strip: std::mem::transmute::<*mut c_void, D3DStripShaderFn>(s),
            })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Resolves `#include "x"`: first next to the including file (or `root_dir` for the main
/// source), then each search directory in order, as Unity does for CGIncludes.
#[derive(Debug, Clone, Default)]
pub struct IncludePaths {
    /// Directory of the main source.
    pub root_dir: PathBuf,
    /// Further directories, e.g. Unity's CGIncludes and the project root.
    pub search: Vec<PathBuf>,
}

#[repr(C)]
struct IncludeVtbl {
    open: unsafe extern "system" fn(
        this: *mut Include,
        kind: u32,
        name: *const c_char,
        parent: *const c_void,
        data: *mut *const c_void,
        bytes: *mut u32,
    ) -> Hresult,
    close: unsafe extern "system" fn(this: *mut Include, data: *const c_void) -> Hresult,
}

#[repr(C)]
struct Include {
    vtbl: *const IncludeVtbl,
    paths: *const IncludePaths,
    /// Open files by data pointer: (directory, contents).
    open: RefCell<OpenFiles>,
    /// Files that were opened, in order (for dependency tracking).
    used: RefCell<Vec<IncludeUse>>,
}

/// An `#include` the compiler resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeUse {
    /// The name as written in the directive.
    pub name: String,
    /// Directory searched first: the including file's ([`IncludePaths::root_dir`] for the
    /// main source).
    pub parent_dir: PathBuf,
    /// The file opened.
    pub path: PathBuf,
}

/// Open include files by data pointer: (directory, contents).
type OpenFiles = HashMap<usize, (PathBuf, Box<[u8]>)>;

/// One mistake often causes hundreds of errors.
const MAX_ERRORS_SHOWN: usize = 5;
const E_FAIL: Hresult = 0x8000_4005_u32 as i32;

unsafe extern "system" fn include_open(
    this: *mut Include,
    _kind: u32,
    name: *const c_char,
    parent: *const c_void,
    data: *mut *const c_void,
    bytes: *mut u32,
) -> Hresult {
    // SAFETY: d3dcompiler passes back the `Include` we gave it and valid out pointers.
    let inc = unsafe { &*this };
    let paths = unsafe { &*inc.paths };
    let Ok(name) = (unsafe { CStr::from_ptr(name) }).to_str() else {
        return E_FAIL;
    };
    let parent_dir = if parent.is_null() {
        paths.root_dir.clone()
    } else {
        match inc.open.borrow().get(&(parent as usize)) {
            Some((d, _)) => d.clone(),
            None => paths.root_dir.clone(),
        }
    };
    let candidates = std::iter::once(parent_dir.clone()).chain(paths.search.iter().cloned());
    for dir in candidates {
        let p = dir.join(name);
        if let Ok(mut contents) = std::fs::read(&p) {
            // FXC rejects a UTF-8 byte-order mark; Unity strips it.
            if contents.starts_with(b"\xEF\xBB\xBF") {
                contents.drain(..3);
            }
            let contents = contents.into_boxed_slice();
            let ptr = contents.as_ptr() as usize;
            let len = contents.len() as u32;
            let file_dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
            inc.open.borrow_mut().insert(ptr, (file_dir, contents));
            inc.used.borrow_mut().push(IncludeUse {
                name: name.to_owned(),
                parent_dir,
                path: p,
            });
            unsafe {
                *data = ptr as *const c_void;
                *bytes = len;
            }
            return 0;
        }
    }
    E_FAIL
}

unsafe extern "system" fn include_close(this: *mut Include, data: *const c_void) -> Hresult {
    // SAFETY: as in `include_open`.
    let inc = unsafe { &*this };
    inc.open.borrow_mut().remove(&(data as usize));
    0
}

static INCLUDE_VTBL: IncludeVtbl = IncludeVtbl {
    open: include_open,
    close: include_close,
};

/// Output of [`compile`].
#[derive(Debug, Clone)]
pub struct Compiled {
    /// Unstripped DXBC (with reflection).
    pub dxbc: Vec<u8>,
    /// Compiler warnings.
    pub warnings: String,
    /// Include files opened, in order.
    pub includes: Vec<PathBuf>,
}

/// `D3DCompile`.
pub fn compile(
    source: &str,
    source_name: &str,
    defines: &[(String, String)],
    includes: &IncludePaths,
    entry: &str,
    target: &str,
    flags: u32,
) -> Result<Compiled, String> {
    let api = api()?;
    let cstr = |s: &str| CString::new(s).map_err(|_| format!("NUL in {s:?}"));
    let def_strings: Vec<(CString, CString)> = defines
        .iter()
        .map(|(k, v)| Ok((cstr(k)?, cstr(v)?)))
        .collect::<Result<_, String>>()?;
    let mut macros: Vec<Macro> = def_strings
        .iter()
        .map(|(k, v)| Macro {
            name: k.as_ptr(),
            definition: v.as_ptr(),
        })
        .collect();
    macros.push(Macro {
        name: std::ptr::null(),
        definition: std::ptr::null(),
    });
    let name = cstr(source_name)?;
    let entry = cstr(entry)?;
    let target = cstr(target)?;
    let mut inc = Include {
        vtbl: &INCLUDE_VTBL,
        paths: includes,
        open: RefCell::new(HashMap::new()),
        used: RefCell::new(Vec::new()),
    };
    let mut code: *mut Blob = std::ptr::null_mut();
    let mut errors: *mut Blob = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the duration of the call; `inc` outlives it.
    let hr = unsafe {
        (api.compile)(
            source.as_ptr().cast(),
            source.len(),
            name.as_ptr(),
            macros.as_ptr(),
            &mut inc,
            entry.as_ptr(),
            target.as_ptr(),
            flags,
            0,
            &mut code,
            &mut errors,
        )
    };
    // SAFETY: blobs come from the call above.
    let code = unsafe { take_blob(code) };
    let messages = String::from_utf8_lossy(&unsafe { take_blob(errors) }).into_owned();
    if hr < 0 {
        let mut reasons: Vec<&str> = messages
            .lines()
            .filter(|l| !l.contains(": warning X") && !l.trim().is_empty())
            .collect();
        reasons.truncate(MAX_ERRORS_SHOWN);
        return Err(format!(
            "D3DCompile failed ({:#x}): {}",
            hr as u32,
            reasons.join("\n")
        ));
    }
    Ok(Compiled {
        dxbc: code,
        warnings: messages,
        includes: inc.used.into_inner().into_iter().map(|u| u.path).collect(),
    })
}

/// `D3DPreprocess`: the source after includes and macros, as FXC would compile it (same
/// include resolution as [`compile`]).
pub fn preprocess(
    source: &str,
    source_name: &str,
    defines: &[(String, String)],
    includes: &IncludePaths,
) -> Result<Vec<u8>, String> {
    preprocess_tracked(source, source_name, defines, includes).map(|(code, _)| code)
}

/// [`preprocess`], also returning the includes it resolved, in order.
pub fn preprocess_tracked(
    source: &str,
    source_name: &str,
    defines: &[(String, String)],
    includes: &IncludePaths,
) -> Result<(Vec<u8>, Vec<IncludeUse>), String> {
    let api = api()?;
    let cstr = |s: &str| CString::new(s).map_err(|_| format!("NUL in {s:?}"));
    let def_strings: Vec<(CString, CString)> = defines
        .iter()
        .map(|(k, v)| Ok((cstr(k)?, cstr(v)?)))
        .collect::<Result<_, String>>()?;
    let mut macros: Vec<Macro> = def_strings
        .iter()
        .map(|(k, v)| Macro {
            name: k.as_ptr(),
            definition: v.as_ptr(),
        })
        .collect();
    macros.push(Macro {
        name: std::ptr::null(),
        definition: std::ptr::null(),
    });
    let name = cstr(source_name)?;
    let mut inc = Include {
        vtbl: &INCLUDE_VTBL,
        paths: includes,
        open: RefCell::new(HashMap::new()),
        used: RefCell::new(Vec::new()),
    };
    let mut code: *mut Blob = std::ptr::null_mut();
    let mut errors: *mut Blob = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the duration of the call; `inc` outlives it.
    let hr = unsafe {
        (api.preprocess)(
            source.as_ptr().cast(),
            source.len(),
            name.as_ptr(),
            macros.as_ptr(),
            &mut inc,
            &mut code,
            &mut errors,
        )
    };
    // SAFETY: blobs come from the call above.
    let code = unsafe { take_blob(code) };
    let messages = String::from_utf8_lossy(&unsafe { take_blob(errors) }).into_owned();
    if hr < 0 {
        return Err(format!(
            "D3DPreprocess failed ({:#x}): {messages}",
            hr as u32
        ));
    }
    Ok((code, inc.used.into_inner()))
}

/// `D3DStripShader`.
pub fn strip(dxbc: &[u8], flags: u32) -> Result<Vec<u8>, String> {
    let api = api()?;
    let mut out: *mut Blob = std::ptr::null_mut();
    // SAFETY: valid input slice and out pointer.
    let hr = unsafe { (api.strip)(dxbc.as_ptr().cast(), dxbc.len(), flags, &mut out) };
    let out = unsafe { take_blob(out) };
    if hr < 0 {
        return Err(format!("D3DStripShader failed ({:#x})", hr as u32));
    }
    Ok(out)
}

/// Lowers the calling thread to below-normal priority, so compile workers leave the desktop
/// responsive. Best effort.
pub fn lower_thread_priority() {
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    // SAFETY: GetCurrentThread returns a pseudo-handle that needs no closing.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_with_utf8_bom_compiles() {
        let dir = std::env::temp_dir().join(format!("sc-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bom.cginc"), b"\xEF\xBB\xBFfloat4 Tint;\r\n").unwrap();
        let src = "#include \"bom.cginc\"\nfloat4 main() : SV_Target { return Tint; }";
        let inc = IncludePaths {
            root_dir: dir.clone(),
            search: Vec::new(),
        };
        let r = compile(src, "t.hlsl", &[], &inc, "main", "ps_5_0", 0);
        std::fs::remove_dir_all(&dir).ok();
        r.unwrap();
    }
}
