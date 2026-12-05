//! Vulkan Streamline DLSS Super Resolution evaluator (`ExternalUpscale` -> `slEvaluateFeature`),
//! with safe cached `vk::ImageView` management and bilinear blit fallback when unavailable.

pub mod abi;
pub mod plan;

use crate::dev::Dev;
use ash::vk::{self, Handle};
use plan::{CameraInput, Mode};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

static ACTIVE_LABEL_CODE: AtomicU8 = AtomicU8::new(0);

/// Active DLSS status label displayed in F3 Stats Panel (`PART_PICTURE`).
pub fn active_label() -> Option<&'static str> {
    match ACTIVE_LABEL_CODE.load(Relaxed) {
        1 => Some("DLSS DLAA"),
        2 => Some("DLSS QUALITY"),
        3 => Some("DLSS BALANCED"),
        4 => Some("DLSS PERF"),
        5 => Some("DLSS ULTRA PERF"),
        6 => Some("BILINEAR FALLBACK"),
        _ => None,
    }
}

pub struct VkTextureInput {
    pub image: vk::Image,
    pub mem: vk::DeviceMemory,
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub layers: u32,
    pub aspect: vk::ImageAspectFlags,
}

struct Fns {
    set_tag: abi::SlSetTagForFrame,
    set_constants: abi::SlSetConstants,
    evaluate: abi::SlEvaluateFeature,
    free_resources: abi::SlFreeResources,
    new_token: abi::SlGetNewFrameToken,
    dlss_set_options: abi::SlDlssSetOptions,
}

pub struct VkDlss {
    fns: Option<Fns>,
    views: HashMap<(u64, u32, u32), vk::ImageView>,
    frame_counter: u32,
    last_mode: Option<(u64, u32, [u32; 2])>,
    warned_fail: bool,
}

impl VkDlss {
    pub fn new() -> Self {
        let fns = Self::load_fns();
        Self {
            fns,
            views: HashMap::new(),
            frame_counter: 1,
            last_mode: None,
            warned_fail: false,
        }
    }

    fn load_fns() -> Option<Fns> {
        let h = umem::streamline::raw_handles()?;
        let get = |name: &std::ffi::CStr| -> Option<*const c_void> {
            let p = (h.get_proc)(h.module, name);
            (!p.is_null()).then_some(p)
        };
        unsafe {
            let set_tag: abi::SlSetTagForFrame = std::mem::transmute(get(c"slSetTagForFrame")?);
            let set_constants: abi::SlSetConstants = std::mem::transmute(get(c"slSetConstants")?);
            let evaluate: abi::SlEvaluateFeature = std::mem::transmute(get(c"slEvaluateFeature")?);
            let free_resources: abi::SlFreeResources = std::mem::transmute(get(c"slFreeResources")?);
            let new_token: abi::SlGetNewFrameToken = std::mem::transmute(get(c"slGetNewFrameToken")?);
            let get_feat: abi::SlGetFeatureFunction = std::mem::transmute(get(c"slGetFeatureFunction")?);
            let mut opt_ptr: *mut c_void = std::ptr::null_mut();
            let rc = get_feat(abi::FEATURE_DLSS, c"slDLSSSetOptions".as_ptr(), &mut opt_ptr);
            if rc != 0 || opt_ptr.is_null() {
                eprintln!("vkback streamline: slGetFeatureFunction(DLSS, slDLSSSetOptions) failed rc={rc}; using bilinear fallback");
                return None;
            }
            let dlss_set_options: abi::SlDlssSetOptions = std::mem::transmute(opt_ptr);
            Some(Fns { set_tag, set_constants, evaluate, free_resources, new_token, dlss_set_options })
        }
    }

