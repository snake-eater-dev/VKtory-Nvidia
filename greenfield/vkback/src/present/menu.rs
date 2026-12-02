//! F1 Vulkan Settings Menu state machine, mouse/keyboard/gamepad navigation, and Vice City card renderer.

use ash::vk;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::canvas::{Canvas, Layer, opacity_to_bg_alpha, sc, scu, theme};
use super::menu_items::{
    ACT_CLEAR_CACHE, ACT_CLOSE_NOW, ACT_EXPORT_SAVE, ACT_IMPORT_SAVE, ACT_PRELOAD_SHADERS,
    ACT_RESET_DEFAULTS, ACT_RESTART_NOW, ALL_SETTING_KEYS, ItemKind, MenuItem, Page, items_for,
};
use super::settings::{
    Binds, PRESETS, SEC_ALL, apply_preset, auto_center_on, format_sections, load_settings_map,
    menu_open, overlay_opacity_pct, panel_sections, parse_sections, request_pe_action,
    save_settings_map, set_live_env_value, set_menu_open, take_action_status, take_pad_events,
    take_wheel_notches,
};
use crate::dev::Dev;

const VISIBLE_ROWS: usize = 9;

#[derive(Clone, Copy)]
enum Nav {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    NextTab,
    PrevTab,
}

/// Interactive F1 menu controller & premultiplied-RGBA compositor.
pub struct MenuState {
    page: Page,
    sel: usize,
    scroll: usize,
    preset_idx: usize,
    values: BTreeMap<String, String>,
    initial: BTreeMap<String, String>,
    adapters: Vec<(String, String)>,
    binds: Option<Binds>,
    layer: Layer,
    dirty: bool,
    was_open: bool,
    restart_needed: bool,
    toast: Option<(String, Instant)>,
    key_prev: [bool; 256],
    lmb_prev: bool,
    last_ext: vk::Extent2D,
    last_opacity: u32,
    last_auto_center: bool,
}

impl MenuState {
    pub fn new(d: &Dev) -> Self {
        let mut adapters = vec![(String::new(), "AUTO (FIRST DISCRETE)".to_owned())];
        // SAFETY: read-only physical device property enumeration on live instance.
        if let Ok(pdevs) = unsafe { d.instance.enumerate_physical_devices() } {
            for (idx, pdev) in pdevs.into_iter().enumerate() {
                let props = unsafe { d.instance.get_physical_device_properties(pdev) };
                let name = props
                    .device_name_as_c_str()
                    .map(|c| c.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| format!("GPU {idx}"));
                adapters.push((name.clone(), format!("{idx}: {name}")));
            }
        }
        let values = load_settings_map();
        let initial = values.clone();
        Self {
            page: Page::Picture,
            sel: 0,
            scroll: 0,
            preset_idx: 0,
            values,
            initial,
            adapters,
            binds: Binds::open(),
            layer: Layer::default(),
            dirty: true,
            was_open: false,
            restart_needed: false,
            toast: None,
            key_prev: [false; 256],
            lmb_prev: false,
            last_ext: vk::Extent2D::default(),
            last_opacity: u32::MAX,
            last_auto_center: auto_center_on(),
        }
    }

    pub fn free(&mut self, dev: &ash::Device) {
        self.layer.free(dev);
    }

    fn set_toast(&mut self, msg: &str) {
        self.toast = Some((msg.to_owned(), Instant::now()));
        self.dirty = true;
    }

    fn value_for<'a>(&'a self, item: &'a MenuItem) -> &'a str {
        if item.env_key.is_empty() {
            return item.default_val;
        }
        self.values.get(item.env_key).map(String::as_str).unwrap_or(item.default_val)
    }

    fn is_modified(&self, item: &MenuItem) -> bool {
        if item.env_key.is_empty() {
            return false;
        }
        let cur = self.values.get(item.env_key).map(String::as_str).unwrap_or(item.default_val);
        let init = self.initial.get(item.env_key).map(String::as_str).unwrap_or(item.default_val);
        !item.live && cur != init
    }

