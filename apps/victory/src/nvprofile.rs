//! `victory nv-profile`: NVIDIA's shader heap via NVAPI driver settings (DRS).

use std::ffi::c_void;

use anyhow::{Context, Result, bail};

pub const SHADER_HEAP_SETTING: u32 = 0x001A_BC0F;
pub const PROFILE: &str = "VKtory (shader heap)";
pub const SIZES_MB: [u32; 2] = [1024, 2048];

const UNICODE_LEN: usize = 2048;
type Unicode = [u16; UNICODE_LEN];

const OK: i32 = 0;
const SETTING_NOT_FOUND: i32 = -160;
const PROFILE_NOT_FOUND: i32 = -163;
const EXECUTABLE_NOT_FOUND: i32 = -166;
const INVALID_USER_PRIVILEGE: i32 = -137;

const fn version<T>(v: u32) -> u32 {
    size_of::<T>() as u32 | (v << 16)
}

#[repr(C)]
struct Profile {
    version: u32,
    name: Unicode,
    gpu_support: u32,
    is_predefined: u32,
    num_apps: u32,
    num_settings: u32,
}

#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    app_name: Unicode,
    friendly_name: Unicode,
    launcher: Unicode,
}

#[repr(C)]
struct Setting {
    version: u32,
    name: Unicode,
    id: u32,
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: [u8; 4100],
    current: [u8; 4100],
}

const _: () = assert!(size_of::<Profile>() == 4116);
const _: () = assert!(size_of::<Application>() == 12296);
const _: () = assert!(size_of::<Setting>() == 12320);

fn unicode(s: &str) -> Box<Unicode> {
    let mut out = Box::new([0u16; UNICODE_LEN]);
    for (slot, unit) in out.iter_mut().take(UNICODE_LEN - 1).zip(s.encode_utf16()) {
        *slot = unit;
    }
    out
}

fn from_unicode(s: &Unicode) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

fn zeroed<T>() -> Box<T> {
    // SAFETY: plain integer/array POD layouts.
    unsafe { Box::new(std::mem::zeroed()) }
}

pub fn bytes_of(mb: u32) -> u32 {
    mb << 20
}

