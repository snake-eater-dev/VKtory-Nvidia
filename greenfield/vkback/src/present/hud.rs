//! Vulkan HUD compositor: F3 Stats Panel (9 configurable sections, hardware specs, 2-minute
//! 240-sample sparklines, interactive hoverable VRAM & Frame-Time breakdown bars), F2 Bottleneck
//! Advisor (with 60s first-start showcase), 30s Startup Notice, and 4-corner FPS pill.

use ash::vk;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::canvas::{Canvas, Face, Layer, border_px, opacity_to_bg_alpha, sc, scu, shadow_px, theme, ui_scale};
use super::i18n::{format as tr_format, text_or_key as tr};
use super::settings::{
    HudCorner, PART_COST, PART_CPU, PART_FPS, PART_GAME, PART_GPU, PART_GRAPHS, PART_MEMORY,
    PART_PICTURE, PART_SPECS, advisor_open, claim_first_start_advisor, console_is_series_s,
    fps_line_on, gpu_busy_us, hud_corner, overlay_opacity_pct, panel_open, panel_parts,
    pe_render_res_hint,
};
use crate::dev::Dev;

const HISTORY_SAMPLES: usize = 240;
const SAMPLE_EVERY: Duration = Duration::from_millis(500);
const START_NOTICE_FOR: Duration = Duration::from_secs(30);
const FIRST_ADVISOR_FOR: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTelemetry {
    pub present_no: u64,
    pub draws: u64,
    pub dispatches: u64,
    pub pipes_building: u32,
    pub draws_dropped: u64,
    pub record_us: u64,
    pub vram_used: u64,
    pub vram_budget: u64,
    pub gtt_used: u64,
    pub gtt_budget: u64,
    pub src_w: u32,
    pub src_h: u32,
}

#[derive(Clone, Copy, Default)]
struct PcSample {
    private_bytes: u64,
    free_ram: u64,
    total_ram: u64,
    commit_left: u64,
    cpu_game: f32,
    cpu_pc: f32,
}

/// Returns `(avail_phys, total_phys, avail_page_file)` in bytes.
#[cfg(windows)]
pub fn pc_memory() -> (u64, u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: stack-owned POD struct initialized with dwLength.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        (m.ullAvailPhys, m.ullTotalPhys, m.ullAvailPageFile)
    } else {
        (0, 0, 0)
    }
}

#[cfg(not(windows))]
pub fn pc_memory() -> (u64, u64, u64) {
    (0, 0, 0)
}

#[cfg(windows)]
struct CpuProbe {
    last_proc: u64,
    last_sys_idle: u64,
    last_sys_total: u64,
    cpus: f32,
}

#[cfg(windows)]
impl CpuProbe {
    fn new() -> Self {
        use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
        // SAFETY: stack-owned POD struct.
        let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut si) };
        Self { last_proc: 0, last_sys_idle: 0, last_sys_total: 0, cpus: si.dwNumberOfProcessors.max(1) as f32 }
    }

    fn sample(&mut self) -> PcSample {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let ft = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        let z = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (free_ram, total_ram, commit_left) = pc_memory();
        let mut s = PcSample { free_ram, total_ram, commit_left, ..Default::default() };
        // SAFETY: OS queries into stack-owned POD structs for the current process.
        unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut pmc).cast(), pmc.cb) != 0 {
                s.private_bytes = pmc.PagefileUsage as u64;
            }
            let (mut c, mut e, mut k, mut u) = (z(), z(), z(), z());
            let (mut si, mut sk, mut su) = (z(), z(), z());
            if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) != 0
                && GetSystemTimes(&mut si, &mut sk, &mut su) != 0
            {
                let proc_now = ft(k) + ft(u);
                let idle_now = ft(si);
                let total_now = ft(sk) + ft(su);
                if self.last_sys_total > 0 && total_now > self.last_sys_total {
                    let dt = (total_now - self.last_sys_total) as f32;
                    let di = idle_now.saturating_sub(self.last_sys_idle) as f32;
                    let dp = proc_now.saturating_sub(self.last_proc) as f32;
                    s.cpu_pc = ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0);
                    s.cpu_game = ((dp / dt) * 100.0 * self.cpus).clamp(0.0, 100.0);
                }
                self.last_proc = proc_now;
                self.last_sys_idle = idle_now;
                self.last_sys_total = total_now;
            }
        }
        s
    }
}

