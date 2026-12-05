//! Offscreen dark-glass UI canvas and 3-slot ring-buffered Vulkan layer storage.
//!
//! Uses Win32 GDI (`CreateCompatibleDC` + top-down 32bpp `CreateDIBSection` +
//! `CreateFontW` with `ANTIALIASED_QUALITY`, `Bahnschrift`/`Consolas`/`Microsoft YaHei UI`)
//! for smooth anti-aliased text, SDF rounded pills/buttons, gradient shading, and
//! premultiplied `RGBA8` output matching `present/blend.frag`.

use ash::vk;
use crate::dev::Dev;

pub const MONO: &str = "Consolas";
pub const UI: &str = "Bahnschrift";
const CJK: &str = "Microsoft YaHei UI";

/// VKtory dark-glass cyan/pink palette (`0xAARRGGBB`).
pub mod theme {
    pub const BG: u32 = 0xFF100E1B;
    pub const BORDER: u32 = 0xFF6B2D5C;
    pub const DIVIDER: u32 = 0xFF28203E;
    pub const ROW_HI: u32 = 0xFF23183A;
    pub const GRAPH_BG: u32 = 0xFF0A0812;
    pub const PINK: u32 = 0xFFFF6EC7;
    pub const CYAN: u32 = 0xFF4DEEEA;
    pub const TEXT: u32 = 0xFFF3F0FA;
    pub const LABEL: u32 = 0xFFAFA8C8;
    pub const MUTED: u32 = 0xFF6F6888;
    pub const AMBER: u32 = 0xFFFFB86C;
    pub const MINT: u32 = 0xFF5AF7B0;
    pub const CORAL: u32 = 0xFFFF6B8B;
}

/// Maps `0..=100` see-through percent (`0` = solid, `75` = very transparent) to background alpha.
pub fn opacity_to_bg_alpha(see_through_pct: u32) -> u8 {
    match see_through_pct {
        0..=12 => 245,
        13..=37 => 196,
        38..=62 => 136,
        _ => 76,
    }
}

/// Computes UI scale percentage for framebuffer height (`VICTORY_UI_PCT` overrides auto scaling).
pub fn scale_for(height: u32, over: Option<u32>) -> u32 {
    over.filter(|&pct| pct >= 50)
        .map_or_else(|| (height * 117 / 1080).clamp(95, 275), |pct| pct.clamp(50, 400))
}

pub fn ui_scale(height: u32) -> u32 {
    scale_for(height, super::settings::ui_scale_pct())
}

pub const fn layout_scale(pct: u32) -> u32 {
    if pct < 73 { 73 } else { pct }
}

pub const fn text_px(base: u32, pct: u32) -> u32 {
    let px = (base * pct + 50) / 100;
    if px < 8 { 8 } else { px }
}

pub const fn border_px(pct: u32) -> u32 {
    if pct < 200 { 1 } else { pct / 100 }
}

pub const fn shadow_px(pct: u32) -> i32 {
    if pct < 220 { 1 } else { (pct / 110) as i32 }
}

#[inline]
pub fn sc(v: i32, pct: u32) -> i32 {
    ((v * pct as i32) + 50) / 100
}

#[inline]
pub fn scu(v: u32, pct: u32) -> u32 {
    ((v * pct) + 50) / 100
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    pub name: &'static str,
    pub px: u32,
    pub bold: bool,
}

impl Face {
    pub const fn mono(px: u32, bold: bool) -> Self {
        Self { name: MONO, px, bold }
    }

    pub const fn ui(px: u32, bold: bool) -> Self {
        Self { name: UI, px, bold }
    }

    fn resolved(self, text: &str) -> Self {
        if !text.is_ascii()
            && text
                .chars()
                .any(|c| ('\u{3000}'..='\u{9FFF}').contains(&c) || ('\u{FF00}'..='\u{FFEF}').contains(&c))
        {
            Self { name: CJK, ..self }
        } else {
            self
        }
    }
}

#[inline]
pub fn mix_argb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| -> u32 {
        let av = ((a >> s) & 0xFF) as f32;
        let bv = ((b >> s) & 0xFF) as f32;
        (av + (bv - av) * t).round().clamp(0.0, 255.0) as u32
    };
    0xFF00_0000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

