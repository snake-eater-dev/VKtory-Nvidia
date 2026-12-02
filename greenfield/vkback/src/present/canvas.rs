//! Offscreen Vice City UI canvas and reusable Vulkan premultiplied-RGBA layer buffer.
//!
//! Uses Win32 GDI (`CreateCompatibleDC` + top-down 32bpp `CreateDIBSection` +
//! `CreateFontW` with `ANTIALIASED_QUALITY`) for smooth Segoe UI / Consolas glyph
//! rasterization and 1px drop shadows on Windows, with a portable fallback
//! on non-Windows hosts. Outputs premultiplied `RGBA8` words matching `present/blend.frag`.

use ash::vk;
use crate::dev::Dev;

/// Vice City dark-glass palette (`0xAARRGGBB`).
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
        13..=37 => 192,
        38..=62 => 132,
        _ => 72,
    }
}

/// Scales a logical metric by `pct` percent (`100` = 1x, `133` = 1440p, `200` = 4K).
#[inline]
pub fn sc(v: i32, pct: u32) -> i32 {
    ((v * pct as i32) + 50) / 100
}

#[inline]
pub fn scu(v: u32, pct: u32) -> u32 {
    ((v * pct) + 50) / 100
}

/// GPU-visible staging buffer for one UI overlay layer (`Blend::record`).
#[derive(Default)]
pub struct Layer {
    buf: Option<crate::dev::Buf>,
    w: u32,
    h: u32,
}

impl Layer {
    pub fn upload(&mut self, d: &Dev, w: u32, h: u32, pixels: &[u32]) -> Result<(), String> {
        let bytes = (pixels.len() as u64) * 4;
        if bytes == 0 || w == 0 || h == 0 {
            return Ok(());
        }
        if self.buf.as_ref().is_none_or(|b| b.size < bytes) {
            if let Some(old) = self.buf.take() {
                d.free_buf(old);
            }
            self.buf = Some(d.buffer(bytes, vk::BufferUsageFlags::STORAGE_BUFFER, true)?);
        }
        let b = self.buf.as_ref().unwrap();
        // SAFETY: `b.ptr` points to mapped coherent host-visible memory of `b.size >= bytes`.
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), b.ptr, bytes as usize) };
        self.w = w;
        self.h = h;
        Ok(())
    }

    pub unsafe fn record(&self, cb: vk::CommandBuffer, idx: usize, dst: vk::Image, ext: vk::Extent2D, bl: &super::blend::Blend, pos: (u32, u32)) {
        let Some(b) = &self.buf else { return };
        if self.w == 0 || self.h == 0 || pos.0 >= ext.width || pos.1 >= ext.height {
            return;
        }
        unsafe { bl.record(cb, idx, dst, (ext.width, ext.height), b.addr, (pos.0, pos.1, self.w, self.h)) };
    }

    pub fn free(&mut self, dev: &ash::Device) {
        if let Some(b) = self.buf.take() {
            // SAFETY: caller ensures device/queue idle before dropping presenter buffers.
            unsafe {
                dev.destroy_buffer(b.buf, None);
                dev.free_memory(b.mem, None);
            }
        }
        self.w = 0;
        self.h = 0;
    }
}

#[cfg(windows)]
mod imp {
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
        fonts: Vec<((String, i32, bool), *mut c_void)>,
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
                        bi_compression: 0, // BI_RGB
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

