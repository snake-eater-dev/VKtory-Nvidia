//! State and hooks shared between `victory-hle`, `victory-gpu`, and vkback's Vulkan UI.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

/// Whether the in-process settings menu is currently open. While true, the
/// title receives no keyboard or mouse look input.
pub static SETTINGS_MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Incremented whenever the in-process menu writes `bindings.ini` so
/// `victory-hle::modules::mnk` reloads key bindings live.
pub static MNK_BINDINGS_CHANGED: AtomicU32 = AtomicU32::new(0);

/// Controller access mode for the in-process settings menu (`VICTORY_MENU_PAD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPadMode {
    Off,
    MenuOnly,
    StickShortcut,
}

static PAD_TOGGLE_PENDING: AtomicBool = AtomicBool::new(false);
static PENDING_PAD_KEY: AtomicU16 = AtomicU16::new(0);
static PENDING_PAD_STATE: AtomicU8 = AtomicU8::new(0); // 0=none, 1=disconnect/None, 2=key
static PENDING_WHEEL: AtomicI32 = AtomicI32::new(0);
/// 0=unchanged/unset, 1=auto-center off, 2=auto-center on.
static VEHICLE_AUTO_CENTER_LIVE: AtomicU8 = AtomicU8::new(0);
static F8_SYNC_PENDING: AtomicU8 = AtomicU8::new(0); // 0=none, 1=off, 2=on
static LAST_BINDINGS_GEN: AtomicU64 = AtomicU64::new(0);
static PENDING_ACTION_STATUS: AtomicU8 = AtomicU8::new(0);
static ACTION_HANDLER: OnceLock<fn(u8) -> u8> = OnceLock::new();

/// Registers the PE-side handler for F1 Tools menu actions (restart, close, shaders, saves).
pub fn set_ui_action_handler(handler: fn(u8) -> u8) {
    let _ = ACTION_HANDLER.set(handler);
}

/// Returns the live vehicle auto-center state pushed by the F1 menu, if set (`Some(true)` = enabled).
pub fn vehicle_auto_center_override() -> Option<bool> {
    match VEHICLE_AUTO_CENTER_LIVE.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Notifies vkback's F1 menu when `F8` toggles vehicle camera auto-center on the PE side.
pub fn notify_f8_auto_center(on: bool) {
    let v = if on { 2 } else { 1 };
    VEHICLE_AUTO_CENTER_LIVE.store(v, Ordering::Relaxed);
    F8_SYNC_PENDING.store(v, Ordering::Relaxed);
    #[cfg(all(windows, feature = "diagnostics"))]
    crate::vklive::sync_ui_fast();
}

/// Reads `VICTORY_MENU_PAD` (`menu` -> `MenuOnly`, `1` -> `StickShortcut`,
/// otherwise `Off`), cached for the process lifetime.
pub fn settings_pad_mode() -> SettingsPadMode {
    static MODE: OnceLock<SettingsPadMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("VICTORY_MENU_PAD").as_deref() {
        Ok("menu") => SettingsPadMode::MenuOnly,
        Ok("1") => SettingsPadMode::StickShortcut,
        _ => SettingsPadMode::Off,
    })
}

/// Returns `(menu_open, toggle_pending)` for the controller menu router.
pub fn settings_pad_capture() -> (bool, bool) {
    (
        SETTINGS_MENU_OPEN.load(Ordering::Relaxed),
        PAD_TOGGLE_PENDING.load(Ordering::Relaxed),
    )
}

/// Routes a synthesized virtual-key event from the controller to the settings menu.
pub fn settings_pad_key(key: Option<u16>) {
    match key {
        Some(vk) => {
            PENDING_PAD_KEY.store(vk, Ordering::Relaxed);
            PENDING_PAD_STATE.store(2, Ordering::Relaxed);
            if vk == 0x70 {
                PAD_TOGGLE_PENDING.store(true, Ordering::Relaxed);
            }
        }
        None => {
            PENDING_PAD_KEY.store(0, Ordering::Relaxed);
            PENDING_PAD_STATE.store(1, Ordering::Relaxed);
        }
    }
    #[cfg(all(windows, feature = "diagnostics"))]
    crate::vklive::sync_ui_fast();
}

