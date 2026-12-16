//! DXBC → SPIR-V through vkd3d-shader (Wine's translator, LGPL-2.1+), loaded at runtime from
//! `vkd3d-shader.dll` (built by `tools/vkd3d/build.sh`). The Vulkan backend runs the same
//! compiled DXBC as the D3D backends; this only translates it.
//!
//! The DLL is looked for in `UNBOUND_VKD3D` (a file path), then next to the executable and in
//! each parent folder, also in a `vkd3d` subfolder (so `target/vkd3d/` is found from
//! `target/release/examples/`).

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{HSTRING, PCSTR};

/// What a register is bound as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descriptor {
    ConstantBuffer,
    Texture,
    Sampler,
}

/// One register of one stage, bound at `binding` of descriptor set 0 (wgpu bind group 0).
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub kind: Descriptor,
    pub register: u32,
    pub binding: u32,
}

// vkd3d_shader.h (1.19), x86-64 Windows layouts: enums are 32-bit.
const COMPILE_INFO: u32 = 0;
const INTERFACE_INFO: u32 = 1;
const SCAN_SIGNATURE_INFO: u32 = 9;
const VARYING_MAP_INFO: u32 = 10;
const SOURCE_DXBC_TPF: u32 = 1;
const TARGET_SPIRV_BINARY: u32 = 1;
const LOG_WARNING: u32 = 2;
const OPTION_API_VERSION: u32 = 4;
const API_VERSION_1_19: u32 = 19;
const DESCRIPTOR_SRV: u32 = 0;
const DESCRIPTOR_CBV: u32 = 2;
const DESCRIPTOR_SAMPLER: u32 = 3;
const VISIBILITY_ALL: u32 = 0;
const FLAG_BUFFER: u32 = 1;
const FLAG_IMAGE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Code {
    code: *const c_void,
    size: usize,
}

#[repr(C)]
struct CompileOption {
    name: u32,
    value: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CompileInfo {
    ty: u32,
    next: *const c_void,
    source: Code,
    source_type: u32,
    target_type: u32,
    options: *const CompileOption,
    option_count: u32,
    log_level: u32,
    source_name: *const c_char,
}

#[repr(C)]
struct DescriptorBinding {
    set: u32,
    binding: u32,
    count: u32,
}

#[repr(C)]
struct ResourceBinding {
    ty: u32,
    register_space: u32,
    register_index: u32,
    shader_visibility: u32,
    flags: u32,
    binding: DescriptorBinding,
}

#[repr(C)]
struct InterfaceInfo {
    ty: u32,
    next: *const c_void,
    bindings: *const ResourceBinding,
    binding_count: u32,
    push_constant_buffers: *const c_void,
    push_constant_buffer_count: u32,
    combined_samplers: *const c_void,
    combined_sampler_count: u32,
    uav_counters: *const c_void,
    uav_counter_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VaryingMap {
    output_signature_index: u32,
    input_register_index: u32,
    input_mask: u32,
}

#[repr(C)]
struct VaryingMapInfo {
    ty: u32,
    next: *const c_void,
    varying_map: *const VaryingMap,
    varying_count: u32,
}

#[repr(C)]
struct Signature {
    elements: *mut c_void,
    element_count: u32,
}

#[repr(C)]
struct ScanSignatureInfo {
    ty: u32,
    next: *const c_void,
    input: Signature,
    output: Signature,
    patch_constant: Signature,
}

type CompileFn = unsafe extern "C" fn(*const CompileInfo, *mut Code, *mut *mut c_char) -> i32;
type ScanFn = unsafe extern "C" fn(*const CompileInfo, *mut *mut c_char) -> i32;
type FreeCodeFn = unsafe extern "C" fn(*mut Code);
type FreeMessagesFn = unsafe extern "C" fn(*mut c_char);
type FreeSignatureInfoFn = unsafe extern "C" fn(*mut ScanSignatureInfo);
type BuildVaryingMapFn =
    unsafe extern "C" fn(*const Signature, *const Signature, *mut u32, *mut VaryingMap);
type VersionFn = unsafe extern "C" fn(*mut u32, *mut u32) -> *const c_char;
/// What `GetProcAddress` returns.
type Proc = unsafe extern "system" fn() -> isize;

/// The loaded library.
pub struct Vkd3d {
    compile: CompileFn,
    scan: ScanFn,
    free_code: FreeCodeFn,
    free_messages: FreeMessagesFn,
    free_signature_info: FreeSignatureInfoFn,
    build_varying_map: BuildVaryingMapFn,
    /// e.g. "vkd3d-shader 1.19".
    pub version: String,
}

/// The library, loaded once; an error says where it was looked for.
pub fn get() -> Result<&'static Vkd3d, String> {
    static LIB: OnceLock<Result<Vkd3d, String>> = OnceLock::new();
    LIB.get_or_init(load).as_ref().map_err(Clone::clone)
}

const DLL: &str = "vkd3d-shader.dll";

fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("UNBOUND_VKD3D") {
        out.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1) {
            out.push(dir.join(DLL));
            out.push(dir.join("vkd3d").join(DLL));
        }
    }
    out
}

