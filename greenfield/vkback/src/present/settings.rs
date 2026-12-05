//! Persistent `victory-settings.txt`, live Vulkan UI atomics, preset profiles, and live `bindings.ini`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Swapchain present mode selected by `VKB_PRESENT_MODE`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentModeChoice {
    Auto = 0,
    Immediate = 1,
    Mailbox = 2,
    Fifo = 3,
}

impl PresentModeChoice {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "immediate" | "off" | "0" => Self::Immediate,
            "mailbox" | "fast" => Self::Mailbox,
            "fifo" | "vsync" | "on" | "1" => Self::Fifo,
            _ => Self::Auto,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Immediate,
            2 => Self::Mailbox,
            3 => Self::Fifo,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Immediate => "immediate",
            Self::Mailbox => "mailbox",
            Self::Fifo => "fifo",
        }
    }
}

/// HUD placement corner (`VICTORY_HUD_SIDE`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudCorner {
    TopLeft = 0,
    TopRight = 1,
    BottomLeft = 2,
    BottomRight = 3,
}

impl HudCorner {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "right" | "top-right" => Self::TopRight,
            "bottom-left" => Self::BottomLeft,
            "bottom-right" => Self::BottomRight,
            _ => Self::TopLeft,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::TopRight,
            2 => Self::BottomLeft,
            3 => Self::BottomRight,
            _ => Self::TopLeft,
        }
    }

    pub fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    pub fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }
}

/// Legacy bitmask constants preserved for existing callers (`SEC_*`).
pub const SEC_TIMING: u8 = 1 << 0;
pub const SEC_VULKAN: u8 = 1 << 1;
pub const SEC_MEMORY: u8 = 1 << 2;
pub const SEC_SYSTEM: u8 = 1 << 3;
pub const SEC_GRAPHS: u8 = 1 << 4;
pub const SEC_ALL: u8 = SEC_TIMING | SEC_VULKAN | SEC_MEMORY | SEC_SYSTEM | SEC_GRAPHS;

/// 9 individual F3 Stats Panel part flags matching `darner`'s 9 toggles (`VICTORY_PANEL_*`).
pub const PART_FPS: u16 = 1 << 0;
pub const PART_GAME: u16 = 1 << 1;
pub const PART_PICTURE: u16 = 1 << 2;
pub const PART_GPU: u16 = 1 << 3;
pub const PART_MEMORY: u16 = 1 << 4;
pub const PART_CPU: u16 = 1 << 5;
pub const PART_SPECS: u16 = 1 << 6;
pub const PART_COST: u16 = 1 << 7;
pub const PART_GRAPHS: u16 = 1 << 8;
pub const PART_ALL: u16 =
    PART_FPS | PART_GAME | PART_PICTURE | PART_GPU | PART_MEMORY | PART_CPU | PART_SPECS | PART_COST | PART_GRAPHS;

pub const PART_KEYS: [(u16, &str); 9] = [
    (PART_FPS, "VICTORY_PANEL_FPS"),
    (PART_GAME, "VICTORY_PANEL_GAME"),
    (PART_PICTURE, "VICTORY_PANEL_PICTURE"),
    (PART_GPU, "VICTORY_PANEL_GPU"),
    (PART_MEMORY, "VICTORY_PANEL_MEMORY"),
    (PART_CPU, "VICTORY_PANEL_CPU"),
    (PART_SPECS, "VICTORY_PANEL_SPECS"),
    (PART_COST, "VICTORY_PANEL_COST"),
    (PART_GRAPHS, "VICTORY_PANEL_GRAPHS"),
];

