//! Render target and depth clears: the clear value per view format and clear rectangles, as
//! vkd3d-proton (the D3D12 path hands both to it: victory-gpu list.rs:1369-1470 `clear_rtv`,
//! `clear_dsv` call ClearRenderTargetView / ClearDepthStencilView with the title's rects).

use crate::{fmt, viewdesc};
use ash::vk;
use frame::backend::TargetRef;

/// Clear values for `ClearUnorderedAccessViewUint` and `ClearUnorderedAccessViewFloat`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum UavClear {
    Uint([u32; 4]),
    Float([f32; 4]),
}

/// 32-bit fill word for clearing a buffer UAV with `vkCmdFillBuffer`.
pub(crate) fn uav_buffer_word(desc: Option<&[u32; 10]>, clear: UavClear) -> u32 {
    match clear {
        UavClear::Float(v) => {
            if v == [0.0; 4] {
                0
            } else {
                v[0].to_bits()
            }
        }
        UavClear::Uint(v) => {
            if v == [0; 4] {
                return 0;
            }
            let fmt = desc.map_or(0, |d| d[0]);
            match fmt {
                60..=65 => (v[0] & 0xff) * 0x0101_0101,
                48..=52 => (v[0] & 0xff) | ((v[1] & 0xff) << 8) | (((v[0] & 0xff) | ((v[1] & 0xff) << 8)) << 16),
                27..=32 | 87..=93 => (v[0] & 0xff) | ((v[1] & 0xff) << 8) | ((v[2] & 0xff) << 16) | ((v[3] & 0xff) << 24),
                53..=59 => (v[0] & 0xffff) * 0x0001_0001,
                33..=38 => (v[0] & 0xffff) | ((v[1] & 0xffff) << 16),
                _ => v[0],
            }
        }
    }
}

/// Converts `ClearUnorderedAccessViewUint` values into a `vk::ClearColorValue` appropriate for `fmt`.
pub(crate) fn uav_uint_color_value(fmt: vk::Format, values: [u32; 4]) -> vk::ClearColorValue {
    use vk::Format as F;
    match fmt {
        F::R8_UINT
        | F::R8G8_UINT
        | F::R8G8B8A8_UINT
        | F::R16_UINT
        | F::R16G16_UINT
        | F::R16G16B16A16_UINT
        | F::R32_UINT
        | F::R32G32_UINT
        | F::R32G32B32_UINT
        | F::R32G32B32A32_UINT
        | F::A2B10G10R10_UINT_PACK32 => vk::ClearColorValue { uint32: values },
        F::R8_SINT
        | F::R8G8_SINT
        | F::R8G8B8A8_SINT
        | F::R16_SINT
        | F::R16G16_SINT
        | F::R16G16B16A16_SINT
        | F::R32_SINT
        | F::R32G32_SINT
        | F::R32G32B32_SINT
        | F::R32G32B32A32_SINT => vk::ClearColorValue { int32: values.map(|v| v as i32) },
        F::R8_UNORM | F::A8_UNORM_KHR | F::R8G8_UNORM | F::R8G8B8A8_UNORM | F::R8G8B8A8_SRGB | F::B8G8R8A8_UNORM | F::B8G8R8A8_SRGB => {
            vk::ClearColorValue { float32: values.map(|v| (v & 0xff) as f32 / 255.0) }
        }
        F::R16_UNORM | F::R16G16_UNORM | F::R16G16B16A16_UNORM => {
            vk::ClearColorValue { float32: values.map(|v| (v & 0xffff) as f32 / 65535.0) }
        }
        F::A2B10G10R10_UNORM_PACK32 => vk::ClearColorValue {
            float32: [
                (values[0] & 0x3ff) as f32 / 1023.0,
                (values[1] & 0x3ff) as f32 / 1023.0,
                (values[2] & 0x3ff) as f32 / 1023.0,
                (values[3] & 0x3) as f32 / 3.0,
            ],
        },
        F::R8_SNORM | F::R8G8_SNORM | F::R8G8B8A8_SNORM => {
            vk::ClearColorValue { float32: values.map(|v| ((v as i8) as f32 / 127.0).clamp(-1.0, 1.0)) }
        }
        F::R16_SNORM | F::R16G16_SNORM | F::R16G16B16A16_SNORM => {
            vk::ClearColorValue { float32: values.map(|v| ((v as i16) as f32 / 32767.0).clamp(-1.0, 1.0)) }
        }
        _ => {
            if values == [0; 4] {
                vk::ClearColorValue { float32: [0.0; 4] }
            } else {
                vk::ClearColorValue { float32: values.map(f32::from_bits) }
            }
        }
    }
}

