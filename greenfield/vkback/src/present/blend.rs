//! The overlay's blend draw: one quad over the panel's rectangle in the swapchain image, its pixels
//! read from the panel buffer by device address (blend.frag), blended premultiplied (ONE,
//! ONE_MINUS_SRC_ALPHA) over what the image holds (the held frame). No descriptors, no vertex
//! buffer; dynamic rendering into a view of the swapchain image.
use ash::vk;

/// SPIR-V of blend.vert/blend.frag, compiled by build.rs.
mod spv {
    include!(concat!(env!("OUT_DIR"), "/blend_spv.rs"));
}

/// The push constants of blend.vert/blend.frag: `rect` (NDC), the panel's address, its origin in
/// the image and its size in pixels.
#[repr(C)]
#[derive(Clone, Copy)]
struct Push {
    rect: [f32; 4],
    addr: [u32; 2],
    origin: [i32; 2],
    size: [u32; 2],
}

pub struct Blend {
    dev: ash::Device,
    layout: vk::PipelineLayout,
    pipe: vk::Pipeline,
    /// One view per swapchain image.
    views: Vec<vk::ImageView>,
}

impl Blend {
    /// For swapchain `images` of `format`.
    pub fn new(dev: &ash::Device, images: &[vk::Image], format: vk::Format) -> Result<Blend, String> {
        unsafe {
            let range = vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, offset: 0, size: std::mem::size_of::<Push>() as u32 };
            let layout = dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(std::slice::from_ref(&range)), None).map_err(|e| format!("blend layout: {e}"))?;
            let mut b = Blend { dev: dev.clone(), layout, pipe: vk::Pipeline::null(), views: vec![] };
            let vs = dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(spv::VERT), None).map_err(|e| e.to_string())?;
            let fs = match dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(spv::FRAG), None) {
                Ok(m) => m,
                Err(e) => {
                    dev.destroy_shader_module(vs, None);
                    return Err(e.to_string());
                }
            };
            let stages = [
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(c"main"),
            ];
            let vi = vk::PipelineVertexInputStateCreateInfo::default();
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
            let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let rs = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let att = vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ZERO)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA);
            let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(std::slice::from_ref(&att));
            let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
            let formats = [format];
            let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
            let ci = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .color_blend_state(&cb)
                .dynamic_state(&dy)
                .layout(layout)
                .push_next(&mut rendering);
            let r = dev.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None);
            dev.destroy_shader_module(vs, None);
            dev.destroy_shader_module(fs, None);
            b.pipe = r.map_err(|(_, e)| format!("blend pipeline: {e}"))?[0];
            for &img in images {
                let vci = vk::ImageViewCreateInfo::default().image(img).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(super::color_range());
                b.views.push(dev.create_image_view(&vci, None).map_err(|e| format!("blend view: {e}"))?);
            }
            Ok(b)
        }
    }

    /// Records the panel (`addr`: its pixels, `pw` x `ph` at `(x, y)`) blended over swapchain image
    /// `idx` (`dst`, `ew` x `eh`), which is in TRANSFER_DST_OPTIMAL after a transfer write and is
    /// left so.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn record(&self, cb: vk::CommandBuffer, idx: usize, dst: vk::Image, (ew, eh): (u32, u32), addr: u64, (x, y, pw, ph): (u32, u32, u32, u32)) {
        if pw == 0 || ph == 0 {
            return;
        }
        let d = &self.dev;
        let range = super::color_range();
        let to_att = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .image(dst)
            .subresource_range(range);
        let back = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .image(dst)
            .subresource_range(range);
        let area = vk::Rect2D { offset: vk::Offset2D { x: x as i32, y: y as i32 }, extent: vk::Extent2D { width: pw, height: ph } };
        let att = vk::RenderingAttachmentInfo::default().image_view(self.views[idx]).image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE);
        let ri = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(std::slice::from_ref(&att));
        let ndc = |v: u32, size: u32| v as f32 / size as f32 * 2.0 - 1.0;
        let push = Push { rect: [ndc(x, ew), ndc(y, eh), ndc(x + pw, ew), ndc(y + ph, eh)], addr: [addr as u32, (addr >> 32) as u32], origin: [x as i32, y as i32], size: [pw, ph] };
        // SAFETY: `Push` is repr(C), plain data.
        let bytes = unsafe { std::slice::from_raw_parts((&push as *const Push).cast::<u8>(), std::mem::size_of::<Push>()) };
        unsafe {
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT, vk::DependencyFlags::empty(), &[], &[], &[to_att]);
            d.cmd_begin_rendering(cb, &ri);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipe);
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: ew as f32, height: eh as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[area]);
            d.cmd_push_constants(cb, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytes);
            d.cmd_draw(cb, 4, 1, 0, 0);
            d.cmd_end_rendering(cb);
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[back]);
        }
    }
}