#[inline]
fn blend_pixel(dst_rgb: &mut u32, dst_a: &mut u8, src_argb: u32, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let ch = |old: u32, new: u32| -> u32 {
        let o = old as f32;
        let n = new as f32;
        (o + (n - o) * a).round().clamp(0.0, 255.0) as u32
    };
    let r = ch((*dst_rgb >> 16) & 0xFF, (src_argb >> 16) & 0xFF);
    let g = ch((*dst_rgb >> 8) & 0xFF, (src_argb >> 8) & 0xFF);
    let b = ch(*dst_rgb & 0xFF, src_argb & 0xFF);
    *dst_rgb = 0xFF00_0000 | (r << 16) | (g << 8) | b;
    let da = f32::from(*dst_a) / 255.0;
    let out_a = (a + da * (1.0 - a)).clamp(0.0, 1.0);
    *dst_a = (out_a * 255.0).round() as u8;
}

/// 3-slot ring-buffered GPU staging storage for one overlay layer (`Blend::record`).
#[derive(Default)]
pub struct Layer {
    slots: [Option<crate::dev::Buf>; 3],
    turn: usize,
    active: bool,
    w: u32,
    h: u32,
}

impl Layer {
    pub fn upload(&mut self, d: &Dev, w: u32, h: u32, pixels: &[u32]) -> Result<(), String> {
        let bytes = (pixels.len() as u64) * 4;
        if bytes == 0 || w == 0 || h == 0 {
            self.active = false;
            return Ok(());
        }
        self.turn = (self.turn + 1) % self.slots.len();
        if self.slots[self.turn].as_ref().is_none_or(|b| b.size < bytes) {
            if let Some(old) = self.slots[self.turn].take() {
                d.free_buf(old);
            }
            self.slots[self.turn] = Some(d.buffer(bytes, vk::BufferUsageFlags::STORAGE_BUFFER, true)?);
        }
        let b = self.slots[self.turn].as_ref().unwrap();
        // SAFETY: `b.ptr` is coherent host-visible memory sized >= `bytes`, rotating across 3 in-flight slots.
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), b.ptr, bytes as usize) };
        self.w = w;
        self.h = h;
        self.active = true;
        Ok(())
    }

    pub unsafe fn record(&self, cb: vk::CommandBuffer, idx: usize, dst: vk::Image, ext: vk::Extent2D, bl: &super::blend::Blend, pos: (u32, u32)) {
        if !self.active || self.w == 0 || self.h == 0 || pos.0 >= ext.width || pos.1 >= ext.height {
            return;
        }
        let Some(b) = &self.slots[self.turn] else { return };
        unsafe { bl.record(cb, idx, dst, (ext.width, ext.height), b.addr, (pos.0, pos.1, self.w, self.h)) };
    }

    pub fn free(&mut self, dev: &ash::Device) {
        for slot in &mut self.slots {
            if let Some(b) = slot.take() {
                // SAFETY: caller ensures device/queue idle before dropping presenter buffers.
                unsafe {
                    dev.destroy_buffer(b.buf, None);
                    dev.free_memory(b.mem, None);
                }
            }
        }
        self.w = 0;
        self.h = 0;
        self.active = false;
    }
}