/// What vkd3d-proton makes of the four floats ClearRenderTargetView takes, for a view of format
/// `fmt` (command.c:15856 `d3d12_command_list_ClearRenderTargetView`): integer formats get the
/// values converted and clamped to the channel's range (NaN and below 0 -> 0; `clamp_float_to_uint32`,
/// `clamp_float_to_sint32`), half floats are clamped to the largest finite value, unorm/snorm get NaN
/// as 0 (`copy_and_clamp_clear_color`). Passing the float bits to an integer image cleared R8_UINT to
/// 0 for 1.0 and to 255 for 0.5 (parity.md rank 9).
pub(crate) fn color_value(fmt: vk::Format, c: [f32; 4]) -> vk::ClearColorValue {
    use vk::Format as F;
    let uint_max = match fmt {
        F::R8_UINT | F::R8G8_UINT | F::R8G8B8A8_UINT => Some(u32::from(u8::MAX)),
        F::R16_UINT | F::R16G16_UINT | F::R16G16B16A16_UINT => Some(u32::from(u16::MAX)),
        F::R32_UINT | F::R32G32_UINT | F::R32G32B32_UINT | F::R32G32B32A32_UINT | F::A2B10G10R10_UINT_PACK32 => Some(u32::MAX),
        _ => None,
    };
    if let Some(max) = uint_max {
        return vk::ClearColorValue { uint32: c.map(|v| to_uint(v, max)) };
    }
    let sint = match fmt {
        F::R8_SINT | F::R8G8_SINT | F::R8G8B8A8_SINT => Some((i32::from(i8::MIN), i32::from(i8::MAX))),
        F::R16_SINT | F::R16G16_SINT | F::R16G16B16A16_SINT => Some((i32::from(i16::MIN), i32::from(i16::MAX))),
        F::R32_SINT | F::R32G32_SINT | F::R32G32B32_SINT | F::R32G32B32A32_SINT => Some((i32::MIN, i32::MAX)),
        _ => None,
    };
    if let Some((min, max)) = sint {
        return vk::ClearColorValue { int32: c.map(|v| to_sint(v, min, max)) };
    }
    let float32 = match fmt {
        F::R16_SFLOAT | F::R16G16_SFLOAT | F::R16G16B16_SFLOAT | F::R16G16B16A16_SFLOAT => c.map(|v| narrow(v, 65504.0, false, false)),
        F::B10G11R11_UFLOAT_PACK32 => [narrow(c[0], 65024.0, true, false), narrow(c[1], 65024.0, true, false), narrow(c[2], 64512.0, true, false), 0.0],
        F::E5B9G9R9_UFLOAT_PACK32 => [narrow(c[0], 511.0 * 128.0, true, true), narrow(c[1], 511.0 * 128.0, true, true), narrow(c[2], 511.0 * 128.0, true, true), 0.0],
        F::R8_UNORM | F::A8_UNORM_KHR | F::R8G8_UNORM | F::R8G8B8A8_UNORM | F::R8G8B8A8_SRGB | F::B8G8R8A8_UNORM | F::B8G8R8A8_SRGB | F::R16_UNORM | F::R16G16_UNORM | F::R16G16B16A16_UNORM | F::R8_SNORM | F::R8G8_SNORM | F::R8G8B8A8_SNORM | F::R16_SNORM | F::R16G16_SNORM | F::R16G16B16A16_SNORM => {
            c.map(|v| if v.is_nan() { 0.0 } else { v })
        }
        _ => c,
    };
    vk::ClearColorValue { float32 }
}

/// command.c:15756 `clamp_float_to_uint32`.
fn to_uint(v: f32, max: u32) -> u32 {
    let v = if v >= 0.0 { v } else { 0.0 };
    if v >= max as f32 { max } else { v as u32 }
}

/// command.c:15769 `clamp_float_to_sint32`.
fn to_sint(v: f32, min: i32, max: i32) -> i32 {
    let v = if v.is_nan() { 0.0 } else { v };
    if v >= max as f32 {
        max
    } else if v <= min as f32 {
        min
    } else {
        v as i32
    }
}

