//! Hardware-tier Auto-Detect for the F1 Tools -> Auto-Detect action (`autodetect.rs`).
//! Computes safe console profile, render resolution, FPS cap, Vulkan record threads,
//! and VRAM budget cap from GPU dedicated VRAM, vendor, system RAM, and monitor refresh rate.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: &'static str,
    pub old: Option<String>,
    pub new: String,
}

#[derive(Clone, Debug)]
pub struct HardwareSpec {
    pub gpu_name: String,
    pub vendor_id: u32,
    pub vram_mb: u64,
    pub ram_mb: u64,
    pub refresh_hz: u32,
    pub width: u32,
    pub threads: usize,
}

impl HardwareSpec {
    pub fn from_vk(d: &crate::dev::Dev) -> Self {
        let (gpu_name, vram_bytes, vendor_id) = super::specs::gpu_summary(d);
        let (_, total_ram, _) = super::hud::pc_memory();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let (width, refresh_hz) = monitor_metrics();
        Self {
            gpu_name,
            vendor_id,
            vram_mb: vram_bytes >> 20,
            ram_mb: total_ram >> 20,
            refresh_hz,
            width,
            threads,
        }
    }
}

#[cfg(windows)]
fn monitor_metrics() -> (u32, u32) {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    // SAFETY: plain POD struct queried for current primary monitor.
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    if unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) } != 0 {
        (dm.dmPelsWidth.max(1920), dm.dmDisplayFrequency.max(60))
    } else {
        (1920, 60)
    }
}

#[cfg(not(windows))]
fn monitor_metrics() -> (u32, u32) {
    (1920, 60)
}

pub fn recommend(hw: &HardwareSpec) -> Vec<(&'static str, &'static str)> {
    let laptop = hw.gpu_name.to_ascii_lowercase().contains("laptop");
    let mut tier: u8 = if hw.vram_mb < 6_000 {
        0
    } else if hw.vram_mb < 10_000 {
        1
    } else if hw.vram_mb < 14_500 {
        2
    } else if hw.vram_mb < 20_500 {
        3
    } else {
        4
    };
    if hw.ram_mb <= 17_000 || laptop {
        tier = tier.min(1);
    }
    if hw.vendor_id != 0x10DE && tier > 2 {
        tier = 2;
    }

    let (console, res, vram_cap) = match tier {
        0 => ("series-s", "720p", "4096"),
        1 => ("series-s", "1080p", "6144"),
        2 => ("series-s", "1080p", "8192"),
        3 => ("series-x", "1440p", ""),
        _ => ("series-x", if hw.width >= 3840 { "4k" } else { "1440p" }, ""),
    };
    let fps = if hw.refresh_hz >= 100 { "none" } else { "60" };
    let rec_threads = if hw.threads >= 12 { "4" } else if hw.threads >= 8 { "3" } else { "2" };
    vec![
        ("VICTORY_MENU_CONSOLE", console),
        ("VICTORY_MENU_RES", res),
        ("VICTORY_MENU_RT", "off"),
        ("VICTORY_MENU_FPS", fps),
        ("VKB_PRESENT_MODE", if fps == "none" { "mailbox" } else { "auto" }),
        ("VKB_REC_THREADS", rec_threads),
        ("VICTORY_VRAM_BUDGET_MB", vram_cap),
    ]
}

/// Applies auto-detect picks to `values` and returns `(changes, snapshot_before)` for Undo.
pub fn apply(hw: &HardwareSpec, values: &mut BTreeMap<String, String>) -> (Vec<Change>, BTreeMap<String, String>) {
    let before = values.clone();
    let picks = recommend(hw);
    let mut changes = Vec::new();
    for (key, new_val) in picks {
        let old = values.get(key).cloned();
        let changed = old.as_deref().unwrap_or("") != new_val;
        if new_val.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.to_owned(), new_val.to_owned());
        }
        super::settings::set_live_env_value(key, new_val);
        if key == "VKB_REC_THREADS" {
            let _ = crate::switches::apply_lines(&format!("{key}={new_val}"), 0.0, 0);
        }
        if changed {
            changes.push(Change { key, old, new: new_val.to_owned() });
        }
    }
    (changes, before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_reasonable_tiers_by_vram_and_ram() {
        let low = HardwareSpec { gpu_name: "RTX 3060 Laptop GPU".into(), vendor_id: 0x10DE, vram_mb: 6144, ram_mb: 16384, refresh_hz: 144, width: 1920, threads: 16 };
        let picks = recommend(&low);
        assert!(picks.contains(&("VICTORY_MENU_CONSOLE", "series-s")));
        assert!(picks.contains(&("VICTORY_MENU_RES", "1080p")));
        assert!(picks.contains(&("VICTORY_MENU_FPS", "none")));

        let high = HardwareSpec { gpu_name: "RTX 4090".into(), vendor_id: 0x10DE, vram_mb: 24564, ram_mb: 65536, refresh_hz: 144, width: 3840, threads: 16 };
        let hp = recommend(&high);
        assert!(hp.contains(&("VICTORY_MENU_CONSOLE", "series-x")));
        assert!(hp.contains(&("VICTORY_MENU_RES", "4k")));
        assert!(hp.contains(&("VKB_REC_THREADS", "4")));
    }
}