static INIT_ONCE: OnceLock<()> = OnceLock::new();
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
static ADVISOR_OPEN: AtomicBool = AtomicBool::new(false);
static PANEL_OPEN: AtomicBool = AtomicBool::new(false);
static FPS_LINE_ON: AtomicBool = AtomicBool::new(false);
static PRESENT_MODE: AtomicU8 = AtomicU8::new(0);
static HUD_SIDE: AtomicU8 = AtomicU8::new(1); // default top-right for stats panel
static OPACITY_PCT: AtomicU32 = AtomicU32::new(25);
static SHADOW_LIFT_PCT: AtomicU32 = AtomicU32::new(0);
static SHARPEN_PCT: AtomicU32 = AtomicU32::new(0);
static UI_SCALE_PCT: AtomicU32 = AtomicU32::new(0); // 0 = auto
static PANEL_SECTIONS: AtomicU8 = AtomicU8::new(SEC_ALL);
static PANEL_PARTS: AtomicU16 = AtomicU16::new(PART_ALL);
static AUTO_CENTER_DIRTY: AtomicBool = AtomicBool::new(false);
static AUTO_CENTER_ON: AtomicBool = AtomicBool::new(false);
static PAD_TOGGLE_PENDING: AtomicBool = AtomicBool::new(false);
static LIVE_FPS_CAP: AtomicU32 = AtomicU32::new(0);
static MNK_BINDINGS_GEN: AtomicU64 = AtomicU64::new(0);
static PENDING_PE_ACTION: AtomicU8 = AtomicU8::new(0);
static GPU_BUSY_US: AtomicU64 = AtomicU64::new(0);
static CONSOLE_IS_SERIES_S: AtomicBool = AtomicBool::new(false);
static RENDER_RES_HINT: AtomicU64 = AtomicU64::new(0);
static LAST_ACTION_STATUS: AtomicU8 = AtomicU8::new(0);
static PAD_EVENT_QUEUE: Mutex<std::collections::VecDeque<Option<u16>>> = Mutex::new(std::collections::VecDeque::new());
static WHEEL_DELTA: AtomicI32 = AtomicI32::new(0);

pub(crate) fn init_from_env() {
    INIT_ONCE.get_or_init(|| {
        super::i18n::initialize();
        if let Ok(v) = std::env::var("VKB_PRESENT_MODE") {
            PRESENT_MODE.store(PresentModeChoice::parse(&v) as u8, Relaxed);
        }
        FPS_LINE_ON.store(env_bool("VICTORY_FPS_LINE", false), Relaxed);
        ADVISOR_OPEN.store(env_bool("VICTORY_ADVISOR", false), Relaxed);
        PANEL_OPEN.store(env_bool("VICTORY_PANEL", false), Relaxed);
        AUTO_CENTER_ON.store(env_bool("VICTORY_VEHICLE_AUTO_CENTER", false), Relaxed);
        if let Ok(v) = std::env::var("VICTORY_HUD_SIDE") {
            HUD_SIDE.store(HudCorner::parse(&v) as u8, Relaxed);
        }
        if let Ok(v) = std::env::var("VICTORY_OVERLAY_OPACITY")
            && let Ok(n) = v.trim().trim_end_matches('%').parse::<u32>()
        {
            OPACITY_PCT.store(n.min(75), Relaxed);
        }
        if let Ok(v) = std::env::var("VICTORY_SHADOW_LIFT")
            && let Ok(n) = v.trim().trim_end_matches('%').parse::<u32>()
        {
            SHADOW_LIFT_PCT.store(n.min(100), Relaxed);
        }
        if let Ok(v) = std::env::var("VICTORY_SHARPEN")
            && let Ok(n) = v.trim().trim_end_matches('%').parse::<u32>()
        {
            SHARPEN_PCT.store(n.min(100), Relaxed);
        }
        if let Ok(v) = std::env::var("VICTORY_UI_PCT")
            && let Ok(n) = v.trim().parse::<u32>()
            && n >= 50
        {
            UI_SCALE_PCT.store(n.clamp(50, 400), Relaxed);
        }
        let mut parts = PART_ALL;
        if let Ok(v) = std::env::var("VICTORY_PANEL_SECTIONS") {
            let sec = parse_sections(&v);
            PANEL_SECTIONS.store(sec, Relaxed);
            if sec & SEC_TIMING == 0 { parts &= !(PART_FPS | PART_GAME | PART_PICTURE); }
            if sec & SEC_VULKAN == 0 { parts &= !(PART_GPU | PART_COST); }
            if sec & SEC_MEMORY == 0 { parts &= !PART_MEMORY; }
            if sec & SEC_SYSTEM == 0 { parts &= !(PART_CPU | PART_SPECS); }
            if sec & SEC_GRAPHS == 0 { parts &= !PART_GRAPHS; }
        }
        for (bit, key) in PART_KEYS {
            if let Ok(v) = std::env::var(key) {
                if matches!(v.trim(), "0" | "off" | "false") {
                    parts &= !bit;
                } else if matches!(v.trim(), "1" | "on" | "true") {
                    parts |= bit;
                }
            }
        }
        PANEL_PARTS.store(parts, Relaxed);
        if let Ok(v) = std::env::var("VICTORY_MENU_FPS") {
            apply_live_fps_str(&v);
        }
        if let Ok(v) = std::env::var("VKTORY_CONSOLE")
            && v.trim().eq_ignore_ascii_case("series-s")
        {
            CONSOLE_IS_SERIES_S.store(true, Relaxed);
            frame::tiling::set_series_s(true);
        }
    });
}

