//! Vulkan Streamline SDK (`sl.interposer.dll`) loader and device lifecycle hook in `umem`.
//! Loaded only when `VICTORY_DLSS=1` (or `VICTORY_MENU_DLSS` != `off`). Authenticode-verified on Windows.

use ash::vk::{self, Handle};
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BaseStructure {
    pub next: *mut BaseStructure,
    pub kind: Guid,
    pub version: usize,
}

const PREFS_GUID: Guid = Guid { data1: 0x1ca1_0965, data2: 0xbf8e, data3: 0x432b, data4: [0x8d, 0xa1, 0x67, 0x16, 0xd8, 0x79, 0xfb, 0x14] };
const REQ_GUID: Guid = Guid { data1: 0x6671_4097, data2: 0xac6d, data3: 0x4bc6, data4: [0x89, 0x15, 0x1e, 0x0f, 0x55, 0xa6, 0xb6, 0x1f] };
const VULKAN_INFO_GUID: Guid = Guid { data1: 0x0eed_6fd5, data2: 0x82cd, data3: 0x43a9, data4: [0xbd, 0xb5, 0x47, 0xa5, 0xba, 0x2f, 0x45, 0xd6] };

const SDK_VERSION: u64 = (2 << 48) | (14 << 32) | (16 << 16) | 0xfedc;
const FEATURE_DLSS: u32 = 0;
const RENDER_API_VULKAN: u32 = 2;
const PREF_DISABLE_CL_TRACKING: u64 = 1 << 0;
const PREF_USE_MANUAL_HOOKING: u64 = 1 << 2;

#[repr(C)]
struct Preferences {
    base: BaseStructure,
    show_console: bool,
    log_level: u32,
    paths_to_plugins: *const *const u16,
    num_paths_to_plugins: u32,
    path_to_logs_and_data: *const u16,
    allocate_callback: *const c_void,
    release_callback: *const c_void,
    log_message_callback: *const c_void,
    flags: u64,
    features_to_load: *const u32,
    num_features_to_load: u32,
    application_id: u32,
    engine: u32,
    engine_version: *const c_char,
    project_id: *const c_char,
    render_api: u32,
}

#[repr(C)]
struct FeatureRequirements {
    base: BaseStructure,
    flags: u32,
    max_num_cpu_threads: u32,
    max_num_viewports: u32,
    num_required_tags: u32,
    required_tags: *const u32,
    os_ver: [u32; 3],
    os_req: [u32; 3],
    drv_ver: [u32; 3],
    drv_req: [u32; 3],
    vk_num_compute_queues_required: u32,
    vk_num_graphics_queues_required: u32,
    vk_num_device_extensions: u32,
    vk_device_extensions: *const *const c_char,
    vk_num_instance_extensions: u32,
    vk_instance_extensions: *const *const c_char,
    vk_num_features12: u32,
    vk_features12: *const *const c_char,
    vk_num_features13: u32,
    vk_features13: *const *const c_char,
    vk_num_optical_flow_queues_required: u32,
}

#[repr(C)]
pub struct VulkanInfo {
    pub base: BaseStructure,
    pub device: *mut c_void,
    pub instance: *mut c_void,
    pub physical_device: *mut c_void,
    pub compute_queue_index: u32,
    pub compute_queue_family: u32,
    pub graphics_queue_index: u32,
    pub graphics_queue_family: u32,
    pub optical_flow_queue_index: u32,
    pub optical_flow_queue_family: u32,
    pub use_native_optical_flow_mode: bool,
    pub compute_queue_create_flags: u32,
    pub graphics_queue_create_flags: u32,
    pub optical_flow_queue_create_flags: u32,
}

#[derive(Clone, Copy)]
pub struct RawHandles {
    pub module: usize,
    pub get_proc: fn(usize, &CStr) -> *const c_void,
}

static STATE: OnceLock<Option<LoadedState>> = OnceLock::new();
static ATTACHED: AtomicBool = AtomicBool::new(false);
static EXTS: OnceLock<Mutex<(Vec<Vec<u8>>, Vec<Vec<u8>>)>> = OnceLock::new();

struct LoadedState {
    module: usize,
    sl_set_vulkan_info: unsafe extern "C" fn(*const VulkanInfo) -> i32,
    sl_shutdown: Option<unsafe extern "C" fn() -> i32>,
}

pub fn dlss_requested() -> bool {
    if let Ok(v) = std::env::var("VICTORY_DLSS") {
        let s = v.trim();
        if s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on") {
            return true;
        }
    }
    if let Ok(v) = std::env::var("VICTORY_MENU_DLSS") {
        let s = v.trim().to_ascii_lowercase();
        if !s.is_empty() && s != "off" && s != "0" {
            return true;
        }
    }
    false
}

