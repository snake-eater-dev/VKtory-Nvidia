//! Vulkan HUD telemetry collector & renderer: top-left FPS pill, F2 Bottleneck Advisor,
//! and F3 Stats Panel with configurable sections, opacity, and 4 two-minute sparklines.

use ash::vk;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::canvas::{Canvas, Layer, opacity_to_bg_alpha, sc, scu, theme};
use super::settings::{
    SEC_GRAPHS, SEC_MEMORY, SEC_SYSTEM, SEC_TIMING, SEC_VULKAN,
    advisor_open, console_is_series_s, fps_line_on, gpu_busy_us, overlay_opacity_pct,
    panel_open, panel_sections, pe_render_res_hint,
};
use crate::dev::Dev;

const HISTORY_SAMPLES: usize = 120;

/// Per-present Vulkan telemetry snapshot passed from `Live::present` / `pipewait::show_title`.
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
        // SAFETY: SYSTEM_INFO is a plain POD struct filled by GetSystemInfo.
        let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut si) };
        Self {
            last_proc: 0,
            last_sys_idle: 0,
            last_sys_total: 0,
            cpus: (si.dwNumberOfProcessors.max(1)) as f32,
        }
    }

    fn sample(&mut self) -> PcSample {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};

        let ft = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        let zero_ft = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut s = PcSample::default();
        // SAFETY: OS queries into stack-owned POD structs.
        unsafe {
            let mut mem: MEMORYSTATUSEX = std::mem::zeroed();
            mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut mem) != 0 {
                s.free_ram = mem.ullAvailPhys;
                s.total_ram = mem.ullTotalPhys;
                s.commit_left = mem.ullAvailPageFile;
            }
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut pmc).cast(), pmc.cb) != 0 {
                s.private_bytes = pmc.PagefileUsage as u64;
            }
            let (mut c, mut e, mut k, mut u) = (zero_ft(), zero_ft(), zero_ft(), zero_ft());
            let (mut si, mut sk, mut su) = (zero_ft(), zero_ft(), zero_ft());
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
                    s.cpu_game = ((dp / dt) * 100.0 * self.cpus).clamp(0.0, 100.0 * self.cpus);
                }
                self.last_proc = proc_now;
                self.last_sys_idle = idle_now;
                self.last_sys_total = total_now;
            }
        }
        s
    }
}

/// Manages F2 Advisor, F3 Stats Panel, and top-left FPS pill updates and compositing.
pub struct HudState {
    last_present: Option<Instant>,
    frame_times: VecDeque<f32>,
    last_1hz: Instant,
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
    #[cfg(windows)]
    probe: CpuProbe,
    pc: PcSample,
    history: [Vec<f32>; 4],
    pill_layer: Layer,
    stats_layer: Layer,
    adv_layer: Layer,
    pill_visible: bool,
    stats_visible: bool,
    adv_visible: bool,
    adv_h: u32,
    last_opacity: u32,
    last_sections: u8,
}

impl Default for HudState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            last_present: None,
            frame_times: VecDeque::with_capacity(240),
            last_1hz: now - Duration::from_secs(2),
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
            #[cfg(windows)]
            probe: CpuProbe::new(),
            pc: PcSample::default(),
            history: [Vec::with_capacity(HISTORY_SAMPLES), Vec::with_capacity(HISTORY_SAMPLES), Vec::with_capacity(HISTORY_SAMPLES), Vec::with_capacity(HISTORY_SAMPLES)],
            pill_layer: Layer::default(),
            stats_layer: Layer::default(),
            adv_layer: Layer::default(),
            pill_visible: false,
            stats_visible: false,
            adv_visible: false,
            adv_h: 0,
            last_opacity: u32::MAX,
            last_sections: u8::MAX,
        }
    }
}