    fn view_for(&mut self, d: &Dev, t: &VkTextureInput) -> Option<vk::ImageView> {
        let key = (t.image.as_raw(), t.format.as_raw() as u32, t.aspect.as_raw());
        if let Some(&v) = self.views.get(&key) {
            return Some(v);
        }
        let info = vk::ImageViewCreateInfo::default()
            .image(t.image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(t.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: t.aspect,
                base_mip_level: 0,
                level_count: t.mips.max(1),
                base_array_layer: 0,
                layer_count: t.layers.max(1),
            });
        let v = unsafe { d.dev.create_image_view(&info, None) }.ok()?;
        self.views.insert(key, v);
        Some(v)
    }

    pub fn free(&mut self, dev: &ash::Device) {
        if let Some(f) = &self.fns {
            let vp = abi::ViewportHandle::new(1);
            unsafe { (f.free_resources)(abi::FEATURE_DLSS, &vp) };
        }
        for (_, v) in self.views.drain() {
            unsafe { dev.destroy_image_view(v, None) };
        }
        ACTIVE_LABEL_CODE.store(0, Relaxed);
    }

    pub fn destroy_context(&mut self, _context: u64) {
        if let Some(f) = &self.fns {
            let vp = abi::ViewportHandle::new(1);
            unsafe { (f.free_resources)(abi::FEATURE_DLSS, &vp) };
        }
        self.last_mode = None;
    }

    pub fn is_ready(&self) -> bool {
        self.fns.is_some()
    }

    fn warn_once(&mut self, msg: &str) {
        if !self.warned_fail {
            self.warned_fail = true;
            eprintln!("vkback streamline: {msg}; falling back to bilinear scale");
        }
    }

