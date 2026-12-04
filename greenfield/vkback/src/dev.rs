//! Vulkan instance/device with every feature the card offers (the title's shaders
//! need bindless arrays, BDA, the memory model, typed UAV access).
use ash::{Device, Entry, Instance, vk};
use std::collections::HashMap;
use std::sync::Mutex;

/// Deduplicated immutable samplers shared across pipelines on one device. NVIDIA's
/// `maxSamplerAllocationCount` is 4,000; creating nine per pipeline exhausts it after ~444
/// pipelines. Declared before `Dev::keep` so samplers are destroyed while the device is alive.
pub(crate) struct SamplerPool {
    dev: Device,
    map: Mutex<HashMap<crate::layout::SamplerKey, vk::Sampler>>,
}

impl SamplerPool {
    fn new(dev: Device) -> Self {
        Self { dev, map: Mutex::new(HashMap::new()) }
    }

    pub(crate) fn get_or_insert(
        &self,
        key: crate::layout::SamplerKey,
        make: impl FnOnce() -> Result<vk::Sampler, String>,
    ) -> Result<vk::Sampler, String> {
        let mut g = umem::lockwait::lock(&self.map).unwrap_or_else(|p| p.into_inner());
        if let Some(&s) = g.get(&key) {
            return Ok(s);
        }
        let s = make()?;
        g.insert(key, s);
        Ok(s)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
}

impl Drop for SamplerPool {
    fn drop(&mut self) {
        if let Ok(mut g) = self.map.lock() {
            for (_, s) in g.drain() {
                // SAFETY: `Dev` fields drop after `VulkanBackend::drop` has idled the device and
                // destroyed all pipelines/set layouts, and before `Dev::keep` destroys the device.
                unsafe { self.dev.destroy_sampler(s, None) };
            }
        }
    }
}

pub struct Dev {
    pub entry: Entry,
    pub instance: Instance,
    pub phys: vk::PhysicalDevice,
    pub dev: Device,
    pub queue: vk::Queue,
    pub family: u32,
    pub mem: vk::PhysicalDeviceMemoryProperties,
    pub pool: vk::CommandPool,
    pub name: String,
    /// PCI vendor ID (`0x10de` NVIDIA, `0x1002` AMD).
    pub vendor_id: u32,
    /// Supported compute/mesh subgroup size range `(min, max)` (e.g. `(32, 32)` on NVIDIA, `(32, 64)` on RDNA).
    pub subgroup_range: (u32, u32),
    /// Largest `DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT` heap size (bytes): 214 MiB on non-ReBAR NVIDIA,
    /// full VRAM on ReBAR cards. Used by [`Self::buffer_bar`] to fall back to host-visible system memory
    /// when a large descriptor buffer would overflow a small BAR.
    pub bar_heap_size: u64,
    /// The device's limits (buffer view ranges and offset alignments: `VulkanBackend::view_range`).
    pub limits: vk::PhysicalDeviceLimits,
    /// VK_KHR_maintenance5 when the device has it enabled: index buffers are bound with their size.
    pub m5: Option<ash::khr::maintenance5::Device>,
    /// VK_EXT_debug_utils device wrapper when enabled (`VKB_DEBUG_UTILS=1` or bindlog).
    pub debug_utils: Option<ash::ext::debug_utils::Device>,
    /// VK_EXT_image_view_min_lod's `minLod` is enabled: views carry ResourceMinLODClamp (`view_for`).
    pub min_lod: bool,
    /// The `depthBounds` feature (enabled with every other feature the device offers).
    pub depth_bounds: bool,
    /// VK_EXT_mesh_shader's `meshShaderQueries` (off on RADV): the diagnostics query pool leaves out
    /// the mesh/task statistics bits when it is false.
    pub mesh_queries: bool,
    /// VK_EXT_conservative_rasterization is enabled (umem's device; the replay tools' own device has
    /// it off): pipelines with ConservativeRaster get it (`pipestate::host_state`, `pipejob::make_gfx`).
    pub conservative: bool,
    /// VK_EXT_custom_border_color is enabled with customBorderColorWithoutFormat (umem's device): heap
    /// samplers with other border colours get them (`viewdesc::border_color`).
    pub custom_border: bool,
    /// Deduplicated static samplers for `layout::with_samplers` (must stay declared before `keep`).
    pub(crate) sampler_pool: SamplerPool,
    /// The memory layer that owns the device (keeps it alive).
    pub keep: Option<std::sync::Arc<umem::Memory>>,
}

/// Largest `DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT` heap size in bytes (0 if none).
fn bar_heap_bytes(mem: &vk::PhysicalDeviceMemoryProperties) -> u64 {
    let want = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    (0..mem.memory_type_count as usize)
        .filter(|&i| mem.memory_types[i].property_flags.contains(want))
        .map(|i| mem.memory_heaps[mem.memory_types[i].heap_index as usize].size)
        .max()
        .unwrap_or(0)
}

/// Queries the physical device's `(min_subgroup_size, max_subgroup_size)`.
unsafe fn query_subgroup_range(instance: &Instance, phys: vk::PhysicalDevice) -> (u32, u32) {
    let mut sub = vk::PhysicalDeviceSubgroupProperties::default();
    let mut ctrl = vk::PhysicalDeviceSubgroupSizeControlProperties::default();
    let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut sub).push_next(&mut ctrl);
    unsafe { instance.get_physical_device_properties2(phys, &mut p2) };
    let base = sub.subgroup_size.max(32);
    let min = if ctrl.min_subgroup_size != 0 { ctrl.min_subgroup_size } else { base };
    let max = if ctrl.max_subgroup_size != 0 { ctrl.max_subgroup_size } else { base };
    (min, max.max(min))
}

