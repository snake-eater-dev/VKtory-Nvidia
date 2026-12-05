//! Interactive F1 Settings Menu state, 10ms key-repeat/mouse watcher, save picker, and auto-detect diff/undo.

use ash::vk;
use std::collections::BTreeMap;
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use super::autodetect::{self, Change};
use super::canvas::{Layer, theme};
use super::i18n::text_or_key as tr;
use super::menu_items::{
    ACT_AUTODETECT, ACT_CLEAR_CACHE, ACT_CLOSE_NOW, ACT_EXPORT_SAVE, ACT_IMPORT_SAVE,
    ACT_PRELOAD_SHADERS, ACT_RESET_DEFAULTS, ACT_RESTART_NOW, ALL_SETTING_KEYS, ItemKind,
    MenuItem, Page, items_for,
};
use super::menu_render::{Hits, Layout, RenderRow, RenderView, VISIBLE_ROWS, render_hits};
use super::settings::{
    self, Binds, PRESETS, apply_preset, load_settings_map, menu_open, request_pe_action,
    save_settings_map, set_live_env_value, set_menu_open, take_action_status, take_pad_events,
    take_wheel_notches, toggle_advisor, toggle_menu, toggle_panel,
};
use crate::dev::Dev;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavEvent {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Back,
    PrevTab,
    NextTab,
    Click(i32, i32, i32, i32),
}

static EVENT_QUEUE: OnceLock<Mutex<Vec<NavEvent>>> = OnceLock::new();
static WATCHER: Once = Once::new();

fn events() -> &'static Mutex<Vec<NavEvent>> {
    EVENT_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn push_event(ev: NavEvent) {
    events().lock().unwrap_or_else(|e| e.into_inner()).push(ev);
}

#[cfg(windows)]
fn cursor_pos_client(hwnd_raw: usize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
    let hwnd = hwnd_raw as windows_sys::Win32::Foundation::HWND;
    let mut pt = POINT { x: 0, y: 0 };
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: Win32 HWND query for current foreground game window.
    unsafe {
        if GetCursorPos(&mut pt) == 0 || ScreenToClient(hwnd, &mut pt) == 0 || GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }
    }
    Some((pt.x, pt.y, rc.right.max(1), rc.bottom.max(1)))
}