fn find_interposer() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VICTORY_STREAMLINE_DIR") {
        if !dir.is_empty() {
            let direct = PathBuf::from(&dir).join("sl.interposer.dll");
            if direct.is_file() {
                return Some(direct);
            }
            let nested = PathBuf::from(&dir).join("bin").join("x64").join("sl.interposer.dll");
            if nested.is_file() {
                return Some(nested);
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("victory").join("streamline").join("bin").join("x64").join("sl.interposer.dll");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(windows)]
fn verify_authenticode(path: &Path) -> bool {
    #[repr(C)]
    struct FileInfo {
        cb: u32,
        file_path: *const u16,
        file: *mut c_void,
        known_subject: *const c_void,
    }
    #[repr(C)]
    struct TrustData {
        cb: u32,
        policy_cb: *mut c_void,
        sip_cb: *mut c_void,
        ui_choice: u32,
        revocation: u32,
        union_choice: u32,
        file_info: *mut FileInfo,
        state_action: u32,
        state_data: *mut c_void,
        url_ref: *mut u16,
        prov_flags: u32,
        ui_context: u32,
        sig_settings: *mut c_void,
    }
    #[link(name = "wintrust")]
    unsafe extern "system" {
        fn WinVerifyTrust(hwnd: *mut c_void, action: *mut Guid, data: *mut c_void) -> i32;
    }
    let mut action = Guid {
        data1: 0x00aa_c56b,
        data2: 0xcd44,
        data3: 0x11d0,
        data4: [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
    };
    let wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let mut fi = FileInfo {
        cb: std::mem::size_of::<FileInfo>() as u32,
        file_path: wide.as_ptr(),
        file: std::ptr::null_mut(),
        known_subject: std::ptr::null_mut(),
    };
    let mut td = TrustData {
        cb: std::mem::size_of::<TrustData>() as u32,
        policy_cb: std::ptr::null_mut(),
        sip_cb: std::ptr::null_mut(),
        ui_choice: 2,   // WTD_UI_NONE
        revocation: 0,  // WTD_REVOKE_NONE
        union_choice: 1, // WTD_CHOICE_FILE
        file_info: &mut fi,
        state_action: 1, // WTD_STATEACTION_VERIFY
        state_data: std::ptr::null_mut(),
        url_ref: std::ptr::null_mut(),
        prov_flags: 0x1000, // WTD_CACHE_ONLY_URL_RETRIEVAL
        ui_context: 0,
        sig_settings: std::ptr::null_mut(),
    };
    // SAFETY: standard WinVerifyTrust invocation against WTD_CHOICE_FILE.
    let res = unsafe { WinVerifyTrust((-1isize) as *mut c_void, &mut action, (&raw mut td).cast()) };
    td.state_action = 2; // WTD_STATEACTION_CLOSE
    let _ = unsafe { WinVerifyTrust((-1isize) as *mut c_void, &mut action, (&raw mut td).cast()) };
    res == 0
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

#[cfg(windows)]
fn proc_addr(module: usize, name: &CStr) -> *const c_void {
    unsafe { GetProcAddress(module as *mut c_void, name.as_ptr().cast()) }
}

#[cfg(not(windows))]
fn proc_addr(_module: usize, _name: &CStr) -> *const c_void {
    std::ptr::null()
}

pub fn preinit() {
    if !dlss_requested() {
        return;
    }
    let _ = STATE.get_or_init(init_inner);
}

#[cfg(not(windows))]
fn init_inner() -> Option<LoadedState> {
    None
}

#[cfg(windows)]
fn init_inner() -> Option<LoadedState> {
    let dll = find_interposer()?;
    if !verify_authenticode(&dll) {
        eprintln!("umem streamline: {} failed Authenticode signature verification; DLSS off", dll.display());
        return None;
    }
    let wpath: Vec<u16> = dll.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let module = unsafe { LoadLibraryW(wpath.as_ptr()) } as usize;
    if module == 0 {
        return None;
    }
    type SlInit = unsafe extern "C" fn(*const Preferences, u64) -> i32;
    type SlReq = unsafe extern "C" fn(u32, *mut FeatureRequirements) -> i32;
    type SlSetVk = unsafe extern "C" fn(*const VulkanInfo) -> i32;

    let init_ptr = proc_addr(module, c"slInit");
    let set_vk_ptr = proc_addr(module, c"slSetVulkanInfo");
    if init_ptr.is_null() || set_vk_ptr.is_null() {
        return None;
    }
    let sl_init: SlInit = unsafe { std::mem::transmute(init_ptr) };
    let sl_set_vulkan_info: SlSetVk = unsafe { std::mem::transmute(set_vk_ptr) };
    let shutdown_ptr = proc_addr(module, c"slShutdown");
    let sl_shutdown = (!shutdown_ptr.is_null())
        .then(|| unsafe { std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> i32>(shutdown_ptr) });

    let plugin_dir: Vec<u16> = dll.parent().unwrap_or(&dll).to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let dir_ptr = plugin_dir.as_ptr();
    let feat = FEATURE_DLSS;
    let prefs = Preferences {
        base: BaseStructure { next: std::ptr::null_mut(), kind: PREFS_GUID, version: 1 },
        show_console: false,
        log_level: 0,
        paths_to_plugins: &dir_ptr,
        num_paths_to_plugins: 1,
        path_to_logs_and_data: std::ptr::null(),
        allocate_callback: std::ptr::null(),
        release_callback: std::ptr::null(),
        log_message_callback: std::ptr::null(),
        flags: PREF_DISABLE_CL_TRACKING | PREF_USE_MANUAL_HOOKING,
        features_to_load: &feat,
        num_features_to_load: 1,
        application_id: 0,
        engine: 0,
        engine_version: c"VKtory 0.1".as_ptr(),
        project_id: c"6f0d7b2e-3a41-4c1e-9b57-2d8e4f1a9c30".as_ptr(),
        render_api: RENDER_API_VULKAN,
    };
    let rc = unsafe { sl_init(&prefs, SDK_VERSION) };
    if rc != 0 {
        eprintln!("umem streamline: slInit(Vulkan) returned {rc}; DLSS off");
        return None;
    }
    let req_ptr = proc_addr(module, c"slGetFeatureRequirements");
    if !req_ptr.is_null() {
        let sl_req: SlReq = unsafe { std::mem::transmute(req_ptr) };
        let mut req = FeatureRequirements {
            base: BaseStructure { next: std::ptr::null_mut(), kind: REQ_GUID, version: 2 },
            flags: 0,
            max_num_cpu_threads: 0,
            max_num_viewports: 0,
            num_required_tags: 0,
            required_tags: std::ptr::null(),
            os_ver: [0; 3],
            os_req: [0; 3],
            drv_ver: [0; 3],
            drv_req: [0; 3],
            vk_num_compute_queues_required: 0,
            vk_num_graphics_queues_required: 0,
            vk_num_device_extensions: 0,
            vk_device_extensions: std::ptr::null(),
            vk_num_instance_extensions: 0,
            vk_instance_extensions: std::ptr::null(),
            vk_num_features12: 0,
            vk_features12: std::ptr::null(),
            vk_num_features13: 0,
            vk_features13: std::ptr::null(),
            vk_num_optical_flow_queues_required: 0,
        };
        if unsafe { sl_req(FEATURE_DLSS, &mut req) } == 0 {
            let copy_strs = |ptr: *const *const c_char, n: u32| -> Vec<Vec<u8>> {
                let mut v = Vec::new();
                if !ptr.is_null() {
                    for i in 0..n as usize {
                        let p = unsafe { *ptr.add(i) };
                        if !p.is_null() {
                            v.push(unsafe { CStr::from_ptr(p) }.to_bytes_with_nul().to_vec());
                        }
                    }
                }
                v
            };
            let inst = copy_strs(req.vk_instance_extensions, req.vk_num_instance_extensions);
            let dev = copy_strs(req.vk_device_extensions, req.vk_num_device_extensions);
            let _ = EXTS.set(Mutex::new((inst, dev)));
        }
    }
    Some(LoadedState { module, sl_set_vulkan_info, sl_shutdown })
}

pub fn extra_instance_exts() -> Vec<Vec<u8>> {
    EXTS.get()
        .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).0.clone())
        .unwrap_or_default()
}

pub fn extra_device_exts() -> Vec<Vec<u8>> {
    EXTS.get()
        .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()).1.clone())
        .unwrap_or_default()
}