        #[inline]
        fn slice_mut(&mut self) -> &mut [u32] {
            unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w as usize) * (self.h as usize)) }
        }

        pub fn clear(&mut self, argb: u32, alpha: u8) {
            let px = (argb & 0x00FF_FFFF) | 0xFF00_0000;
            self.slice_mut().fill(px);
            self.alphas.fill(alpha);
        }

        pub fn fill_rect_alpha(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32, alpha: u8) {
            let x0 = x0.min(self.w);
            let x1 = x1.min(self.w);
            let y0 = y0.min(self.h);
            let y1 = y1.min(self.h);
            if x0 >= x1 || y0 >= y1 {
                return;
            }
            let px = (argb & 0x00FF_FFFF) | 0xFF00_0000;
            let w = self.w as usize;
            let bits = unsafe { std::slice::from_raw_parts_mut(self.bits, w * (self.h as usize)) };
            for y in y0 as usize..y1 as usize {
                let row = y * w;
                bits[row + x0 as usize..row + x1 as usize].fill(px);
                self.alphas[row + x0 as usize..row + x1 as usize].fill(alpha);
            }
        }

        pub fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32) {
            self.fill_rect_alpha(x0, y0, x1, y1, argb, 255);
        }

        pub fn stroke_border(&mut self, thickness: u32, argb: u32) {
            let (w, h, t) = (self.w, self.h, thickness.max(1));
            self.fill_rect(0, 0, w, t, argb);
            self.fill_rect(0, h.saturating_sub(t), w, h, argb);
            self.fill_rect(0, 0, t, h, argb);
            self.fill_rect(w.saturating_sub(t), 0, w, h, argb);
        }

        pub fn top_gradient_bar(&mut self, bar_h: u32, left: u32, right: u32) {
            let (w, bh) = (self.w, bar_h.min(self.h));
            if w == 0 || bh == 0 {
                return;
            }
            let (lr, lg, lb) = (((left >> 16) & 0xFF) as f32, ((left >> 8) & 0xFF) as f32, (left & 0xFF) as f32);
            let (rr, rg, rb) = (((right >> 16) & 0xFF) as f32, ((right >> 8) & 0xFF) as f32, (right & 0xFF) as f32);
            let denom = (w - 1).max(1) as f32;
            let stride = self.w as usize;
            let bits = unsafe { std::slice::from_raw_parts_mut(self.bits, stride * (self.h as usize)) };
            for x in 0..w as usize {
                let t = x as f32 / denom;
                let r = (lr + (rr - lr) * t).round() as u32;
                let g = (lg + (rg - lg) * t).round() as u32;
                let b = (lb + (rb - lb) * t).round() as u32;
                let c = 0xFF00_0000 | (r << 16) | (g << 8) | b;
                for y in 0..bh as usize {
                    let i = y * stride + x;
                    bits[i] = c;
                    self.alphas[i] = 255;
                }
            }
        }

        fn font(&mut self, face: &str, height: i32, bold: bool) -> *mut c_void {
            let h = height.max(6);
            if let Some((_, f)) = self.fonts.iter().find(|((n, fh, b), _)| *fh == h && *b == bold && n == face) {
                return *f;
            }
            let wface: Vec<u16> = face.encode_utf16().chain([0]).collect();
            let weight = if bold { FW_BOLD } else { FW_NORMAL };
            // SAFETY: Win32 GDI font handle cached on Canvas and freed in Drop.
            let f = unsafe {
                CreateFontW(-h, 0, 0, 0, weight, 0, 0, 0, 1, 4, 0, ANTIALIASED_QUALITY, 0, wface.as_ptr())
            };
            self.fonts.push(((face.to_owned(), h, bold), f));
            f
        }

        pub fn measure(&mut self, text: &str, face: &str, height: i32, bold: bool) -> i32 {
            let f = self.font(face, height, bold);
            let wide: Vec<u16> = text.encode_utf16().collect();
            if wide.is_empty() {
                return 0;
            }
            let mut sz = GdiSize { cx: 0, cy: 0 };
            // SAFETY: valid DC and font handle.
            unsafe {
                let old = SelectObject(self.dc, f);
                GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut sz);
                SelectObject(self.dc, old);
            }
            sz.cx
        }

        fn draw_run(&mut self, x: i32, y: i32, wide: &[u16], font: *mut c_void, argb: u32) {
            // SAFETY: memory DC + DIB stay mapped; GdiFlush commits DIB writes before alpha lift.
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

        pub fn text(&mut self, x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let wide: Vec<u16> = s.encode_utf16().collect();
            if wide.is_empty() {
                return;
            }
            let f = self.font(face, height, bold);
            if shadow > 0 {
                self.draw_run(x + shadow, y + shadow, &wide, f, 0xFF050409);
            }
            self.draw_run(x, y, &wide, f, argb);
        }

        pub fn text_right(&mut self, right_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(right_x - w, y, s, face, height, bold, argb, shadow);
        }

        pub fn text_center(&mut self, center_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(center_x - w / 2, y, s, face, height, bold, argb, shadow);
        }

        /// Converts internal GDI BGRA + per-pixel alpha into premultiplied RGBA8 `u32` words.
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
    pub struct Canvas {
        w: u32,
        h: u32,
        px: Vec<u32>,
        alphas: Vec<u8>,
    }

    impl Canvas {
        pub fn new(w: u32, h: u32) -> Option<Self> {
            let w = w.max(1);
            let h = h.max(1);
            let n = (w as usize) * (h as usize);
            Some(Self { w, h, px: vec![0; n], alphas: vec![255; n] })
        }

        pub fn clear(&mut self, argb: u32, alpha: u8) {
            self.px.fill(argb);
            self.alphas.fill(alpha);
        }

        pub fn fill_rect_alpha(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32, alpha: u8) {
            for y in y0.min(self.h)..y1.min(self.h) {
                for x in x0.min(self.w)..x1.min(self.w) {
                    let i = (y * self.w + x) as usize;
                    self.px[i] = argb;
                    self.alphas[i] = alpha;
                }
            }
        }

        pub fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, argb: u32) {
            self.fill_rect_alpha(x0, y0, x1, y1, argb, 255);
        }

        pub fn stroke_border(&mut self, thickness: u32, argb: u32) {
            let (w, h, t) = (self.w, self.h, thickness.max(1));
            self.fill_rect(0, 0, w, t, argb);
            self.fill_rect(0, h.saturating_sub(t), w, h, argb);
            self.fill_rect(0, 0, t, h, argb);
            self.fill_rect(w.saturating_sub(t), 0, w, h, argb);
        }

        pub fn top_gradient_bar(&mut self, bar_h: u32, left: u32, right: u32) {
            let w = self.w.max(1);
            for x in 0..self.w {
                let t = x as f32 / (w - 1).max(1) as f32;
                let mix = |s: u32| -> u32 {
                    let a = ((left >> s) & 0xFF) as f32;
                    let b = ((right >> s) & 0xFF) as f32;
                    (a + (b - a) * t).round() as u32
                };
                let c = 0xFF00_0000 | (mix(16) << 16) | (mix(8) << 8) | mix(0);
                self.fill_rect(x, 0, x + 1, bar_h.min(self.h), c);
            }
        }

        pub fn measure(&mut self, text: &str, _face: &str, height: i32, _bold: bool) -> i32 {
            (text.chars().count() as i32) * ((height.max(8) * 6) / 10).max(5)
        }

        pub fn text(&mut self, _x: i32, _y: i32, _s: &str, _face: &str, _height: i32, _bold: bool, _argb: u32, _shadow: i32) {}

        pub fn text_right(&mut self, right_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(right_x - w, y, s, face, height, bold, argb, shadow);
        }

        pub fn text_center(&mut self, center_x: i32, y: i32, s: &str, face: &str, height: i32, bold: bool, argb: u32, shadow: i32) {
            let w = self.measure(s, face, height, bold);
            self.text(center_x - w / 2, y, s, face, height, bold, argb, shadow);
        }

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

pub use imp::Canvas;