    /// Evaluates NVIDIA DLSS SR via Streamline Vulkan, falling back cleanly to `vkCmdBlitImage` linear.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn evaluate(
        &mut self,
        d: &Dev,
        vk: &crate::tape::Tape,
        cb: vk::CommandBuffer,
        context: u64,
        color: &VkTextureInput,
        depth: Option<&VkTextureInput>,
        mvec: Option<&VkTextureInput>,
        exposure: Option<&VkTextureInput>,
        reactive: Option<&VkTextureInput>,
        output: &VkTextureInput,
        cam: &CameraInput,
        sharpness: f32,
        pre_exposure: f32,
    ) {
        let mode = Mode::from_name(&std::env::var("VICTORY_DLSS_MODE").unwrap_or_default())
            .or_else(|| Mode::of_size(cam.render, cam.output))
            .unwrap_or(Mode::Quality);

        let evaluated = self.try_dlss(d, cb, context, color, depth, mvec, exposure, reactive, output, cam, mode, sharpness, pre_exposure);
        if evaluated {
            ACTIVE_LABEL_CODE.store(match mode {
                Mode::Dlaa => 1,
                Mode::Quality => 2,
                Mode::Balanced => 3,
                Mode::Performance => 4,
                Mode::UltraPerformance => 5,
            }, Relaxed);
            return;
        }
        ACTIVE_LABEL_CODE.store(6, Relaxed);
        unsafe { Self::blit_fallback(d, vk, cb, color, output, cam) };
    }

    #[allow(clippy::too_many_arguments)]
    fn try_dlss(
        &mut self,
        d: &Dev,
        cb: vk::CommandBuffer,
        context: u64,
        color: &VkTextureInput,
        depth: Option<&VkTextureInput>,
        mvec: Option<&VkTextureInput>,
        exposure: Option<&VkTextureInput>,
        reactive: Option<&VkTextureInput>,
        output: &VkTextureInput,
        cam: &CameraInput,
        mode: Mode,
        sharpness: f32,
        pre_exposure: f32,
    ) -> bool {
        if self.fns.is_none() || depth.is_none() || mvec.is_none() || crate::tape::is_virtual(cb) {
            return false;
        }
        let color_view = match self.view_for(d, color) { Some(v) => v, None => return false };
        let output_view = match self.view_for(d, output) { Some(v) => v, None => return false };
        let depth_t = depth.unwrap();
        let depth_view = match self.view_for(d, depth_t) { Some(v) => v, None => return false };
        let mvec_t = mvec.unwrap();
        let mvec_view = match self.view_for(d, mvec_t) { Some(v) => v, None => return false };
        let exp_view = exposure.and_then(|e| self.view_for(d, e));
        let react_view = reactive.and_then(|r| self.view_for(d, r));

        let to_sl_res = |t: &VkTextureInput, v: vk::ImageView| -> abi::Resource {
            abi::Resource::vk_tex2d(
                t.image.as_raw() as *mut c_void,
                t.mem.as_raw() as *mut c_void,
                v.as_raw() as *mut c_void,
                vk::ImageLayout::GENERAL.as_raw() as u32,
                t.width,
                t.height,
                t.format.as_raw() as u32,
                t.mips,
                t.layers,
                (vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::COLOR_ATTACHMENT).as_raw(),
            )
        };

        let mut r_col = to_sl_res(color, color_view);
        let mut r_dep = to_sl_res(depth_t, depth_view);
        let mut r_mv = to_sl_res(mvec_t, mvec_view);
        let mut r_out = to_sl_res(output, output_view);
        let mut r_exp = exposure.zip(exp_view).map(|(t, v)| to_sl_res(t, v));
        let mut r_rea = reactive.zip(react_view).map(|(t, v)| to_sl_res(t, v));

        let mut tags = vec![
            abi::ResourceTag::new(&mut r_col, abi::BUFFER_SCALING_INPUT_COLOR, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized(cam.render)),
            abi::ResourceTag::new(&mut r_dep, abi::BUFFER_DEPTH, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized(cam.render)),
            abi::ResourceTag::new(&mut r_mv, abi::BUFFER_MOTION_VECTORS, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized(cam.render)),
            abi::ResourceTag::new(&mut r_out, abi::BUFFER_SCALING_OUTPUT_COLOR, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized(cam.output)),
        ];
        if let Some(re) = &mut r_exp {
            tags.push(abi::ResourceTag::new(re, abi::BUFFER_EXPOSURE, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized([1, 1])));
        }
        if let Some(rr) = &mut r_rea {
            tags.push(abi::ResourceTag::new(rr, abi::BUFFER_BIAS_CURRENT_COLOR_HINT, abi::VALID_UNTIL_EVALUATE, abi::Extent::sized(cam.render)));
        }

        let vp = abi::ViewportHandle::new(1);
        let sl_mode = mode.sl_mode();
        if self.last_mode != Some((context, sl_mode, cam.output)) {
            let mut opts = abi::DlssOptions::new(sl_mode, cam.output, plan::preset_from_env());
            opts.sharpness = sharpness;
            opts.pre_exposure = if pre_exposure > 0.0 { pre_exposure } else { 1.0 };
            opts.use_auto_exposure = abi::boolean(exposure.is_none());
            let dlss_set_options = self.fns.as_ref().unwrap().dlss_set_options;
            let rc = unsafe { dlss_set_options(&vp, &opts) };
            if rc != 0 {
                self.warn_once(&format!("slDLSSSetOptions returned {rc}"));
                return false;
            }
            self.last_mode = Some((context, sl_mode, cam.output));
        }

        self.frame_counter = self.frame_counter.wrapping_add(1).max(1);
        let idx = self.frame_counter;
        let mut token: *mut abi::FrameToken = std::ptr::null_mut();
        let (new_token, set_constants, set_tag, evaluate) = {
            let f = self.fns.as_ref().unwrap();
            (f.new_token, f.set_constants, f.set_tag, f.evaluate)
        };
        let rc_tok = unsafe { new_token(&mut token, &idx) };
        if rc_tok != 0 || token.is_null() {
            self.warn_once(&format!("slGetNewFrameToken returned {rc_tok}"));
            return false;
        }
        let consts = plan::build_constants(cam);
        let rc_c = unsafe { set_constants(&consts, token, &vp) };
        if rc_c != 0 {
            self.warn_once(&format!("slSetConstants returned {rc_c}"));
            return false;
        }
        let cmd = cb.as_raw() as *mut c_void;
        let rc_t = unsafe { set_tag(token, &vp, tags.as_ptr(), tags.len() as u32, cmd) };
        if rc_t != 0 {
            self.warn_once(&format!("slSetTagForFrame returned {rc_t}"));
            return false;
        }
        let inputs: [*const abi::BaseStructure; 1] = [(&vp.base) as *const abi::BaseStructure];
        let rc = unsafe { evaluate(abi::FEATURE_DLSS, token, inputs.as_ptr(), 1, cmd) };
        if rc != 0 {
            self.warn_once(&format!("slEvaluateFeature(DLSS) returned {rc}"));
        }
        rc == 0
    }

    unsafe fn blit_fallback(d: &Dev, vk: &crate::tape::Tape, cb: vk::CommandBuffer, color: &VkTextureInput, output: &VkTextureInput, cam: &CameraInput) {
        if color.aspect != vk::ImageAspectFlags::COLOR || output.aspect != vk::ImageAspectFlags::COLOR || color.width == 0 || color.height == 0 || output.width == 0 || output.height == 0 {
            return;
        }
        let src_props = unsafe { d.instance.get_physical_device_format_properties(d.phys, color.format) };
        let dst_props = unsafe { d.instance.get_physical_device_format_properties(d.phys, output.format) };
        if !src_props.optimal_tiling_features.contains(vk::FormatFeatureFlags::BLIT_SRC)
            || !dst_props.optimal_tiling_features.contains(vk::FormatFeatureFlags::BLIT_DST)
        {
            return;
        }
        let range = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let b_in = [
            vk::ImageMemoryBarrier::default().src_access_mask(vk::AccessFlags::MEMORY_WRITE).dst_access_mask(vk::AccessFlags::TRANSFER_READ).old_layout(vk::ImageLayout::GENERAL).new_layout(vk::ImageLayout::GENERAL).image(color.image).subresource_range(range),
            vk::ImageMemoryBarrier::default().src_access_mask(vk::AccessFlags::MEMORY_WRITE).dst_access_mask(vk::AccessFlags::TRANSFER_WRITE).old_layout(vk::ImageLayout::GENERAL).new_layout(vk::ImageLayout::GENERAL).image(output.image).subresource_range(range),
        ];
        unsafe { vk.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &b_in) };
        let layer = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
        let blit = vk::ImageBlit {
            src_subresource: layer,
            src_offsets: [vk::Offset3D::default(), vk::Offset3D { x: cam.render[0].min(color.width).max(1) as i32, y: cam.render[1].min(color.height).max(1) as i32, z: 1 }],
            dst_subresource: layer,
            dst_offsets: [vk::Offset3D::default(), vk::Offset3D { x: cam.output[0].min(output.width).max(1) as i32, y: cam.output[1].min(output.height).max(1) as i32, z: 1 }],
        };
        unsafe {
            vk.cmd_blit_image(cb, color.image, vk::ImageLayout::GENERAL, output.image, vk::ImageLayout::GENERAL, &[blit], vk::Filter::LINEAR);
            let b_out = vk::ImageMemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE).old_layout(vk::ImageLayout::GENERAL).new_layout(vk::ImageLayout::GENERAL).image(output.image).subresource_range(range);
            vk.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::ALL_COMMANDS, vk::DependencyFlags::empty(), &[], &[], &[b_out]);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn evaluate_imgs<S: std::hash::BuildHasher>(
        &mut self,
        d: &Dev,
        vk: &crate::tape::Tape,
        cb: vk::CommandBuffer,
        images: &HashMap<u64, crate::Img, S>,
        context: u64,
        color: u64,
        depth: u64,
        mvec: u64,
        exposure: u64,
        reactive: u64,
        output: u64,
        render: [u32; 2],
        output_size: [u32; 2],
        jitter: [f32; 2],
        motion_scale: [f32; 2],
        near: f32,
        far: f32,
        fov_y: f32,
        sharpness: f32,
        pre_exposure: f32,
        reset: bool,
        flags: u32,
    ) {
        let to_tex = |img: &crate::Img| VkTextureInput {
            image: img.image,
            mem: img.mem,
            format: img.fmt,
            width: img.desc.width as u32,
            height: img.desc.height.max(1),
            mips: img.mips,
            layers: img.layers,
            aspect: if img.depth { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR },
        };
        let Some(c_img) = images.get(&color).copied() else { return };
        let Some(o_img) = images.get(&output).copied() else { return };
        let d_tex = images.get(&depth).copied().map(|i| to_tex(&i));
        let mv_tex = images.get(&mvec).copied().map(|i| to_tex(&i));
        let exp_tex = images.get(&exposure).copied().map(|i| to_tex(&i));
        let rea_tex = images.get(&reactive).copied().map(|i| to_tex(&i));
        let cam = CameraInput { jitter, motion_scale, render, output: output_size, near, far, fov_y, reset, flags };
        let c_tex = to_tex(&c_img);
        let o_tex = to_tex(&o_img);
        unsafe {
            self.evaluate(
                d,
                vk,
                cb,
                context,
                &c_tex,
                d_tex.as_ref(),
                mv_tex.as_ref(),
                exp_tex.as_ref(),
                rea_tex.as_ref(),
                &o_tex,
                &cam,
                sharpness,
                pre_exposure,
            );
        }
    }
}