fn env_bool(name: &str, default: bool) -> bool {
    match std::env::var(name).ok().as_deref().map(str::trim) {
        Some("1") | Some("on") | Some("true") => true,
        Some("0") | Some("off") | Some("false") => false,
        _ => default,
    }
}

pub fn parse_sections(s: &str) -> u8 {
    let mut bits = 0u8;
    for part in s.split(',') {
        match part.trim().to_ascii_lowercase().as_str() {
            "all" => bits |= SEC_ALL,
            "timing" => bits |= SEC_TIMING,
            "vulkan" => bits |= SEC_VULKAN,
            "memory" => bits |= SEC_MEMORY,
            "system" => bits |= SEC_SYSTEM,
            "graphs" => bits |= SEC_GRAPHS,
            _ => {}
        }
    }
    if bits == 0 && s.trim().is_empty() { SEC_ALL } else { bits }
}

pub fn format_sections(bits: u8) -> String {
    if bits == SEC_ALL {
        return "all".to_owned();
    }
    let mut parts = Vec::new();
    for (bit, name) in [
        (SEC_TIMING, "timing"),
        (SEC_VULKAN, "vulkan"),
        (SEC_MEMORY, "memory"),
        (SEC_SYSTEM, "system"),
        (SEC_GRAPHS, "graphs"),
    ] {
        if bits & bit != 0 {
            parts.push(name);
        }
    }
    if parts.is_empty() { "none".to_owned() } else { parts.join(",") }
}

pub fn add_gpu_busy_us(us: u64) {
    GPU_BUSY_US.fetch_add(us, Relaxed);
}

pub fn gpu_busy_us() -> u64 {
    GPU_BUSY_US.load(Relaxed)
}

pub fn menu_open() -> bool {
    init_from_env();
    MENU_OPEN.load(Relaxed)
}

pub fn toggle_menu() {
    init_from_env();
    let was = MENU_OPEN.load(Relaxed);
    MENU_OPEN.store(!was, Relaxed);
    PAD_TOGGLE_PENDING.store(false, Relaxed);
}

pub fn set_menu_open(open: bool) {
    init_from_env();
    MENU_OPEN.store(open, Relaxed);
    PAD_TOGGLE_PENDING.store(false, Relaxed);
}

pub fn toggle_advisor() {
    init_from_env();
    let next = !ADVISOR_OPEN.load(Relaxed);
    ADVISOR_OPEN.store(next, Relaxed);
    persist_live_bool("VICTORY_ADVISOR", next);
}

pub fn toggle_panel() {
    init_from_env();
    let next = !PANEL_OPEN.load(Relaxed);
    PANEL_OPEN.store(next, Relaxed);
    persist_live_bool("VICTORY_PANEL", next);
}

pub fn advisor_open() -> bool {
    init_from_env();
    ADVISOR_OPEN.load(Relaxed)
}

pub fn panel_open() -> bool {
    init_from_env();
    PANEL_OPEN.load(Relaxed)
}

pub fn fps_line_on() -> bool {
    init_from_env();
    FPS_LINE_ON.load(Relaxed)
}

pub fn overlay_opacity_pct() -> u32 {
    init_from_env();
    OPACITY_PCT.load(Relaxed).min(75)
}

pub fn hud_corner() -> HudCorner {
    init_from_env();
    HudCorner::from_u8(HUD_SIDE.load(Relaxed))
}

pub fn ui_scale_pct() -> Option<u32> {
    init_from_env();
    let n = UI_SCALE_PCT.load(Relaxed);
    (n >= 50).then_some(n)
}

pub fn panel_sections() -> u8 {
    init_from_env();
    PANEL_SECTIONS.load(Relaxed)
}

pub fn panel_parts() -> u16 {
    init_from_env();
    PANEL_PARTS.load(Relaxed)
}

pub fn live_present_mode() -> PresentModeChoice {
    init_from_env();
    PresentModeChoice::from_u8(PRESENT_MODE.load(Relaxed))
}