#[cfg(windows)]
fn cursor_in_backbuffer(hwnd_raw: Option<usize>, ext: vk::Extent2D) -> Option<(u32, u32)> {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetClientRect, GetCursorInfo, GetCursorPos};
    let hwnd = hwnd_raw? as HWND;
    let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    let mut pt = POINT { x: 0, y: 0 };
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: safe Win32 queries for cursor visibility and client coordinates.
    unsafe {
        if GetCursorInfo(&mut ci) == 0 || (ci.flags & CURSOR_SHOWING) == 0 {
            return None;
        }
        if GetCursorPos(&mut pt) == 0 || ScreenToClient(hwnd, &mut pt) == 0 || GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }
    }
    if pt.x < 0 || pt.y < 0 || pt.x >= rc.right || pt.y >= rc.bottom {
        return None;
    }
    let bx = ((i64::from(pt.x) * i64::from(ext.width)) / i64::from(rc.right.max(1))) as u32;
    let by = ((i64::from(pt.y) * i64::from(ext.height)) / i64::from(rc.bottom.max(1))) as u32;
    Some((bx, by))
}

#[cfg(not(windows))]
fn cursor_in_backbuffer(_hwnd_raw: Option<usize>, _ext: vk::Extent2D) -> Option<(u32, u32)> {
    None
}

#[derive(Clone, Copy)]
struct Piece {
    short: &'static str,
    full_key: &'static str,
    amount: u64,
    is_bytes: bool,
    color: u32,
}

#[derive(Clone)]
struct BarRect {
    top_rel: u32,
    height: u32,
    left_rel: u32,
    right_rel: u32,
    whole: u64,
    mark: u64,
    pieces: Vec<Piece>,
}

impl BarRect {
    fn spans(&self) -> Vec<(u32, u32)> {
        let across = u64::from(self.right_rel.saturating_sub(self.left_rel));
        let whole = self.whole.max(1);
        let mut at = self.left_rel;
        let mut out = Vec::with_capacity(self.pieces.len());
        for p in &self.pieces {
            let wide = ((p.amount * across + whole / 2) / whole).max(1) as u32;
            let end = (at + wide).min(self.right_rel);
            if at >= end {
                break;
            }
            out.push((at, end));
            at = end;
        }
        out
    }

    fn hit(&self, rel_x: u32, rel_y: u32) -> Option<usize> {
        if rel_y < self.top_rel || rel_y >= self.top_rel + self.height {
            return None;
        }
        self.spans().iter().position(|&(x0, x1)| rel_x >= x0 && rel_x < x1)
    }
}

enum PanelRow {
    Metric { label: String, value: String, color: u32, small: bool },
    Line(String),
    Divider,
}

pub struct HudState {
    started_at: Instant,
    last_present: Option<Instant>,
    frame_times: VecDeque<f32>,
    last_sample: Instant,
    last_pill: Instant,
    last_adv: Instant,
    last_record_us: u64,
    last_gpu_us: u64,
    smooth_rec_ms: f32,
    smooth_gpu_ms: f32,
    fps_now: f32,
    ms_avg: f32,
    ms_longest: f32,
    ms_p99: f32,
    last_cost_us: u64,
    #[cfg(windows)]
    probe: CpuProbe,
    pc: PcSample,
    history: [Vec<f32>; 4],
    pill_layer: Layer,
    stats_layer: Layer,
    adv_layer: Layer,
    notice_layer: Layer,
    stats_size: (u32, u32),
    stats_pos: (u32, u32),
    bars_layout: Vec<BarRect>,
    hover_state: Option<(usize, usize)>,
    adv_h: u32,
    first_advisor_active: bool,
    first_advisor_checked: bool,
    notice_h: u32,
    notice_rendered: bool,
    last_opacity: u32,
    last_parts: u16,
    last_corner: HudCorner,
}

impl Default for HudState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            started_at: now,
            last_present: None,
            frame_times: VecDeque::with_capacity(240),
            last_sample: now - Duration::from_secs(2),
            last_pill: now - Duration::from_secs(2),
            last_adv: now - Duration::from_secs(2),
            last_record_us: 0,
            last_gpu_us: 0,
            smooth_rec_ms: 0.0,
            smooth_gpu_ms: 0.0,
            fps_now: 0.0,
            ms_avg: 0.0,
            ms_longest: 0.0,
            ms_p99: 0.0,
            last_cost_us: 0,
            #[cfg(windows)]
            probe: CpuProbe::new(),
            pc: PcSample::default(),
            history: [
                Vec::with_capacity(HISTORY_SAMPLES),
                Vec::with_capacity(HISTORY_SAMPLES),
                Vec::with_capacity(HISTORY_SAMPLES),
                Vec::with_capacity(HISTORY_SAMPLES),
            ],
            pill_layer: Layer::default(),
            stats_layer: Layer::default(),
            adv_layer: Layer::default(),
            notice_layer: Layer::default(),
            stats_size: (0, 0),
            stats_pos: (0, 0),
            bars_layout: Vec::new(),
            hover_state: None,
            adv_h: 0,
            first_advisor_active: false,
            first_advisor_checked: false,
            notice_h: 0,
            notice_rendered: false,
            last_opacity: u32::MAX,
            last_parts: u16::MAX,
            last_corner: HudCorner::TopRight,
        }
    }
}

