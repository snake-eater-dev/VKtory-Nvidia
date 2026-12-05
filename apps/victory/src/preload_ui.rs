//! Native Win32 GDI progress window shown while shaders precompile (`victory preload`).
//!
//! Spawns the preload worker with piped stdout, parses `vk-store progress step=... done=... total=...`
//! updates, computes ETA, and provides **Play Now** (keeps already-committed SQLite WAL batches and
//! launches immediately) and **Quit**.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

/// How the preload ended.
pub(crate) enum Outcome {
    /// Worker completed on its own (or failed to spawn).
    Finished(std::io::Result<ExitStatus>),
    /// "Play Now": stopped early by user; committed shader batches are preserved.
    PlayNow,
    /// Window closed or "Quit" pressed: abort without launching the title.
    Quit,
}

#[derive(Clone)]
struct Progress {
    /// 0 before the first update, then 1..=3.
    step: usize,
    done: u64,
    total: u64,
    since: Option<Instant>,
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress {
    step: 0,
    done: 0,
    total: 0,
    since: None,
});
static ENDED: AtomicBool = AtomicBool::new(false);
/// 0 = none, 1 = play now, 2 = quit.
static CHOICE: AtomicU8 = AtomicU8::new(0);
/// 0 = none, 1 = play now, 2 = quit.
static HOVER: AtomicU8 = AtomicU8::new(0);

fn progress() -> Progress {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn step_name(step: usize) -> &'static str {
    let key = match step {
        1 => "preload.step.translate",
        2 => "preload.step.build",
        3 => "preload.step.store",
        _ => "",
    };
    let loc = if victory_core::i18n::chinese() && !key.is_empty() {
        victory_core::i18n::text(key)
    } else {
        ""
    };
    if !loc.is_empty() {
        return loc;
    }
    match step {
        1 => "Scanning title shaders",
        2 => "Translating shaders (DXIL)",
        3 => "Compiling Vulkan SPIR-V",
        _ => "Preparing shader store",
    }
}

fn note(line: &str, p: &mut Progress) {
    let Some(rest) = line.trim().strip_prefix("vk-store progress ") else {
        return;
    };
    let (mut step, mut done, mut total) = (None, None, None);
    for tok in rest.split_whitespace() {
        if let Some(v) = tok.strip_prefix("step=") {
            step = v.parse::<usize>().ok();
        } else if let Some(v) = tok.strip_prefix("done=") {
            done = v.parse::<u64>().ok();
        } else if let Some(v) = tok.strip_prefix("total=") {
            total = v.parse::<u64>().ok();
        }
    }
    if let (Some(step), Some(done), Some(total)) = (step, done, total) {
        if p.step != step {
            p.since = None;
        }
        if p.since.is_none() && done > 0 {
            p.since = Some(Instant::now());
        }
        p.step = step;
        p.done = done;
        p.total = total;
    }
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn time_left(p: &Progress, now: Instant) -> Option<String> {
    let secs = now.duration_since(p.since?).as_secs_f64();
    if secs < 8.0 || p.done == 0 || p.total <= p.done {
        return None;
    }
    let left = secs * (p.total - p.done) as f64 / p.done as f64;
    Some(if left < 90.0 {
        "about 1 min left".to_owned()
    } else {
        format!("about {:.0} min left", left / 60.0)
    })
}

fn lines(p: &Progress, now: Instant) -> (String, String) {
    if p.step == 0 {
        return (
            "Starting shader precompilation".to_owned(),
            "Inspecting shader database...".to_owned(),
        );
    }
    let step = format!("Step {} of 3: {}", p.step.min(3), step_name(p.step));
    if p.total == 0 {
        return (step, "Counting items...".to_owned());
    }
    let unit = if p.step == 1 { "files" } else { "shaders" };
    let pct = p.done.min(p.total) * 100 / p.total;
    let mut count = format!("{} of {} {unit}  ({pct}%)", grouped(p.done), grouped(p.total));
    if let Some(left) = time_left(p, now) {
        count.push_str("  ");
        count.push_str(&left);
    }
    (step, count)
}

/// Runs `victory_exe preload [folder] [--jobs N] --no-ui` with a progress window.
pub(crate) fn run(victory_exe: &Path, folder: Option<&Path>, jobs: Option<usize>) -> Outcome {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = Progress {
        step: 0,
        done: 0,
        total: 0,
        since: None,
    };
    ENDED.store(false, Ordering::Relaxed);
    CHOICE.store(0, Ordering::Relaxed);
    HOVER.store(0, Ordering::Relaxed);

    let mut cmd = Command::new(victory_exe);
    cmd.arg("preload");
    if let Some(dir) = folder {
        cmd.arg(dir);
    }
    if let Some(j) = jobs {
        cmd.arg("--jobs").arg(j.to_string());
    }
    cmd.arg("--no-ui")
        .env("VKB_PROGRESS", "1")
        .stdout(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::Finished(Err(e)),
    };
    let reader = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                println!("{line}");
                note(&line, &mut PROGRESS.lock().unwrap_or_else(|e| e.into_inner()));
            }
            ENDED.store(true, Ordering::Relaxed);
        })
    });
    window::show();
    let choice = CHOICE.load(Ordering::Relaxed);
    if choice != 0 && !ENDED.load(Ordering::Relaxed) {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let status = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    match choice {
        1 => Outcome::PlayNow,
        2 => Outcome::Quit,
        _ => Outcome::Finished(status),
    }
}