pub fn attach_vulkan(instance: vk::Instance, phys: vk::PhysicalDevice, device: vk::Device, queue_family: u32) {
    let Some(Some(st)) = STATE.get() else { return };
    let info = VulkanInfo {
        base: BaseStructure { next: std::ptr::null_mut(), kind: VULKAN_INFO_GUID, version: 3 },
        device: device.as_raw() as *mut c_void,
        instance: instance.as_raw() as *mut c_void,
        physical_device: phys.as_raw() as *mut c_void,
        compute_queue_index: 0,
        compute_queue_family: queue_family,
        graphics_queue_index: 0,
        graphics_queue_family: queue_family,
        optical_flow_queue_index: 0,
        optical_flow_queue_family: 0,
        use_native_optical_flow_mode: false,
        compute_queue_create_flags: 0,
        graphics_queue_create_flags: 0,
        optical_flow_queue_create_flags: 0,
    };
    let rc = unsafe { (st.sl_set_vulkan_info)(&info) };
    if rc == 0 {
        ATTACHED.store(true, Relaxed);
    } else {
        eprintln!("umem streamline: slSetVulkanInfo returned {rc}; DLSS off");
    }
}

pub fn is_ready() -> bool {
    ATTACHED.load(Relaxed)
}

/// Calls `slShutdown()` once before Vulkan device/instance teardown so Streamline hooks do not
/// access destroyed handles or fault on process exit.
pub fn shutdown() {
    if !ATTACHED.swap(false, Relaxed) {
        return;
    }
    if let Some(Some(st)) = STATE.get() {
        if let Some(sl_shutdown) = st.sl_shutdown {
            unsafe {
                let _ = sl_shutdown();
            }
        }
    }
}

pub fn raw_handles() -> Option<RawHandles> {
    if !is_ready() {
        return None;
    }
    let st = STATE.get()?.as_ref()?;
    Some(RawHandles { module: st.module, get_proc: proc_addr })
}