/// command.c `clamp_float_to_narrow_float`.
fn narrow(v: f32, max: f32, ufloat: bool, flush: bool) -> f32 {
    if ufloat && v < 0.0 {
        return 0.0;
    }
    if v.is_nan() {
        return if flush { 0.0 } else { v };
    }
    if v.is_infinite() {
        return if flush { max } else { v };
    }
    let v = v.min(max);
    if ufloat { v } else { v.max(-max) }
}

/// The title's clear rectangles clipped to the subresource (`vk_rect_from_d3d12`, command.c:3510;
/// empty ones dropped). None when there are none or one covers it all (a whole clear,
/// `d3d12_rect_fully_covers_region`, command.c:15652).
pub(crate) fn clip(rects: &[frame::d3d::Rect], extent: vk::Extent2D) -> Option<Vec<vk::Rect2D>> {
    let (w, h) = (extent.width as i32, extent.height as i32);
    if rects.is_empty() || rects.iter().any(|r| r.left <= 0 && r.top <= 0 && r.right >= w && r.bottom >= h) {
        return None;
    }
    Some(
        rects
            .iter()
            .filter_map(|r| {
                let (l, t, rr, b) = (r.left.max(0), r.top.max(0), r.right.min(w), r.bottom.min(h));
                (l < rr && t < b).then(|| vk::Rect2D { offset: vk::Offset2D { x: l, y: t }, extent: vk::Extent2D { width: (rr - l) as u32, height: (b - t) as u32 } })
            })
            .collect(),
    )
}