#[cfg(windows)]
pub fn start_input_watcher() {
    WATCHER.call_once(|| {
        let _ = std::thread::Builder::new().name("victory-ui-keys".into()).spawn(|| {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_DOWN, VK_E, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_LBUTTON,
                VK_LEFT, VK_Q, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_UP,
            };
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
            let our_pid = std::process::id();
            let mut down = [false; 12];
            let vks = [
                VK_F1, VK_F2, VK_F3, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN, VK_ESCAPE, VK_Q,
                VK_E, VK_RBUTTON,
            ];
            let mut repeat_at: [Option<Instant>; 4] = [None; 4]; // Up/Down/Left/Right
            let mut lmb_was = false;
            loop {
                std::thread::sleep(Duration::from_millis(10));
                let mut fg_pid = 0u32;
                // SAFETY: safe query of foreground HWND owner PID.
                let fg = unsafe {
                    let h = GetForegroundWindow();
                    GetWindowThreadProcessId(h, &mut fg_pid);
                    h
                };
                if fg_pid != our_pid {
                    down.fill(false);
                    repeat_at.fill(None);
                    lmb_was = false;
                    continue;
                }
                let now = Instant::now();
                let mut pressed = [false; 12];
                for (i, &vk) in vks.iter().enumerate() {
                    // SAFETY: plain key-state poll.
                    pressed[i] = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
                }
                let edge = |i: usize, d: &mut [bool; 12]| {
                    let was = d[i];
                    d[i] = pressed[i];
                    pressed[i] && !was
                };

                let mut f2 = down[1];
                if pressed[1] && !f2 {
                    toggle_advisor();
                }
                f2 = pressed[1];
                down[1] = f2;

                let f3_was = down[2];
                if pressed[2] && !f3_was {
                    toggle_panel();
                }
                down[2] = pressed[2];

                let f1_was = down[0];
                if pressed[0] && !f1_was {
                    toggle_menu();
                }
                down[0] = pressed[0];

                if !menu_open() {
                    for i in 3..12 {
                        down[i] = pressed[i];
                    }
                    repeat_at.fill(None);
                    lmb_was = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
                    continue;
                }

                // 300ms initial delay, 60ms auto-repeat for arrow navigation
                let nav_ev = [NavEvent::Up, NavEvent::Down, NavEvent::Left, NavEvent::Right];
                for (idx, ev) in nav_ev.iter().enumerate() {
                    let k = idx + 3;
                    if pressed[k] {
                        let fire = if !down[k] {
                            repeat_at[idx] = Some(now + Duration::from_millis(300));
                            true
                        } else if repeat_at[idx].is_some_and(|t| now >= t) {
                            repeat_at[idx] = Some(now + Duration::from_millis(60));
                            true
                        } else {
                            false
                        };
                        if fire {
                            push_event(*ev);
                        }
                    } else {
                        repeat_at[idx] = None;
                    }
                    down[k] = pressed[k];
                }
                if edge(7, &mut down) { push_event(NavEvent::Enter); }
                if edge(8, &mut down) || edge(11, &mut down) { push_event(NavEvent::Back); }
                if edge(9, &mut down) { push_event(NavEvent::PrevTab); }
                if edge(10, &mut down) { push_event(NavEvent::NextTab); }

                let lmb = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
                if lmb && !lmb_was && !fg.is_null()
                    && let Some((x, y, cw, ch)) = cursor_pos_client(fg as usize)
                {
                    push_event(NavEvent::Click(x, y, cw, ch));
                }
                lmb_was = lmb;
            }
        });
    });
}

#[cfg(not(windows))]
pub fn start_input_watcher() {}

enum SubView {
    Main,
    SavePicker {
        entries: Vec<(String, std::path::PathBuf)>,
        picked: usize,
        confirm_idx: Option<usize>,
    },
    AutoDetect {
        changes: Vec<Change>,
        before: BTreeMap<String, String>,
        picked: usize,
    },
}

pub struct MenuState {
    layer: Layer,
    layout: Option<Layout>,
    hits: Hits,
    page: Page,
    rows: Vec<MenuItem>,
    picked: usize,
    scroll: usize,
    preset_idx: usize,
    pending_preset: Option<usize>,
    pending_confirm: Option<u8>,
    subview: SubView,
    values: BTreeMap<String, String>,
    binds: Option<Binds>,
    adapters: Vec<(String, String)>,
    dirty: bool,
    note: String,
    startup_values: BTreeMap<String, String>,
}

impl MenuState {
    pub fn new(d: &Dev) -> Self {
        let mut values = load_settings_map();
        if !values.contains_key("VICTORY_MENU_CONSOLE")
            && let Some(c) = std::env::var_os("VKTORY_CONSOLE")
        {
            values.insert("VICTORY_MENU_CONSOLE".into(), c.to_string_lossy().into_owned());
        }
        let adapters = Self::enum_adapters(d);
        let page = Page::Picture;
        let rows = items_for(page);
        let preset_idx = Self::detect_preset(&values);
        let startup_values = values.clone();
        Self {
            layer: Layer::default(),
            layout: None,
            hits: Hits::default(),
            page,
            rows,
            picked: 0,
            scroll: 0,
            preset_idx,
            pending_preset: None,
            pending_confirm: None,
            subview: SubView::Main,
            values,
            binds: Binds::open(),
            adapters,
            dirty: true,
            note: String::new(),
            startup_values,
        }
    }

    pub fn free(&mut self, dev: &ash::Device) {
        self.layer.free(dev);
    }