impl HudState {
    pub fn free(&mut self, dev: &ash::Device) {
        self.pill_layer.free(dev);
        self.stats_layer.free(dev);
        self.adv_layer.free(dev);
        self.notice_layer.free(dev);
    }

    pub unsafe fn record_layers(
        &mut self,
        d: &Dev,
        cb: vk::CommandBuffer,
        idx: usize,
        dst: vk::Image,
        ext: vk::Extent2D,
        bl: &super::blend::Blend,
        tel: &FrameTelemetry,
        hwnd_raw: Option<usize>,
    ) {
        let now = Instant::now();
        if !self.first_advisor_checked {
            self.first_advisor_checked = true;
            if claim_first_start_advisor() {
                self.first_advisor_active = true;
            }
        }
        if self.first_advisor_active && now.duration_since(self.started_at) >= FIRST_ADVISOR_FOR {
            self.first_advisor_active = false;
        }
        if let Some(prev) = self.last_present.replace(now) {
            let dt_ms = (now - prev).as_secs_f32() * 1000.0;
            if self.frame_times.len() >= 180 {
                self.frame_times.pop_front();
            }
            self.frame_times.push_back(dt_ms);
        }
        let rec_delta = tel.record_us.saturating_sub(self.last_record_us);
        self.last_record_us = tel.record_us;
        let gpu_now = gpu_busy_us();
        let gpu_delta = gpu_now.saturating_sub(self.last_gpu_us);
        self.last_gpu_us = gpu_now;
        self.smooth_rec_ms = self.smooth_rec_ms * 0.8 + (rec_delta as f32 / 1000.0) * 0.2;
        self.smooth_gpu_ms = self.smooth_gpu_ms * 0.8 + (gpu_delta as f32 / 1000.0) * 0.2;

        if !self.frame_times.is_empty() {
            let mut sorted: Vec<f32> = self.frame_times.iter().copied().collect();
            let sum: f32 = sorted.iter().sum();
            self.ms_avg = (sum / sorted.len() as f32).max(0.05);
            self.fps_now = 1000.0 / self.ms_avg;
            self.ms_longest = sorted.iter().copied().fold(0.0f32, f32::max);
            sorted.sort_by(|a, b| a.total_cmp(b));
            self.ms_p99 = sorted[((sorted.len() as f32 * 0.99) as usize).min(sorted.len() - 1)];
        }

        let want_pill = fps_line_on();
        let want_stats = panel_open();
        let want_adv = advisor_open() || self.first_advisor_active;
        let show_notice = now.duration_since(self.started_at) < START_NOTICE_FOR;
        let pct = ui_scale(ext.height);
        let opacity = overlay_opacity_pct();
        let parts = panel_parts();
        let corner = hud_corner();
        let margin = scu(12, pct);

        if show_notice && !self.notice_rendered {
            let (nw, nh, npx) = render_notice_box(pct, opacity);
            let _ = self.notice_layer.upload(d, nw, nh, &npx);
            self.notice_h = nh;
            self.notice_rendered = true;
        }

        if want_pill && (now.duration_since(self.last_pill) >= Duration::from_millis(500) || self.last_opacity != opacity || self.last_corner != corner) {
            self.last_pill = now;
            if let Some((w, h, px)) = self.render_pill(pct, opacity) {
                let _ = self.pill_layer.upload(d, w, h, &px);
                let px_x = if corner.is_right() { ext.width.saturating_sub(w + margin) } else { margin };
                let px_y = if corner.is_bottom() { ext.height.saturating_sub(h + margin) } else { margin };
                // SAFETY: 3-slot staged buffer remains valid while GPU reads this frame.
                unsafe { self.pill_layer.record(cb, idx, dst, ext, bl, (px_x, px_y)) };
            }
        } else if want_pill {
            let w = scu(248, pct);
            let h = scu(28, pct);
            let px_x = if corner.is_right() { ext.width.saturating_sub(w + margin) } else { margin };
            let px_y = if corner.is_bottom() { ext.height.saturating_sub(h + margin) } else { margin };
            unsafe { self.pill_layer.record(cb, idx, dst, ext, bl, (px_x, px_y)) };
        }

        if want_stats {
            let hover = if self.stats_size.0 > 0 {
                cursor_in_backbuffer(hwnd_raw, ext).and_then(|(cx, cy)| {
                    if cx >= self.stats_pos.0 && cy >= self.stats_pos.1 {
                        let (rx, ry) = (cx - self.stats_pos.0, cy - self.stats_pos.1);
                        self.bars_layout.iter().enumerate().find_map(|(bi, bar)| bar.hit(rx, ry).map(|pi| (bi, pi)))
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let need_sample = now.duration_since(self.last_sample) >= SAMPLE_EVERY
                || self.last_opacity != opacity
                || self.last_parts != parts
                || self.last_corner != corner
                || hover != self.hover_state;
            if need_sample {
                let t0 = Instant::now();
                if now.duration_since(self.last_sample) >= SAMPLE_EVERY {
                    self.last_sample = now;
                    #[cfg(windows)]
                    {
                        self.pc = self.probe.sample();
                    }
                    let push = |v: &mut Vec<f32>, val: f32| {
                        if v.len() >= HISTORY_SAMPLES {
                            v.remove(0);
                        }
                        v.push(val.clamp(0.0, 1.0));
                    };
                    push(&mut self.history[0], self.fps_now / 120.0);
                    push(&mut self.history[1], self.pc.cpu_game / 100.0);
                    let used_ram = self.pc.total_ram.saturating_sub(self.pc.free_ram);
                    push(&mut self.history[2], if self.pc.total_ram > 0 { used_ram as f32 / self.pc.total_ram as f32 } else { 0.0 });
                    push(&mut self.history[3], if tel.vram_budget > 0 { tel.vram_used as f32 / tel.vram_budget as f32 } else { 0.0 });
                }
                self.hover_state = hover;
                self.last_cost_us = t0.elapsed().as_micros() as u64;
                if let Some((w, h, px, bars)) = self.render_stats(d, tel, ext, pct, opacity, parts, hover) {
                    self.stats_size = (w, h);
                    self.bars_layout = bars;
                    self.stats_pos = (
                        if corner.is_right() { ext.width.saturating_sub(w + margin) } else { margin },
                        if corner.is_bottom() { ext.height.saturating_sub(h + margin) } else { margin },
                    );
                    let _ = self.stats_layer.upload(d, w, h, &px);
                }
            }
            if self.stats_size.0 > 0 {
                unsafe { self.stats_layer.record(cb, idx, dst, ext, bl, self.stats_pos) };
            }
        }

        if want_adv && (now.duration_since(self.last_adv) >= SAMPLE_EVERY || self.last_opacity != opacity || self.adv_h == 0) {
            self.last_adv = now;
            if let Some((w, h, px, draw_h)) = self.render_advisor(tel, pct, opacity) {
                self.adv_h = draw_h;
                let _ = self.adv_layer.upload(d, w, h, &px);
            }
        }
        if want_adv && self.adv_h > 0 {
            let w = scu(640, pct);
            let x = ext.width.saturating_sub(w) / 2;
            let y = if show_notice && self.notice_h > 0 { margin + self.notice_h + scu(8, pct) } else { margin };
            unsafe { self.adv_layer.record(cb, idx, dst, ext, bl, (x, y)) };
        }
        if show_notice && self.notice_h > 0 {
            let w = scu(540, pct);
            let x = ext.width.saturating_sub(w) / 2;
            unsafe { self.notice_layer.record(cb, idx, dst, ext, bl, (x, margin)) };
        }

        self.last_opacity = opacity;
        self.last_parts = parts;
        self.last_corner = corner;
    }

    fn render_pill(&self, pct: u32, opacity: u32) -> Option<(u32, u32, Vec<u32>)> {
        let w = scu(248, pct);
        let h = scu(28, pct);
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        c.clear(theme::BG, alpha);
        c.stroke_border(border_px(pct), theme::BORDER);
        c.top_gradient_bar(scu(2, pct).max(1), theme::PINK, theme::CYAN);
        let line = format!("{:.0} FPS  {:.1} MS  GPU {:.1} MS", self.fps_now, self.ms_avg, self.smooth_gpu_ms);
        c.text_mid(sc(10, pct), (h / 2) as i32, &line, Face::mono(scu(12, pct), true), theme::CYAN, false, shadow_px(pct));
        Some((w, h, c.pack_premul_rgba()))
    }

    fn render_stats(
        &self,
        d: &Dev,
        tel: &FrameTelemetry,
        ext: vk::Extent2D,
        pct: u32,
        opacity: u32,
        parts: u16,
        hover: Option<(usize, usize)>,
    ) -> Option<(u32, u32, Vec<u32>, Vec<BarRect>)> {
        let w = scu(284, pct);
        let pad_x = scu(10, pct);
        let step = scu(16, pct);
        let div_h = scu(6, pct);
        let sh = shadow_px(pct);
        let face_reg = Face::mono(scu(11, pct), false);
        let face_bold = Face::mono(scu(11, pct), true);
        let face_small = Face::mono(scu(9, pct), false);

        let mut rows: Vec<PanelRow> = Vec::new();
        let add_div = |rows: &mut Vec<PanelRow>| {
            if !rows.is_empty() && !matches!(rows.last(), Some(PanelRow::Divider)) {
                rows.push(PanelRow::Divider);
            }
        };
        if parts & PART_FPS != 0 {
            rows.push(PanelRow::Metric { label: tr("panel.metric.fps").to_owned(), value: format!("{:.1}", self.fps_now), color: theme::CYAN, small: false });
            rows.push(PanelRow::Metric { label: tr("panel.metric.frame_time").to_owned(), value: format!("{:.1} ({:.1}) MS", self.ms_avg, self.ms_p99), color: theme::TEXT, small: false });
        }
        if parts & PART_GAME != 0 {
            add_div(&mut rows);
            rows.push(PanelRow::Metric { label: tr("panel.metric.draws_dispatches").to_owned(), value: format!("{} / {}", tel.draws, tel.dispatches), color: theme::TEXT, small: false });
            rows.push(PanelRow::Metric {
                label: tr("panel.metric.pipelines").to_owned(),
                value: format!("{} BUILD / {} DROP", tel.pipes_building, tel.draws_dropped),
                color: if tel.pipes_building > 0 { theme::AMBER } else { theme::MINT },
                small: false,
            });
        }
        if parts & PART_PICTURE != 0 {
            add_div(&mut rows);
            let prof = if console_is_series_s() { "SERIES S" } else { "SERIES X" };
            let (rw, rh) = pe_render_res_hint().unwrap_or((tel.src_w, tel.src_h));
            rows.push(PanelRow::Metric { label: tr("panel.metric.console").to_owned(), value: prof.to_owned(), color: theme::CYAN, small: false });
            rows.push(PanelRow::Metric { label: tr("panel.metric.picture").to_owned(), value: format!("{rw}x{rh} -> {}x{}", ext.width, ext.height), color: theme::LABEL, small: false });
            if let Some(dlss) = crate::streamline::active_label() {
                rows.push(PanelRow::Metric { label: tr("panel.metric.dlss").to_owned(), value: dlss.to_owned(), color: theme::CYAN, small: false });
            }
            let sharp = super::settings::live_sharpen();
            if sharp > 0.0 {
                rows.push(PanelRow::Metric { label: "CAS".to_owned(), value: format!("{:.0}%", sharp * 100.0), color: theme::MINT, small: false });
            }
        }
        if parts & PART_GPU != 0 {
            add_div(&mut rows);
            rows.push(PanelRow::Metric { label: tr("panel.metric.record_us").to_owned(), value: format!("{:.2} MS", self.smooth_rec_ms), color: theme::TEXT, small: false });
            rows.push(PanelRow::Metric { label: tr("panel.metric.gpu_busy").to_owned(), value: format!("{:.2} MS", self.smooth_gpu_ms), color: theme::PINK, small: false });
        }
        if parts & PART_MEMORY != 0 {
            add_div(&mut rows);
            let v_used = tel.vram_used as f64 / (1024.0 * 1024.0 * 1024.0);
            let v_bgt = tel.vram_budget as f64 / (1024.0 * 1024.0 * 1024.0);
            let v_col = if tel.vram_budget > 0 && tel.vram_used * 100 / tel.vram_budget >= 88 { theme::CORAL } else { theme::MINT };
            rows.push(PanelRow::Metric { label: "VRAM".to_owned(), value: format!("{v_used:.2} / {v_bgt:.1} GB"), color: v_col, small: false });
            rows.push(PanelRow::Metric {
                label: "GTT".to_owned(),
                value: format!("{:.2} / {:.1} GB", tel.gtt_used as f64 / (1u64 << 30) as f64, tel.gtt_budget as f64 / (1u64 << 30) as f64),
                color: theme::LABEL,
                small: false,
            });
        }
        if parts & PART_CPU != 0 {
            add_div(&mut rows);
            rows.push(PanelRow::Metric { label: tr("panel.metric.cpu").to_owned(), value: format!("{:.0}% (PC {:.0}%)", self.pc.cpu_game, self.pc.cpu_pc), color: theme::TEXT, small: false });
            rows.push(PanelRow::Metric { label: tr("panel.metric.ram").to_owned(), value: format!("{} MB (FREE {:.1} GB)", self.pc.private_bytes >> 20, self.pc.free_ram as f64 / (1u64 << 30) as f64), color: theme::LABEL, small: false });
        }
        if parts & PART_SPECS != 0 {
            add_div(&mut rows);
            for line in super::specs::lines(d, 38) {
                rows.push(PanelRow::Line(line));
            }
        }
        if parts & PART_COST != 0 {
            add_div(&mut rows);
            rows.push(PanelRow::Metric { label: tr("panel.metric.panel_cost").to_owned(), value: format!("{} US", self.last_cost_us), color: theme::MUTED, small: true });
        }

        // Breakdown bars
        let bar_h = scu(12, pct);
        let bar_gap = scu(5, pct);
        let gh = scu(16, pct);
        let ggap = scu(4, pct);
        let mut content_h = scu(10, pct);
        for r in &rows {
            content_h += match r {
                PanelRow::Divider => div_h,
                _ => step,
            };
        }
        let graphs_top = content_h + scu(4, pct);
        let bars_top = if parts & PART_GRAPHS != 0 { graphs_top + 4 * (gh + ggap) + scu(4, pct) } else { content_h };
        let mut total_h = bars_top;
        if parts & PART_GRAPHS != 0 {
            total_h += 2 * (bar_h + bar_gap) + hover.map_or(0, |_| step);
        }
        total_h += scu(8, pct);

        let mut c = Canvas::new(w, total_h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        c.clear(theme::BG, alpha);
        c.stroke_border_height(border_px(pct), total_h, theme::BORDER);
        c.top_gradient_bar(scu(3, pct).max(1), theme::PINK, theme::CYAN);

        let mut y = scu(10, pct);
        let lx = pad_x as i32;
        let rx = (w - pad_x) as i32;
        for row in &rows {
            match row {
                PanelRow::Divider => {
                    c.shade((pad_x as f32, (y + div_h / 2) as f32, (w - pad_x) as f32, (y + div_h / 2) as f32 + 1.0), theme::DIVIDER, theme::DIVIDER, 0.85, 0.85);
                    y += div_h;
                }
                PanelRow::Line(txt) => {
                    let s = c.fitted(txt, face_small, rx - lx).into_owned();
                    c.text_mid(lx, (y + step / 2) as i32, &s, face_small, theme::MUTED, false, sh);
                    y += step;
                }
                PanelRow::Metric { label, value, color, small } => {
                    let f = if *small { face_small } else { face_bold };
                    let vw = c.text_mid(rx, (y + step / 2) as i32, value, f, *color, true, sh);
                    let lbl = c.fitted(label, face_reg, (rx - lx - vw - 8).max(20)).into_owned();
                    c.text_mid(lx, (y + step / 2) as i32, &lbl, face_reg, theme::LABEL, false, sh);
                    y += step;
                }
            }
        }

        let mut bars_layout = Vec::new();
        if parts & PART_GRAPHS != 0 {
            let (gx0, gx1) = (pad_x, w - pad_x);
            let gw = gx1.saturating_sub(gx0);
            let cols = [theme::CYAN, theme::PINK, theme::AMBER, theme::MINT];
            let gkeys = ["panel.graph.fps", "panel.graph.cpu", "panel.graph.ram", "panel.graph.vram"];
            let mut gy = graphs_top;
            for i in 0..4 {
                c.fill_rect_alpha(gx0, gy, gx1, gy + gh, theme::GRAPH_BG, alpha.max(165));
                let samples = &self.history[i];
                let n = gw.min(samples.len() as u32);
                for dx in 0..n {
                    let s = samples[samples.len() - n as usize + dx as usize];
                    let bh = (s.clamp(0.0, 1.0) * (gh - 1) as f32).round() as u32;
                    if bh > 0 {
                        let x = gx1 - n + dx;
                        c.fill_rect(x, gy + gh - bh, x + 1, gy + gh, cols[i]);
                    }
                }
                c.text_mid(gx0 as i32 + 4, (gy + gh / 2) as i32, tr(gkeys[i]), face_small, theme::TEXT, false, sh);
                gy += gh + ggap;
            }

            let vram_whole = tel.vram_budget.max(tel.vram_used + tel.gtt_used).max(1);
            let headroom = tel.vram_budget.saturating_sub(tel.vram_used);
            let vram_bar = BarRect {
                top_rel: gy,
                height: bar_h,
                left_rel: gx0,
                right_rel: gx1,
                whole: vram_whole,
                mark: tel.vram_budget,
                pieces: vec![
                    Piece { short: "VK", full_key: "panel.vram.used", amount: tel.vram_used, is_bytes: true, color: theme::CYAN },
                    Piece { short: "GTT", full_key: "panel.vram.gtt", amount: tel.gtt_used, is_bytes: true, color: theme::AMBER },
                    Piece { short: "FREE", full_key: "panel.vram.free_budget", amount: headroom, is_bytes: true, color: theme::DIVIDER },
                ],
            };
            let rec_us = (self.smooth_rec_ms * 1000.0).round() as u64;
            let gpu_us = (self.smooth_gpu_ms * 1000.0).round() as u64;
            let tot_us = (self.ms_avg * 1000.0).round() as u64;
            let sync_us = tot_us.saturating_sub(rec_us.min(tot_us));
            let frame_bar = BarRect {
                top_rel: gy + bar_h + bar_gap,
                height: bar_h,
                left_rel: gx0,
                right_rel: gx1,
                whole: tot_us.max(33_333),
                mark: 33_333,
                pieces: vec![
                    Piece { short: "REC", full_key: "panel.frame.record", amount: rec_us, is_bytes: false, color: theme::PINK },
                    Piece { short: "GPU", full_key: "panel.frame.gpu", amount: gpu_us, is_bytes: false, color: theme::MINT },
                    Piece { short: "SYNC", full_key: "panel.frame.other", amount: sync_us, is_bytes: false, color: theme::MUTED },
                ],
            };
            bars_layout = vec![vram_bar, frame_bar];
            let mut detail_row: Option<(u32, Piece)> = None;
            for (bi, b) in bars_layout.iter().enumerate() {
                c.fill_rect_alpha(b.left_rel, b.top_rel, b.right_rel, b.top_rel + b.height, theme::GRAPH_BG, alpha.max(180));
                let spans = b.spans();
                for (pi, (&(sx0, sx1), p)) in spans.iter().zip(&b.pieces).enumerate() {
                    let is_hov = hover == Some((bi, pi));
                    c.fill_rect(sx0, b.top_rel + if is_hov { 0 } else { 1 }, sx1, b.top_rel + b.height - if is_hov { 0 } else { 1 }, p.color);
                    if sx1.saturating_sub(sx0) >= scu(24, pct) {
                        c.text_mid((sx0 + 2) as i32, (b.top_rel + b.height / 2) as i32, p.short, face_small, theme::BG, false, 0);
                    }
                    if is_hov {
                        detail_row = Some((b.top_rel + b.height + 2, *p));
                    }
                }
                if b.mark > 0 && b.mark < b.whole {
                    let mx = b.left_rel + ((u64::from(b.right_rel - b.left_rel) * b.mark) / b.whole) as u32;
                    c.fill_rect(mx, b.top_rel, (mx + 2).min(b.right_rel), b.top_rel + b.height, theme::CORAL);
                }
            }
            if let Some((dy, p)) = detail_row {
                let val_str = if p.is_bytes {
                    format!("{:.2} GB", p.amount as f64 / (1u64 << 30) as f64)
                } else {
                    format!("{:.1} MS", p.amount as f64 / 1000.0)
                };
                c.text_mid(rx, (dy + step / 2) as i32, &val_str, face_small, p.color, true, sh);
                let fname = c.fitted(tr(p.full_key), face_small, rx - lx - 60).into_owned();
                c.text_mid(lx, (dy + step / 2) as i32, &fname, face_small, p.color, false, sh);
            }
        }
        Some((w, total_h, c.pack_premul_rgba(), bars_layout))
    }

    fn render_advisor(&self, tel: &FrameTelemetry, pct: u32, opacity: u32) -> Option<(u32, u32, Vec<u32>, u32)> {
        let w = scu(640, pct);
        let h = scu(130, pct);
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        let sh = shadow_px(pct);
        let bar_h = scu(3, pct).max(2);
        let pad_x = sc(14, pct);
        let fh = scu(12, pct);
        let step = scu(18, pct);

        let lines = self.diagnose(tel);
        let draw_h = (bar_h + scu(8, pct) + (lines.len() as u32) * step + scu(8, pct)).min(h);
        c.clear(theme::BG, alpha);
        c.stroke_border_height(border_px(pct), draw_h, theme::BORDER);
        c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);

        let mut y = bar_h + scu(8, pct);
        let lim = tr("advisor.label.limit");
        let try_lbl = tr("advisor.label.try");
        for (i, line) in lines.iter().enumerate() {
            let (col, bold) = if i == 0 {
                (theme::CYAN, true)
            } else if line.starts_with(lim) || line.starts_with("LIMIT:") {
                (theme::CORAL, true)
            } else if line.trim_start().starts_with(try_lbl) || line.starts_with("  TRY:") {
                (theme::MINT, false)
            } else {
                (theme::LABEL, false)
            };
            let s = c.fitted(line, Face::mono(fh, bold), w as i32 - 2 * pad_x).into_owned();
            c.text_mid(pad_x, (y + step / 2) as i32, &s, Face::mono(fh, bold), col, false, sh);
            y += step;
        }
        Some((w, h, c.pack_premul_rgba(), draw_h))
    }

    fn diagnose(&self, tel: &FrameTelemetry) -> Vec<String> {
        let mut out = vec![tr_format("advisor.status.frame_time", &[&format_args!("{:.0}", self.fps_now), &format_args!("{:.1}", self.ms_avg)])];
        let vram_pct = if tel.vram_budget > 0 { tel.vram_used * 100 / tel.vram_budget } else { 0 };
        let gtt_pct = if tel.gtt_budget > 0 { tel.gtt_used * 100 / tel.gtt_budget } else { 0 };

        if self.pc.commit_left > 0 && (self.pc.commit_left as f64 / (1u64 << 30) as f64) < 2.0 {
            let left_gb = self.pc.commit_left as f64 / (1u64 << 30) as f64;
            out.push(tr_format("advisor.warning.windows_commit", &[&format_args!("{left_gb:.1}")]));
            out.push(format!("  {} {}", tr("advisor.label.try"), tr("advisor.help.free_page_file_space")));
        } else if tel.pipes_building > 0 || tel.draws_dropped > 0 {
            out.push(tr_format("advisor.limit.compiling_shaders", &[&tel.pipes_building]));
            out.push(format!("  {} {}", tr("advisor.label.try"), tr("advisor.help.precompile_shaders")));
        } else if vram_pct >= 88 || gtt_pct >= 65 {
            out.push(tr_format(
                "advisor.status.windows_vram_budget",
                &[&format_args!("{:.1}", tel.vram_used as f64 / (1u64 << 30) as f64), &format_args!("{:.1}", tel.vram_budget as f64 / (1u64 << 30) as f64)],
            ));
            out.push(format!("  {} {}", tr("advisor.label.try"), tr("advisor.help.reduce_textures_or_close_gpu_apps")));
        } else if self.ms_avg > 12.0 && self.smooth_rec_ms > self.ms_avg * 0.55 {
            let idle = (self.ms_avg - self.smooth_gpu_ms).max(0.0);
            out.push(tr_format("advisor.limit.cpu_busy", &[&format_args!("{idle:.0}"), &format_args!("{:.0}", self.ms_avg)]));
            out.push(format!("  {} {}", tr("advisor.label.try"), tr("advisor.help.close_background_apps_if_cpu_bound")));
        } else if self.smooth_gpu_ms > self.ms_avg * 0.65 && self.fps_now < 55.0 {
            out.push(tr_format(
                "advisor.status.gpu_busy",
                &[&tr("advisor.label.limit"), &format_args!("{:.0}", self.smooth_gpu_ms), &format_args!("{:.0}", self.ms_avg)],
            ));
            out.push(format!("  {} {}", tr("advisor.label.try"), tr("advisor.help.reduce_dlss_quality")));
        } else {
            out.push(tr("advisor.status.balanced").to_owned());
            out.push(tr_format(
                "advisor.status.info_vk",
                &[&format_args!("{:.1}", self.smooth_rec_ms), &format_args!("{:.1}", self.smooth_gpu_ms), &vram_pct, &gtt_pct],
            ));
        }
        out
    }
}

fn render_notice_box(pct: u32, opacity: u32) -> (u32, u32, Vec<u32>) {
    let w = scu(540, pct);
    let mut lines = vec![format!("VKtory {} (Vulkan)", super::start_notice::BUILD)];
    let custom = super::start_notice::lines();
    if custom.is_empty() {
        lines.push("F1 Settings   F2 Advisor   F3 Stats Panel".to_owned());
    } else {
        lines.extend(custom);
    }
    let bar_h = scu(3, pct).max(2);
    let step = scu(17, pct);
    let h = (bar_h + scu(12, pct) + (lines.len() as u32) * step + scu(6, pct)).max(scu(42, pct));
    let mut c = Canvas::new(w, h).unwrap();
    c.clear(theme::BG, opacity_to_bg_alpha(opacity));
    c.stroke_border(border_px(pct), theme::BORDER);
    c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);
    let fh = scu(12, pct);
    let pad = sc(14, pct);
    let sh = shadow_px(pct);
    let mut y = bar_h + scu(8, pct);
    for (i, line) in lines.iter().enumerate() {
        let f = Face::mono(fh, i == 0);
        let s = c.fitted(line, f, w as i32 - 2 * pad).into_owned();
        let col = if i == 0 { theme::CYAN } else { theme::TEXT };
        c.text_mid(pad, (y + step / 2) as i32, &s, f, col, false, sh);
        y += step;
    }
    (w, h, c.pack_premul_rgba())
}