impl HudState {
    pub fn free(&mut self, dev: &ash::Device) {
        self.pill_layer.free(dev);
        self.stats_layer.free(dev);
        self.adv_layer.free(dev);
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
    ) {
        let now = Instant::now();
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

        let want_pill = fps_line_on();
        let want_stats = panel_open();
        let want_adv = advisor_open();
        self.pill_visible = want_pill;
        self.stats_visible = want_stats;
        self.adv_visible = want_adv;

        if !self.frame_times.is_empty() {
            let mut sorted: Vec<f32> = self.frame_times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let sum: f32 = sorted.iter().sum();
            self.ms_avg = sum / sorted.len() as f32;
            self.fps_now = if self.ms_avg > 0.01 { 1000.0 / self.ms_avg } else { 0.0 };
            self.ms_longest = *sorted.last().unwrap_or(&0.0);
            self.ms_p99 = sorted[((sorted.len() * 99) / 100).min(sorted.len() - 1)];
        }

        let opacity = overlay_opacity_pct();
        let sections = panel_sections();
        let dirty_style = opacity != self.last_opacity || sections != self.last_sections;
        self.last_opacity = opacity;
        self.last_sections = sections;

        if now.duration_since(self.last_1hz) >= Duration::from_secs(1) {
            self.last_1hz = now;
            #[cfg(windows)]
            {
                self.pc = self.probe.sample();
            }
            let vram_frac = if tel.vram_budget > 0 { tel.vram_used as f32 / tel.vram_budget as f32 } else { 0.0 };
            let ram_frac = if self.pc.total_ram > 0 {
                (self.pc.total_ram - self.pc.free_ram) as f32 / self.pc.total_ram as f32
            } else {
                0.0
            };
            let vals = [
                (self.fps_now / 60.0).clamp(0.0, 1.5) / 1.5,
                (self.pc.cpu_pc / 100.0).clamp(0.0, 1.0),
                ram_frac.clamp(0.0, 1.0),
                vram_frac.clamp(0.0, 1.0),
            ];
            for (h, v) in self.history.iter_mut().zip(vals) {
                if h.len() >= HISTORY_SAMPLES {
                    h.remove(0);
                }
                h.push(v);
            }
            if want_stats && let Some((w, h, px)) = self.render_stats(tel, ext, opacity, sections) {
                let _ = self.stats_layer.upload(d, w, h, &px);
            }
        } else if dirty_style && want_stats {
            if let Some((w, h, px)) = self.render_stats(tel, ext, opacity, sections) {
                let _ = self.stats_layer.upload(d, w, h, &px);
            }
        }

        let pct = ((ext.height * 100) / 1080).clamp(90, 220);
        if want_pill && (dirty_style || now.duration_since(self.last_pill) >= Duration::from_millis(250)) {
            self.last_pill = now;
            if let Some((w, h, px)) = self.render_pill(pct, opacity) {
                let _ = self.pill_layer.upload(d, w, h, &px);
            }
        }

        if want_adv && (dirty_style || now.duration_since(self.last_adv) >= Duration::from_millis(500)) {
            self.last_adv = now;
            if let Some((w, h, px, ah)) = self.render_advisor(tel, pct, opacity) {
                self.adv_h = ah;
                let _ = self.adv_layer.upload(d, w, h, &px);
            }
        }

        let margin = scu(12, pct);
        if self.pill_visible {
            unsafe { self.pill_layer.record(cb, idx, dst, ext, bl, (margin, margin)) };
        }
        if self.stats_visible {
            let sw = self.stats_width(pct);
            let sx = ext.width.saturating_sub(sw + margin);
            unsafe { self.stats_layer.record(cb, idx, dst, ext, bl, (sx, margin)) };
        }
        if self.adv_visible {
            let aw = scu(640, pct);
            let ax = ext.width.saturating_sub(aw) / 2;
            let ay = ext.height.saturating_sub(self.adv_h + margin);
            unsafe { self.adv_layer.record(cb, idx, dst, ext, bl, (ax, ay)) };
        }
    }

    fn stats_width(&self, pct: u32) -> u32 {
        scu(290, pct)
    }