/// Forwards a `WM_MOUSEWHEEL` delta (`WHEEL_DELTA = 120` per notch) to the settings menu.
pub fn push_settings_menu_wheel(delta: i16) {
    PENDING_WHEEL.fetch_add(i32::from(delta), Ordering::Relaxed);
    #[cfg(all(windows, feature = "diagnostics"))]
    crate::vklive::sync_ui_fast();
}

#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn take_ui_sync_args() -> [u64; 3] {
    let pad_state = PENDING_PAD_STATE.swap(0, Ordering::Relaxed);
    let pad_key = PENDING_PAD_KEY.swap(0, Ordering::Relaxed);
    let wheel = PENDING_WHEEL.swap(0, Ordering::Relaxed).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    let f8 = F8_SYNC_PENDING.swap(0, Ordering::Relaxed);
    let mut flags = u64::from(pad_key);
    if wheel != 0 {
        flags |= (1u64 << 16) | (u64::from(wheel as u16) << 17);
    }
    if crate::console::current() == crate::console::Console::SeriesS {
        flags |= 1u64 << 33;
    }
    if f8 != 0 {
        flags |= 1u64 << 34;
        if f8 == 2 {
            flags |= 1u64 << 35;
        }
    }
    if pad_state != 0 {
        flags |= 1u64 << 36;
        if pad_state == 2 {
            flags |= 1u64 << 37;
        }
    }
    let status = u64::from(PENDING_ACTION_STATUS.swap(0, Ordering::Relaxed));
    let (rw, rh) = parse_size_env("VICTORY_NATIVE_SIZE")
        .or_else(|| parse_size_env("VICTORY_DISPLAY_MODE"))
        .unwrap_or((0, 0));
    let res = (u64::from(rw) << 16) | u64::from(rh);
    [flags, status, res]
}

#[cfg(all(windows, feature = "diagnostics"))]
fn parse_size_env(name: &str) -> Option<(u32, u32)> {
    let val = std::env::var(name).ok()?;
    let (w, h) = val.trim().split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn apply_ui_sync_outputs(o: &[u64; 6]) {
    let flags = o[0];
    SETTINGS_MENU_OPEN.store((flags & 1) != 0, Ordering::Relaxed);
    PAD_TOGGLE_PENDING.store((flags & 2) != 0, Ordering::Relaxed);
    if (flags & 4) != 0 {
        let on = (flags & 8) != 0;
        VEHICLE_AUTO_CENTER_LIVE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
        // SAFETY: updates process-local env to stay consistent with F8 toggle.
        unsafe {
            if on {
                std::env::set_var("VICTORY_VEHICLE_AUTO_CENTER", "1");
            } else {
                std::env::remove_var("VICTORY_VEHICLE_AUTO_CENTER");
            }
        }
    }
    let bindings_gen = o[1];
    let prev = LAST_BINDINGS_GEN.swap(bindings_gen, Ordering::Relaxed);
    if bindings_gen > prev && bindings_gen > 0 {
        MNK_BINDINGS_CHANGED.fetch_add(1, Ordering::Relaxed);
    }
    let fps = o[2] as u32;
    if fps != 0 {
        crate::frame::set_live_fps_cap(fps);
    }
    let action = ((flags >> 8) & 0xFF) as u8;
    if action != 0
        && let Some(handler) = ACTION_HANDLER.get()
    {
        let status = handler(action);
        if status != 0 {
            PENDING_ACTION_STATUS.store(status, Ordering::Relaxed);
        }
    }
}

static WORLD_SINCE: OnceLock<Instant> = OnceLock::new();

/// Instant when the first frame of 500 draws or more was presented (past menus and loading screens).
pub fn world_since() -> Option<Instant> {
    WORLD_SINCE.get().copied()
}

/// Records a presented frame's draw count to detect when the 3D world begins rendering.
pub(crate) fn note_world_draws(draws: u64) {
    if draws >= 500
        && WORLD_SINCE.get().is_none()
        && WORLD_SINCE.set(Instant::now()).is_ok()
    {
        tracing::info!(
            frames = crate::frames_begun(),
            "the world: the first frame of 500 draws or more"
        );
    }
}