pub fn exe_names(own: Option<&str>, extra: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let candidates = std::iter::once("victory.exe")
        .chain(own)
        .chain(extra.iter().map(String::as_str));
    for name in candidates {
        let name = name.rsplit(['\\', '/']).next().unwrap_or(name).trim();
        if name.is_empty() {
            continue;
        }
        let name = if name.to_ascii_lowercase().ends_with(".exe") {
            name.to_owned()
        } else {
            format!("{name}.exe")
        };
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    names
}

type Session = *mut c_void;
type Handle = *mut c_void;

struct Api {
    create_session: unsafe extern "C" fn(*mut Session) -> i32,
    destroy_session: unsafe extern "C" fn(Session) -> i32,
    load_settings: unsafe extern "C" fn(Session) -> i32,
    save_settings: unsafe extern "C" fn(Session) -> i32,
    find_profile: unsafe extern "C" fn(Session, *const u16, *mut Handle) -> i32,
    create_profile: unsafe extern "C" fn(Session, *mut Profile, *mut Handle) -> i32,
    delete_profile: unsafe extern "C" fn(Session, Handle) -> i32,
    create_application: unsafe extern "C" fn(Session, Handle, *mut Application) -> i32,
    find_application: unsafe extern "C" fn(Session, *const u16, *mut Handle, *mut Application) -> i32,
    set_setting: unsafe extern "C" fn(Session, Handle, *mut Setting) -> i32,
    get_setting: unsafe extern "C" fn(Session, Handle, u32, *mut Setting) -> i32,
    get_profile_info: unsafe extern "C" fn(Session, Handle, *mut Profile) -> i32,
}

impl Api {
    fn load() -> Result<Self> {
        use windows_sys::Win32::System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        };
        let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
        // SAFETY: System32 DLL load.
        let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            bail!("nvapi64.dll is not on this PC: no NVIDIA driver, nothing to do");
        }
        // SAFETY: exported symbol name.
        let query = unsafe { GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()) }
            .context("nvapi64.dll has no nvapi_QueryInterface")?;
        // SAFETY: nvapi_QueryInterface ABI.
        let query: unsafe extern "C" fn(u32) -> *mut c_void = unsafe { std::mem::transmute(query) };
        let get = |id: u32, what: &str| -> Result<*mut c_void> {
            // SAFETY: documented NVAPI interface IDs.
            let f = unsafe { query(id) };
            if f.is_null() {
                bail!("this NVIDIA driver does not give {what}")
            } else {
                Ok(f)
            }
        };
        let initialize = get(0x0150_E828, "NvAPI_Initialize")?;
        // SAFETY: NvAPI_Initialize(void).
        let status =
            unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(initialize)() };
        if status != OK {
            bail!("NvAPI_Initialize failed ({status}): no NVIDIA card in use?");
        }
        // SAFETY: standard NVAPI DRS entry point signatures.
        unsafe {
            Ok(Self {
                create_session: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut Session) -> i32>(get(0x0694_D52E, "NvAPI_DRS_CreateSession")?),
                destroy_session: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session) -> i32>(get(0xDAD9_CFF8, "NvAPI_DRS_DestroySession")?),
                load_settings: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session) -> i32>(get(0x375D_BD6B, "NvAPI_DRS_LoadSettings")?),
                save_settings: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session) -> i32>(get(0xFCBC_7E14, "NvAPI_DRS_SaveSettings")?),
                find_profile: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, *const u16, *mut Handle) -> i32>(get(0x7E4A_9A0B, "NvAPI_DRS_FindProfileByName")?),
                create_profile: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, *mut Profile, *mut Handle) -> i32>(get(0xCC17_6068, "NvAPI_DRS_CreateProfile")?),
                delete_profile: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, Handle) -> i32>(get(0x1709_3206, "NvAPI_DRS_DeleteProfile")?),
                create_application: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, Handle, *mut Application) -> i32>(get(0x4347_A9DE, "NvAPI_DRS_CreateApplication")?),
                find_application: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, *const u16, *mut Handle, *mut Application) -> i32>(get(0xEEE5_66B2, "NvAPI_DRS_FindApplicationByName")?),
                set_setting: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, Handle, *mut Setting) -> i32>(get(0x577D_D202, "NvAPI_DRS_SetSetting")?),
                get_setting: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, Handle, u32, *mut Setting) -> i32>(get(0x73BF_8338, "NvAPI_DRS_GetSetting")?),
                get_profile_info: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Session, Handle, *mut Profile) -> i32>(get(0x61CD_6FD6, "NvAPI_DRS_GetProfileInfo")?),
            })
        }
    }
}

struct Drs {
    api: Api,
    session: Session,
}

impl Drs {
    fn open() -> Result<Self> {
        let api = Api::load()?;
        let mut session: Session = std::ptr::null_mut();
        // SAFETY: out-parameter.
        let status = unsafe { (api.create_session)(&mut session) };
        if status != OK {
            bail!("NvAPI_DRS_CreateSession failed ({status})");
        }
        let drs = Self { api, session };
        // SAFETY: open session.
        let status = unsafe { (drs.api.load_settings)(drs.session) };
        if status != OK {
            bail!("NvAPI_DRS_LoadSettings failed ({status})");
        }
        Ok(drs)
    }

    fn find_profile(&self, name: &str) -> Result<Option<Handle>> {
        let name = unicode(name);
        let mut handle: Handle = std::ptr::null_mut();
        // SAFETY: NUL-terminated UTF-16 profile name and out-parameter.
        match unsafe { (self.api.find_profile)(self.session, name.as_ptr(), &mut handle) } {
            OK => Ok(Some(handle)),
            PROFILE_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_FindProfileByName failed ({status})"),
        }
    }