    fn render_pill(&self, pct: u32, opacity: u32) -> Option<(u32, u32, Vec<u32>)> {
        let (w, h) = (scu(310, pct), scu(30, pct));
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        let border = (pct / 100).max(1);
        let bar_h = scu(2, pct).max(1);
        c.clear(theme::BG, alpha);
        c.stroke_border(border, theme::BORDER);
        c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);
        let text = format!("{:.1} FPS  |  {:.1} ms  |  GPU {:.1} ms", self.fps_now, self.ms_avg, self.smooth_gpu_ms);
        c.text(sc(10, pct), sc(6, pct), &text, "Consolas", sc(12, pct), true, theme::CYAN, 1);
        Some((w, h, c.pack_premul_rgba()))
    }

    fn render_stats(&self, tel: &FrameTelemetry, ext: vk::Extent2D, opacity: u32, sec: u8) -> Option<(u32, u32, Vec<u32>)> {
        let pct = ((ext.height * 100) / 1080).clamp(90, 220);
        let w = self.stats_width(pct);
        let h = scu(510, pct).min(ext.height.saturating_sub(24));
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        let border = (pct / 100).max(1);
        let bar_h = scu(3, pct).max(2);
        let pad_x = sc(10, pct);
        let rx = w as i32 - pad_x;
        let fh = sc(11, pct);
        let step = sc(15, pct);
        let gb = |b: u64| b as f64 / (1024.0 * 1024.0 * 1024.0);

        c.clear(theme::BG, alpha);
        c.stroke_border(border, theme::BORDER);
        c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);
        let mut y = (bar_h + scu(6, pct)) as i32;
        c.text(pad_x, y, "VULKAN TELEMETRY (F3)", "Segoe UI", sc(11, pct), true, theme::CYAN, 1);
        y += sc(17, pct);

        if sec & SEC_TIMING != 0 {
            let console = if console_is_series_s() { "SERIES S" } else { "SERIES X" };
            let r_hint = pe_render_res_hint().unwrap_or((tel.src_w, tel.src_h));
            let res_str = if r_hint.0 > 0 { format!("{}x{} -> {}x{}", r_hint.0, r_hint.1, ext.width, ext.height) } else { format!("{}x{}", ext.width, ext.height) };
            for (l, v, col, b) in [
                ("FPS / AVG MS", format!("{:.1}  ({:.1} ms)", self.fps_now, self.ms_avg), theme::MINT, true),
                ("P99 / MAX MS", format!("{:.1} / {:.1} ms", self.ms_p99, self.ms_longest), theme::TEXT, false),
                ("CONSOLE", console.to_owned(), theme::PINK, false),
                ("RESOLUTION", res_str, theme::TEXT, false),
            ] {
                c.text(pad_x, y, l, "Consolas", fh, false, theme::LABEL, 1);
                c.text_right(rx, y, &v, "Consolas", fh, b, col, 1);
                y += step;
            }
            c.fill_rect(pad_x as u32, y as u32 + 2, w - pad_x as u32, y as u32 + 3, theme::DIVIDER);
            y += sc(6, pct);
        }

        if sec & SEC_VULKAN != 0 {
            let build_col = if tel.pipes_building > 0 { theme::AMBER } else { theme::TEXT };
            let drop_col = if tel.draws_dropped > 0 { theme::CORAL } else { theme::TEXT };
            for (l, v, col) in [
                ("DRAWS / DISP", format!("{} / {}", tel.draws, tel.dispatches), theme::TEXT),
                ("BUILDING PIPES", format!("{}", tel.pipes_building), build_col),
                ("DROPPED DRAWS", format!("{}", tel.draws_dropped), drop_col),
                ("VKBACK RECORD", format!("{:.2} ms", self.smooth_rec_ms), theme::CYAN),
                ("GPU BUSY", format!("{:.2} ms", self.smooth_gpu_ms), theme::CYAN),
            ] {
                c.text(pad_x, y, l, "Consolas", fh, false, theme::LABEL, 1);
                c.text_right(rx, y, &v, "Consolas", fh, false, col, 1);
                y += step;
            }
            c.fill_rect(pad_x as u32, y as u32 + 2, w - pad_x as u32, y as u32 + 3, theme::DIVIDER);
            y += sc(6, pct);
        }

        if sec & SEC_MEMORY != 0 {
            let vram_pct = if tel.vram_budget > 0 { tel.vram_used * 100 / tel.vram_budget } else { 0 };
            let vcol = if vram_pct >= 90 { theme::CORAL } else if vram_pct >= 75 { theme::AMBER } else { theme::MINT };
            c.text(pad_x, y, "VRAM USED/BUDGET", "Consolas", fh, false, theme::LABEL, 1);
            c.text_right(rx, y, &format!("{:.1} / {:.1} GB", gb(tel.vram_used), gb(tel.vram_budget)), "Consolas", fh, false, vcol, 1);
            y += step;
            c.text(pad_x, y, "GTT USED/BUDGET", "Consolas", fh, false, theme::LABEL, 1);
            c.text_right(rx, y, &format!("{:.1} / {:.1} GB", gb(tel.gtt_used), gb(tel.gtt_budget)), "Consolas", fh, false, theme::MUTED, 1);
            y += step;
            c.fill_rect(pad_x as u32, y as u32 + 2, w - pad_x as u32, y as u32 + 3, theme::DIVIDER);
            y += sc(6, pct);
        }

        if sec & SEC_SYSTEM != 0 {
            for (l, v) in [
                ("RAM (GAME)", format!("{:.1} GB", gb(self.pc.private_bytes))),
                ("FREE / TOTAL", format!("{:.1} / {:.0} GB", gb(self.pc.free_ram), gb(self.pc.total_ram))),
                ("CPU (GAME/PC)", format!("{:.0}% / {:.0}%", self.pc.cpu_game, self.pc.cpu_pc)),
            ] {
                c.text(pad_x, y, l, "Consolas", fh, false, theme::LABEL, 1);
                c.text_right(rx, y, &v, "Consolas", fh, false, theme::TEXT, 1);
                y += step;
            }
            c.fill_rect(pad_x as u32, y as u32 + 2, w - pad_x as u32, y as u32 + 3, theme::DIVIDER);
            y += sc(6, pct);
        }

        if sec & SEC_GRAPHS != 0 {
            let gx0 = pad_x as u32;
            let gx1 = w.saturating_sub(pad_x as u32);
            let gw = gx1.saturating_sub(gx0);
            let gh = scu(16, pct).max(10);
            let gap = scu(4, pct).max(2);
            let mut gy = y.max(0) as u32;
            let cols = [theme::CYAN, theme::PINK, theme::AMBER, theme::MINT];
            let lbls = ["FPS", "CPU", "RAM", "VRAM"];
            for i in 0..4 {
                if gy + gh + border >= h {
                    break;
                }
                c.fill_rect_alpha(gx0, gy, gx1, gy + gh, theme::GRAPH_BG, alpha.max(160));
                let samples = &self.history[i];
                let bars = gw.min(samples.len() as u32);
                for dx in 0..bars {
                    let s = samples[samples.len() - bars as usize + dx as usize];
                    let bh = (s.clamp(0.0, 1.0) * (gh - 1) as f32).round() as u32;
                    if bh > 0 {
                        let x = gx1 - bars + dx;
                        c.fill_rect(x, gy + gh - bh, x + 1, gy + gh, cols[i]);
                    }
                }
                c.text(gx0 as i32 + 3, gy as i32 + 1, lbls[i], "Consolas", sc(9, pct), true, theme::TEXT, 1);
                gy += gh + gap;
            }
        }
        Some((w, h, c.pack_premul_rgba()))
    }

    fn render_advisor(&self, tel: &FrameTelemetry, pct: u32, opacity: u32) -> Option<(u32, u32, Vec<u32>, u32)> {
        let w = scu(640, pct);
        let h = scu(130, pct);
        let mut c = Canvas::new(w, h)?;
        let alpha = opacity_to_bg_alpha(opacity);
        let border = (pct / 100).max(1);
        let bar_h = scu(3, pct).max(2);
        let pad_x = sc(14, pct);
        let fh = sc(12, pct);
        let step = sc(18, pct);

        let lines = self.diagnose(tel);
        let draw_h = (bar_h + scu(8, pct) + (lines.len() as u32) * scu(18, pct) + scu(8, pct)).min(h);
        c.clear(theme::BG, alpha);
        c.fill_rect(0, 0, w, border, theme::BORDER);
        c.fill_rect(0, draw_h.saturating_sub(border), w, draw_h, theme::BORDER);
        c.fill_rect(0, 0, border, draw_h, theme::BORDER);
        c.fill_rect(w.saturating_sub(border), 0, w, draw_h, theme::BORDER);
        c.top_gradient_bar(bar_h, theme::PINK, theme::CYAN);

        let mut y = (bar_h + scu(8, pct)) as i32;
        for (i, line) in lines.iter().enumerate() {
            let (col, bold) = if i == 0 {
                (theme::CYAN, true)
            } else if line.starts_with("LIMIT:") {
                (theme::CORAL, true)
            } else if line.starts_with("  TRY:") {
                (theme::MINT, false)
            } else {
                (theme::LABEL, false)
            };
            c.text(pad_x, y, line, "Consolas", fh, bold, col, 1);
            y += step;
        }
        Some((w, h, c.pack_premul_rgba(), draw_h))
    }

    fn diagnose(&self, tel: &FrameTelemetry) -> Vec<String> {
        let mut out = vec![format!(
            "BOTTLENECK ADVISOR (F2)  —  {:.1} FPS ({:.1} ms avg | p99 {:.1} ms)",
            self.fps_now, self.ms_avg, self.ms_p99
        )];
        let vram_pct = if tel.vram_budget > 0 { tel.vram_used * 100 / tel.vram_budget } else { 0 };
        let gtt_pct = if tel.gtt_budget > 0 { tel.gtt_used * 100 / tel.gtt_budget } else { 0 };

        if tel.pipes_building > 0 || tel.draws_dropped > 0 {
            out.push(format!(
                "LIMIT: COMPILING VULKAN PIPELINES ({} building, {} dropped)",
                tel.pipes_building, tel.draws_dropped
            ));
            out.push("  TRY: F1 -> TOOLS -> PRELOAD / WARM SHADERS before playing".to_owned());
        } else if vram_pct >= 88 || gtt_pct >= 65 {
            out.push(format!("LIMIT: MEMORY PRESSURE (VRAM {}% | GTT {}% of budget)", vram_pct, gtt_pct));
            out.push("  TRY: Lower RENDER RESOLUTION or cap VICTORY_VRAM_BUDGET_MB in F1".to_owned());
        } else if self.ms_avg > 12.0 && self.smooth_rec_ms > self.ms_avg * 0.55 {
            out.push(format!(
                "LIMIT: CPU COMMAND RECORDING ({:.1} ms of {:.1} ms frame)",
                self.smooth_rec_ms, self.ms_avg
            ));
            out.push("  TRY: Tune VKB_REC_THREADS live in F1 -> VULKAN / PERF".to_owned());
        } else if self.smooth_gpu_ms > self.ms_avg * 0.65 && self.fps_now < 55.0 {
            out.push(format!("LIMIT: GPU RENDERING BOUND ({:.1} ms GPU busy)", self.smooth_gpu_ms));
            out.push("  TRY: Lower RENDER RESOLUTION or switch CONSOLE PROFILE to Series S".to_owned());
        } else {
            out.push("STATUS: BALANCED / SMOOTH — No active Vulkan bottleneck detected".to_owned());
            out.push(format!(
                "  INFO: Record {:.1} ms | GPU {:.1} ms | VRAM {}% | GTT {}%",
                self.smooth_rec_ms, self.smooth_gpu_ms, vram_pct, gtt_pct
            ));
        }
        out
    }
}