impl crate::VulkanBackend {
    #[allow(clippy::too_many_arguments)]
    pub fn external_upscale(
        &mut self, context: u64, color: u64, depth: u64, mvec: u64, exposure: u64, reactive: u64,
        output: u64, render: [u32; 2], output_size: [u32; 2], jitter: [f32; 2],
        motion_scale: [f32; 2], near: f32, far: f32, fov_y: f32, sharpness: f32,
        _frame_ms: f32, pre_exposure: f32, reset: bool, flags: u32,
    ) {
        for id in [color, depth, mvec, exposure, reactive, output] {
            if id != 0 {
                self.ensure_image(id, true);
                if id != output { self.used_now(id); }
            }
        }
        self.gpu_wrote(output);
        let Some(cb) = self.cb else { return };
        let cb = self.pre_op(cb, "op: upscale");
        let want_dlss = self.dlss.is_ready()
            && depth != 0
            && mvec != 0
            && self.images.contains_key(&depth)
            && self.images.contains_key(&mvec);
        if want_dlss && crate::tape::is_virtual(cb) {
            // Streamline C calls take a genuine VkCommandBuffer, never a virtual tape handle.
            // Finish the current virtual buffer in submission order, record DLSS on a real buffer,
            // then continue recording the rest of the list onto a fresh virtual buffer.
            if self.precise && !(self.direct && self.epoch_copies.is_empty() && self.epoch_clamps.is_empty()) {
                self.close_epoch(cb);
            } else {
                self.end_pass(cb);
                self.mark(cb, "end");
                self.ts(cb);
                self.vk.end(cb);
                self.ended.push(cb);
            }
            if let Ok(real_cb) = self.vk.alloc_real() {
                self.ts(real_cb);
                self.cb_gen += 1;
                self.mark(real_cb, "op: upscale");
                self.barrier_all(real_cb);
                self.dlss.evaluate_imgs(&self.d, &self.vk, real_cb, &self.images, context, color, depth, mvec, exposure, reactive, output, render, output_size, jitter, motion_scale, near, far, fov_y, sharpness, pre_exposure, reset, flags);
                self.mark(real_cb, "end");
                self.ts(real_cb);
                self.vk.end(real_cb);
                self.ended.push(real_cb);
            }
            let next = self.vk.new_cb();
            self.bound.0 = vk::CommandBuffer::null();
            self.cb = Some(next);
            self.ts(next);
            self.cb_gen += 1;
            self.mark(next, "other (list start, non-op commands)");
            if self.direct {
                self.since = (vk::PipelineStageFlags2::ALL_COMMANDS, vk::AccessFlags2::MEMORY_WRITE | vk::AccessFlags2::MEMORY_READ);
            }
        } else {
            self.dlss.evaluate_imgs(&self.d, &self.vk, cb, &self.images, context, color, depth, mvec, exposure, reactive, output, render, output_size, jitter, motion_scale, near, far, fov_y, sharpness, pre_exposure, reset, flags);
        }
        self.dirty = true;
    }