    fn enum_adapters(d: &Dev) -> Vec<(String, String)> {
        let mut out = vec![("".into(), "AUTO (DISCRETE)".into())];
        // SAFETY: queries enumerated Vulkan physical devices on the live instance.
        if let Ok(list) = unsafe { d.instance.enumerate_physical_devices() } {
            for p in list {
                let props = unsafe { d.instance.get_physical_device_properties(p) };
                let name = unsafe { std::ffi::CStr::from_ptr(props.device_name.as_ptr()) }.to_string_lossy().into_owned();
                if !out.iter().any(|(v, _)| v == &name) {
                    out.push((name.clone(), name));
                }
            }
        }
        out
    }

    fn detect_preset(values: &BTreeMap<String, String>) -> usize {
        for (idx, &name) in PRESETS.iter().enumerate().skip(1) {
            let mut probe = BTreeMap::new();
            apply_preset(name, &mut probe);
            if probe.iter().all(|(k, v)| values.get(k).map(String::as_str) == Some(v.as_str())) {
                return idx;
            }
        }
        0
    }

    fn set_page(&mut self, page: Page) {
        self.page = page;
        self.rows = items_for(page);
        self.picked = 0;
        self.scroll = 0;
        self.pending_confirm = None;
        self.pending_preset = None;
        self.dirty = true;
    }

    fn val_for(&self, item: &MenuItem) -> String {
        if item.env_key.is_empty() {
            return item.default_val.to_owned();
        }
        self.values
            .get(item.env_key)
            .cloned()
            .or_else(|| std::env::var(item.env_key).ok())
            .unwrap_or_else(|| item.default_val.to_owned())
    }

    fn set_val(&mut self, key: &str, val: &str) {
        if val.is_empty() {
            self.values.remove(key);
        } else {
            self.values.insert(key.to_owned(), val.to_owned());
        }
        set_live_env_value(key, val);
        if matches!(key, "VKB_REC_THREADS" | "VKB_POOL_TRIM_MS") {
            let _ = crate::switches::apply_lines(&format!("{key}={val}"), 0.0, 0);
        }
        self.preset_idx = Self::detect_preset(&self.values);
        let _ = save_settings_map(&self.values);
        self.dirty = true;
    }

    fn ensure_scroll(&mut self) {
        let list_len = self.rows.iter().filter(|r| !matches!(r.kind, ItemKind::Action(_))).count();
        if self.picked >= list_len {
            return;
        }
        if self.picked < self.scroll {
            self.scroll = self.picked;
        } else if self.picked >= self.scroll + VISIBLE_ROWS {
            self.scroll = self.picked + 1 - VISIBLE_ROWS;
        }
    }