/// Shadow lift normalized into `0.0..=0.30` (from `0..=100`%).
pub fn live_shadow_lift() -> f32 {
    init_from_env();
    (SHADOW_LIFT_PCT.load(Relaxed).min(100) as f32 / 100.0) * 0.30
}

/// Compute sharpening strength `0.0..=1.0` (from `VICTORY_SHARPEN` `0..=100`%).
pub fn live_sharpen() -> f32 {
    init_from_env();
    (SHARPEN_PCT.load(Relaxed).min(100) as f32) / 100.0
}

pub fn auto_center_on() -> bool {
    init_from_env();
    AUTO_CENTER_ON.load(Relaxed)
}

pub fn set_auto_center_live(on: bool) {
    init_from_env();
    AUTO_CENTER_ON.store(on, Relaxed);
    AUTO_CENTER_DIRTY.store(true, Relaxed);
}

pub fn apply_live_fps_str(v: &str) {
    let cap = match v.trim().to_ascii_lowercase().as_str() {
        "none" | "0" => u32::MAX,
        other => other.parse::<u32>().unwrap_or(0),
    };
    if cap != 0 {
        LIVE_FPS_CAP.store(cap, Relaxed);
    }
}

/// Checks and consumes the one-time per-build 60s F2 Advisor intro flag (`VICTORY_ADVISOR_FIRST`).
pub fn claim_first_start_advisor() -> bool {
    let mut map = load_settings_map();
    let build = super::start_notice::BUILD;
    if map.get("VICTORY_ADVISOR_FIRST").is_some_and(|v| v == build) {
        return false;
    }
    map.insert("VICTORY_ADVISOR_FIRST".to_owned(), build.to_owned());
    let _ = save_settings_map(&map);
    true
}

pub fn set_live_env_value(key: &str, val: &str) {
    init_from_env();
    match key {
        "VKB_PRESENT_MODE" => PRESENT_MODE.store(PresentModeChoice::parse(val) as u8, Relaxed),
        "VICTORY_MENU_FPS" => apply_live_fps_str(val),
        "VICTORY_FPS_LINE" => FPS_LINE_ON.store(val.trim() == "1", Relaxed),
        "VICTORY_ADVISOR" => ADVISOR_OPEN.store(val.trim() == "1", Relaxed),
        "VICTORY_PANEL" => PANEL_OPEN.store(val.trim() == "1", Relaxed),
        "VICTORY_HUD_SIDE" => HUD_SIDE.store(HudCorner::parse(val) as u8, Relaxed),
        "VICTORY_MENU_LANGUAGE" => super::i18n::set_language(val),
        "VICTORY_UI_PCT" => {
            let n = val.trim().parse::<u32>().unwrap_or(0);
            UI_SCALE_PCT.store(if n >= 50 { n.clamp(50, 400) } else { 0 }, Relaxed);
        }
        "VICTORY_OVERLAY_OPACITY" => {
            if let Ok(n) = val.trim().trim_end_matches('%').parse::<u32>() {
                OPACITY_PCT.store(n.min(75), Relaxed);
            }
        }
        "VICTORY_SHADOW_LIFT" => {
            if let Ok(n) = val.trim().trim_end_matches('%').parse::<u32>() {
                SHADOW_LIFT_PCT.store(n.min(100), Relaxed);
            }
        }
        "VICTORY_SHARPEN" => {
            if let Ok(n) = val.trim().trim_end_matches('%').parse::<u32>() {
                SHARPEN_PCT.store(n.min(100), Relaxed);
            }
        }
        "VICTORY_PANEL_SECTIONS" => PANEL_SECTIONS.store(parse_sections(val), Relaxed),
        "VICTORY_VEHICLE_AUTO_CENTER" => set_auto_center_live(val.trim() == "1"),
        other => {
            for (bit, k) in PART_KEYS {
                if k == other {
                    let on = !matches!(val.trim(), "0" | "off" | "false");
                    let cur = PANEL_PARTS.load(Relaxed);
                    PANEL_PARTS.store(if on { cur | bit } else { cur & !bit }, Relaxed);
                    break;
                }
            }
        }
    }
}

pub fn request_pe_action(code: u8) {
    PENDING_PE_ACTION.store(code, Relaxed);
}