#[cfg(windows)]
mod imp {
    use super::{BlendExt, Face};
    use std::borrow::Cow;
    use std::ffi::c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[repr(C)]
    struct GdiSize {
        cx: i32,
        cy: i32,
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut c_void,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            hsection: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
        fn DeleteObject(ho: *mut c_void) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strikeout: u32,
            charset: u32,
            out_prec: u32,
            clip_prec: u32,
            quality: u32,
            pitch_family: u32,
            face: *const u16,
        ) -> *mut c_void;
        fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
        fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
        fn TextOutW(hdc: *mut c_void, x: i32, y: i32, lpstring: *const u16, c: i32) -> i32;
        fn GetTextExtentPoint32W(hdc: *mut c_void, lpstring: *const u16, c: i32, psizl: *mut GdiSize) -> i32;
        fn GetTextExtentExPointW(
            hdc: *mut c_void,
            lpstring: *const u16,
            c: i32,
            max_ext: i32,
            fit: *mut i32,
            dx: *mut i32,
            psizl: *mut GdiSize,
        ) -> i32;
        fn GdiFlush() -> i32;
    }

    const TRANSPARENT: i32 = 1;
    const ANTIALIASED_QUALITY: u32 = 4;
    const FW_NORMAL: i32 = 400;
    const FW_BOLD: i32 = 700;

    #[inline]
    fn colorref(argb: u32) -> u32 {
        let r = (argb >> 16) & 0xFF;
        let g = (argb >> 8) & 0xFF;
        let b = argb & 0xFF;
        r | (g << 8) | (b << 16)
    }

    pub struct Canvas {
        w: u32,
        h: u32,
        dc: *mut c_void,
        bmp: *mut c_void,
        old_bmp: *mut c_void,
        bits: *mut u32,
        alphas: Vec<u8>,
        fonts: Vec<((&'static str, i32, bool), *mut c_void)>,
    }

    impl BlendExt for Canvas {
        fn size_wh(&self) -> (u32, u32) {
            (self.w, self.h)
        }
        fn buffers_mut(&mut self) -> (&mut [u32], &mut [u8]) {
            // SAFETY: DIB backing memory has `w * h` u32 pixels owned until Drop.
            let sl = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w as usize) * (self.h as usize)) };
            (sl, &mut self.alphas)
        }
    }

    impl Canvas {
        pub fn new(w: u32, h: u32) -> Option<Self> {
            let w = w.max(1);
            let h = h.max(1);
            // SAFETY: allocates a memory DC and top-down 32bpp DIB owned until Drop.
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return None;
                }
                let bi = BitmapInfo {
                    header: BitmapInfoHeader {
                        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        bi_width: w as i32,
                        bi_height: -(h as i32),
                        bi_planes: 1,
                        bi_bit_count: 32,
                        bi_compression: 0,
                        bi_size_image: 0,
                        bi_x_pels_per_meter: 0,
                        bi_y_pels_per_meter: 0,
                        bi_clr_used: 0,
                        bi_clr_important: 0,
                    },
                    colors: [0],
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &bi, 0, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old_bmp = SelectObject(dc, bmp);
                SetBkMode(dc, TRANSPARENT);
                Some(Self {
                    w,
                    h,
                    dc,
                    bmp,
                    old_bmp,
                    bits: bits.cast(),
                    alphas: vec![255; (w as usize) * (h as usize)],
                    fonts: Vec::new(),
                })
            }
        }

        pub fn clear(&mut self, argb: u32, alpha: u8) {
            let px = (argb & 0x00FF_FFFF) | 0xFF00_0000;
            // SAFETY: `bits` is valid for `w * h`.
            unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w as usize) * (self.h as usize)) }.fill(px);
            self.alphas.fill(alpha);
        }

        pub fn fill_rect_alpha(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32, alpha: u8) {
            let (x0, x1) = (x0.min(self.w), x1.min(self.w));
            let (y0, y1) = (y0.min(self.h), y1.min(self.h));
            if x0 >= x1 || y0 >= y1 {
                return;
            }
            let px = (argb & 0x00FF_FFFF) | 0xFF00_0000;
            let w = self.w as usize;
            let (bits, alphas) = self.buffers_mut();
            for y in y0 as usize..y1 as usize {
                let row = y * w;
                bits[row + x0 as usize..row + x1 as usize].fill(px);
                alphas[row + x0 as usize..row + x1 as usize].fill(alpha);
            }
        }

        pub fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32) {
            self.fill_rect_alpha(x0, y0, x1, y1, argb, 255);
        }

        pub fn stroke_border(&mut self, thickness: u32, argb: u32) {
            self.stroke_border_height(thickness, self.h, argb);
        }

        pub fn stroke_border_height(&mut self, thickness: u32, height: u32, argb: u32) {
            let (w, h, t) = (self.w, height.min(self.h), thickness.max(1));
            self.fill_rect(0, 0, w, t, argb);
            self.fill_rect(0, h.saturating_sub(t), w, h, argb);
            self.fill_rect(0, 0, t, h, argb);
            self.fill_rect(w.saturating_sub(t), 0, w, h, argb);
        }

        pub fn top_gradient_bar(&mut self, bar_h: u32, left: u32, right: u32) {
            self.shade((0.0, 0.0, self.w as f32, bar_h.min(self.h) as f32), left, right, 1.0, 1.0);
        }

        pub fn shade(&mut self, rect: (f32, f32, f32, f32), left: u32, right: u32, alpha_l: f32, alpha_r: f32) {
            super::shade_impl(self, rect, left, right, alpha_l, alpha_r);
        }

        pub fn round_rect(&mut self, rect: (f32, f32, f32, f32), radius: f32, left: u32, right: u32, alpha: f32, stroke: Option<f32>) {
            super::round_rect_impl(self, rect, radius, left, right, alpha, stroke);
        }

        fn font(&mut self, face: Face) -> *mut c_void {
            let h = (face.px as i32).max(8);
            if let Some((_, f)) = self.fonts.iter().find(|((n, fh, b), _)| *fh == h && *b == face.bold && *n == face.name) {
                return *f;
            }
            let wface: Vec<u16> = face.name.encode_utf16().chain([0]).collect();
            let weight = if face.bold { FW_BOLD } else { FW_NORMAL };
            // SAFETY: Win32 GDI font handle cached on Canvas and freed in Drop.
            let f = unsafe {
                CreateFontW(-h, 0, 0, 0, weight, 0, 0, 0, 1, 4, 0, ANTIALIASED_QUALITY, 0, wface.as_ptr())
            };
            self.fonts.push(((face.name, h, face.bold), f));
            f
        }

        pub fn text_size(&mut self, text: &str, face: Face) -> (i32, i32) {
            let f = self.font(face.resolved(text));
            let wide: Vec<u16> = text.encode_utf16().collect();
            if wide.is_empty() {
                return (0, face.px as i32);
            }
            let mut sz = GdiSize { cx: 0, cy: 0 };
            // SAFETY: valid DC and font handle.
            unsafe {
                let old = SelectObject(self.dc, f);
                GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut sz);
                SelectObject(self.dc, old);
            }
            (sz.cx, sz.cy)
        }

        pub fn measure(&mut self, text: &str, face: &str, height: i32, bold: bool) -> i32 {
            let f = if face == super::MONO { Face::mono(height.max(8) as u32, bold) } else { Face::ui(height.max(8) as u32, bold) };
            self.text_size(text, f).0
        }

        pub fn fitted<'a>(&mut self, text: &'a str, face: Face, room: i32) -> Cow<'a, str> {
            if room <= 0 || self.text_size(text, face).0 <= room {
                return Cow::Borrowed(text);
            }
            let dots = "...";
            let dots_w = self.text_size(dots, face).0;
            if dots_w >= room {
                return Cow::Borrowed("");
            }
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut fit = 0i32;
            let mut sz = GdiSize { cx: 0, cy: 0 };
            let f = self.font(face.resolved(text));
            // SAFETY: valid GDI DC/font; `fit` receives character prefix count fitting within `room - dots_w`.
            unsafe {
                let old = SelectObject(self.dc, f);
                GetTextExtentExPointW(self.dc, wide.as_ptr(), wide.len() as i32, room - dots_w, &mut fit, std::ptr::null_mut(), &mut sz);
                SelectObject(self.dc, old);
            }
            let prefix = String::from_utf16_lossy(&wide[..(fit.max(0) as usize).min(wide.len())]);
            Cow::Owned(format!("{prefix}{dots}"))
        }

        fn draw_run(&mut self, x: i32, y: i32, wide: &[u16], font: *mut c_void, argb: u32) {
            // SAFETY: DIB memory stays mapped; diff before/after `TextOutW` lifts per-pixel alpha cleanly.
            unsafe {
                let old = SelectObject(self.dc, font);
                let mut sz = GdiSize { cx: 0, cy: 0 };
                GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut sz);
                let x0 = x.max(0) as u32;
                let y0 = y.max(0) as u32;
                let x1 = (x + sz.cx + 4).clamp(0, self.w as i32) as u32;
                let y1 = (y + sz.cy + 4).clamp(0, self.h as i32) as u32;
                if x0 < x1 && y0 < y1 {
                    let stride = self.w as usize;
                    let len = (x1 - x0) as usize;
                    let mut snap = Vec::with_capacity(len * (y1 - y0) as usize);
                    let bits = std::slice::from_raw_parts(self.bits, stride * (self.h as usize));
                    for ry in y0 as usize..y1 as usize {
                        snap.extend_from_slice(&bits[ry * stride + x0 as usize..ry * stride + x1 as usize]);
                    }
                    SetTextColor(self.dc, colorref(argb));
                    TextOutW(self.dc, x, y, wide.as_ptr(), wide.len() as i32);
                    GdiFlush();
                    let bits_mut = std::slice::from_raw_parts_mut(self.bits, stride * (self.h as usize));
                    let (fr, fg, fb) = (((argb >> 16) & 0xFF) as i32, ((argb >> 8) & 0xFF) as i32, (argb & 0xFF) as i32);
                    for (ri, ry) in (y0 as usize..y1 as usize).enumerate() {
                        for ci in 0..len {
                            let idx = ry * stride + x0 as usize + ci;
                            let prev = snap[ri * len + ci];
                            let cur = bits_mut[idx];
                            if (cur & 0x00FF_FFFF) != (prev & 0x00FF_FFFF) {
                                let (pr, pg, pb) = (((prev >> 16) & 0xFF) as i32, ((prev >> 8) & 0xFF) as i32, (prev & 0xFF) as i32);
                                let (cr, cg, cb) = (((cur >> 16) & 0xFF) as i32, ((cur >> 8) & 0xFF) as i32, (cur & 0xFF) as i32);
                                let num = (cr - pr).abs() + (cg - pg).abs() + (cb - pb).abs();
                                let den = ((fr - pr).abs() + (fg - pg).abs() + (fb - pb).abs()).max(1);
                                let cov = ((num * 255) / den).clamp(0, 255) as u32;
                                let bg_a = u32::from(self.alphas[idx]);
                                self.alphas[idx] = (bg_a + ((255 - bg_a) * cov) / 255).min(255) as u8;
                            }
                            bits_mut[idx] |= 0xFF00_0000;
                        }
                    }
                }
                SelectObject(self.dc, old);
            }
        }

        pub fn text_face(&mut self, x: i32, y: i32, s: &str, face: Face, argb: u32, shadow: i32) {
            let wide: Vec<u16> = s.encode_utf16().collect();
            if wide.is_empty() {
                return;
            }
            let f = self.font(face.resolved(s));
            if shadow > 0 {
                self.draw_run(x + shadow, y + shadow, &wide, f, 0xFF050409);
            }
            self.draw_run(x, y, &wide, f, argb);
        }

        /// Draws text vertically centered on `mid_y`, right-aligned when `right` is true; returns width.
        pub fn text_mid(&mut self, x: i32, mid_y: i32, s: &str, face: Face, argb: u32, right: bool, shadow: i32) -> i32 {
            let (tw, th) = self.text_size(s, face);
            let draw_x = if right { x - tw } else { x };
            self.text_face(draw_x, mid_y - th / 2, s, face, argb, shadow);
            tw
        }

        pub fn text(&mut self, x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let f = if face == super::MONO { Face::mono(height.max(8) as u32, bold) } else { Face::ui(height.max(8) as u32, bold) };
            self.text_face(x, y, s, f, argb, shadow);
        }

        pub fn text_right(&mut self, right_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(right_x - w, y, s, face, height, bold, argb, shadow);
        }

        pub fn text_center(&mut self, center_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(center_x - w / 2, y, s, face, height, bold, argb, shadow);
        }

        pub fn pack_premul_rgba(&self) -> Vec<u32> {
            let n = (self.w as usize) * (self.h as usize);
            let bits = unsafe { std::slice::from_raw_parts(self.bits, n) };
            let mut out = Vec::with_capacity(n);
            for (&bgra, &a) in bits.iter().zip(&self.alphas) {
                let r = (bgra >> 16) & 0xFF;
                let g = (bgra >> 8) & 0xFF;
                let b = bgra & 0xFF;
                let au = u32::from(a);
                let pr = (r * au + 127) / 255;
                let pg = (g * au + 127) / 255;
                let pb = (b * au + 127) / 255;
                out.push(pr | (pg << 8) | (pb << 16) | (au << 24));
            }
            out
        }
    }

    impl Drop for Canvas {
        fn drop(&mut self) {
            // SAFETY: frees GDI font handles, DIB section, and memory DC once.
            unsafe {
                for (_, f) in self.fonts.drain(..) {
                    if !f.is_null() {
                        DeleteObject(f);
                    }
                }
                SelectObject(self.dc, self.old_bmp);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{BlendExt, Face};
    use std::borrow::Cow;

    pub struct Canvas {
        w: u32,
        h: u32,
        px: Vec<u32>,
        alphas: Vec<u8>,
    }

    impl BlendExt for Canvas {
        fn size_wh(&self) -> (u32, u32) {
            (self.w, self.h)
        }
        fn buffers_mut(&mut self) -> (&mut [u32], &mut [u8]) {
            (&mut self.px, &mut self.alphas)
        }
    }

    impl Canvas {
        pub fn new(w: u32, h: u32) -> Option<Self> {
            let (w, h) = (w.max(1), h.max(1));
            let n = (w as usize) * (h as usize);
            Some(Self { w, h, px: vec![0; n], alphas: vec![255; n] })
        }
        pub fn clear(&mut self, argb: u32, alpha: u8) {
            self.px.fill((argb & 0x00FF_FFFF) | 0xFF00_0000);
            self.alphas.fill(alpha);
        }
        pub fn fill_rect_alpha(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32, alpha: u8) {
            for y in y0.min(self.h)..y1.min(self.h) {
                for x in x0.min(self.w)..x1.min(self.w) {
                    let i = (y * self.w + x) as usize;
                    self.px[i] = (argb & 0x00FF_FFFF) | 0xFF00_0000;
                    self.alphas[i] = alpha;
                }
            }
        }
        pub fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32) {
            self.fill_rect_alpha(x0, y0, x1, y1, argb, 255);
        }
        pub fn stroke_border(&mut self, thickness: u32, argb: u32) {
            self.stroke_border_height(thickness, self.h, argb);
        }
        pub fn stroke_border_height(&mut self, thickness: u32, height: u32, argb: u32) {
            let (w, h, t) = (self.w, height.min(self.h), thickness.max(1));
            self.fill_rect(0, 0, w, t, argb);
            self.fill_rect(0, h.saturating_sub(t), w, h, argb);
            self.fill_rect(0, 0, t, h, argb);
            self.fill_rect(w.saturating_sub(t), 0, w, h, argb);
        }
        pub fn top_gradient_bar(&mut self, bar_h: u32, left: u32, right: u32) {
            self.shade((0.0, 0.0, self.w as f32, bar_h.min(self.h) as f32), left, right, 1.0, 1.0);
        }
        pub fn shade(&mut self, rect: (f32, f32, f32, f32), left: u32, right: u32, alpha_l: f32, alpha_r: f32) {
            super::shade_impl(self, rect, left, right, alpha_l, alpha_r);
        }
        pub fn round_rect(&mut self, rect: (f32, f32, f32, f32), radius: f32, left: u32, right: u32, alpha: f32, stroke: Option<f32>) {
            super::round_rect_impl(self, rect, radius, left, right, alpha, stroke);
        }
        pub fn text_size(&mut self, text: &str, face: Face) -> (i32, i32) {
            ((text.chars().count() as i32) * ((face.px as i32 * 6) / 10).max(5), face.px as i32)
        }
        pub fn measure(&mut self, text: &str, _face: &str, height: i32, _bold: bool) -> i32 {
            self.text_size(text, Face::ui(height.max(8) as u32, false)).0
        }
        pub fn fitted<'a>(&mut self, text: &'a str, face: Face, room: i32) -> Cow<'a, str> {
            let cw = ((face.px as i32 * 6) / 10).max(5);
            let max_chars = (room / cw).max(0) as usize;
            if text.chars().count() <= max_chars { Cow::Borrowed(text) } else { Cow::Owned(text.chars().take(max_chars).collect()) }
        }
        pub fn text_face(&mut self, _x: i32, _y: i32, _s: &str, _face: Face, _argb: u32, _shadow: i32) {}
        pub fn text_mid(&mut self, _x: i32, _mid_y: i32, s: &str, face: Face, _argb: u32, _right: bool, _shadow: i32) -> i32 {
            self.text_size(s, face).0
        }
        pub fn text(&mut self, _x: i32, _y: i32, _s: &str, _face: &str, _height: i32, _bold: bool, _argb: u32, _shadow: i32) {}
        pub fn text_right(&mut self, _right_x: i32, _y: i32, _s: &str, _face: &str, _height: i32, _bold: bool, _argb: u32, _shadow: i32) {}
        pub fn text_center(&mut self, _center_x: i32, _y: i32, _s: &str, _face: &str, _height: i32, _bold: bool, _argb: u32, _shadow: i32) {}
        pub fn pack_premul_rgba(&self) -> Vec<u32> {
            self.px.iter().zip(&self.alphas).map(|(&argb, &a)| {
                let au = u32::from(a);
                let pr = (((argb >> 16) & 0xFF) * au + 127) / 255;
                let pg = (((argb >> 8) & 0xFF) * au + 127) / 255;
                let pb = ((argb & 0xFF) * au + 127) / 255;
                pr | (pg << 8) | (pb << 16) | (au << 24)
            }).collect()
        }
    }
}

