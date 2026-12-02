//! State and hooks shared between `victory-hle` and the in-process settings menu.
//!
//! Phase 2 uses these handles directly; the Vulkan/ImGui settings menu (Phase 1)
//! will bind to the same atomics and entry points.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
    (SETTINGS_MENU_OPEN.load(Ordering::Relaxed), false)
}

/// Routes a synthesized virtual-key event from the controller to the settings menu.
pub fn settings_pad_key(_key: Option<u16>) {}

/// Forwards a `WM_MOUSEWHEEL` delta (`WHEEL_DELTA = 120` per notch) to the settings menu.
pub fn push_settings_menu_wheel(_delta: i16) {}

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