pub fn take_action_status() -> Option<u8> {
    let s = LAST_ACTION_STATUS.swap(0, Relaxed);
    (s != 0).then_some(s)
}

pub fn take_wheel_notches() -> i32 {
    WHEEL_DELTA.swap(0, Relaxed) / 120
}

pub fn take_pad_events() -> Vec<Option<u16>> {
    let mut g = PAD_EVENT_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    g.drain(..).collect()
}

pub fn console_is_series_s() -> bool {
    CONSOLE_IS_SERIES_S.load(Relaxed)
}

pub fn pe_render_res_hint() -> Option<(u32, u32)> {
    let packed = RENDER_RES_HINT.load(Relaxed);
    let (w, h) = ((packed >> 16) as u32, (packed & 0xFFFF) as u32);
    (w > 0 && h > 0).then_some((w, h))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UiSyncIn {
    pub pad_event: Option<Option<u16>>,
    pub wheel_delta: i16,
    pub is_series_s: bool,
    pub f8_auto_center: Option<bool>,
    pub pe_action_status: u8,
    pub render_res_hint: (u32, u32),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UiSyncOut {
    pub menu_open: bool,
    pub pad_toggle_pending: bool,
    pub auto_center: Option<bool>,
    pub pending_pe_action: u8,
    pub mnk_bindings_gen: u64,
    pub live_fps_cap: u32,
}

/// Processes PE->vkback UI events and returns updated vkback->PE states.
pub fn ui_sync(input: UiSyncIn) -> UiSyncOut {
    init_from_env();
    CONSOLE_IS_SERIES_S.store(input.is_series_s, Relaxed);
    frame::tiling::set_series_s(input.is_series_s);
    if input.render_res_hint.0 > 0 && input.render_res_hint.1 > 0 {
        RENDER_RES_HINT.store((u64::from(input.render_res_hint.0) << 16) | u64::from(input.render_res_hint.1), Relaxed);
    }
    if input.pe_action_status != 0 {
        LAST_ACTION_STATUS.store(input.pe_action_status, Relaxed);
    }
    if input.wheel_delta != 0 {
        WHEEL_DELTA.fetch_add(i32::from(input.wheel_delta), Relaxed);
    }
    if let Some(ev) = input.pad_event {
        if ev == Some(0x70) {
            toggle_menu();
        } else {
            PAD_EVENT_QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push_back(ev);
        }
    }
    if let Some(on) = input.f8_auto_center {
        AUTO_CENTER_ON.store(on, Relaxed);
        persist_live_bool("VICTORY_VEHICLE_AUTO_CENTER", on);
    }
    let ac = if AUTO_CENTER_DIRTY.swap(false, Relaxed) {
        Some(AUTO_CENTER_ON.load(Relaxed))
    } else {
        None
    };
    UiSyncOut {
        menu_open: MENU_OPEN.load(Relaxed),
        pad_toggle_pending: PAD_TOGGLE_PENDING.load(Relaxed),
        auto_center: ac,
        pending_pe_action: PENDING_PE_ACTION.swap(0, Relaxed),
        mnk_bindings_gen: MNK_BINDINGS_GEN.load(Relaxed),
        live_fps_cap: LIVE_FPS_CAP.swap(0, Relaxed),
    }
}

/// Resolves `%LOCALAPPDATA%\victory\victory-settings.txt` or `VICTORY_MENU_FILE` / `VICTORY_HOME`.
pub fn settings_file_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("VICTORY_MENU_FILE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(h) = std::env::var_os("VICTORY_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(h).join("victory-settings.txt"));
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join("victory").join("victory-settings.txt"))
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local/share/victory/victory-settings.txt")))
}

/// Lists available `.zip` or save folders in `VICTORY_SAVE_SHARE` for the Import Save picker.
pub fn list_share_saves() -> Vec<(String, PathBuf)> {
    let Some(dir) = std::env::var_os("VICTORY_SAVE_SHARE").filter(|v| !v.is_empty()).map(PathBuf::from) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(std::time::SystemTime, String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let is_zip = p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"));
            let is_dir = p.is_dir();
            if !is_zip && !is_dir {
                return None;
            }
            let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, name, p))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    entries.into_iter().map(|(_, n, p)| (n, p)).collect()
}

pub fn load_settings_map() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(path) = settings_file_path() else { return map };
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    for line in text.lines() {
        let s = line.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = s.split_once('=') {
            let k = k.trim();
            if !k.is_empty() {
                map.insert(k.to_owned(), v.trim().to_owned());
            }
        }
    }
    map
}