    fn display_value(&self, item: &MenuItem) -> String {
        match item.kind {
            ItemKind::Preset => PRESETS[self.preset_idx].to_owned(),
            ItemKind::PanelSection(bit) => {
                let sec = self
                    .values
                    .get("VICTORY_PANEL_SECTIONS")
                    .map(|s| parse_sections(s))
                    .unwrap_or_else(panel_sections);
                if sec & bit != 0 { "ON".to_owned() } else { "OFF".to_owned() }
            }
            ItemKind::AdapterPicker => {
                let v = self.value_for(item);
                self.adapters
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(v) || (!v.is_empty() && k.to_ascii_lowercase().contains(&v.to_ascii_lowercase())))
                    .map(|(_, lbl)| lbl.clone())
                    .unwrap_or_else(|| if v.is_empty() { "AUTO".into() } else { v.to_owned() })
            }
            ItemKind::BindRow(idx) => {
                if self.binds.as_ref().is_some_and(|b| b.waiting.is_some() && b.at == idx) {
                    return "PRESS ANY KEY...".to_owned();
                }
                let (key, _) = Binds::ROWS[idx];
                self.binds
                    .as_ref()
                    .map(|b| b.value(key))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "-".to_owned())
            }
            ItemKind::Action(_) => "RUN ->".to_owned(),
            ItemKind::OptionList => {
                let cur = self.value_for(item);
                item.options
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(cur))
                    .map(|(_, lbl)| (*lbl).to_owned())
                    .unwrap_or_else(|| if cur.is_empty() { "DEFAULT".into() } else { cur.to_ascii_uppercase() })
            }
        }
    }

    fn set_setting(&mut self, item: &MenuItem, val: &str) {
        if item.env_key.is_empty() {
            return;
        }
        if val.is_empty() {
            self.values.remove(item.env_key);
        } else {
            self.values.insert(item.env_key.to_owned(), val.to_owned());
        }
        set_live_env_value(item.env_key, val);
        if matches!(item.env_key, "VKB_REC_THREADS" | "VKB_POOL_TRIM_MS") {
            let _ = crate::switches::apply_lines(&format!("{}={}", item.env_key, val), 0.0, 0);
        }
        if item.live {
            self.set_toast("APPLIED LIVE & SAVED");
        } else {
            self.restart_needed = true;
            self.set_toast("SAVED (RESTART TO APPLY)");
        }
        let _ = save_settings_map(&self.values);
        self.dirty = true;
    }

    fn step_item(&mut self, item: &MenuItem, dir: isize) {
        match item.kind {
            ItemKind::Preset => {
                let n = PRESETS.len();
                self.preset_idx = (self.preset_idx as isize + dir).rem_euclid(n as isize) as usize;
                let preset = PRESETS[self.preset_idx];
                if preset != "CUSTOM" {
                    apply_preset(preset, &mut self.values);
                    let _ = save_settings_map(&self.values);
                    self.restart_needed = true;
                    self.set_toast(&format!("PRESET {preset} APPLIED"));
                }
                self.dirty = true;
            }
            ItemKind::PanelSection(bit) => {
                let cur = self
                    .values
                    .get("VICTORY_PANEL_SECTIONS")
                    .map(|s| parse_sections(s))
                    .unwrap_or_else(panel_sections);
                let next = cur ^ bit;
                let s = format_sections(next);
                self.set_setting(item, &s);
            }
            ItemKind::AdapterPicker => {
                if self.adapters.is_empty() {
                    return;
                }
                let cur = self.value_for(item);
                let pos = self
                    .adapters
                    .iter()
                    .position(|(k, _)| k.eq_ignore_ascii_case(cur))
                    .unwrap_or(0);
                let next = (pos as isize + dir).rem_euclid(self.adapters.len() as isize) as usize;
                let next_val = self.adapters[next].0.clone();
                self.set_setting(item, &next_val);
            }
            ItemKind::OptionList => {
                if item.options.is_empty() {
                    return;
                }
                let cur = self.value_for(item);
                let pos = item
                    .options
                    .iter()
                    .position(|(k, _)| k.eq_ignore_ascii_case(cur))
                    .unwrap_or(0);
                let next = (pos as isize + dir).rem_euclid(item.options.len() as isize) as usize;
                let next_val = item.options[next].0;
                let save_val = if item.env_key == "VICTORY_LEAVE_OUT" && next_val == "clear" { "" } else { next_val };
                self.set_setting(item, save_val);
            }
            ItemKind::BindRow(idx) => {
                if let Some(binds) = self.binds.as_mut() {
                    binds.at = idx;
                    if Binds::ROWS[idx].0 == Binds::SENSITIVITY {
                        if let Some(next) = binds.sensitivity(dir) {
                            self.set_toast(&format!("SENSITIVITY = {next}"));
                        }
                    } else if dir == 0 {
                        #[cfg(windows)]
                        binds.listen();
                        self.set_toast("PRESS NEW KEY / MOUSE BUTTON (ESC CANCELS)");
                    }
                }
            }
            ItemKind::Action(act) if dir == 0 => self.run_action(act),
            ItemKind::Action(_) => {}
        }
    }

    fn run_action(&mut self, act: u8) {
        let _ = save_settings_map(&self.values);
        match act {
            ACT_PRELOAD_SHADERS => {
                self.set_toast("PRELOADING SHADERS (RESTARTING)...");
                request_pe_action(3);
            }
            ACT_CLEAR_CACHE => {
                self.set_toast("CLEARING SHADER CACHE (RESTARTING)...");
                request_pe_action(4);
            }
            ACT_EXPORT_SAVE => {
                self.set_toast("EXPORTING SAVE ZIP...");
                request_pe_action(5);
            }
            ACT_IMPORT_SAVE => {
                self.set_toast("STAGING NEWEST SAVE IMPORT...");
                request_pe_action(6);
            }
            ACT_RESET_DEFAULTS => {
                for key in ALL_SETTING_KEYS {
                    self.values.remove(*key);
                }
                for (k, v) in [
                    ("VKB_PRESENT_MODE", "auto"),
                    ("VICTORY_MENU_FPS", "60"),
                    ("VICTORY_SHADOW_LIFT", "0"),
                    ("VICTORY_FPS_LINE", "0"),
                    ("VICTORY_ADVISOR", "0"),
                    ("VICTORY_PANEL", "0"),
                    ("VICTORY_OVERLAY_OPACITY", "25"),
                    ("VICTORY_PANEL_SECTIONS", &format_sections(SEC_ALL)),
                    ("VICTORY_VEHICLE_AUTO_CENTER", "0"),
                ] {
                    set_live_env_value(k, v);
                }
                let _ = crate::switches::apply_lines("VKB_REC_THREADS=3\nVKB_POOL_TRIM_MS=1000", 0.0, 0);
                self.preset_idx = 0;
                self.restart_needed = true;
                let _ = save_settings_map(&self.values);
                self.set_toast("ALL SETTINGS RESET TO DEFAULTS");
            }
            ACT_RESTART_NOW => {
                self.set_toast("SAVING & RESTARTING...");
                request_pe_action(1);
            }
            ACT_CLOSE_NOW => {
                self.set_toast("SAVING & CLOSING GAME...");
                request_pe_action(2);
            }
            _ => {}
        }
    }

    fn box_rect(ext: vk::Extent2D) -> (u32, u32, u32, u32, u32) {
        let pct = ((ext.height * 100) / 1080).clamp(90, 210);
        let w = scu(780, pct).min(ext.width.saturating_sub(24));
        let h = scu(520, pct).min(ext.height.saturating_sub(24));
        let x = ext.width.saturating_sub(w) / 2;
        let y = ext.height.saturating_sub(h) / 2;
        (x, y, w, h, pct)
    }

    #[cfg(windows)]
    fn poll_inputs(&mut self, ext: vk::Extent2D, hwnd_raw: Option<usize>) {
        use windows_sys::Win32::Foundation::{HWND, POINT};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

        #[link(name = "user32")]
        unsafe extern "system" {
            fn ScreenToClient(hwnd: HWND, pt: *mut POINT) -> i32;
        }

        // Check waiting keybind capture first.
        if let Some(binds) = self.binds.as_mut()
            && binds.waiting.is_some()
        {
            if unsafe { GetAsyncKeyState(0x1B) } < 0 {
                binds.waiting = None;
                self.set_toast("REBIND CANCELLED");
                return;
            }
            if let Some(vk) = binds.heard() {
                let row = binds.at;
                let name = Binds::vk_name(vk);
                if binds.set(Binds::ROWS[row].0, &name) {
                    self.set_toast(&format!("{} = {name}", Binds::ROWS[row].1));
                }
                return;
            }
            return;
        }

        let mut events: Vec<Nav> = Vec::new();
        for ev in take_pad_events().into_iter().flatten() {
            match ev {
                0x26 => events.push(Nav::Up),
                0x28 => events.push(Nav::Down),
                0x25 => events.push(Nav::Left),
                0x27 => events.push(Nav::Right),
                0x0D => events.push(Nav::Confirm),
                0x1B => events.push(Nav::Back),
                _ => {}
            }
        }

        let focused = hwnd_raw.is_some_and(|h| unsafe { GetForegroundWindow() } == h as HWND);
        if focused {
            let map = [
                (0x26usize, Nav::Up),    // VK_UP
                (0x28, Nav::Down),       // VK_DOWN
                (0x25, Nav::Left),       // VK_LEFT
                (0x27, Nav::Right),      // VK_RIGHT
                (0x0D, Nav::Confirm),    // VK_RETURN
                (0x1B, Nav::Back),       // VK_ESCAPE
                (0x09, Nav::NextTab),    // VK_TAB
                (0x22, Nav::NextTab),    // VK_NEXT (PgDn)
                (0x21, Nav::PrevTab),    // VK_PRIOR (PgUp)
            ];
            for &(vk, nav) in &map {
                let down = unsafe { GetAsyncKeyState(vk as i32) } < 0;
                let was = std::mem::replace(&mut self.key_prev[vk], down);
                if down && !was {
                    events.push(nav);
                }
            }
        }

        let items = items_for(self.page);
        let len = items.len().max(1);
        for nav in events {
            self.dirty = true;
            match nav {
                Nav::Up => self.sel = (self.sel + len - 1) % len,
                Nav::Down => self.sel = (self.sel + 1) % len,
                Nav::Left => {
                    if let Some(it) = items.get(self.sel) {
                        self.step_item(it, -1);
                    }
                }
                Nav::Right => {
                    if let Some(it) = items.get(self.sel) {
                        self.step_item(it, 1);
                    }
                }
                Nav::Confirm => {
                    if let Some(it) = items.get(self.sel) {
                        if matches!(it.kind, ItemKind::BindRow(_) | ItemKind::Action(_)) {
                            self.step_item(it, 0);
                        } else {
                            self.step_item(it, 1);
                        }
                    }
                }
                Nav::Back => {
                    set_menu_open(false);
                    return;
                }
                Nav::NextTab | Nav::PrevTab => {
                    let dir = if matches!(nav, Nav::NextTab) { 1isize } else { -1 };
                    let p = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
                    let np = (p as isize + dir).rem_euclid(Page::ALL.len() as isize) as usize;
                    self.page = Page::ALL[np];
                    self.sel = 0;
                    self.scroll = 0;
                }
            }
        }

        let notches = take_wheel_notches();
        if notches != 0 {
            let next = (self.sel as isize - notches as isize).clamp(0, len.saturating_sub(1) as isize) as usize;
            if next != self.sel {
                self.sel = next;
                self.dirty = true;
            }
        }

        // Mouse hover & left click inside menu card.
        if focused && let Some(hwnd) = hwnd_raw {
            let lmb = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0;
            let click = lmb && !self.lmb_prev;
            self.lmb_prev = lmb;
            let mut pt = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut pt) } != 0 && unsafe { ScreenToClient(hwnd as HWND, &mut pt) } != 0 {
                let (bx, by, bw, bh, pct) = Self::box_rect(ext);
                let mx = pt.x - bx as i32;
                let my = pt.y - by as i32;
                if mx >= 0 && my >= 0 && mx < bw as i32 && my < bh as i32 {
                    let tab_y0 = sc(42, pct);
                    let tab_y1 = sc(72, pct);
                    let list_y0 = sc(84, pct);
                    let row_h = sc(32, pct);
                    if my >= tab_y0 && my < tab_y1 && click {
                        let tab_w = (bw as i32 - sc(24, pct)) / Page::ALL.len() as i32;
                        let idx = ((mx - sc(12, pct)) / tab_w.max(1)).clamp(0, Page::ALL.len() as i32 - 1) as usize;
                        if Page::ALL[idx] != self.page {
                            self.page = Page::ALL[idx];
                            self.sel = 0;
                            self.scroll = 0;
                            self.dirty = true;
                        }
                    } else if my >= list_y0 {
                        let vis = ((my - list_y0) / row_h.max(1)) as usize;
                        if vis < VISIBLE_ROWS && self.scroll + vis < items.len() {
                            if self.sel != self.scroll + vis {
                                self.sel = self.scroll + vis;
                                self.dirty = true;
                            }
                            if click {
                                let it = &items[self.sel];
                                if matches!(it.kind, ItemKind::BindRow(_) | ItemKind::Action(_)) {
                                    self.step_item(it, 0);
                                } else {
                                    self.step_item(it, 1);
                                }
                            }
                        }
                    }
                }
            }
        }

        let cur_items = items_for(self.page);
        if self.sel >= cur_items.len() {
            self.sel = cur_items.len().saturating_sub(1);
        }
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + VISIBLE_ROWS {
            self.scroll = self.sel + 1 - VISIBLE_ROWS;
        }
    }

    #[cfg(not(windows))]
    fn poll_inputs(&mut self, _ext: vk::Extent2D, _hwnd_raw: Option<usize>) {
        let _ = (take_pad_events(), take_wheel_notches());
    }

    pub unsafe fn update_and_draw(
        &mut self,
        d: &Dev,
        cb: vk::CommandBuffer,
        idx: usize,
        dst: vk::Image,
        ext: vk::Extent2D,
        bl: &super::blend::Blend,
        hwnd_raw: Option<usize>,
    ) {
        if let Some(status) = take_action_status() {
            let msg = match status {
                1 => "SAVE ZIP EXPORTED TO SAVES\\",
                2 => "SAVE EXPORT FAILED",
                3 => "IMPORT STAGED - RESTARTING...",
                4 => "NO SAVE FOUND IN SAVES\\",
                5 => "SHADER CACHE CLEARED",
                6 => "PRELOAD SHADERS QUEUED",
                _ => "ACTION DONE",
            };
            self.set_toast(msg);
        }
        let ac = auto_center_on();
        if ac != self.last_auto_center {
            self.last_auto_center = ac;
            if ac {
                self.values.insert("VICTORY_VEHICLE_AUTO_CENTER".into(), "1".into());
            } else {
                self.values.insert("VICTORY_VEHICLE_AUTO_CENTER".into(), "0".into());
            }
            self.dirty = true;
        }
        if let Some((_, when)) = &self.toast
            && when.elapsed() >= Duration::from_secs(4)
        {
            self.toast = None;
            self.dirty = true;
        }

        let open = menu_open();
        if !open {
            self.was_open = false;
            return;
        }
        if !self.was_open {
            self.was_open = true;
            self.dirty = true;
        }

        self.poll_inputs(ext, hwnd_raw);
        if !menu_open() {
            return;
        }

        let opacity = overlay_opacity_pct();
        if self.last_ext != ext || self.last_opacity != opacity {
            self.last_ext = ext;
            self.last_opacity = opacity;
            self.dirty = true;
        }

        let (bx, by, bw, bh, pct) = Self::box_rect(ext);
        if self.dirty {
            self.dirty = false;
            if let Some(px) = self.render(bw, bh, pct, opacity) {
                let _ = self.layer.upload(d, bw, bh, &px);
            }
        }
        unsafe { self.layer.record(cb, idx, dst, ext, bl, (bx, by)) };
    }

    fn render(&self, w: u32, h: u32, pct: u32, opacity: u32) -> Option<Vec<u32>> {
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        let border = (pct / 100).max(1);
        let bar_h = scu(3, pct).max(2);
        let pad_x = sc(14, pct);
        c.clear(theme::BG, alpha);
        c.stroke_border(border, theme::BORDER);
        c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);

        c.text(pad_x, sc(12, pct), "VICTORY  //  VULKAN SETTINGS", "Segoe UI", sc(16, pct), true, theme::CYAN, 1);
        let hint = "UP/DOWN SELECT  |  LEFT/RIGHT CHANGE  |  TAB PAGE  |  F1/ESC CLOSE";
        c.text_right(w as i32 - pad_x, sc(15, pct), hint, "Consolas", sc(10, pct), false, theme::MUTED, 1);

        // Page tabs strip.
        let tab_y0 = scu(42, pct);
        let tab_y1 = scu(72, pct);
        let tab_total = w.saturating_sub(scu(24, pct));
        let tab_w = tab_total / Page::ALL.len() as u32;
        for (i, p) in Page::ALL.iter().enumerate() {
            let x0 = scu(12, pct) + (i as u32) * tab_w;
            let x1 = x0 + tab_w.saturating_sub(4);
            let active = *p == self.page;
            if active {
                c.fill_rect_alpha(x0, tab_y0, x1, tab_y1, theme::ROW_HI, alpha.max(210));
                c.fill_rect(x0, tab_y1.saturating_sub(2), x1, tab_y1, theme::PINK);
            } else {
                c.fill_rect_alpha(x0, tab_y0, x1, tab_y1, theme::GRAPH_BG, alpha.max(150));
            }
            let col = if active { theme::CYAN } else { theme::LABEL };
            c.text_center(((x0 + x1) / 2) as i32, tab_y0 as i32 + sc(7, pct), p.label(), "Segoe UI", sc(11, pct), active, col, 1);
        }

        // Scrollable item list.
        let items = items_for(self.page);
        let list_y0 = sc(84, pct);
        let row_h = sc(32, pct);
        let rx = w as i32 - pad_x - sc(8, pct);
        for vis in 0..VISIBLE_ROWS {
            let idx = self.scroll + vis;
            let Some(item) = items.get(idx) else { break };
            let ry = list_y0 + (vis as i32) * row_h;
            let selected = idx == self.sel;
            if selected {
                c.fill_rect_alpha(scu(12, pct), ry as u32, w - scu(12, pct), (ry + row_h - 2) as u32, theme::ROW_HI, alpha.max(220));
                c.fill_rect(scu(12, pct), ry as u32, scu(16, pct), (ry + row_h - 2) as u32, theme::CYAN);
            }
            let mark_x = sc(22, pct);
            if self.is_modified(item) {
                c.text(mark_x, ry + sc(7, pct), "*", "Consolas", sc(14, pct), true, theme::AMBER, 1);
            }
            let lcol = if selected { theme::TEXT } else { theme::LABEL };
            c.text(sc(34, pct), ry + sc(8, pct), item.label, "Segoe UI", sc(13, pct), selected, lcol, 1);

            let val_str = self.display_value(item);
            let badge_w = if item.live { sc(46, pct) } else { 0 };
            if item.live {
                let bx = rx - sc(40, pct);
                c.fill_rect(bx as u32, (ry + sc(8, pct)) as u32, (bx + sc(38, pct)) as u32, (ry + sc(23, pct)) as u32, theme::GRAPH_BG);
                c.text_center(bx + sc(19, pct), ry + sc(9, pct), "LIVE", "Consolas", sc(10, pct), true, theme::MINT, 0);
            }
            let vcol = if matches!(item.kind, ItemKind::Action(_)) {
                theme::PINK
            } else if item.live {
                theme::CYAN
            } else {
                theme::TEXT
            };
            let disp = if selected && !matches!(item.kind, ItemKind::Action(_)) {
                format!("< {val_str} >")
            } else {
                val_str
            };
            c.text_right(rx - badge_w, ry + sc(8, pct), &disp, "Consolas", sc(12, pct), selected, vcol, 1);
        }

        // Description box + status footer.
        let footer_y = h.saturating_sub(scu(116, pct));
        c.fill_rect(scu(12, pct), footer_y, w - scu(12, pct), footer_y + border, theme::DIVIDER);
        if let Some(it) = items.get(self.sel) {
            for (i, line) in it.desc.iter().enumerate() {
                c.text(pad_x, footer_y as i32 + sc(8 + (i as i32) * 18, pct), line, "Segoe UI", sc(12, pct), false, theme::LABEL, 1);
            }
        }

        let bar_y = h as i32 - sc(32, pct);
        c.fill_rect(scu(12, pct), (bar_y - 4).max(0) as u32, w - scu(12, pct), (bar_y - 3).max(0) as u32, theme::DIVIDER);
        if let Some((msg, _)) = &self.toast {
            c.text(pad_x, bar_y + sc(2, pct), msg, "Consolas", sc(12, pct), true, theme::MINT, 1);
        } else if self.restart_needed {
            c.text(pad_x, bar_y + sc(2, pct), "* RESTART RECOMMENDED FOR STARTUP OPTIONS (TOOLS -> SAVE AND RESTART)", "Consolas", sc(11, pct), true, theme::AMBER, 1);
        } else {
            c.text(pad_x, bar_y + sc(2, pct), "F2 ADVISOR  |  F3 TELEMETRY PANEL  |  F8 AUTO-CENTER  |  F9 SCREENSHOT", "Consolas", sc(10, pct), false, theme::MUTED, 1);
        }
        Some(c.pack_premul_rgba())
    }
}