pub struct Buf {
    pub buf: vk::Buffer,
    pub mem: vk::DeviceMemory,
    pub ptr: *mut u8,
    pub size: u64,
    pub addr: u64,
}

/// Whether the physical device offers the extension `name`.
fn has_ext(instance: &Instance, phys: vk::PhysicalDevice, name: &std::ffi::CStr) -> bool {
    unsafe { instance.enumerate_device_extension_properties(phys) }.is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(name)))
}

impl Dev {
    pub fn new() -> Result<Dev, String> {
        let e = |x: vk::Result| format!("vulkan: {x}");
        unsafe {
            let entry = Entry::load().map_err(|e| e.to_string())?;
            let app = vk::ApplicationInfo::default().api_version(vk::make_api_version(0, 1, 3, 0));
            let want_du = crate::envc!("VKB_DEBUG_UTILS").is_ok_and(|v| v != "0" && !v.is_empty());
            let has_du = want_du
                && entry
                    .enumerate_instance_extension_properties(None)
                    .unwrap_or_default()
                    .iter()
                    .any(|p| p.extension_name_as_c_str() == Ok(ash::ext::debug_utils::NAME));
            let iexts: Vec<*const i8> = if has_du { vec![ash::ext::debug_utils::NAME.as_ptr()] } else { vec![] };
            let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&iexts), None).map_err(e)?;
            let phys_list = instance.enumerate_physical_devices().map_err(e)?;
            let (phys, _picked_name) = umem::adapter::pick_physical_device(&instance, &phys_list, None, true)?;
            let props = instance.get_physical_device_properties(phys);
            let name = props.device_name_as_c_str().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
            let vendor_id = props.vendor_id;
            let subgroup_range = query_subgroup_range(&instance, phys);
            let family = instance
                .get_physical_device_queue_family_properties(phys)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER))
                .ok_or("no queue family")? as u32;
            let mut f11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
            let mut dbf = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default();
            let mut rob2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
            let mut mesh = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
            let mut m5f = vk::PhysicalDeviceMaintenance5FeaturesKHR::default();
            let mut deriv = vk::PhysicalDeviceComputeShaderDerivativesFeaturesNV::default();
            let mut mem_prio = vk::PhysicalDeviceMemoryPriorityFeaturesEXT::default();
            let mut pageable = vk::PhysicalDevicePageableDeviceLocalMemoryFeaturesEXT::default();
            // Pipeline statistics and the compiled code of a pipeline (the offline cost tool, vk-xlcost):
            // RADV only keeps them for pipelines made with the capture flags, so the other tools pay nothing.
            let mut pexf = vk::PhysicalDevicePipelineExecutablePropertiesFeaturesKHR::default();
            let has_pex = has_ext(&instance, phys, ash::khr::pipeline_executable_properties::NAME);
            let has_m5 = has_ext(&instance, phys, ash::khr::maintenance5::NAME);
            let has_deriv = has_ext(&instance, phys, umem::KHR_COMPUTE_SHADER_DERIVATIVES);
            let has_mem_prio = has_ext(&instance, phys, ash::ext::memory_priority::NAME);
            let has_pageable = has_mem_prio && has_ext(&instance, phys, ash::ext::pageable_device_local_memory::NAME);
            let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut f11).push_next(&mut f12).push_next(&mut f13).push_next(&mut dbf).push_next(&mut rob2);
            if has_m5 {
                f2 = f2.push_next(&mut m5f);
            }
            if has_pex {
                f2 = f2.push_next(&mut pexf);
            }
            if has_deriv {
                f2 = f2.push_next(&mut deriv);
            }
            if has_mem_prio {
                f2 = f2.push_next(&mut mem_prio);
            }
            if has_pageable {
                f2 = f2.push_next(&mut pageable);
            }
            instance.get_physical_device_features2(phys, &mut f2);
            // RADV reports primitiveFragmentShadingRateMeshShader on, but enabling it without
            // primitiveFragmentShadingRate is invalid (VUID-...meshShader-07033). No translated program
            // writes a per-primitive shading rate, so the dependent bit is cleared rather than enabling
            // the whole fragment-shading-rate family. Queried on its own and chained after the main
            // query, so the main query cannot set the bit again.
            instance.get_physical_device_features2(phys, &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut mesh));
            mesh.primitive_fragment_shading_rate_mesh_shader = vk::FALSE;
            f2 = f2.push_next(&mut mesh);
            // Kept on: robustBufferAccess2 requires it (as umem's full_features device, which notes why).
            let prio = [1.0f32];
            let q = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&prio)];
            let mut exts = vec![ash::ext::descriptor_buffer::NAME.as_ptr(), ash::ext::robustness2::NAME.as_ptr(), ash::ext::mesh_shader::NAME.as_ptr()];
            if has_m5 {
                exts.push(ash::khr::maintenance5::NAME.as_ptr());
            }
            if has_pex {
                exts.push(ash::khr::pipeline_executable_properties::NAME.as_ptr());
            }
            if has_deriv {
                exts.push(umem::KHR_COMPUTE_SHADER_DERIVATIVES.as_ptr());
            }
            if has_mem_prio {
                exts.push(ash::ext::memory_priority::NAME.as_ptr());
            }
            if has_pageable {
                exts.push(ash::ext::pageable_device_local_memory::NAME.as_ptr());
            }
            let ci = vk::DeviceCreateInfo::default().queue_create_infos(&q).enabled_extension_names(&exts).push_next(&mut f2);
            let dev = instance.create_device(phys, &ci, None).map_err(e)?;
            let queue = dev.get_device_queue(family, 0);
            let pool = dev
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(e)?;
            let mem = instance.get_physical_device_memory_properties(phys);
            let bar_heap_size = bar_heap_bytes(&mem);
            let limits = props.limits;
            let m5 = has_m5.then(|| ash::khr::maintenance5::Device::new(&instance, &dev));
            let debug_utils = has_du.then(|| ash::ext::debug_utils::Device::new(&instance, &dev));
            let depth_bounds = instance.get_physical_device_features(phys).depth_bounds == vk::TRUE;
            let d16s8_ok = instance
                .get_physical_device_format_properties(phys, vk::Format::D16_UNORM_S8_UINT)
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT);
            crate::fmt::set_d16s8_supported(d16s8_ok);
            let e5b9g9r9_ok = instance
                .get_physical_device_format_properties(phys, vk::Format::E5B9G9R9_UFLOAT_PACK32)
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::STORAGE_IMAGE);
            crate::fmt::set_e5b9g9r9_rw_supported(e5b9g9r9_ok);
            crate::pipejob::set_subgroup_range(subgroup_range.0, subgroup_range.1);
            let sampler_pool = SamplerPool::new(dev.clone());
            Ok(Dev { entry, instance, phys, dev, queue, family, mem, pool, name, vendor_id, subgroup_range, bar_heap_size, limits, m5, debug_utils, min_lod: false, depth_bounds, mesh_queries: mesh.mesh_shader_queries == vk::TRUE, conservative: false, custom_border: false, sampler_pool, keep: None })
        }
    }

    /// Shares umem's instance and device (created with `full_features`).
    pub fn from_umem(m: std::sync::Arc<umem::Memory>) -> Result<Dev, String> {
        let e = |x: vk::Result| format!("vulkan: {x}");
        unsafe {
            let entry = Entry::load().map_err(|e| e.to_string())?;
            let instance = m.instance().clone();
            let dev = m.device().clone();
            let phys = m.physical_device();
            let family = m.queue_family();
            let props = instance.get_physical_device_properties(phys);
            let name = props.device_name_as_c_str().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
            let vendor_id = m.vendor_id();
            let subgroup_range = m.subgroup_size_range();
            let queue = dev.get_device_queue(family, 0);
            let pool = dev
                .create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None)
                .map_err(e)?;
            let mem = instance.get_physical_device_memory_properties(phys);
            let bar_heap_size = bar_heap_bytes(&mem);
            let limits = props.limits;
            let m5 = m.has_maintenance5().then(|| ash::khr::maintenance5::Device::new(&instance, &dev));
            let debug_utils = m.has_debug_utils().then(|| ash::ext::debug_utils::Device::new(&instance, &dev));
            let min_lod = m.has_min_lod();
            let conservative = m.has_conservative();
            let custom_border = m.has_custom_border_color();
            crate::pipejob::DEPTH_CLIP_EXT.store(m.has_depth_clip_enable(), std::sync::atomic::Ordering::Relaxed);
            let d16s8_ok = instance
                .get_physical_device_format_properties(phys, vk::Format::D16_UNORM_S8_UINT)
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT);
            crate::fmt::set_d16s8_supported(d16s8_ok);
            let e5b9g9r9_ok = instance
                .get_physical_device_format_properties(phys, vk::Format::E5B9G9R9_UFLOAT_PACK32)
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT | vk::FormatFeatureFlags::STORAGE_IMAGE);
            crate::fmt::set_e5b9g9r9_rw_supported(e5b9g9r9_ok);
            crate::pipejob::set_subgroup_range(subgroup_range.0, subgroup_range.1);
            let depth_bounds = instance.get_physical_device_features(phys).depth_bounds == vk::TRUE;
            let sampler_pool = SamplerPool::new(dev.clone());
            Ok(Dev { entry, instance, phys, dev, queue, family, mem, pool, name, vendor_id, subgroup_range, bar_heap_size, limits, m5, debug_utils, min_lod, depth_bounds, mesh_queries: m.has_mesh_queries(), conservative, custom_border, sampler_pool, keep: Some(m) })
        }
    }

    /// Names a Vulkan object via `VK_EXT_debug_utils` when enabled (no-op otherwise).
    pub fn set_object_name<T: vk::Handle>(&self, handle: T, name: &str) {
        let Some(du) = &self.debug_utils else { return };
        let Ok(cname) = std::ffi::CString::new(name) else { return };
        let info = vk::DebugUtilsObjectNameInfoEXT::default().object_handle(handle).object_name(&cname);
        unsafe { let _ = du.set_debug_utils_object_name(&info); }
    }

    pub fn find_mem(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem.memory_type_count).find(|&i| bits & (1 << i) != 0 && self.mem.memory_types[i as usize].property_flags.contains(want))
    }

    pub fn alloc(&self, req: vk::MemoryRequirements, want: vk::MemoryPropertyFlags, bda: bool) -> Result<vk::DeviceMemory, String> {
        let ty = self.find_mem(req.memory_type_bits, want).ok_or("no memory type")?;
        let mut fl = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut ai = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty);
        if bda {
            ai = ai.push_next(&mut fl);
        }
        unsafe { self.dev.allocate_memory(&ai, None).map_err(|e| format!("allocate_memory {} B: {e}", req.size)) }
    }

    /// A buffer; `host` = mapped and host visible (staging/readback), else device local.
    #[track_caller]
    pub fn buffer(&self, size: u64, usage: vk::BufferUsageFlags, host: bool) -> Result<Buf, String> {
        unsafe {
            let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
            let buf = self.dev.create_buffer(&vk::BufferCreateInfo::default().size(size.max(4)).usage(usage), None).map_err(|e| e.to_string())?;
            let req = self.dev.get_buffer_memory_requirements(buf);
            let want = if host {
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
            } else {
                vk::MemoryPropertyFlags::DEVICE_LOCAL
            };
            let _tag = { let loc = std::panic::Location::caller(); umem::memreport::enabled().then(|| umem::memreport::tag_default(umem::memreport::at(loc, if host { "vkback buffer host" } else { "vkback buffer device" }))) };
            let mem = self.alloc(req, want, true)?;
            self.dev.bind_buffer_memory(buf, mem, 0).map_err(|e| e.to_string())?;
            let ptr = if host { self.dev.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(|e| e.to_string())? as *mut u8 } else { std::ptr::null_mut() };
            let addr = self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buf));
            Ok(Buf { buf, mem, ptr, size, addr })
        }
    }

    /// A mapped readback buffer in host-cached memory where the device has it (CPU reads at memory
    /// speed; the plain `buffer(.., true)` takes the first host-visible type, write-combined on RADV,
    /// whose reads are uncached), else as `buffer(.., true)`.
    #[track_caller]
    pub fn buffer_readback(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<Buf, String> {
        unsafe {
            let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
            let buf = self.dev.create_buffer(&vk::BufferCreateInfo::default().size(size.max(4)).usage(usage), None).map_err(|e| e.to_string())?;
            let req = self.dev.get_buffer_memory_requirements(buf);
            let cached = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT | vk::MemoryPropertyFlags::HOST_CACHED;
            let want = if self.find_mem(req.memory_type_bits, cached).is_some() { cached } else { vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT };
            let _tag = { let loc = std::panic::Location::caller(); umem::memreport::enabled().then(|| umem::memreport::tag_default(umem::memreport::at(loc, "vkback buffer readback"))) };
            let mem = match self.alloc(req, want, true) {
                Ok(m) => m,
                Err(e) => {
                    self.dev.destroy_buffer(buf, None);
                    return Err(e);
                }
            };
            self.dev.bind_buffer_memory(buf, mem, 0).map_err(|e| e.to_string())?;
            let ptr = self.dev.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(|e| e.to_string())? as *mut u8;
            let addr = self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buf));
            Ok(Buf { buf, mem, ptr, size, addr })
        }
    }

    /// A mapped buffer in VRAM through the BAR (device local + host visible): GPU reads stay off PCIe.
    /// On cards without Resizable BAR (e.g. RTX 3070 with a 214 MiB BAR heap), allocations larger than
    /// half the BAR (such as the ~240 MiB descriptor buffer) fall back to host-visible coherent RAM.
    #[track_caller]
    pub fn buffer_bar(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<Buf, String> {
        unsafe {
            let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
            let buf = self.dev.create_buffer(&vk::BufferCreateInfo::default().size(size.max(4)).usage(usage), None).map_err(|e| e.to_string())?;
            let req = self.dev.get_buffer_memory_requirements(buf);
            let _tag = { let loc = std::panic::Location::caller(); umem::memreport::enabled().then(|| umem::memreport::tag_default(umem::memreport::at(loc, "vkback buffer bar"))) };
            let bar_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let host_flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let fits_bar = self.bar_heap_size > 0 && req.size <= self.bar_heap_size / 2;
            let mem = if fits_bar {
                self.alloc(req, bar_flags, true).or_else(|_| self.alloc(req, host_flags, true))
            } else {
                self.alloc(req, host_flags, true)
            };
            let mem = match mem {
                Ok(m) => m,
                Err(e) => {
                    self.dev.destroy_buffer(buf, None);
                    return Err(e);
                }
            };
            self.dev.bind_buffer_memory(buf, mem, 0).map_err(|e| e.to_string())?;
            let ptr = self.dev.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(|e| e.to_string())? as *mut u8;
            let addr = self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buf));
            Ok(Buf { buf, mem, ptr, size, addr })
        }
    }

    pub fn free_buf(&self, b: Buf) {
        unsafe {
            self.dev.destroy_buffer(b.buf, None);
            self.dev.free_memory(b.mem, None);
        }
    }

    /// Records with `f`, submits and waits.
    pub fn one_shot(&self, f: impl FnOnce(vk::CommandBuffer)) -> Result<(), String> {
        unsafe {
            let cb = self
                .dev
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(1))
                .map_err(|e| e.to_string())?[0];
            self.dev.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(|e| e.to_string())?;
            f(cb);
            self.dev.end_command_buffer(cb).map_err(|e| e.to_string())?;
            let cbs = [cb];
            self.submit(&cbs, None, vk::Fence::null()).map_err(|e| e.to_string())?;
            let _q = queue_lock();
            self.dev.queue_wait_idle(self.queue).map_err(|e| e.to_string())?;
            self.dev.free_command_buffers(self.pool, &cbs);
        }
        Ok(())
    }
}