trait BlendExt {
    fn size_wh(&self) -> (u32, u32);
    fn buffers_mut(&mut self) -> (&mut [u32], &mut [u8]);
}

fn shade_impl<C: BlendExt>(c: &mut C, (x0, y0, x1, y1): (f32, f32, f32, f32), left: u32, right: u32, alpha_l: f32, alpha_r: f32) {
    let (cw, ch) = c.size_wh();
    let (x0c, x1c) = ((x0.floor().max(0.0) as u32).min(cw), (x1.ceil().max(0.0) as u32).min(cw));
    let (y0c, y1c) = ((y0.floor().max(0.0) as u32).min(ch), (y1.ceil().max(0.0) as u32).min(ch));
    let span = (x1 - x0).max(1.0);
    let (bits, alphas) = c.buffers_mut();
    for y in y0c..y1c {
        let vy = ((y as f32 + 1.0).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
        for x in x0c..x1c {
            let hx = ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
            let t = ((x as f32 + 0.5 - x0) / span).clamp(0.0, 1.0);
            let col = mix_argb(left, right, t);
            let a = (alpha_l + (alpha_r - alpha_l) * t) * hx * vy;
            let idx = (y * cw + x) as usize;
            blend_pixel(&mut bits[idx], &mut alphas[idx], col, a);
        }
    }
}

fn round_rect_impl<C: BlendExt>(c: &mut C, (x0, y0, x1, y1): (f32, f32, f32, f32), radius: f32, left: u32, right: u32, alpha: f32, stroke: Option<f32>) {
    let (cw, ch) = c.size_wh();
    let (hw, hh) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
    if hw <= 0.0 || hh <= 0.0 {
        return;
    }
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let r = radius.clamp(0.0, hw.min(hh));
    let span = (x1 - x0).max(1.0);
    let (x0c, x1c) = (((x0 - 1.0).floor().max(0.0) as u32).min(cw), ((x1 + 1.0).ceil().max(0.0) as u32).min(cw));
    let (y0c, y1c) = (((y0 - 1.0).floor().max(0.0) as u32).min(ch), ((y1 + 1.0).ceil().max(0.0) as u32).min(ch));
    let (bits, alphas) = c.buffers_mut();
    for y in y0c..y1c {
        let qy = (y as f32 + 0.5 - cy).abs() - (hh - r);
        for x in x0c..x1c {
            let qx = (x as f32 + 0.5 - cx).abs() - (hw - r);
            let d = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r;
            let cov = match stroke {
                None => (0.5 - d).clamp(0.0, 1.0),
                Some(w) => (0.5 - d).clamp(0.0, 1.0) * (d + w + 0.5).clamp(0.0, 1.0),
            };
            if cov > 0.0 {
                let t = ((x as f32 + 0.5 - x0) / span).clamp(0.0, 1.0);
                let idx = (y * cw + x) as usize;
                blend_pixel(&mut bits[idx], &mut alphas[idx], mix_argb(left, right, t), alpha * cov);
            }
        }
    }
}

pub use imp::Canvas;
