//! Startup loader for `victory-settings.txt` so persistent F1 settings take effect before
//! title initialization (`CLI / explicit env > victory-settings.txt > defaults`).

use std::path::PathBuf;

/// Resolves the persistent settings file path (`VICTORY_MENU_FILE` > `VICTORY_HOME\victory-settings.txt`
/// > `%LOCALAPPDATA%\victory\victory-settings.txt`).
pub fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("VICTORY_MENU_FILE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(h) = std::env::var_os("VICTORY_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(h).join("victory-settings.txt"));
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join("victory").join("victory-settings.txt"))
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share/victory/victory-settings.txt"))
        })
}

/// Reads `victory-settings.txt` at process startup and seeds any unset environment variables.
/// Explicit environment variables or launcher CLI flags always take precedence.
pub fn load_startup_env() -> Option<PathBuf> {
    let p = path()?;
    if std::env::var_os("VICTORY_MENU_FILE").is_none_or(|v| v.is_empty()) {
        // SAFETY: called once on the main thread before worker threads spawn.
        unsafe { std::env::set_var("VICTORY_MENU_FILE", &p) };
    }
    let Ok(text) = std::fs::read_to_string(&p) else {
        return Some(p);
    };
    for line in text.lines() {
        let s = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = s.split_once('=') else { continue };
        let k = k.trim();
        let v = v.trim();
        if k.is_empty() || v.is_empty() {
            continue;
        }
        // One-shot action flags must never stick across restarts via settings file.
        if matches!(k, "VICTORY_CLEAR_SHADERS" | "VICTORY_PRELOAD_SHADERS") {
            continue;
        }
        if std::env::var_os(k).is_none_or(|cur| cur.is_empty()) {
            // SAFETY: called once on main thread at startup before spawning workers/title threads.
            unsafe { std::env::set_var(k, v) };
        }
    }
    translate_menu_res();
    translate_menu_rt();
    translate_menu_dlss();
    Some(p)
}

/// Applies `VICTORY_MENU_DLSS` (`off|quality|balanced|performance|ultraperformance|dlaa`) so both
/// `VICTORY_DLSS=1` and `VICTORY_DLSS_MODE=<mode>` are set consistently before device creation.
pub fn translate_menu_dlss() {
    let Ok(mode) = std::env::var("VICTORY_MENU_DLSS") else { return };
    let clean = mode.trim().to_ascii_lowercase();
    // SAFETY: called during startup before worker threads spawn.
    unsafe {
        if clean.is_empty() || clean == "off" || clean == "0" {
            std::env::remove_var("VICTORY_DLSS");
            std::env::remove_var("VICTORY_DLSS_MODE");
        } else {
            if std::env::var_os("VICTORY_DLSS").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_DLSS", "1");
            }
            if std::env::var_os("VICTORY_DLSS_MODE").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_DLSS_MODE", &clean);
            }
        }
    }
}

/// Applies `VICTORY_MENU_RT` (`on` | `software` | `off`, default `on`) so RT toggles match
/// before Vulkan backend and shader translation initialize.
pub fn translate_menu_rt() {
    let mode = std::env::var("VICTORY_MENU_RT")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase());
    let off = matches!(mode.as_deref(), Some("off" | "0" | "false"));
    // SAFETY: startup main thread before spawning worker threads.
    unsafe {
        if off {
            if std::env::var_os("VKB_RT_OFF").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VKB_RT_OFF", "1");
            }
            if std::env::var_os("VICTORY_BVH_MISS").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_BVH_MISS", "1");
            }
            std::env::remove_var("VICTORY_BVH_BUILDER");
            if std::env::var_os("VICTORY_SHADOW_LIFT").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_SHADOW_LIFT", "25");
            }
        } else {
            if std::env::var_os("VICTORY_BVH_BUILDER").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_BVH_BUILDER", "1");
            }
            if matches!(mode.as_deref(), Some("on" | "software" | "1" | "true")) {
                std::env::remove_var("VKB_RT_OFF");
                std::env::remove_var("VICTORY_BVH_MISS");
            }
        }
    }
}

fn translate_menu_res() {
    let is_series_s = std::env::var("VICTORY_MENU_CONSOLE")
        .is_ok_and(|c| c.trim().eq_ignore_ascii_case("series-s"));
    if is_series_s {
        return;
    }
    let Ok(res) = std::env::var("VICTORY_MENU_RES") else { return };
    let target = match res.trim().to_ascii_lowercase().as_str() {
        "720p" => Some("1280x720"),
        "1080p" => Some("1920x1080"),
        "1440p" => Some("2560x1440"),
        _ => None,
    };
    if let Some(dims) = target {
        // SAFETY: startup main thread before native_1440p checks.
        unsafe {
            if std::env::var_os("VICTORY_NATIVE_SIZE").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_NATIVE_SIZE", dims);
            }
            if std::env::var_os("VICTORY_NATIVE_1440P").is_none_or(|v| v.is_empty()) {
                std::env::set_var("VICTORY_NATIVE_1440P", "1");
            }
        }
    }
}

/// Returns the saved console profile (`"series-s"` or `"series-x"`) if present in `victory-settings.txt`/env.
pub fn saved_console() -> Option<String> {
    std::env::var("VICTORY_MENU_CONSOLE")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "series-s" | "series-x"))
}