impl Dev {
    /// Submits `cbs` to the device queue (`submit_on`).
    pub fn submit(&self, cbs: &[vk::CommandBuffer], signal: Option<(vk::Semaphore, u64)>, fence: vk::Fence) -> ash::prelude::VkResult<()> {
        submit_on(&self.dev, self.queue, self.keep.as_deref(), cbs, signal, fence)
    }
}

/// Every submission to the device queue goes here. With umem owning the device, it waits for the
/// sparse binds queued before it and publishes the timeline value it signals, so umem's unbinds wait for
/// it (`umem::Memory::queue_submit`, the port of vkd3d-proton's sparse flush on the queue timeline,
/// command.c:26335-26385; victory-gpu tiles.rs keeps UpdateTileMappings on the queue for the same reason).
pub fn submit_on(dev: &Device, queue: vk::Queue, mem: Option<&umem::Memory>, cbs: &[vk::CommandBuffer], signal: Option<(vk::Semaphore, u64)>, fence: vk::Fence) -> ash::prelude::VkResult<()> {
    let _q = queue_lock();
    match mem {
        Some(m) => m.queue_submit(queue, cbs, signal, fence),
        None => {
            let (ss, sv) = match signal { Some((s, v)) => (vec![s], vec![v]), None => (vec![], vec![]) };
            let mut tsi = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&sv);
            unsafe { dev.queue_submit(queue, &[vk::SubmitInfo::default().command_buffers(cbs).signal_semaphores(&ss).push_next(&mut tsi)], fence) }
        }
    }
}

/// The device queue is shared by vkback's renderer, its submission thread and umem's copies
/// (vkback-unix `gpu_run`, title threads): Vulkan wants submissions to one queue serialised.
static QUEUE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held while submitting to (or presenting on, or waiting idle for) the device queue.
pub fn queue_lock() -> std::sync::MutexGuard<'static, ()> {
    umem::lockwait::lock(&QUEUE).unwrap_or_else(|p| p.into_inner())
}