impl Drop for Blend {
    /// The caller made sure no present uses it any more (the device is idle: `recreate`, `Drop`).
    fn drop(&mut self) {
        unsafe {
            for v in self.views.drain(..) {
                self.dev.destroy_image_view(v, None);
            }
            if self.pipe != vk::Pipeline::null() {
                self.dev.destroy_pipeline(self.pipe, None);
            }
            self.dev.destroy_pipeline_layout(self.layout, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper invocations in 2x2 pixel quads cross odd panel edges (`y = 1377` at 1440p or
    /// `x = 27` at 1080p) and evaluate `blend.frag` with `q.y == -1` / `q.x == -1`; without the
    /// bounds check + clamp, `Px(p.addr)` faults with `READ_INVALID` / `VK_ERROR_DEVICE_LOST`.
    #[test]
    fn blend_odd_origin_no_fault() {
        assert_eq!(std::mem::size_of::<Push>(), 40);
        let d = match crate::dev::Dev::new() {
            Ok(d) => d,
            Err(e) if !cfg!(windows) => {
                eprintln!("skipping GPU blend test without Vulkan device: {e}");
                return;
            }
            Err(e) => panic!("Dev::new on Windows Vulkan: {e}"),
        };
        let (ew, eh) = (2560u32, 1440u32);
        let (pw, ph) = (258u32, 27u32);
        let fmt = vk::Format::B8G8R8A8_UNORM;
        unsafe {
            let ci = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(fmt)
                .extent(vk::Extent3D { width: ew, height: eh, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT);
            let img = d.dev.create_image(&ci, None).expect("create target image");
            let mem = d.alloc(d.dev.get_image_memory_requirements(img), vk::MemoryPropertyFlags::DEVICE_LOCAL, false).expect("alloc target memory");
            d.dev.bind_image_memory(img, mem, 0).expect("bind target memory");
            let blend = Blend::new(&d.dev, &[img], fmt).expect("Blend::new");
            let px_count = (pw * ph) as usize;
            let panel = d.buffer(px_count as u64 * 4, vk::BufferUsageFlags::STORAGE_BUFFER, true).expect("panel buffer");
            std::slice::from_raw_parts_mut(panel.ptr.cast::<u32>(), px_count).fill(0xffff_ffff);
            let rb = d.buffer_readback(20 * 4, vk::BufferUsageFlags::TRANSFER_DST).expect("readback buffer");
            std::slice::from_raw_parts_mut(rb.ptr.cast::<u32>(), 20).fill(0);

            let res = d.one_shot(|cb| {
                let range = super::super::color_range();
                let to_dst = vk::ImageMemoryBarrier::default()
                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .image(img)
                    .subresource_range(range);
                d.dev.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[to_dst]);
                let black = vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] };
                d.dev.cmd_clear_color_image(cb, img, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &black, &[range]);
                blend.record(cb, 0, img, (ew, eh), panel.addr, (36, 1377, pw, ph));
                blend.record(cb, 0, img, (ew, eh), panel.addr, (27, 1026, pw, ph));
                let to_src = vk::ImageMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::TRANSFER_READ)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                    .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                    .image(img)
                    .subresource_range(range);
                d.dev.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[to_src]);
                let regions = [
                    vk::BufferImageCopy::default()
                        .buffer_offset(0)
                        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                        .image_offset(vk::Offset3D { x: 34, y: 1375, z: 0 })
                        .image_extent(vk::Extent3D { width: 4, height: 4, depth: 1 }),
                    vk::BufferImageCopy::default()
                        .buffer_offset(16 * 4)
                        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                        .image_offset(vk::Offset3D { x: 26, y: 1025, z: 0 })
                        .image_extent(vk::Extent3D { width: 2, height: 2, depth: 1 }),
                ];
                d.dev.cmd_copy_image_to_buffer(cb, img, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, rb.buf, &regions);
                let host = vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::HOST_READ);
                d.dev.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[host], &[], &[]);
            });

            let got = std::slice::from_raw_parts(rb.ptr.cast::<u32>(), 20).to_vec();
            drop(blend);
            d.free_buf(panel);
            d.free_buf(rb);
            d.dev.destroy_image(img, None);
            d.dev.free_memory(mem, None);

            res.expect("blend at odd origins must not fault the GPU");
            // Outside `(36, 1377)`: `(35, 1376)` at (1, 1) in 4x4 region -> black (`0xff000000`).
            assert_eq!(got[1 * 4 + 1] & 0x00ff_ffff, 0, "outside pixel (35, 1376) must remain black");
            // Top-left edge pixel `(36, 1377)` at (2, 2) -> blended white.
            assert_eq!(got[2 * 4 + 2], 0xffff_ffff, "top-left panel pixel (36, 1377) must blend white");
            // Outside `(27, 1026)`: `(26, 1025)` at (0, 0) in 2x2 region -> black.
            assert_eq!(got[16] & 0x00ff_ffff, 0, "outside pixel (26, 1025) must remain black");
            // Top-left edge pixel `(27, 1026)` at (1, 1) in 2x2 region -> blended white.
            assert_eq!(got[16 + 3], 0xffff_ffff, "top-left panel pixel (27, 1026) must blend white");
        }
    }
}