    pub fn external_upscaler_destroy(&mut self, context: u64) {
        self.dlss.destroy_context(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn blit_fallback_records_onto_virtual_tape() {
        let d = Dev::new().expect("Dev::new on Windows Vulkan");
        let tape = crate::tape::Tape::new(
            crate::tape::Fns {
                dev: d.dev.clone(),
                m5: d.m5.clone(),
                mesh: ash::ext::mesh_shader::Device::new(&d.instance, &d.dev),
                dbx: ash::ext::descriptor_buffer::Device::new(&d.instance, &d.dev),
                debug_utils: d.debug_utils.clone(),
            },
            d.pool,
            d.family,
        );
        let cb = tape.store.open();
        assert!(crate::tape::is_virtual(cb));

        let mut dlss = VkDlss::new();
        let color = VkTextureInput {
            image: vk::Image::from_raw(1),
            mem: vk::DeviceMemory::null(),
            format: vk::Format::R16G16B16A16_SFLOAT,
            width: 1280,
            height: 720,
            mips: 1,
            layers: 1,
            aspect: vk::ImageAspectFlags::COLOR,
        };
        let output = VkTextureInput {
            image: vk::Image::from_raw(2),
            mem: vk::DeviceMemory::null(),
            format: vk::Format::R16G16B16A16_SFLOAT,
            width: 1920,
            height: 1080,
            mips: 1,
            layers: 1,
            aspect: vk::ImageAspectFlags::COLOR,
        };
        let cam = CameraInput {
            jitter: [0.0, 0.0],
            motion_scale: [1.0, 1.0],
            render: [1280, 720],
            output: [1920, 1080],
            near: 0.1,
            far: 1000.0,
            fov_y: 1.0,
            reset: false,
            flags: 0,
        };
        unsafe { dlss.evaluate(&d, &tape, cb, 1, &color, None, None, None, None, &output, &cam, 0.0, 1.0) };
        let ops = tape.store.ops_of(cb);
        assert_eq!(ops.len(), 3);
        assert!(matches!(ops[0], crate::tape::Op::Barrier(..)));
        assert!(matches!(ops[1], crate::tape::Op::BlitImage(_, _, _, _, _, vk::Filter::LINEAR)));
        assert!(matches!(ops[2], crate::tape::Op::Barrier(..)));
        dlss.free(&d.dev);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "loads live sl.interposer.dll when VICTORY_DLSS=1 is set"]
    fn live_streamline_loads_dlss_fns() {
        let mut cfg = umem::Config::default();
        cfg.full_features = true;
        let m = std::sync::Arc::new(umem::Memory::new(cfg).expect("umem::Memory::new"));
        assert!(umem::streamline::is_ready(), "umem::streamline must be ready when VICTORY_DLSS=1");
        let dev = Dev::from_umem(m).expect("Dev::from_umem");
        let mut dlss = VkDlss::new();
        assert!(dlss.is_ready(), "VkDlss::load_fns must resolve slDLSSSetOptions");
        dlss.free(&dev.dev);
    }
}