fn load() -> Result<Vkd3d, String> {
    let tried = candidates();
    let path = tried.iter().find(|p| p.is_file()).ok_or_else(|| {
        format!(
            "{DLL} not found (build it with tools/vkd3d/build.sh); looked in {}",
            tried
                .iter()
                .filter_map(|p| p.parent().map(Path::display))
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    // SAFETY: loading a library we built; its entry points have the C signatures above
    // (vkd3d_shader.h 1.19, checked against the version below).
    unsafe {
        let module: HMODULE = LoadLibraryW(&HSTRING::from(path.as_os_str()))
            .map_err(|e| format!("loading {}: {e}", path.display()))?;
        let sym = |name: &CStr| {
            GetProcAddress(module, PCSTR(name.as_ptr().cast()))
                .ok_or_else(|| format!("{} has no {}", path.display(), name.to_string_lossy()))
        };
        // An entry point as its C type.
        macro_rules! entry {
            ($name:literal as $ty:ty) => {
                std::mem::transmute::<Proc, $ty>(sym($name)?)
            };
        }
        let get_version = entry!(c"vkd3d_shader_get_version" as VersionFn);
        let (mut major, mut minor) = (0, 0);
        let v = get_version(&mut major, &mut minor);
        let version = CStr::from_ptr(v).to_string_lossy().into_owned();
        if (major, minor) < (1, 19) {
            return Err(format!("{version} is too old (need 1.19)"));
        }
        Ok(Vkd3d {
            compile: entry!(c"vkd3d_shader_compile" as CompileFn),
            scan: entry!(c"vkd3d_shader_scan" as ScanFn),
            free_code: entry!(c"vkd3d_shader_free_shader_code" as FreeCodeFn),
            free_messages: entry!(c"vkd3d_shader_free_messages" as FreeMessagesFn),
            free_signature_info: entry!(
                c"vkd3d_shader_free_scan_signature_info" as FreeSignatureInfoFn
            ),
            build_varying_map: entry!(c"vkd3d_shader_build_varying_map" as BuildVaryingMapFn),
            version,
        })
    }
}

impl Vkd3d {
    /// Translates a vertex and a pixel shader (DXBC) to SPIR-V for Vulkan 1.0, each register
    /// bound as its stage's `bindings` say. The vertex shader's outputs are matched to the
    /// pixel shader's inputs by semantic, as D3D links stages (FXC compiles each stage on its
    /// own, so their registers need not line up).
    pub fn translate(
        &self,
        vs: &[u8],
        ps: &[u8],
        bindings: [&[Binding]; 2],
    ) -> Result<[Vec<u32>; 2], String> {
        let options = [CompileOption {
            name: OPTION_API_VERSION,
            value: API_VERSION_1_19,
        }];
        let info = |code: &[u8], next: *const c_void| CompileInfo {
            ty: COMPILE_INFO,
            next,
            source: Code {
                code: code.as_ptr().cast(),
                size: code.len(),
            },
            source_type: SOURCE_DXBC_TPF,
            target_type: TARGET_SPIRV_BINARY,
            options: options.as_ptr(),
            option_count: options.len() as u32,
            log_level: LOG_WARNING,
            source_name: std::ptr::null(),
        };
        // Signatures: the vertex shader's outputs, the pixel shader's inputs.
        let mut vs_sig = self.signatures(&info(vs, std::ptr::null()))?;
        let mut ps_sig = match self.signatures(&info(ps, std::ptr::null())) {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: filled by `scan`.
                unsafe { (self.free_signature_info)(&mut vs_sig) };
                return Err(e);
            }
        };
        let mut map = vec![VaryingMap::default(); ps_sig.input.element_count.max(1) as usize];
        let mut count = 0u32;
        // SAFETY: `map` has room for every pixel shader input, as the call requires.
        unsafe {
            (self.build_varying_map)(&vs_sig.output, &ps_sig.input, &mut count, map.as_mut_ptr());
            (self.free_signature_info)(&mut vs_sig);
            (self.free_signature_info)(&mut ps_sig);
        }
        let varyings = VaryingMapInfo {
            ty: VARYING_MAP_INFO,
            next: std::ptr::null(),
            varying_map: map.as_ptr(),
            varying_count: count,
        };
        let stage = |code: &[u8], bindings: &[Binding], next: *const c_void| {
            let resources: Vec<ResourceBinding> = bindings
                .iter()
                .map(|b| ResourceBinding {
                    ty: match b.kind {
                        Descriptor::ConstantBuffer => DESCRIPTOR_CBV,
                        Descriptor::Texture => DESCRIPTOR_SRV,
                        Descriptor::Sampler => DESCRIPTOR_SAMPLER,
                    },
                    register_space: 0,
                    register_index: b.register,
                    shader_visibility: VISIBILITY_ALL,
                    flags: match b.kind {
                        Descriptor::ConstantBuffer => FLAG_BUFFER,
                        Descriptor::Texture => FLAG_IMAGE,
                        Descriptor::Sampler => 0,
                    },
                    binding: DescriptorBinding {
                        set: 0,
                        binding: b.binding,
                        count: 1,
                    },
                })
                .collect();
            let interface = InterfaceInfo {
                ty: INTERFACE_INFO,
                next,
                bindings: resources.as_ptr(),
                binding_count: resources.len() as u32,
                push_constant_buffers: std::ptr::null(),
                push_constant_buffer_count: 0,
                combined_samplers: std::ptr::null(),
                combined_sampler_count: 0,
                uav_counters: std::ptr::null(),
                uav_counter_count: 0,
            };
            self.compile(&info(code, (&raw const interface).cast()))
        };
        let vs = stage(vs, bindings[0], (&raw const varyings).cast())
            .map_err(|e| format!("vertex shader: {e}"))?;
        let ps =
            stage(ps, bindings[1], std::ptr::null()).map_err(|e| format!("pixel shader: {e}"))?;
        Ok([vs, ps])
    }

    /// Scans a shader's input and output signatures (free with `free_signature_info`).
    fn signatures(&self, info: &CompileInfo) -> Result<ScanSignatureInfo, String> {
        let mut sig = ScanSignatureInfo {
            ty: SCAN_SIGNATURE_INFO,
            next: std::ptr::null(),
            input: Signature {
                elements: std::ptr::null_mut(),
                element_count: 0,
            },
            output: Signature {
                elements: std::ptr::null_mut(),
                element_count: 0,
            },
            patch_constant: Signature {
                elements: std::ptr::null_mut(),
                element_count: 0,
            },
        };
        let chained = CompileInfo {
            next: (&raw mut sig).cast_const().cast(),
            ..*info
        };
        let mut messages = std::ptr::null_mut();
        // SAFETY: `chained` and the structures it points to outlive the call, which fills
        // `sig`.
        let r = unsafe { (self.scan)(&chained, &mut messages) };
        let text = self.take_messages(messages);
        if r < 0 {
            return Err(format!("vkd3d-shader scan failed ({r}): {text}"));
        }
        Ok(sig)
    }

    fn compile(&self, info: &CompileInfo) -> Result<Vec<u32>, String> {
        let mut out = Code {
            code: std::ptr::null(),
            size: 0,
        };
        let mut messages = std::ptr::null_mut();
        // SAFETY: `info` and what it points to outlive the call; `out` is freed below.
        let r = unsafe { (self.compile)(info, &mut out, &mut messages) };
        let text = self.take_messages(messages);
        if r < 0 {
            return Err(format!("vkd3d-shader failed ({r}): {text}"));
        }
        // SAFETY: vkd3d wrote `size` bytes of SPIR-V words at `code`.
        let words =
            unsafe { std::slice::from_raw_parts(out.code.cast::<u32>(), out.size / 4).to_vec() };
        // SAFETY: allocated by `compile`.
        unsafe { (self.free_code)(&mut out) };
        Ok(words)
    }

    fn take_messages(&self, messages: *mut c_char) -> String {
        if messages.is_null() {
            return String::new();
        }
        // SAFETY: a NUL-terminated string vkd3d allocated, freed after copying.
        unsafe {
            let s = CStr::from_ptr(messages)
                .to_string_lossy()
                .trim()
                .to_string();
            (self.free_messages)(messages);
            s
        }
    }
}

// SAFETY: plain function pointers into a library that is never unloaded; vkd3d-shader's
// entry points are thread-safe.
unsafe impl Send for Vkd3d {}
unsafe impl Sync for Vkd3d {}