    fn profile_of(&self, exe: &str) -> Result<Option<(Handle, String)>> {
        let name = unicode(exe);
        let mut handle: Handle = std::ptr::null_mut();
        let mut app = zeroed::<Application>();
        app.version = version::<Application>(1);
        // SAFETY: NUL-terminated UTF-16 exe name and out-parameters.
        match unsafe { (self.api.find_application)(self.session, name.as_ptr(), &mut handle, &mut *app) } {
            OK => Ok(Some((handle, self.profile_name(handle)?))),
            EXECUTABLE_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_FindApplicationByName({exe}) failed ({status})"),
        }
    }

    fn profile_name(&self, handle: Handle) -> Result<String> {
        let mut info = zeroed::<Profile>();
        info.version = version::<Profile>(1);
        // SAFETY: valid handle and output buffer.
        let status = unsafe { (self.api.get_profile_info)(self.session, handle, &mut *info) };
        if status != OK {
            bail!("NvAPI_DRS_GetProfileInfo failed ({status})");
        }
        Ok(from_unicode(&info.name))
    }

    fn heap(&self, profile: Handle) -> Result<Option<u32>> {
        let mut setting = zeroed::<Setting>();
        setting.version = version::<Setting>(1);
        // SAFETY: valid handle and setting buffer.
        match unsafe { (self.api.get_setting)(self.session, profile, SHADER_HEAP_SETTING, &mut *setting) } {
            OK => Ok(Some(u32::from_le_bytes(setting.current[..4].try_into().expect("4 bytes")))),
            SETTING_NOT_FOUND => Ok(None),
            status => bail!("NvAPI_DRS_GetSetting failed ({status})"),
        }
    }

    fn set_heap(&self, profile: Handle, bytes: u32) -> Result<()> {
        let mut setting = zeroed::<Setting>();
        setting.version = version::<Setting>(1);
        setting.id = SHADER_HEAP_SETTING;
        setting.kind = 0;
        setting.current[..4].copy_from_slice(&bytes.to_le_bytes());
        // SAFETY: valid handle and setting buffer.
        let status = unsafe { (self.api.set_setting)(self.session, profile, &mut *setting) };
        if status != OK {
            bail!("NvAPI_DRS_SetSetting failed ({status})");
        }
        Ok(())
    }

    fn create_profile(&self, name: &str) -> Result<Handle> {
        let mut profile = zeroed::<Profile>();
        profile.version = version::<Profile>(1);
        profile.name = *unicode(name);
        let mut handle: Handle = std::ptr::null_mut();
        // SAFETY: valid profile struct and out-parameter.
        let status = unsafe { (self.api.create_profile)(self.session, &mut *profile, &mut handle) };
        if status != OK {
            bail!("NvAPI_DRS_CreateProfile failed ({status})");
        }
        Ok(handle)
    }

    fn add_app(&self, profile: Handle, exe: &str) -> Result<()> {
        let mut app = zeroed::<Application>();
        app.version = version::<Application>(1);
        app.app_name = *unicode(exe);
        app.friendly_name = *unicode(exe);
        // SAFETY: valid handle and app struct.
        let status = unsafe { (self.api.create_application)(self.session, profile, &mut *app) };
        if status != OK {
            bail!("NvAPI_DRS_CreateApplication({exe}) failed ({status})");
        }
        Ok(())
    }