mod window {
    use super::{CHOICE, ENDED, HOVER, Ordering, lines, progress};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
        CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, HDC,
        InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, GetClientRect, GetMessageW, GetSystemMetrics, IDC_ARROW, KillTimer,
        LoadCursorW, LoadIconW, MSG, PostQuitMessage, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN,
        SW_SHOW, SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY,
        WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_TIMER, WNDCLASSEXW,
        WS_CAPTION, WS_MINIMIZEBOX, WS_SYSMENU,
    };

    const SIZE: (i32, i32) = (600, 262);
    const MARGIN: i32 = 26;
    const PLAY: [i32; 4] = [SIZE.0 - MARGIN - 160, 204, SIZE.0 - MARGIN, 240];
    const QUIT: [i32; 4] = [SIZE.0 - MARGIN - 160 - 12 - 96, 204, SIZE.0 - MARGIN - 160 - 12, 240];
    const DT_LEFT: u32 = 0x0;
    const DT_CENTER: u32 = 0x1;
    const DT_VCENTER: u32 = 0x4;
    const DT_SINGLELINE: u32 = 0x20;
    const DT_NOPREFIX: u32 = 0x800;
    const VK_RETURN: usize = 0x0D;

    const fn rgb(r: u32, g: u32, b: u32) -> u32 {
        r | (g << 8) | (b << 16)
    }
    // VKtory-Nvidia dark-glass cyan/pink palette
    const BACK: u32 = rgb(16, 14, 27);
    const TRACK: u32 = rgb(34, 30, 54);
    const CYAN: u32 = rgb(77, 238, 234);
    const CYAN_HOT: u32 = rgb(135, 248, 245);
    const PINK: u32 = rgb(255, 110, 199);
    const WHITE: u32 = rgb(243, 240, 255);
    const SOFT: u32 = rgb(168, 161, 199);
    const DIM: u32 = rgb(128, 121, 162);
    const EDGE: u32 = rgb(58, 50, 92);
    const INK: u32 = rgb(16, 14, 27);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn dpi() -> i32 {
        // SAFETY: plain system metric query.
        (unsafe { GetDpiForSystem() } as i32).max(96)
    }

    fn scaled(v: i32) -> i32 {
        v * dpi() / 96
    }

    fn rect(at: [i32; 4]) -> RECT {
        RECT {
            left: scaled(at[0]),
            top: scaled(at[1]),
            right: scaled(at[2]),
            bottom: scaled(at[3]),
        }
    }

    fn button_at(x: i32, y: i32) -> u8 {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if inside(rect(PLAY)) {
            1
        } else if inside(rect(QUIT)) {
            2
        } else {
            0
        }
    }

    unsafe fn fill(dc: HDC, r: &RECT, colour: u32) {
        unsafe {
            let brush = CreateSolidBrush(colour);
            FillRect(dc, r, brush);
            DeleteObject(brush);
        }
    }

    unsafe fn text(
        dc: HDC,
        what: &str,
        at: [i32; 4],
        size: i32,
        weight: i32,
        colour: u32,
        format: u32,
    ) {
        unsafe {
            let has_cjk = what.chars().any(|c| matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF));
            let face = wide(if has_cjk { "Microsoft YaHei UI" } else { "Segoe UI" });
            let font = CreateFontW(
                -scaled(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                face.as_ptr(),
            );
            let old = SelectObject(dc, font);
            SetTextColor(dc, colour);
            let mut r = rect(at);
            let w = wide(what);
            DrawTextW(dc, w.as_ptr(), -1, &mut r, format | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }

    unsafe fn paint(dc: HDC, client: &RECT) {
        let p = progress();
        let (step, count) = lines(&p, Instant::now());
        let hover = HOVER.load(Ordering::Relaxed);
        unsafe {
            fill(dc, client, BACK);
            let mid = client.right / 2;
            fill(dc, &RECT { left: 0, top: 0, right: mid, bottom: scaled(3) }, PINK);
            fill(dc, &RECT { left: mid, top: 0, right: client.right, bottom: scaled(3) }, CYAN);
            SetBkMode(dc, 1);
            let tr = victory_core::i18n::text_or_key;
            let title = tr("preload.title");
            let desc1 = tr("preload.description");
            let desc2 = tr("preload.play_now_description");
            let btn_play = tr("preload.play_now");
            let btn_quit = tr("preload.quit");
            let right = SIZE.0 - MARGIN;
            text(dc, if title == "preload.title" { "Precompiling Shaders" } else { title }, [MARGIN, 20, right, 52], 24, 600, WHITE, DT_LEFT);
            text(dc, &step, [MARGIN, 58, right, 80], 15, 400, SOFT, DT_LEFT);
            let bar = rect([MARGIN, 92, right, 104]);
            fill(dc, &bar, TRACK);
            if p.total > 0 {
                let width = i64::from(bar.right - bar.left) * p.done.min(p.total) as i64 / p.total as i64;
                fill(dc, &RECT { right: bar.left + width as i32, ..bar }, CYAN);
            }
            text(dc, &count, [MARGIN, 114, right, 136], 15, 400, WHITE, DT_LEFT);
            text(
                dc,
                if desc1 == "preload.description" {
                    "Builds Vulkan SPIR-V translations into the local shader database."
                } else {
                    desc1
                },
                [MARGIN, 150, right, 170],
                13,
                400,
                DIM,
                DT_LEFT,
            );
            text(
                dc,
                if desc2 == "preload.play_now_description" {
                    "Press Play Now to keep completed shaders and start immediately."
                } else {
                    desc2
                },
                [MARGIN, 170, right, 190],
                13,
                400,
                DIM,
                DT_LEFT,
            );
            let play = rect(PLAY);
            fill(dc, &play, if hover == 1 { CYAN_HOT } else { CYAN });
            text(dc, if btn_play == "preload.play_now" { "Play Now" } else { btn_play }, PLAY, 15, 600, INK, DT_CENTER | DT_VCENTER);
            let quit = rect(QUIT);
            if hover == 2 {
                fill(dc, &quit, TRACK);
            }
            let edge = CreateSolidBrush(EDGE);
            FrameRect(dc, &quit, edge);
            DeleteObject(edge);
            text(dc, if btn_quit == "preload.quit" { "Quit" } else { btn_quit }, QUIT, 15, 400, SOFT, DT_CENTER | DT_VCENTER);
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let point = || ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
        unsafe {
            match message {
                WM_ERASEBKGND => return 1,
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    let mem = CreateCompatibleDC(dc);
                    let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
                    let old = SelectObject(mem, bitmap);
                    paint(mem, &client);
                    BitBlt(dc, 0, 0, client.right, client.bottom, mem, 0, 0, SRCCOPY);
                    SelectObject(mem, old);
                    DeleteObject(bitmap);
                    DeleteDC(mem);
                    EndPaint(hwnd, &ps);
                    return 0;
                }
                WM_TIMER => {
                    if ENDED.load(Ordering::Relaxed) {
                        DestroyWindow(hwnd);
                    } else {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                WM_MOUSEMOVE => {
                    let (x, y) = point();
                    let over = button_at(x, y);
                    if HOVER.swap(over, Ordering::Relaxed) != over {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                WM_LBUTTONUP => {
                    let (x, y) = point();
                    let pressed = button_at(x, y);
                    if pressed != 0 {
                        CHOICE.store(pressed, Ordering::Relaxed);
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
                WM_KEYDOWN if wparam == VK_RETURN => {
                    CHOICE.store(1, Ordering::Relaxed);
                    DestroyWindow(hwnd);
                    return 0;
                }
                WM_CLOSE => {
                    CHOICE.store(2, Ordering::Relaxed);
                    DestroyWindow(hwnd);
                    return 0;
                }
                WM_DESTROY => {
                    KillTimer(hwnd, 1);
                    PostQuitMessage(0);
                    return 0;
                }
                _ => {}
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    pub(super) fn show() {
        // SAFETY: self-contained Win32 window and message loop on the calling thread.
        let made = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = wide("VictoryPreload");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                hInstance: instance,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&wc);
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scaled(SIZE.0),
                bottom: scaled(SIZE.1),
            };
            AdjustWindowRect(&mut r, style, 0);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let (x, y) = (
                (GetSystemMetrics(SM_CXSCREEN) - w) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - h) / 2,
            );
            let title = wide("VKtory — Shader Precompilation");
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                style,
                x.max(0),
                y.max(0),
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if !hwnd.is_null() {
                SetTimer(hwnd, 1, 250, None);
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            !hwnd.is_null()
        };
        if !made {
            while !ENDED.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vk_store_progress_lines_and_eta() {
        let mut p = Progress {
            step: 0,
            done: 0,
            total: 0,
            since: None,
        };
        note("vk-store progress step=1 done=12 total=60", &mut p);
        assert_eq!((p.step, p.done, p.total), (1, 12, 60));
        note("vk-store progress step=2 done=64 total=512", &mut p);
        assert_eq!((p.step, p.done, p.total), (2, 64, 512));
        note("vk-store progress step=3 done=125 total=500", &mut p);
        assert_eq!((p.step, p.done, p.total), (3, 125, 500));

        assert_eq!(grouped(83559), "83,559");
        let now = Instant::now();
        let since = now.checked_sub(std::time::Duration::from_secs(600));
        let p_eta = Progress {
            step: 3,
            done: 125,
            total: 500,
            since,
        };
        let (step, count) = lines(&p_eta, now);
        assert_eq!(step, "Step 3 of 3: Compiling Vulkan SPIR-V");
        assert!(count.contains("125 of 500 shaders  (25%)"));
        assert!(count.contains("about 30 min left"));
    }
}