impl crate::VulkanBackend {
    /// ClearRenderTargetView.
    pub(crate) fn clear_color(&mut self, t: TargetRef, color: [f32; 4], rects: &[frame::d3d::Rect]) {
        let Some(cb) = self.cb else { return };
        self.clear_att = Some(t.resource);
        let cb = self.pre_op(cb, "op: clear");
        if !self.touched.contains(&t.resource) {
            self.touched.push(t.resource);
        }
        let Some(img) = self.images.get(&t.resource) else {
            self.fail("clear of a target without image", || format!("{:#x}", t.resource));
            return;
        };
        let (image, dim) = (img.image, img.desc.dimension);
        // The view's subresources only, as ClearRenderTargetView clears them (3D: the image's
        // own layer count is 1, so the whole mip); the value as the view's format takes it.
        let sub = self.target_sub(&t);
        let (mip, layer, layers) = match sub {
            Ok((_, _, m, l, n, ..)) if dim != 4 => (m, l, n),
            Ok((_, _, m, ..)) => (m, 0, 1),
            Err(_) => (0, 0, 1),
        };
        let view_fmt = sub.as_ref().map_or(vk::Format::UNDEFINED, |s| s.1);
        // The value as vkd3d-proton converts it for the view's format. `clear_convert` off
        // (VKB_CLEAR_CONVERT=0) passes the float bits as before, for A/B runs.
        let c = if self.clear_convert { color_value(view_fmt, color) } else { vk::ClearColorValue { float32: color } };
        if let Some(r) = sub.as_ref().ok().and_then(|s| clip(rects, s.5)) {
            if self.clear_rects(cb, &t, vk::ImageAspectFlags::COLOR, vk::ClearValue { color: c }, &r, false) {
                self.dirty = true;
                self.sync_op(|| format!("clear rtv rects {:#x}", t.resource));
                return;
            }
        }
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).base_mip_level(mip).level_count(1).base_array_layer(layer).layer_count(layers);
        unsafe { self.vk.cmd_clear_color_image(cb, image, vk::ImageLayout::GENERAL, &c, &[range]) };
        self.dirty = true;
        self.sync_op(|| format!("clear rtv {:#x}", t.resource));
    }
    /// ClearDepthStencilView (flags: 1 depth, 2 stencil).
    pub(crate) fn clear_depth(&mut self, t: TargetRef, flags: u32, depth: f32, stencil: u8, rects: &[frame::d3d::Rect]) {
        self.depth_written(t.resource, [flags & 1 != 0, flags & 2 != 0]);
        let Some(cb) = self.cb else { return };
        self.clear_att = Some(t.resource);
        let cb = self.pre_op(cb, "op: clear");
        if !self.touched.contains(&t.resource) {
            self.touched.push(t.resource);
        }
        let Some(img) = self.images.get(&t.resource) else {
            self.fail("clear of a target without image", || format!("{:#x}", t.resource));
            return;
        };
        let (image, stencil_fmt) = (img.image, fmt::has_stencil(img.fmt));
        let mut aspect = vk::ImageAspectFlags::empty();
        if flags & 1 != 0 {
            aspect |= vk::ImageAspectFlags::DEPTH;
        }
        if flags & 2 != 0 && stencil_fmt {
            aspect |= vk::ImageAspectFlags::STENCIL;
        }
        let sub = self.target_sub(&t);
        let (mip, layer, layers) = sub.as_ref().map_or((0, 0, 1), |&(_, _, m, l, n, ..)| (m, l, n));
        let c = vk::ClearDepthStencilValue { depth, stencil: u32::from(stencil) };
        if let Some(r) = sub.as_ref().ok().and_then(|s| clip(rects, s.5)) {
            if self.clear_rects(cb, &t, aspect, vk::ClearValue { depth_stencil: c }, &r, stencil_fmt) {
                self.dirty = true;
                self.sync_op(|| format!("clear dsv rects {:#x}", t.resource));
                return;
            }
        }
        let range = vk::ImageSubresourceRange::default().aspect_mask(aspect).base_mip_level(mip).level_count(1).base_array_layer(layer).layer_count(layers);
        unsafe { self.vk.cmd_clear_depth_stencil_image(cb, image, vk::ImageLayout::GENERAL, &c, &[range]) };
        self.dirty = true;
        self.sync_op(|| format!("clear dsv {:#x}", t.resource));
    }

    /// Clears `rects` of target `t` (its view's subresource, every layer of it) with
    /// vkCmdClearAttachments in a render pass of its own, as vkd3d-proton's clears of part of an
    /// image (`d3d12_command_list_clear_attachment_inline`, command.c:3606). Whether it could.
    pub(crate) fn clear_rects(&mut self, cb: vk::CommandBuffer, t: &frame::backend::TargetRef, aspect: vk::ImageAspectFlags, value: vk::ClearValue, rects: &[vk::Rect2D], stencil_too: bool) -> bool {
        let (view, ext, layers) = match self.attach_view(t) {
            Ok(v) => v,
            Err(e) => {
                self.fail("clear rects: no attachment view (whole clear instead)", || e);
                return false;
            }
        };
        if rects.is_empty() {
            self.fail("clear rects: all outside the subresource (nothing cleared)", || format!("{:#x}", t.resource));
            return true;
        }
        self.note("clear rects: part of a target cleared (vkCmdClearAttachments)", || format!("{:#x} {} rects, first {:?}, extent {}x{}", t.resource, rects.len(), rects[0], ext.width, ext.height));
        let layers = if layers == u32::MAX { 1 } else { layers.max(1) };
        self.end_pass(cb);
        let att = vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::GENERAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE);
        let colors = [att];
        let mut ri = vk::RenderingInfo::default().render_area(vk::Rect2D { offset: vk::Offset2D::default(), extent: ext }).layer_count(layers);
        if aspect.contains(vk::ImageAspectFlags::COLOR) {
            ri = ri.color_attachments(&colors);
        } else {
            ri = ri.depth_attachment(&colors[0]);
            if stencil_too {
                ri = ri.stencil_attachment(&colors[0]);
            }
        }
        let clear = [vk::ClearAttachment { aspect_mask: aspect, color_attachment: 0, clear_value: value }];
        let cr: Vec<vk::ClearRect> = rects.iter().map(|&rect| vk::ClearRect { rect, base_array_layer: 0, layer_count: layers }).collect();
        unsafe {
            self.vk.cmd_begin_rendering(cb, &ri);
            self.vk.cmd_clear_attachments(cb, &clear, &cr);
            self.vk.cmd_end_rendering(cb);
        }
        true
    }

    /// `ClearUnorderedAccessViewUint` / `ClearUnorderedAccessViewFloat`.
    pub(crate) fn clear_uav(&mut self, resource: frame::backend::Id, desc: Option<[u32; 10]>, clear: UavClear, rects: &[frame::d3d::Rect]) {
        let Some(cb) = self.cb else { return };
        if resource == 0 {
            self.note("clear uav of null resource (skipped)", || String::new());
            return;
        }
        if let Some(&(base, rsize)) = self.buffers.get(&resource) {
            let (start, byte_len) = match desc {
                Some(d) if d[1] == 1 => {
                    let (first, num, stride, raw) = viewdesc::buffer(false, &d);
                    let elem = if raw || d[0] == 39 {
                        4
                    } else if stride != 0 {
                        u64::from(stride)
                    } else {
                        u64::from(fmt::dxgi(d[0], false).map_or(4, |f| f.1))
                    };
                    let off = first.saturating_mul(elem);
                    let start = base.saturating_add(off);
                    let avail = rsize.saturating_sub(off);
                    let len = if num != 0 { num.saturating_mul(elem).min(avail) } else { avail };
                    (start, len)
                }
                _ => (base, rsize),
            };
            let word = uav_buffer_word(desc.as_ref(), clear);
            let mut addr = start;
            let mut rem = byte_len & !3;
            if rem == 0 {
                return;
            }
            if !addr.is_multiple_of(4) {
                self.note("clear uav buffer not 4-byte aligned (skipped)", || format!("{resource:#x} at {addr:#x}"));
                return;
            }
            let cb = self.pre_op(cb, "op: clear uav");
            while rem > 0 {
                let Some(loc) = self.tm.as_ref().and_then(|t| t.locate(addr)) else {
                    self.note("clear uav buffer over uncommitted memory", || format!("{resource:#x} at {addr:#x}"));
                    break;
                };
                let n = rem.min(loc.remaining) & !3;
                if n == 0 {
                    break;
                }
                unsafe { self.vk.cmd_fill_buffer(cb, loc.buffer, loc.offset, n, word) };
                addr += n;
                rem -= n;
            }
            self.dirty = true;
            self.sync_op(|| format!("clear uav buf {resource:#x} {start:#x}+{byte_len:#x}"));
            return;
        }

        if !self.images.contains_key(&resource) && self.lazy.contains_key(&resource) {
            let _ = self.ensure_image_or(resource, true);
        }
        let Some((image, img_fmt, img_desc_fmt, dim, img_mips, img_layers, is_depth, width, height)) =
            self.images.get(&resource).map(|img| (img.image, img.fmt, img.desc.format, img.desc.dimension, img.mips, img.layers, img.depth, img.desc.width, img.desc.height))
        else {
            self.note("clear uav of unknown resource (skipped)", || format!("{resource:#x}"));
            return;
        };
        if is_depth {
            self.note("clear uav of depth texture (skipped)", || format!("{resource:#x}"));
            return;
        }
        let default_layers = if dim == 4 { 1 } else { img_layers.max(1) };
        let (mip, layer, layers) = match desc.and_then(|d| viewdesc::range(false, &d, img_mips, img_layers)) {
            Some((_, m, _, l, n)) => {
                let m = m.min(img_mips.saturating_sub(1));
                let total = if dim == 4 { 1 } else { img_layers.max(1) };
                let l = l.min(total - 1);
                let n = if n == 0 || n == u32::MAX { total - l } else { n.min(total - l) }.max(1);
                (m, l, n)
            }
            None => (0, 0, default_layers),
        };
        let view_fmt = desc.map_or(img_fmt, |d| fmt::view_format_for(d[0], img_desc_fmt, img_fmt));
        let c = match clear {
            UavClear::Float(v) => {
                if self.clear_convert {
                    color_value(view_fmt, v)
                } else {
                    vk::ClearColorValue { float32: v }
                }
            }
            UavClear::Uint(v) => uav_uint_color_value(view_fmt, v),
        };
        self.clear_att = Some(resource);
        let cb = self.pre_op(cb, "op: clear uav");
        if !self.touched.contains(&resource) {
            self.touched.push(resource);
        }
        let ext = vk::Extent2D { width: ((width as u32) >> mip).max(1), height: (height >> mip).max(1) };
        if let Some(r) = clip(rects, ext) {
            let color_att_ok = unsafe { self.d.instance.get_physical_device_format_properties(self.d.phys, img_fmt) }
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT);
            if color_att_ok && mip == 0 && layer == 0 && layers == 1 {
                let t = TargetRef { handle: 0, resource, desc: None, depth: false };
                if self.clear_rects(cb, &t, vk::ImageAspectFlags::COLOR, vk::ClearValue { color: c }, &r, false) {
                    self.dirty = true;
                    self.sync_op(|| format!("clear uav rects {resource:#x}"));
                    return;
                }
            }
            self.note("clear uav partial rects: clearing whole subresource", || format!("{resource:#x} {img_fmt:?} mip {mip}"));
        }
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(mip)
            .level_count(1)
            .base_array_layer(layer)
            .layer_count(layers);
        unsafe { self.vk.cmd_clear_color_image(cb, image, vk::ImageLayout::GENERAL, &c, &[range]) };
        self.dirty = true;
        self.sync_op(|| format!("clear uav img {resource:#x}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frame::d3d::Rect;

    #[test]
    fn integer_targets_get_converted_values() {
        let v = color_value(vk::Format::R8_UINT, [1.0, 0.5, 300.0, f32::NAN]);
        assert_eq!(unsafe { v.uint32 }, [1, 0, 255, 0]);
        let v = color_value(vk::Format::R32_UINT, [4_000_000_000.0, -1.0, 7.9, 1e20]);
        assert_eq!(unsafe { v.uint32 }, [4_000_000_000, 0, 7, u32::MAX]);
        let v = color_value(vk::Format::R16G16_SINT, [-40000.0, 40000.0, -3.7, f32::NAN]);
        assert_eq!(unsafe { v.int32 }, [-32768, 32767, -3, 0]);
    }

    #[test]
    fn float_targets_are_clamped_as_vkd3d_does() {
        let v = color_value(vk::Format::R16G16B16A16_SFLOAT, [1e6, -1e6, 0.25, f32::INFINITY]);
        assert_eq!(unsafe { v.float32 }, [65504.0, -65504.0, 0.25, f32::INFINITY]);
        let v = color_value(vk::Format::B10G11R11_UFLOAT_PACK32, [-1.0, 1e6, 1e6, 1.0]);
        assert_eq!(unsafe { v.float32 }, [0.0, 65024.0, 64512.0, 0.0]);
        let v = color_value(vk::Format::R8G8B8A8_UNORM, [f32::NAN, 0.5, 2.0, 1.0]);
        assert_eq!(unsafe { v.float32 }, [0.0, 0.5, 2.0, 1.0]);
        let v = color_value(vk::Format::R32_SFLOAT, [3.5, 0.0, 0.0, 1.0]);
        assert_eq!(unsafe { v.float32 }, [3.5, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn rects_are_clipped_and_a_full_one_clears_all() {
        let ext = vk::Extent2D { width: 100, height: 50 };
        assert!(clip(&[], ext).is_none());
        assert!(clip(&[Rect { left: -5, top: 0, right: 200, bottom: 50 }], ext).is_none());
        let r = clip(&[Rect { left: 10, top: -3, right: 120, bottom: 20 }, Rect { left: 30, top: 30, right: 30, bottom: 40 }], ext).unwrap();
        assert_eq!(r, vec![vk::Rect2D { offset: vk::Offset2D { x: 10, y: 0 }, extent: vk::Extent2D { width: 90, height: 20 } }]);
    }

    #[test]
    fn uav_buffer_word_packs_zeros_and_typed_widths() {
        assert_eq!(uav_buffer_word(None, UavClear::Uint([0; 4])), 0);
        assert_eq!(uav_buffer_word(None, UavClear::Float([0.0; 4])), 0);
        assert_eq!(uav_buffer_word(None, UavClear::Float([1.0, 0.0, 0.0, 0.0])), 1.0f32.to_bits());
        let mut d = [0u32; 10];
        d[0] = 62; // R8_UINT
        assert_eq!(uav_buffer_word(Some(&d), UavClear::Uint([0x12, 0, 0, 0])), 0x1212_1212);
        d[0] = 30; // R8G8B8A8_UINT
        assert_eq!(uav_buffer_word(Some(&d), UavClear::Uint([1, 2, 3, 4])), 0x0403_0201);
        d[0] = 57; // R16_UINT
        assert_eq!(uav_buffer_word(Some(&d), UavClear::Uint([0xabcd, 0, 0, 0])), 0xabcd_abcd);
        d[0] = 42; // R32_UINT
        assert_eq!(uav_buffer_word(Some(&d), UavClear::Uint([0xdead_beef, 1, 2, 3])), 0xdead_beef);
    }

    #[test]
    fn uav_uint_color_value_matches_format_semantics() {
        let u = uav_uint_color_value(vk::Format::R32_UINT, [7, 0, 0, 0]);
        assert_eq!(unsafe { u.uint32 }, [7, 0, 0, 0]);
        let u8n = uav_uint_color_value(vk::Format::R8G8B8A8_UNORM, [255, 0, 255, 0]);
        assert_eq!(unsafe { u8n.float32 }, [1.0, 0.0, 1.0, 0.0]);
        let fz = uav_uint_color_value(vk::Format::R16G16B16A16_SFLOAT, [0, 0, 0, 0]);
        assert_eq!(unsafe { fz.float32 }, [0.0, 0.0, 0.0, 0.0]);
    }
}