pub fn save_settings_map(map: &BTreeMap<String, String>) -> std::io::Result<PathBuf> {
    let path = settings_file_path().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings path"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut out = format!("# Saved by the F1 menu{eol}");
    for (k, v) in map {
        if !v.is_empty() {
            out.push_str(k);
            out.push('=');
            out.push_str(v);
            out.push_str(eol);
        }
    }
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

fn persist_live_bool(key: &str, on: bool) {
    let mut map = load_settings_map();
    map.insert(key.to_owned(), if on { "1" } else { "0" }.to_owned());
    let _ = save_settings_map(&map);
}

pub const PRESETS: &[&str] = &["CUSTOM", "ULTRA PERFORMANCE", "LOW", "MEDIUM", "HIGH", "MAX"];

pub fn apply_preset(name: &str, values: &mut BTreeMap<String, String>) {
    let set = |m: &mut BTreeMap<String, String>, k: &str, v: &str| {
        if v.is_empty() { m.remove(k); } else { m.insert(k.to_owned(), v.to_owned()); }
        set_live_env_value(k, v);
        if matches!(k, "VKB_REC_THREADS" | "VKB_POOL_TRIM_MS") {
            let _ = crate::switches::apply_lines(&format!("{k}={v}"), 0.0, 0);
        }
    };
    match name {
        "ULTRA PERFORMANCE" => {
            set(values, "VICTORY_MENU_CONSOLE", "series-s");
            set(values, "VICTORY_MENU_RES", "720p");
            set(values, "VICTORY_MENU_FPS", "60");
            set(values, "VKB_PRESENT_MODE", "immediate");
            set(values, "VKB_REC_THREADS", "4");
        }
        "LOW" => {
            set(values, "VICTORY_MENU_CONSOLE", "series-s");
            set(values, "VICTORY_MENU_RES", "1080p");
            set(values, "VICTORY_MENU_FPS", "60");
            set(values, "VKB_PRESENT_MODE", "immediate");
            set(values, "VKB_REC_THREADS", "4");
        }
        "MEDIUM" => {
            set(values, "VICTORY_MENU_CONSOLE", "series-x");
            set(values, "VICTORY_MENU_RES", "1080p");
            set(values, "VICTORY_MENU_FPS", "60");
            set(values, "VKB_PRESENT_MODE", "auto");
            set(values, "VKB_REC_THREADS", "3");
        }
        "HIGH" => {
            set(values, "VICTORY_MENU_CONSOLE", "series-x");
            set(values, "VICTORY_MENU_RES", "1440p");
            set(values, "VICTORY_MENU_FPS", "60");
            set(values, "VKB_PRESENT_MODE", "auto");
            set(values, "VKB_REC_THREADS", "3");
        }
        "MAX" => {
            set(values, "VICTORY_MENU_CONSOLE", "series-x");
            set(values, "VICTORY_MENU_RES", "4k");
            set(values, "VICTORY_MENU_FPS", "none");
            set(values, "VKB_PRESENT_MODE", "mailbox");
            set(values, "VKB_REC_THREADS", "4");
        }
        _ => {}
    }
}

/// Live `bindings.ini` editor for the `CONTROLS` page (`VICTORY_MNK_BINDINGS`).
pub struct Binds {
    file: PathBuf,
    text: String,
    pub at: usize,
    pub waiting: Option<[bool; 256]>,
}

impl Binds {
    pub const SENSITIVITY: &str = "Sensitivity";
    pub const ROWS: [(&str, &str); 21] = [
        ("MoveUp", "MOVE FORWARD"),
        ("MoveDown", "MOVE BACK"),
        ("MoveLeft", "MOVE LEFT"),
        ("MoveRight", "MOVE RIGHT"),
        ("RT", "RT (SHOOT / ACCELERATE)"),
        ("LT", "LT (AIM / BRAKE)"),
        ("A", "A (CONFIRM)"),
        ("B", "B (BACK)"),
        ("X", "X"),
        ("Y", "Y (ENTER / EXIT VEHICLE)"),
        ("LB", "LB"),
        ("RB", "RB"),
        ("LS", "LEFT STICK CLICK"),
        ("RS", "RIGHT STICK CLICK"),
        ("Menu", "MENU"),
        ("View", "VIEW"),
        ("DpadUp", "D-PAD UP"),
        ("DpadDown", "D-PAD DOWN"),
        ("DpadLeft", "D-PAD LEFT"),
        ("DpadRight", "D-PAD RIGHT"),
        (Self::SENSITIVITY, "MOUSE SENSITIVITY"),
    ];

    pub fn open() -> Option<Self> {
        let file = std::env::var_os("VICTORY_MNK_BINDINGS")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("VICTORY_HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join("bindings.ini")))
            .or_else(|| std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|d| PathBuf::from(d).join("victory").join("bindings.ini")))?;
        let text = std::fs::read_to_string(&file).unwrap_or_else(|_| {
            "MoveUp = W\nMoveDown = S\nMoveLeft = A\nMoveRight = D\n\
             RT = Mouse1\nLT = Mouse2\nA = Space\nB = Esc\nX = R\nY = F\n\
             LB = Q\nRB = E\nLS = Shift\nRS = C\nMenu = Tab\nView = V\n\
             DpadUp = Up\nDpadDown = Down\nDpadLeft = Left\nDpadRight = Right\n\
             Sensitivity = 0.135\n"
                .to_owned()
        });
        Some(Self { file, text, at: 0, waiting: None })
    }

    pub fn value(&self, name: &str) -> String {
        self.text
            .lines()
            .find_map(|l| setting_val(l, name))
            .map(|v| v.trim().to_ascii_uppercase())
            .unwrap_or_default()
    }

    pub fn set(&mut self, name: &str, value: &str) -> bool {
        let text = with_setting(&self.text, name, value);
        if let Some(parent) = self.file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&self.file, &text).is_ok() {
            self.text = text;
            MNK_BINDINGS_GEN.fetch_add(1, Relaxed);
            true
        } else {
            false
        }
    }

    pub fn sensitivity(&mut self, step: isize) -> Option<String> {
        let cur = self
            .value(Self::SENSITIVITY)
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.135);
        let next = format!("{:.3}", (cur + 0.015 * step as f32).clamp(0.015, 1.500));
        self.set(Self::SENSITIVITY, &next).then_some(next)
    }

    #[cfg(windows)]
    pub fn listen(&mut self) {
        self.waiting = Some(held_keys());
    }

    #[cfg(windows)]
    pub fn heard(&mut self) -> Option<u8> {
        let was = self.waiting.as_mut()?;
        let now = held_keys();
        let key = (1usize..255)
            .find(|&vk| now[vk] && !was[vk] && !matches!(vk, 0x1B | 0x70))
            .map(|vk| vk as u8);
        *was = now;
        if key.is_some() {
            self.waiting = None;
        }
        key
    }

    pub fn vk_name(vk: u8) -> String {
        match vk {
            b'A'..=b'Z' | b'0'..=b'9' => (vk as char).to_string(),
            1 => "Mouse1".into(),
            2 => "Mouse2".into(),
            4 => "Mouse3".into(),
            5 => "Mouse4".into(),
            6 => "Mouse5".into(),
            8 => "Backspace".into(),
            9 => "Tab".into(),
            13 => "Enter".into(),
            16 => "Shift".into(),
            17 => "Ctrl".into(),
            18 => "Alt".into(),
            32 => "Space".into(),
            37 => "Left".into(),
            38 => "Up".into(),
            39 => "Right".into(),
            40 => "Down".into(),
            _ => format!("0x{vk:02X}"),
        }
    }
}

#[cfg(windows)]
fn held_keys() -> [bool; 256] {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let mut down = [false; 256];
    for (vk, slot) in down.iter_mut().enumerate().skip(1).take(254) {
        // SAFETY: side-effect-free key state query.
        *slot = unsafe { GetAsyncKeyState(vk as i32) } < 0;
    }
    down
}

fn setting_val<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (k, v) = line.split('#').next()?.split_once('=')?;
    k.trim().eq_ignore_ascii_case(name).then_some(v)
}

fn with_setting(text: &str, name: &str, value: &str) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = Vec::new();
    let mut done = false;
    for line in text.lines() {
        if setting_val(line, name).is_some() {
            if !done {
                out.push(format!("{name} = {value}"));
                done = true;
            }
        } else {
            out.push(line.to_owned());
        }
    }
    if !done {
        out.push(format!("{name} = {value}"));
    }
    out.join(end) + end
}
