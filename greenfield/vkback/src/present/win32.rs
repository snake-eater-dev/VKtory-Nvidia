//! Native Win32 window surface and size/minimize/destroy tracking for the live presenter
//! (replaces XCB child-window presentation when running natively on Windows).
use crate::dev::Dev;
use ash::vk;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic, IsWindow};

pub struct Win32 {
    hwnd: HWND,
}

/// What happened to the watched Win32 window on this poll.
#[derive(Default, Debug, PartialEq)]
pub struct Seen {
    pub size: Option<(u32, u32)>,
    pub destroyed: bool,
    pub mapped: Option<bool>,
}

impl Win32 {
    /// Raw Win32 `HWND` for cursor hit-testing and foreground checks in the in-process UI.
    pub fn hwnd_raw(&self) -> HWND {
        self.hwnd
    }

    /// Validates `parent` as a live Win32 `HWND` and returns `(Win32, width, height)`.
    pub fn open(parent: u64) -> Result<(Win32, u32, u32), String> {
        if parent == 0 {
            return Err("null HWND".into());
        }
        let hwnd = parent as usize as HWND;
        if unsafe { IsWindow(hwnd) } == 0 {
            return Err(format!("HWND {parent:#x} is not a valid window"));
        }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetClientRect(hwnd, &mut rc) } == 0 {
            return Err(format!("GetClientRect({parent:#x}) failed"));
        }
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;
        Ok((Win32 { hwnd }, w, h))
    }

    /// Creates a `VK_KHR_win32_surface` directly on the title's `HWND`.
    pub fn create_surface(&self, d: &Dev) -> Result<vk::SurfaceKHR, String> {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let ws = ash::khr::win32_surface::Instance::new(&d.entry, &d.instance);
        let ci = vk::Win32SurfaceCreateInfoKHR::default()
            .hinstance(hinstance as vk::HINSTANCE)
            .hwnd(self.hwnd as vk::HWND);
        unsafe { ws.create_win32_surface(&ci, None) }.map_err(|e| format!("win32 surface: {e}"))
    }

    /// Polls window existence, iconic (minimized) state, and client dimensions.
    pub fn poll(&self) -> Seen {
        if unsafe { IsWindow(self.hwnd) } == 0 {
            return Seen { destroyed: true, ..Default::default() };
        }
        if unsafe { IsIconic(self.hwnd) } != 0 {
            return Seen { mapped: Some(false), ..Default::default() };
        }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetClientRect(self.hwnd, &mut rc) } == 0 {
            return Seen { mapped: Some(false), ..Default::default() };
        }
        let w = (rc.right - rc.left).max(0) as u32;
        let h = (rc.bottom - rc.top).max(0) as u32;
        if w == 0 || h == 0 {
            return Seen { mapped: Some(false), ..Default::default() };
        }
        Seen { size: Some((w, h)), destroyed: false, mapped: Some(true) }
    }
}
