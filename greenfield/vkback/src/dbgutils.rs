//! `VK_EXT_debug_utils` object naming (pipelines, images) and command-buffer labels for
//! Nsight Graphics, Nsight Systems, RenderDoc, and Vulkan Validation (`VKB_DEBUG_UTILS=1`).

use crate::{ResourceDesc, VulkanBackend};
use ash::vk;

impl VulkanBackend {
    /// Human-readable pipeline name (`pipe:<id> <stage>:<hash8>+...`) for captures and labels.
    pub(crate) fn pipe_debug_name(&self, id: u64) -> String {
        let sh = self
            .pipelines
            .get(&id)
            .map(|p| {
                p.shaders
                    .iter()
                    .map(|(st, x)| {
                        let h = self.cfg.shaders.get(*x as usize).map_or("?", |s| &s.1[..8.min(s.1.len())]);
                        format!("{st}:{h}")
                    })
                    .collect::<Vec<_>>()
                    .join("+")
            })
            .unwrap_or_default();
        if sh.is_empty() {
            format!("pipe:{id:#x}")
        } else {
            format!("pipe:{id:#x} {sh}")
        }
    }

    /// Names a built `VkPipeline` when `VK_EXT_debug_utils` is enabled.
    pub(crate) fn name_pipeline(&self, id: u64, pipeline: vk::Pipeline) {
        if self.d.debug_utils.is_some() {
            self.d.set_object_name(pipeline, &self.pipe_debug_name(id));
        }
    }

    /// Names a created `VkImage` when `VK_EXT_debug_utils` is enabled.
    pub(crate) fn name_image(
        &self,
        id: Option<u64>,
        image: vk::Image,
        desc: &ResourceDesc,
        fmt: vk::Format,
        extent: vk::Extent3D,
        mips: u32,
        layers: u32,
    ) {
        if self.d.debug_utils.is_none() {
            return;
        }
        let kind = match id {
            Some(i) => format!("img:{i:#x}"),
            None => "img:linear".to_owned(),
        };
        let tag = format!(
            "{kind} {}x{}x{} dxgi={} {:?} m={} l={} f={:#x}",
            extent.width, extent.height, extent.depth, desc.format, fmt, mips, layers, desc.flags
        );
        self.d.set_object_name(image, &tag);
    }

    /// Emits a command-buffer `debug_utils` marker mirroring `VulkanBackend::mark`.
    pub(crate) fn debug_mark(&self, cb: vk::CommandBuffer, label: &'static str) {
        if self.d.debug_utils.is_none() || label == "end" || label.starts_with("other ") {
            return;
        }
        let color = if label.starts_with("op: draw") {
            [0.3, 0.7, 1.0, 1.0]
        } else if label.starts_with("op: dispatch") {
            [0.8, 0.4, 1.0, 1.0]
        } else if label.starts_with("op: clear") || label.starts_with("op: copy") {
            [0.3, 0.9, 0.5, 1.0]
        } else if label.starts_with("op: indirect") {
            [1.0, 0.7, 0.3, 1.0]
        } else {
            [0.6, 0.6, 0.6, 1.0]
        };
        let text = if label.starts_with("op: draw") || label.starts_with("op: dispatch") || label.starts_with("op: indirect") {
            format!("{label} {}", self.pipe_debug_name(self.rec.cur_pipeline))
        } else {
            label.to_owned()
        };
        unsafe { self.vk.cmd_insert_debug_utils_label(cb, &text, color) };
    }

    /// Opens a `debug_utils` region around a dynamic render pass (`begin_rendering` .. `end_rendering`).
    pub(crate) fn begin_debug_pass(&self, cb: vk::CommandBuffer, ext: vk::Extent2D, ncolors: usize) {
        if self.d.debug_utils.is_none() {
            return;
        }
        let label = format!(
            "RP {}x{} rt={} d={}",
            ext.width,
            ext.height,
            ncolors,
            u8::from(self.rec.depth_target.is_some())
        );
        unsafe { self.vk.cmd_begin_debug_utils_label(cb, &label, [0.2, 0.8, 0.9, 1.0]) };
    }

    /// Closes the `debug_utils` region opened by [`Self::begin_debug_pass`].
    pub(crate) fn end_debug_pass(&self, cb: vk::CommandBuffer) {
        if self.d.debug_utils.is_some() {
            unsafe { self.vk.cmd_end_debug_utils_label(cb) };
        }
    }
}