    fn delete_profile(&self, profile: Handle) -> Result<()> {
        // SAFETY: valid handle from this session.
        let status = unsafe { (self.api.delete_profile)(self.session, profile) };
        if status != OK {
            bail!("NvAPI_DRS_DeleteProfile failed ({status})");
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        // SAFETY: open session.
        match unsafe { (self.api.save_settings)(self.session) } {
            OK => Ok(()),
            INVALID_USER_PRIVILEGE => {
                bail!("the driver refused to save: run this from an administrator prompt (Run as administrator)")
            }
            status => bail!("NvAPI_DRS_SaveSettings failed ({status})"),
        }
    }
}

impl Drop for Drs {
    fn drop(&mut self) {
        // SAFETY: open session from `open`.
        unsafe { (self.api.destroy_session)(self.session) };
    }
}

fn describe(value: Option<u32>) -> String {
    match value {
        Some(bytes) => format!("{} MiB (0x{bytes:08X})", bytes >> 20),
        None => "not set (the driver's 512 MiB)".to_owned(),
    }
}

pub fn status(exes: &[String]) -> Result<()> {
    let drs = Drs::open()?;
    for exe in exes {
        match drs.profile_of(exe)? {
            Some((handle, name)) => {
                println!("{exe}: profile \"{name}\", shader heap {}", describe(drs.heap(handle)?))
            }
            None => println!("{exe}: in no profile, shader heap not set (the driver's 512 MiB)"),
        }
    }
    Ok(())
}

pub fn install(mb: u32, exes: &[String]) -> Result<()> {
    if !SIZES_MB.contains(&mb) {
        bail!("--mb {mb}: use 1024 or 2048");
    }
    let bytes = bytes_of(mb);
    let drs = Drs::open()?;
    let ours = match drs.find_profile(PROFILE)? {
        Some(handle) => handle,
        None => drs.create_profile(PROFILE)?,
    };
    drs.set_heap(ours, bytes)?;
    for exe in exes {
        match drs.profile_of(exe)? {
            Some((_, name)) if name == PROFILE => println!("{exe}: already in \"{PROFILE}\""),
            Some((handle, name)) => {
                drs.set_heap(handle, bytes)?;
                println!("{exe}: is in the profile \"{name}\"; the shader heap is set there (remove will not undo that one)");
            }
            None => {
                drs.add_app(ours, exe)?;
                println!("{exe}: added to \"{PROFILE}\"");
            }
        }
    }
    drs.save()?;
    println!("shader heap set to {mb} MiB. Start the title again for it to apply; `victory nv-profile --remove` takes it away.");
    Ok(())
}

pub fn remove() -> Result<()> {
    let drs = Drs::open()?;
    match drs.find_profile(PROFILE)? {
        Some(handle) => {
            drs.delete_profile(handle)?;
            drs.save()?;
            println!("removed the profile \"{PROFILE}\"; the driver's own settings apply again");
        }
        None => println!("there is no profile \"{PROFILE}\": nothing to remove"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heap_value_is_the_size_in_bytes() {
        assert_eq!(bytes_of(1024), 0x4000_0000);
        assert_eq!(bytes_of(2048), 0x8000_0000);
    }

    #[test]
    fn versions_carry_the_structure_size() {
        assert_eq!(version::<Profile>(1), 0x0001_1014);
        assert_eq!(version::<Application>(1), 0x0001_3008);
        assert_eq!(version::<Setting>(1), 0x0001_3020);
    }

    #[test]
    fn exe_names_are_file_names_once_each() {
        let extra = vec![
            r"C:\Games\x\TestApp.EXE".to_owned(),
            "scarlett".to_owned(),
            "VICTORY.exe".to_owned(),
            " ".to_owned(),
        ];
        assert_eq!(
            exe_names(Some("victory-test.exe"), &extra),
            ["victory.exe", "victory-test.exe", "TestApp.EXE", "scarlett.exe"]
        );
        assert_eq!(exe_names(Some("victory.exe"), &[]), ["victory.exe"]);
    }

    #[test]
    fn names_round_trip_and_long_ones_stay_terminated() {
        assert_eq!(from_unicode(&unicode(PROFILE)), PROFILE);
        let long = "x".repeat(5000);
        let u = unicode(&long);
        assert_eq!(u[UNICODE_LEN - 1], 0);
        assert_eq!(from_unicode(&u).len(), UNICODE_LEN - 1);
    }
}