    fn cycle(&mut self, dir: isize) {
        if !matches!(self.subview, SubView::Main) {
            return;
        }
        let Some(item) = self.rows.get(self.picked).copied() else { return };
        match item.kind {
            ItemKind::Preset => {
                let n = PRESETS.len();
                self.preset_idx = (self.preset_idx as isize + dir).rem_euclid(n as isize) as usize;
                self.pending_preset = Some(self.preset_idx);
                self.note = tr("menu.notice.apply_preset").to_owned();
                self.dirty = true;
            }
            ItemKind::OptionList | ItemKind::Toggle if !item.options.is_empty() => {
                let cur = self.val_for(&item);
                let idx = item.options.iter().position(|(v, _)| *v == cur).unwrap_or(0);
                let next = (idx as isize + dir).rem_euclid(item.options.len() as isize) as usize;
                self.set_val(item.env_key, item.options[next].0);
            }
            ItemKind::AdapterPicker if !self.adapters.is_empty() => {
                let cur = self.val_for(&item);
                let idx = self.adapters.iter().position(|(v, _)| *v == cur).unwrap_or(0);
                let next = (idx as isize + dir).rem_euclid(self.adapters.len() as isize) as usize;
                let picked_val = self.adapters[next].0.clone();
                self.set_val(item.env_key, &picked_val);
            }
            ItemKind::BindRow(bi) => {
                if Binds::ROWS[bi].0 == Binds::SENSITIVITY
                    && let Some(b) = self.binds.as_mut()
                {
                    b.sensitivity(dir);
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn activate(&mut self, d: &Dev) {
        let mut close_after = false;
        match &mut self.subview {
            SubView::SavePicker { entries, picked, confirm_idx } => {
                let back_row = if entries.is_empty() { 0 } else { entries.len() };
                if *picked >= back_row {
                    self.subview = SubView::Main;
                    self.note.clear();
                    self.dirty = true;
                    return;
                }
                if *confirm_idx == Some(*picked) {
                    if let Some((name, path)) = entries.get(*picked) {
                        // SAFETY: updates share dir hint only upon explicit user Import confirmation.
                        unsafe { std::env::set_var("VICTORY_SAVE_SHARE", path.parent().unwrap_or(path)) };
                        self.note = format!("Importing {name}...");
                        let _ = save_settings_map(&self.values);
                        request_pe_action(ACT_IMPORT_SAVE);
                    }
                } else {
                    *confirm_idx = Some(*picked);
                    self.note = tr("menu.confirm.import").to_owned();
                }
                self.dirty = true;
                return;
            }
            SubView::AutoDetect { before, picked, changes } => {
                let undo_row = changes.len().max(1);
                if *picked == undo_row && !before.is_empty() {
                    self.values = before.clone();
                    for (k, v) in &self.values {
                        set_live_env_value(k, v);
                    }
                    let _ = save_settings_map(&self.values);
                    self.note = "Settings restored (Undo).".to_owned();
                }
                self.subview = SubView::Main;
                self.dirty = true;
                return;
            }
            SubView::Main => {}
        }

        let Some(item) = self.rows.get(self.picked).copied() else { return };
        match item.kind {
            ItemKind::Preset => {
                let name = PRESETS[self.preset_idx];
                apply_preset(name, &mut self.values);
                let _ = save_settings_map(&self.values);
                self.pending_preset = None;
                self.note = tr("menu.notice.preset_applied").to_owned();
                self.dirty = true;
            }
            ItemKind::Toggle | ItemKind::OptionList | ItemKind::AdapterPicker => self.cycle(1),
            ItemKind::BindRow(bi) => {
                if Binds::ROWS[bi].0 != Binds::SENSITIVITY
                    && let Some(b) = self.binds.as_mut()
                {
                    b.at = bi;
                    b.listen();
                    self.note = tr("menu.bind.press_key").to_owned();
                    self.dirty = true;
                }
            }
            ItemKind::Action(act) => match act {
                ACT_AUTODETECT => {
                    let hw = autodetect::HardwareSpec::from_vk(d);
                    let (changes, before) = autodetect::apply(&hw, &mut self.values);
                    let _ = save_settings_map(&self.values);
                    let picked = if changes.is_empty() { 1 } else { changes.len() + 1 };
                    self.subview = SubView::AutoDetect { changes, before, picked };
                    self.note.clear();
                    self.dirty = true;
                }
                ACT_IMPORT_SAVE => {
                    let entries = settings::list_share_saves();
                    self.subview = SubView::SavePicker { entries, picked: 0, confirm_idx: None };
                    self.note.clear();
                    self.dirty = true;
                }
                ACT_EXPORT_SAVE => {
                    request_pe_action(ACT_EXPORT_SAVE);
                    self.note = "Exporting save archive...".to_owned();
                    self.dirty = true;
                }
                ACT_PRELOAD_SHADERS | ACT_CLEAR_CACHE | ACT_RESET_DEFAULTS => {
                    if self.pending_confirm == Some(act) {
                        self.pending_confirm = None;
                        if act == ACT_RESET_DEFAULTS {
                            for &k in ALL_SETTING_KEYS {
                                self.values.remove(k);
                                set_live_env_value(k, "");
                            }
                            let _ = save_settings_map(&self.values);
                            self.note = "All settings reset to defaults.".to_owned();
                        } else {
                            let _ = save_settings_map(&self.values);
                            request_pe_action(act);
                        }
                    } else {
                        self.pending_confirm = Some(act);
                        self.note = match act {
                            ACT_PRELOAD_SHADERS => tr("menu.confirm.preload").to_owned(),
                            ACT_CLEAR_CACHE => tr("menu.confirm.clear_shaders").to_owned(),
                            _ => "Press Enter again to reset all settings to defaults.".to_owned(),
                        };
                    }
                    self.dirty = true;
                }
                ACT_RESTART_NOW | ACT_CLOSE_NOW => {
                    let _ = save_settings_map(&self.values);
                    request_pe_action(act);
                    close_after = true;
                }
                _ => {}
            },
        }
        if close_after {
            set_menu_open(false);
        }
    }

    fn process_inputs(&mut self, d: &Dev, ext: vk::Extent2D) {
        if let Some(status) = take_action_status() {
            self.note = match status {
                1 => "Save exported to Saves folder.".to_owned(),
                2 => "Save export failed — see log.".to_owned(),
                3 => "Import staged — restart to load.".to_owned(),
                _ => self.note.clone(),
            };
            self.dirty = true;
        }
        if let Some(b) = self.binds.as_mut()
            && let Some(vk) = b.heard()
        {
            let name = Binds::ROWS[b.at].0;
            let key_str = Binds::vk_name(vk);
            b.set(name, &key_str);
            self.note = format!("Bound {name} = {key_str}");
            self.dirty = true;
        }
        let wheel = take_wheel_notches();
        if wheel != 0 && matches!(self.subview, SubView::Main) {
            let n = self.rows.len();
            if n > 0 {
                self.picked = (self.picked as isize - wheel as isize).rem_euclid(n as isize) as usize;
                self.ensure_scroll();
                self.dirty = true;
            }
        }
        for pad in take_pad_events() {
            match pad {
                Some(0x0001) => push_event(NavEvent::Up),
                Some(0x0002) => push_event(NavEvent::Down),
                Some(0x0004) => push_event(NavEvent::Left),
                Some(0x0008) => push_event(NavEvent::Right),
                Some(0x1000) => push_event(NavEvent::Enter),
                Some(0x2000) => push_event(NavEvent::Back),
                Some(0x0100) => push_event(NavEvent::PrevTab),
                Some(0x0200) => push_event(NavEvent::NextTab),
                _ => {}
            }
        }
        let drained: Vec<NavEvent> = events().lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        for ev in drained {
            self.handle_nav(ev, d, ext);
        }
    }

    fn handle_nav(&mut self, ev: NavEvent, d: &Dev, ext: vk::Extent2D) {
        match ev {
            NavEvent::Back => {
                self.pending_confirm = None;
                self.pending_preset = None;
                if matches!(self.subview, SubView::Main) {
                    set_menu_open(false);
                } else {
                    self.subview = SubView::Main;
                    self.note.clear();
                    self.dirty = true;
                }
            }
            NavEvent::PrevTab if matches!(self.subview, SubView::Main) => {
                let n = Page::ALL.len();
                let next = (self.page as usize + n - 1) % n;
                self.set_page(Page::ALL[next]);
            }
            NavEvent::NextTab if matches!(self.subview, SubView::Main) => {
                let next = (self.page as usize + 1) % Page::ALL.len();
                self.set_page(Page::ALL[next]);
            }
            NavEvent::PrevTab | NavEvent::NextTab => {}
            NavEvent::Up | NavEvent::Down => {
                let delta = if ev == NavEvent::Up { -1 } else { 1 };
                match &mut self.subview {
                    SubView::Main if !self.rows.is_empty() => {
                        self.picked = (self.picked as isize + delta).rem_euclid(self.rows.len() as isize) as usize;
                        self.pending_confirm = None;
                        self.ensure_scroll();
                        self.dirty = true;
                    }
                    SubView::SavePicker { entries, picked, confirm_idx } => {
                        let count = entries.len().max(1) + 1;
                        *picked = (*picked as isize + delta).rem_euclid(count as isize) as usize;
                        *confirm_idx = None;
                        self.dirty = true;
                    }
                    SubView::AutoDetect { changes, picked, .. } => {
                        let count = changes.len().max(1) + 2;
                        *picked = (*picked as isize + delta).rem_euclid(count as isize) as usize;
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
            NavEvent::Left => self.cycle(-1),
            NavEvent::Right => self.cycle(1),
            NavEvent::Enter => self.activate(d),
            NavEvent::Click(cx, cy, cw, ch) => {
                let Some(l) = self.layout else { return };
                let bx = ((i64::from(cx) * i64::from(ext.width)) / i64::from(cw.max(1))) as i32;
                let by = ((i64::from(cy) * i64::from(ext.height)) / i64::from(ch.max(1))) as i32;
                let lx = bx - l.at.0 as i32;
                let ly = by - l.at.1 as i32;
                if lx < 0 || ly < 0 {
                    return;
                }
                let (ux, uy) = (lx as u32, ly as u32);
                if let Some(r) = self.hits.prev_tab
                    && hit_in(ux, uy, r)
                {
                    let n = Page::ALL.len();
                    self.set_page(Page::ALL[(self.page as usize + n - 1) % n]);
                    return;
                }
                if let Some(r) = self.hits.next_tab
                    && hit_in(ux, uy, r)
                {
                    self.set_page(Page::ALL[(self.page as usize + 1) % Page::ALL.len()]);
                    return;
                }
                if matches!(self.subview, SubView::Main) {
                    for &(t, r) in &self.hits.tabs {
                        if hit_in(ux, uy, r) {
                            self.set_page(Page::ALL[t]);
                            return;
                        }
                    }
                }
                for &(row_i, r, back) in &self.hits.rows {
                    if hit_in(ux, uy, r) {
                        match &mut self.subview {
                            SubView::Main => {
                                self.picked = row_i;
                                if let Some((x0, x1)) = back
                                    && ux >= x0
                                    && ux <= x1
                                {
                                    self.cycle(-1);
                                } else {
                                    self.activate(d);
                                }
                            }
                            SubView::SavePicker { picked, .. } | SubView::AutoDetect { picked, .. } => {
                                *picked = row_i;
                                self.activate(d);
                            }
                        }
                        return;
                    }
                }
            }
        }
    }

    fn build_view(&self) -> RenderView {
        match &self.subview {
            SubView::SavePicker { entries, picked, .. } => {
                let mut rows = Vec::new();
                if entries.is_empty() {
                    rows.push(RenderRow::Static {
                        text: tr("menu.import.none").to_owned(),
                        value: String::new(),
                        color: theme::MUTED,
                    });
                } else {
                    for (name, _) in entries {
                        rows.push(RenderRow::Action {
                            text: name.clone(),
                            color: theme::CYAN,
                            is_button: false,
                        });
                    }
                }
                rows.push(RenderRow::Action {
                    text: tr("menu.navigation.back_to_settings").to_owned(),
                    color: theme::LABEL,
                    is_button: true,
                });
                RenderView {
                    title: tr("menu.import.title").to_owned(),
                    hint: tr("menu.navigation.escape_back").to_owned(),
                    tab_idx: None,
                    sub_help: tr("menu.import.help").to_owned(),
                    lead: entries.is_empty().then(|| tr("menu.import.none").to_owned()),
                    rows,
                    scroll: 0,
                    picked: *picked,
                    about_heading: tr("menu.import.title").to_owned(),
                    about_lines: vec![
                        tr("menu.help.pick.1").to_owned(),
                        tr("menu.help.pick.2").to_owned(),
                        tr("menu.help.pick.3").to_owned(),
                    ],
                    about_live: None,
                    about_current: None,
                    note: self.note.clone(),
                    build_tag: format!("victory {}", super::start_notice::BUILD),
                }
            }
            SubView::AutoDetect { changes, picked, .. } => {
                let mut rows = Vec::new();
                if changes.is_empty() {
                    rows.push(RenderRow::Static {
                        text: "NO SETTING CHANGED".to_owned(),
                        value: String::new(),
                        color: theme::MUTED,
                    });
                } else {
                    for c in changes {
                        rows.push(RenderRow::Static {
                            text: c.key.to_owned(),
                            value: format!("{} -> {}", c.old.as_deref().unwrap_or("default"), c.new),
                            color: theme::AMBER,
                        });
                    }
                }
                rows.push(RenderRow::Action { text: "UNDO CHANGES".to_owned(), color: theme::AMBER, is_button: true });
                rows.push(RenderRow::Action {
                    text: tr("menu.navigation.back_to_settings").to_owned(),
                    color: theme::CYAN,
                    is_button: true,
                });
                RenderView {
                    title: "AUTO-DETECT".to_owned(),
                    hint: tr("menu.navigation.escape_back").to_owned(),
                    tab_idx: None,
                    sub_help: "Detected from active Vulkan GPU, VRAM, system RAM, and monitor.".to_owned(),
                    lead: None,
                    rows,
                    scroll: 0,
                    picked: *picked,
                    about_heading: "AUTO-DETECT RESULTS".to_owned(),
                    about_lines: vec![
                        "Applied hardware-tier baseline settings.".to_owned(),
                        "Click UNDO CHANGES to restore previous settings.".to_owned(),
                    ],
                    about_live: Some(true),
                    about_current: None,
                    note: self.note.clone(),
                    build_tag: format!("victory {}", super::start_notice::BUILD),
                }
            }
            SubView::Main => {
                let mut rows = Vec::with_capacity(self.rows.len());
                for item in &self.rows {
                    let star = !item.env_key.is_empty()
                        && !item.live
                        && self.values.get(item.env_key).map(String::as_str)
                            != self.startup_values.get(item.env_key).map(String::as_str);
                    match item.kind {
                        ItemKind::Preset => {
                            let val = PRESETS[self.preset_idx].to_owned();
                            rows.push(RenderRow::Choice {
                                label: item.display_label(),
                                value: val,
                                color: theme::CYAN,
                                restart_star: false,
                                place: Some((self.preset_idx + 1, PRESETS.len())),
                            });
                        }
                        ItemKind::Toggle => {
                            let raw = self.val_for(item);
                            let idx = item.options.iter().position(|(v, _)| *v == raw).unwrap_or(0);
                            let on = raw == "1" || raw.eq_ignore_ascii_case("on") || raw.eq_ignore_ascii_case("true");
                            let disp = item.options.get(idx).map(|(_, l)| tr(l).to_owned()).unwrap_or(raw);
                            rows.push(RenderRow::Toggle {
                                label: item.display_label(),
                                value: disp,
                                on,
                                color: if on { theme::MINT } else { theme::MUTED },
                                restart_star: star,
                            });
                        }
                        ItemKind::OptionList => {
                            let raw = self.val_for(item);
                            let idx = item.options.iter().position(|(v, _)| *v == raw).unwrap_or(0);
                            let disp = item.options.get(idx).map(|(_, l)| tr(l).to_owned()).unwrap_or(raw);
                            let col = if disp.contains("OFF") || disp.contains("NONE") { theme::MUTED } else { theme::CYAN };
                            rows.push(RenderRow::Choice {
                                label: item.display_label(),
                                value: disp,
                                color: col,
                                restart_star: star,
                                place: (!item.options.is_empty()).then_some((idx + 1, item.options.len())),
                            });
                        }
                        ItemKind::AdapterPicker => {
                            let raw = self.val_for(item);
                            let idx = self.adapters.iter().position(|(v, _)| *v == raw).unwrap_or(0);
                            let disp = self.adapters.get(idx).map(|(_, l)| l.clone()).unwrap_or_else(|| "AUTO".into());
                            rows.push(RenderRow::Choice {
                                label: item.display_label(),
                                value: disp,
                                color: theme::CYAN,
                                restart_star: star,
                                place: (!self.adapters.is_empty()).then_some((idx + 1, self.adapters.len())),
                            });
                        }
                        ItemKind::BindRow(bi) => {
                            let key_name = Binds::ROWS[bi].0;
                            let val = self.binds.as_ref().map(|b| b.value(key_name)).unwrap_or_else(|| "NONE".into());
                            let waiting = self.binds.as_ref().is_some_and(|b| b.waiting.is_some() && b.at == bi);
                            rows.push(RenderRow::Bind { label: Binds::ROWS[bi].1.to_owned(), value: val, waiting });
                        }
                        ItemKind::Action(act) => {
                            let color = match act {
                                ACT_RESTART_NOW | ACT_CLOSE_NOW => theme::PINK,
                                ACT_CLEAR_CACHE | ACT_RESET_DEFAULTS => theme::AMBER,
                                _ => theme::CYAN,
                            };
                            rows.push(RenderRow::Action {
                                text: item.display_label(),
                                color,
                                is_button: true,
                            });
                        }
                    }
                }
                let picked_item = self.rows.get(self.picked);
                let about_current = picked_item.and_then(|item| match item.kind {
                    ItemKind::Toggle | ItemKind::OptionList => {
                        let raw = self.val_for(item);
                        Some(item.options.iter().find(|(v, _)| *v == raw).map(|(_, l)| tr(l).to_owned()).unwrap_or(raw))
                    }
                    ItemKind::Preset => Some(PRESETS[self.preset_idx].to_owned()),
                    _ => None,
                });
                let note = if self.note.is_empty() && self.pending_preset.is_some() {
                    tr("menu.notice.apply_preset").to_owned()
                } else {
                    self.note.clone()
                };
                RenderView {
                    title: tr("menu.title").to_owned(),
                    hint: "F1 / ESC / RMB".to_owned(),
                    tab_idx: Some(self.page as usize),
                    sub_help: String::new(),
                    lead: None,
                    rows,
                    scroll: self.scroll,
                    picked: self.picked,
                    about_heading: picked_item.map(MenuItem::display_label).unwrap_or_default(),
                    about_lines: picked_item.map(MenuItem::display_desc).unwrap_or_default(),
                    about_live: picked_item.filter(|i| !matches!(i.kind, ItemKind::Action(_))).map(|i| i.live),
                    about_current,
                    note,
                    build_tag: format!("victory {}", super::start_notice::BUILD),
                }
            }
        }
    }

    pub unsafe fn update_and_draw(
        &mut self,
        d: &Dev,
        cb: vk::CommandBuffer,
        idx: usize,
        dst: vk::Image,
        ext: vk::Extent2D,
        bl: &super::blend::Blend,
        _hwnd_raw: Option<usize>,
    ) {
        start_input_watcher();
        if !menu_open() {
            return;
        }
        self.process_inputs(d, ext);
        if !menu_open() {
            return;
        }
        let fit = Layout::fit(ext.width, ext.height);
        if self.layout.is_none_or(|prev| prev.width != fit.width || prev.height != fit.height) {
            self.layout = Some(fit);
            self.dirty = true;
        }
        if self.dirty {
            let view = self.build_view();
            let opacity = settings::overlay_opacity_pct();
            if let Some((px, hits)) = render_hits(&view, &fit, opacity) {
                if self.layer.upload(d, fit.width, fit.height, &px).is_ok() {
                    self.hits = hits;
                    self.dirty = false;
                }
            }
        }
        // SAFETY: `self.layer` stays valid across 3 in-flight frame slots and composites into `dst`.
        unsafe { self.layer.record(cb, idx, dst, ext, bl, fit.at) };
    }
}

fn hit_in(x: u32, y: u32, [x0, y0, x1, y1]: [u32; 4]) -> bool {
    x >= x0 && x < x1 && y >= y0 && y < y1
}
