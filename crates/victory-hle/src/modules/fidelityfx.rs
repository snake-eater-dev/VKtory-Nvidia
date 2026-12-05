//! `amd_fidelityfx_loader_xbox.dll` interposition for Vulkan Streamline DLSS (`VICTORY_DLSS=1`).

#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use victory_loader::{ImportResolver, Provenance, Resolution};
use victory_pe::ImportSymbol;

pub const LOADER_DLL: &str = "amd_fidelityfx_loader_xbox.dll";

const OK: u32 = 0;
const PARAMETER: u32 = 6;
const CREATE_UPSCALE: u64 = 0x1_0000;
const DISPATCH_UPSCALE: u64 = 0x1_0001;
const SHIPPING_MAX_OUTPUT: [u32; 2] = [1920, 1080];
const SHIPPING_MAX_RENDER: [u32; 2] = [1280, 720];

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Header {
    kind: u64,
    next: *mut Header,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CreateUpscale {
    header: Header,
    flags: u32,
    max_render: [u32; 2],
    max_output: [u32; 2],
    message: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Resource {
    resource: *mut c_void,
    description: [u32; 8],
    state: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct DispatchUpscale {
    header: Header,
    list: *mut c_void,
    resources: [Resource; 7],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    render_size: [u32; 2],
    upscale_size: [u32; 2],
    enable_sharpening: u8,
    sharpness: f32,
    frame_time_delta: f32,
    pre_exposure: f32,
    reset: u8,
    camera_near: f32,
    camera_far: f32,
    camera_fov_angle_vertical: f32,
    view_space_to_meters_factor: f32,
    flags: u32,
}

const _: () = assert!(size_of::<CreateUpscale>() == 0x30);
const _: () = assert!(size_of::<Resource>() == 0x30);
const _: () = assert!(size_of::<DispatchUpscale>() == 0x1b0);

type Create = unsafe extern "C" fn(*mut *mut c_void, *mut Header, *const c_void) -> u32;
type Destroy = unsafe extern "C" fn(*mut *mut c_void, *const c_void) -> u32;
type Call = unsafe extern "C" fn(*mut *mut c_void, *mut Header) -> u32;

static ORIGINALS: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
const NAMES: [&str; 5] = ["ffxCreateContext", "ffxDestroyContext", "ffxConfigure", "ffxQuery", "ffxDispatch"];

#[derive(Clone, Copy, Debug)]
struct Created {
    flags: u32,
    max_output: [u32; 2],
}

static CONTEXTS: Mutex<Option<HashMap<usize, Created>>> = Mutex::new(None);

fn contexts<T>(f: impl FnOnce(&mut HashMap<usize, Created>) -> T) -> T {
    let mut g = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn sl_interposer_present() -> bool {
    static PRESENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PRESENT.get_or_init(|| {
        let mut candidates = Vec::new();
        if let Some(dir) = std::env::var_os("VICTORY_STREAMLINE_DIR").filter(|d| !d.is_empty()) {
            candidates.push(std::path::PathBuf::from(dir).join("sl.interposer.dll"));
        }
        if let Some(data) = std::env::var_os("VKTORY_DATA").filter(|d| !d.is_empty()) {
            candidates.push(std::path::PathBuf::from(data).join("streamline/bin/x64/sl.interposer.dll"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()) {
            candidates.push(std::path::PathBuf::from(local).join("victory/streamline/bin/x64/sl.interposer.dll"));
        }
        candidates.iter().any(|p| p.is_file())
    })
}

pub fn active() -> bool {
    let wanted = std::env::var("VICTORY_DLSS").is_ok_and(|v| v.trim() == "1")
        || std::env::var("VICTORY_MENU_DLSS")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .is_some_and(|s| !s.is_empty() && s != "off" && s != "0");
    if !wanted {
        return false;
    }
    if !sl_interposer_present() {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!("DLSS requested, but sl.interposer.dll is not installed (run Get-NVIDIA-DLSS.cmd); keeping title FidelityFX upscaler");
        });
        return false;
    }
    true
}

pub struct Interpose<'a> {
    pub inner: &'a dyn ImportResolver,
}

impl ImportResolver for Interpose<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let found = self.inner.resolve(dll, symbol);
        if !dll.eq_ignore_ascii_case(LOADER_DLL) || !active() {
            return found;
        }
        match (&found, symbol) {
            (&Resolution::Found { address, .. }, ImportSymbol::Name { name, .. }) => match interpose(name, address) {
                Some(ours) => Resolution::Found { address: ours, provenance: Provenance::Hle },
                None => found,
            },
            _ => found,
        }
    }
}

pub fn wrap(dll: &str, name: &str, address: usize) -> usize {
    if address == 0 || !dll.eq_ignore_ascii_case(LOADER_DLL) || !active() {
        return address;
    }
    interpose(name, address).unwrap_or(address)
}

fn interpose(name: &str, original: usize) -> Option<usize> {
    let i = NAMES.iter().position(|n| *n == name)?;
    ORIGINALS[i].store(original, Relaxed);
    let ours = [
        ffxCreateContext as *const () as usize,
        ffxDestroyContext as *const () as usize,
        ffxConfigure as *const () as usize,
        ffxQuery as *const () as usize,
        ffxDispatch as *const () as usize,
    ][i];
    tracing::info!(name, original = format_args!("{original:#x}"), "FidelityFX: interposed for Vulkan Streamline DLSS");
    Some(ours)
}

fn original(i: usize) -> Option<*const ()> {
    let address = ORIGINALS[i].load(Relaxed);
    (address != 0).then_some(address as *const ())
}

fn find(desc: *mut Header, kind: u64) -> Option<*mut Header> {
    let mut at = desc;
    for _ in 0..16 {
        if at.is_null() {
            return None;
        }
        // SAFETY: title provides an intact descriptor chain.
        let header = unsafe { at.read() };
        if header.kind == kind {
            return Some(at);
        }
        at = header.next;
    }
    None
}

extern "C" fn ffxCreateContext(context: *mut *mut c_void, desc: *mut Header, memory: *const c_void) -> u32 {
    let Some(create) = original(0) else { return PARAMETER };
    // SAFETY: calls title's original `ffxCreateContext`.
    let call = |d: *mut Header| unsafe { std::mem::transmute::<*const (), Create>(create)(context, d, memory) };
    let Some(upscale) = find(desc, CREATE_UPSCALE) else {
        return call(desc);
    };
    // SAFETY: validated header kind is `CREATE_UPSCALE`.
    let asked = unsafe { upscale.cast::<CreateUpscale>().read() };
    let code = if (asked.max_render, asked.max_output) != (SHIPPING_MAX_RENDER, SHIPPING_MAX_OUTPUT) {
        let mut fitted = asked;
        fitted.max_render = SHIPPING_MAX_RENDER;
        fitted.max_output = SHIPPING_MAX_OUTPUT;
        unsafe { upscale.cast::<CreateUpscale>().write(fitted) };
        let c = call(desc);
        unsafe { upscale.cast::<CreateUpscale>().write(asked) };
        c
    } else {
        call(desc)
    };
    if code == OK && !context.is_null() {
        let handle = unsafe { *context } as usize;
        contexts(|c| c.insert(handle, Created { flags: asked.flags, max_output: asked.max_output }));
    }
    code
}

extern "C" fn ffxDestroyContext(context: *mut *mut c_void, memory: *const c_void) -> u32 {
    let Some(destroy) = original(1) else { return PARAMETER };
    if !context.is_null() {
        let handle = unsafe { *context } as usize;
        if contexts(|c| c.remove(&handle)).is_some() {
            victory_gpu::external_upscaler_destroy(handle as u64);
        }
    }
    // SAFETY: calls title's original `ffxDestroyContext`.
    unsafe { std::mem::transmute::<*const (), Destroy>(destroy)(context, memory) }
}

extern "C" fn ffxConfigure(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let Some(configure) = original(2) else { return PARAMETER };
    // SAFETY: calls title's original `ffxConfigure`.
    unsafe { std::mem::transmute::<*const (), Call>(configure)(context, desc) }
}

extern "C" fn ffxQuery(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let Some(query) = original(3) else { return PARAMETER };
    // SAFETY: calls title's original `ffxQuery`.
    unsafe { std::mem::transmute::<*const (), Call>(query)(context, desc) }
}

extern "C" fn ffxDispatch(context: *mut *mut c_void, desc: *mut Header) -> u32 {
    let Some(dispatch) = original(4) else { return PARAMETER };
    let own = || unsafe { std::mem::transmute::<*const (), Call>(dispatch)(context, desc) };
    if !active() || context.is_null() || desc.is_null() {
        return own();
    }
    let handle = unsafe { *context as usize };
    let Some(asked) = find(desc, DISPATCH_UPSCALE) else {
        return own();
    };
    let Some(created) = contexts(|c| c.get(&handle).copied()) else {
        return own();
    };
    // SAFETY: validated header kind is `DISPATCH_UPSCALE`.
    let d = unsafe { asked.cast::<DispatchUpscale>().read() };
    let output_size = if d.upscale_size == [0, 0] { created.max_output } else { d.upscale_size };
    victory_gpu::external_upscale(
        d.list.cast(),
        handle as u64,
        d.resources[0].resource as u64,
        d.resources[1].resource as u64,
        d.resources[2].resource as u64,
        d.resources[3].resource as u64,
        d.resources[4].resource as u64,
        d.resources[6].resource as u64,
        d.render_size,
        output_size,
        d.jitter,
        d.motion_scale,
        d.camera_near,
        d.camera_far,
        d.camera_fov_angle_vertical,
        if d.enable_sharpening != 0 { d.sharpness } else { 0.0 },
        d.frame_time_delta,
        d.pre_exposure,
        d.reset,
        created.flags,
    );
    OK
}
