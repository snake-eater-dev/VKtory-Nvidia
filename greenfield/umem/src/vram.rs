//! GPU `DEVICE_LOCAL` pool chunk placement and on-demand DMA migration to host RAM on Windows.
//!
//! When spare GDDR6 VRAM is available above headroom, `pool_view_gpu_only` places newly created
//! pool chunks directly on the discrete GPU's pure `DEVICE_LOCAL` heap (`UMEM_VRAM_POOL=1`,
//! default on), consuming 0 bytes of WDDM Shared System GPU Memory. If the CPU later maps or reads
//! those pages (`pool_view`, `pool_view_as`, `read_backing`, `memory_of`), or when card VRAM
//! comes under pressure, `umem` copies the data losslessly over an independent transfer queue to
//! a host `SEC_RESERVE` section and buries the old GPU memory behind active work.

use crate::{Kind, Memory, Result, State};
use ash::vk;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
const VRAM_HEADROOM_MIB: u64 = 768;
#[cfg(windows)]
const VRAM_PRESSURE_HEADROOM_MIB: u64 = 512;
#[cfg(windows)]
const VRAM_POOL_CAP_MIB: u64 = 2048;
#[cfg(windows)]
const STAGING_MAX: u64 = 4 * crate::MIB;

#[cfg(windows)]
fn vram_pool_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("UMEM_VRAM_POOL").map_or(true, |v| v.trim() != "0"))
}

#[cfg(windows)]
static VRAM_DEMOTE_LOGS: AtomicU64 = AtomicU64::new(0);

/// Chooses an independent Vulkan queue `(family_index, queue_index)` for VRAM->host DMA copies,
/// never sharing `vkback`'s `(qf, 0)` graphics queue.
pub(crate) fn select_copy_queue(
    qfs: &[vk::QueueFamilyProperties],
    qf: u32,
    bind_qf: Option<u32>,
) -> Option<(u32, u32)> {
    let has_xfer = |i: usize| qfs[i].queue_flags.contains(vk::QueueFlags::TRANSFER);
    if let Some(b) = bind_qf {
        if b != qf && has_xfer(b as usize) && qfs[b as usize].queue_count >= 2 {
            return Some((b, 1));
        }
    }
    if let Some(i) = qfs.iter().enumerate().position(|(i, q)| {
        let u = i as u32;
        u != qf
            && Some(u) != bind_qf
            && !q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
            && q.queue_flags.contains(vk::QueueFlags::TRANSFER)
    }) {
        return Some((i as u32, 0));
    }
    if let Some(i) = qfs
        .iter()
        .enumerate()
        .position(|(i, q)| i as u32 != qf && Some(i as u32) != bind_qf && q.queue_flags.contains(vk::QueueFlags::TRANSFER))
    {
        return Some((i as u32, 0));
    }
    if has_xfer(qf as usize) && qfs[qf as usize].queue_count >= 2 {
        return Some((qf, 1));
    }
    None
}

/// Builds `VkDeviceQueueCreateInfo` list covering `qf`, optional `bind_qf`, and optional `copy_q`.
pub(crate) fn build_queue_infos<'a>(
    qf: u32,
    bind_qf: Option<u32>,
    copy_q: Option<(u32, u32)>,
    prios: &'a [f32; 2],
) -> Vec<vk::DeviceQueueCreateInfo<'a>> {
    let mut fam_counts: Vec<(u32, usize)> = vec![(qf, 1)];
    if let Some(b) = bind_qf {
        if b != qf {
            fam_counts.push((b, 1));
        }
    }
    if let Some((cq, cidx)) = copy_q {
        if let Some(e) = fam_counts.iter_mut().find(|e| e.0 == cq) {
            e.1 = e.1.max(cidx as usize + 1);
        } else {
            fam_counts.push((cq, cidx as usize + 1));
        }
    }
    fam_counts
        .into_iter()
        .map(|(f, n)| {
            vk::DeviceQueueCreateInfo::default()
                .queue_family_index(f)
                .queue_priorities(&prios[..n])
        })
        .collect()
}

#[cfg(windows)]
struct CopyInner {
    queue: vk::Queue,
    pool: vk::CommandPool,
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    staging_type: u32,
    staging_buf: vk::Buffer,
    staging_mem: vk::DeviceMemory,
    staging_ptr: *mut u8,
    staging_size: u64,
}

#[cfg(windows)]
// SAFETY: guarded by `Mutex<CopyInner>`; pointers remain valid until `CopyEngine::destroy`.
unsafe impl Send for CopyInner {}

#[cfg(windows)]
struct CopyEngine {
    inner: Mutex<CopyInner>,
}

#[cfg(windows)]
impl CopyEngine {
    fn new(
        device: &ash::Device,
        mp: &vk::PhysicalDeviceMemoryProperties,
        copy_q: (u32, u32),
    ) -> Option<Self> {
        use vk::MemoryPropertyFlags as F;
        let staging_type = (0..mp.memory_type_count)
            .find(|&i| {
                mp.memory_types[i as usize]
                    .property_flags
                    .contains(F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED)
            })
            .or_else(|| {
                (0..mp.memory_type_count).find(|&i| {
                    mp.memory_types[i as usize]
                        .property_flags
                        .contains(F::HOST_VISIBLE | F::HOST_COHERENT)
                })
            })?;
        let (qf, qidx) = copy_q;
        let queue = unsafe { device.get_device_queue(qf, qidx) };
        let pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(qf)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
        }
        .ok()?;
        let cb = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
        }
        .ok()
        .and_then(|v| v.into_iter().next())
        .or_else(|| {
            unsafe { device.destroy_command_pool(pool, None) };
            None
        })?;
        let fence = match unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) } {
            Ok(f) => f,
            Err(_) => {
                unsafe { device.destroy_command_pool(pool, None) };
                return None;
            }
        };
        Some(Self {
            inner: Mutex::new(CopyInner {
                queue,
                pool,
                cb,
                fence,
                staging_type,
                staging_buf: vk::Buffer::null(),
                staging_mem: vk::DeviceMemory::null(),
                staging_ptr: std::ptr::null_mut(),
                staging_size: 0,
            }),
        })
    }

    fn ensure_staging(&self, g: &mut CopyInner, device: &ash::Device, want: u64) -> Result<()> {
        if g.staging_size >= want && g.staging_buf != vk::Buffer::null() {
            return Ok(());
        }
        unsafe {
            if !g.staging_ptr.is_null() {
                device.unmap_memory(g.staging_mem);
                g.staging_ptr = std::ptr::null_mut();
            }
            if g.staging_buf != vk::Buffer::null() {
                device.destroy_buffer(g.staging_buf, None);
                g.staging_buf = vk::Buffer::null();
            }
            if g.staging_mem != vk::DeviceMemory::null() {
                device.free_memory(g.staging_mem, None);
                g.staging_mem = vk::DeviceMemory::null();
            }
            g.staging_size = 0;

            let sz = want.next_power_of_two().clamp(64 * crate::KIB, STAGING_MAX);
            let buf = device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(sz)
                    .usage(vk::BufferUsageFlags::TRANSFER_DST),
                None,
            )?;
            let req = device.get_buffer_memory_requirements(buf);
            let mem = match device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(g.staging_type),
                None,
            ) {
                Ok(m) => m,
                Err(e) => {
                    device.destroy_buffer(buf, None);
                    return Err(e.into());
                }
            };
            if let Err(e) = device.bind_buffer_memory(buf, mem, 0) {
                device.destroy_buffer(buf, None);
                device.free_memory(mem, None);
                return Err(e.into());
            }
            let ptr = match device.map_memory(mem, 0, sz, vk::MemoryMapFlags::empty()) {
                Ok(p) => p as *mut u8,
                Err(e) => {
                    device.destroy_buffer(buf, None);
                    device.free_memory(mem, None);
                    return Err(e.into());
                }
            };
            g.staging_buf = buf;
            g.staging_mem = mem;
            g.staging_ptr = ptr;
            g.staging_size = sz;
        }
        Ok(())
    }

    fn copy_range(
        &self,
        device: &ash::Device,
        src_buf: vk::Buffer,
        src_off: u64,
        dst: &mut [u8],
        waits: &[(vk::Semaphore, u64)],
    ) -> Result<()> {
        if dst.is_empty() {
            return Ok(());
        }
        let mut g = crate::lockwait::lock(&self.inner).unwrap();
        let want = (dst.len() as u64).min(STAGING_MAX);
        self.ensure_staging(&mut g, device, want)?;

        let wait_sems: Vec<vk::Semaphore> = waits.iter().map(|w| w.0).collect();
        let wait_vals: Vec<u64> = waits.iter().map(|w| w.1).collect();
        let wait_stages: Vec<vk::PipelineStageFlags> = vec![vk::PipelineStageFlags::TRANSFER; waits.len()];

        let mut done = 0usize;
        while done < dst.len() {
            let n = (dst.len() - done).min(g.staging_size as usize);
            unsafe {
                device.reset_command_buffer(g.cb, vk::CommandBufferResetFlags::empty())?;
                device.begin_command_buffer(
                    g.cb,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )?;
                let region = vk::BufferCopy {
                    src_offset: src_off + done as u64,
                    dst_offset: 0,
                    size: n as u64,
                };
                device.cmd_copy_buffer(g.cb, src_buf, g.staging_buf, &[region]);
                let barrier = vk::BufferMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)
                    .buffer(g.staging_buf)
                    .offset(0)
                    .size(n as u64);
                device.cmd_pipeline_barrier(
                    g.cb,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[barrier],
                    &[],
                );
                device.end_command_buffer(g.cb)?;

                device.reset_fences(&[g.fence])?;
                let cbs = [g.cb];
                let mut tsi = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wait_vals);
                let mut si = vk::SubmitInfo::default().command_buffers(&cbs);
                if done == 0 && !wait_sems.is_empty() {
                    si = si
                        .wait_semaphores(&wait_sems)
                        .wait_dst_stage_mask(&wait_stages)
                        .push_next(&mut tsi);
                }
                device.queue_submit(g.queue, &[si], g.fence)?;
                device.wait_for_fences(&[g.fence], true, u64::MAX)?;
                std::ptr::copy_nonoverlapping(g.staging_ptr, dst.as_mut_ptr().add(done), n);
            }
            done += n;
        }
        Ok(())
    }

    unsafe fn destroy(&self, device: &ash::Device) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            if !g.staging_ptr.is_null() {
                device.unmap_memory(g.staging_mem);
                g.staging_ptr = std::ptr::null_mut();
            }
            if g.staging_buf != vk::Buffer::null() {
                device.destroy_buffer(g.staging_buf, None);
                g.staging_buf = vk::Buffer::null();
            }
            if g.staging_mem != vk::DeviceMemory::null() {
                device.free_memory(g.staging_mem, None);
                g.staging_mem = vk::DeviceMemory::null();
            }
            device.destroy_fence(g.fence, None);
            device.destroy_command_pool(g.pool, None);
        }
    }
}

pub(crate) struct VramState {
    pub(crate) device_local_type: Option<u32>,
    pub(crate) has_priority: bool,
    pub(crate) copy_qf: Option<u32>,
    pub(crate) held: AtomicU64,
    pub(crate) buried_bytes: AtomicU64,
    #[cfg(windows)]
    copy_engine: Option<CopyEngine>,
}

impl VramState {
    pub(crate) fn new(
        device: &ash::Device,
        mp: &vk::PhysicalDeviceMemoryProperties,
        vram_device_heap: u32,
        copy_q: Option<(u32, u32)>,
        has_priority: bool,
    ) -> Self {
        use vk::MemoryPropertyFlags as F;
        let device_local_type = (0..mp.memory_type_count)
            .find(|&i| {
                let mt = mp.memory_types[i as usize];
                mt.heap_index == vram_device_heap
                    && mt.property_flags.contains(F::DEVICE_LOCAL)
                    && !mt.property_flags.contains(F::HOST_VISIBLE)
            })
            .or_else(|| {
                (0..mp.memory_type_count).find(|&i| {
                    let mt = mp.memory_types[i as usize];
                    mt.heap_index == vram_device_heap && mt.property_flags.contains(F::DEVICE_LOCAL)
                })
            });
        #[cfg(windows)]
        let copy_engine = if device_local_type.is_some() {
            copy_q.and_then(|q| CopyEngine::new(device, mp, q))
        } else {
            None
        };
        #[cfg(not(windows))]
        let _ = (device, copy_q);
        Self {
            device_local_type,
            has_priority,
            copy_qf: copy_q.map(|q| q.0),
            held: AtomicU64::new(0),
            buried_bytes: AtomicU64::new(0),
            #[cfg(windows)]
            copy_engine,
        }
    }

    pub(crate) unsafe fn destroy(&self, device: &ash::Device) {
        #[cfg(windows)]
        if let Some(ce) = &self.copy_engine {
            unsafe { ce.destroy(device) };
        }
        #[cfg(not(windows))]
        let _ = device;
    }
}

impl Memory {
    /// Whether `size` bytes can be placed into the card's pure `DEVICE_LOCAL` VRAM heap for a
    /// GPU-only pool view without intruding on render-target/texture headroom.
    #[cfg(windows)]
    pub(crate) fn can_use_device_vram(&self, size: u64) -> bool {
        if !vram_pool_enabled()
            || self.vram.device_local_type.is_none()
            || self.vram.copy_engine.is_none()
        {
            return false;
        }
        let v = self.device_vram_budget();
        if v.heap_budget == 0 {
            return false;
        }
        let eff = v.heap_usage.saturating_sub(self.vram.buried_bytes.load(Relaxed));
        let headroom = VRAM_HEADROOM_MIB * crate::MIB;
        let cap = (v.heap_budget / 2).min(VRAM_POOL_CAP_MIB * crate::MIB);
        eff.saturating_add(size).saturating_add(headroom) <= v.heap_budget
            && self.vram.held.load(Relaxed).saturating_add(size) <= cap
    }

    /// Allocates a pure `DEVICE_LOCAL` Vulkan chunk on Windows (0 bytes of GTT and 0 bytes of RAM).
    #[cfg(windows)]
    pub(crate) unsafe fn make_vram_chunk(&self, size: u64) -> Result<crate::RawChunk> {
        let ty = self
            .vram
            .device_local_type
            .ok_or(crate::Error::NoMemoryType(Kind::Vram))?;
        let mut flags =
            vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut prio = vk::MemoryPriorityAllocateInfoEXT::default().priority(0.25);
        let mut ai = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(ty)
            .push_next(&mut flags);
        if self.vram.has_priority {
            ai = ai.push_next(&mut prio);
        }
        let memory = unsafe { self.device.allocate_memory(&ai, None) }.map_err(|e| {
            if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY || e == vk::Result::ERROR_OUT_OF_HOST_MEMORY {
                crate::Error::OutOfMemory(Kind::Vram)
            } else {
                e.into()
            }
        })?;

        use vk::BufferUsageFlags as U;
        let usage = U::TRANSFER_SRC
            | U::TRANSFER_DST
            | U::SHADER_DEVICE_ADDRESS
            | U::STORAGE_BUFFER
            | U::UNIFORM_BUFFER
            | U::VERTEX_BUFFER
            | U::INDEX_BUFFER
            | U::INDIRECT_BUFFER
            | U::STORAGE_TEXEL_BUFFER
            | U::UNIFORM_TEXEL_BUFFER;
        let qfs = [self.queue_family, self.vram.copy_qf.unwrap_or(self.queue_family)];
        let mut bci = vk::BufferCreateInfo::default().size(size).usage(usage);
        if qfs[0] != qfs[1] {
            bci = bci
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&qfs);
        }
        let buffer = match unsafe { self.device.create_buffer(&bci, None) } {
            Ok(b) => b,
            Err(e) => {
                unsafe { self.device.free_memory(memory, None) };
                return Err(e.into());
            }
        };
        let req = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        let fail = |e: crate::Error| {
            unsafe {
                self.device.destroy_buffer(buffer, None);
                self.device.free_memory(memory, None);
            }
            e
        };
        if req.memory_type_bits & (1 << ty) == 0 {
            return Err(fail(crate::Error::NoMemoryType(Kind::Vram)));
        }
        if let Err(e) = unsafe { self.device.bind_buffer_memory(buffer, memory, 0) } {
            return Err(fail(e.into()));
        }
        let da = unsafe {
            self.device
                .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
        };
        Ok(crate::RawChunk {
            memory,
            buffer,
            backing: crate::os::Backing::none(),
            device_address: da,
        })
    }

    /// Reads `[off..off+out.len()]` from a `device_local` VRAM chunk via the copy engine without
    /// demoting the whole chunk.
    #[cfg(windows)]
    pub(crate) fn read_vram_chunk_range(&self, chunk_id: u32, off: u64, out: &mut [u8]) -> Result<()> {
        let ce = self
            .vram
            .copy_engine
            .as_ref()
            .ok_or(crate::Error::Invalid("no copy engine for VRAM read_backing"))?;
        let (buf, waits) = loop {
            let mut st = self.lock_state();
            let Some(c) = st.chunks.get(&chunk_id) else {
                return Err(crate::Error::UnknownBlock);
            };
            if !c.device_local {
                let b = c.backing;
                drop(st);
                return unsafe { b.read_at(off, out) };
            }
            if st.materializing.contains(&chunk_id) {
                let _st = self.idle.wait(st).unwrap();
                continue;
            }
            let buf = c.buffer;
            *st.busy_chunks.entry(chunk_id).or_insert(0) += 1;
            let waits = self.submitted_waits();
            break (buf, waits);
        };
        let r = ce.copy_range(&self.device, buf, off, out, &waits);
        let mut st = self.lock_state();
        if let Some(n) = st.busy_chunks.get_mut(&chunk_id) {
            *n -= 1;
            if *n == 0 {
                st.busy_chunks.remove(&chunk_id);
            }
        }
        self.idle.notify_all();
        r
    }

    #[cfg(windows)]
    fn submitted_waits(&self) -> Vec<(vk::Semaphore, u64)> {
        let (bind_q, reader_sem, reader_sub, bind_tl) = self.order().snapshot_waits();
        let mut waits = Vec::with_capacity(2);
        if bind_q > 0 && bind_tl != vk::Semaphore::null() {
            waits.push((bind_tl, bind_q));
        }
        if reader_sem != 0 && reader_sub > 0 {
            waits.push((<vk::Semaphore as vk::Handle>::from_raw(reader_sem), reader_sub));
        }
        waits
    }

    /// Migrates a pure `DEVICE_LOCAL` chunk to a committed host Win32 section, optionally
    /// importing it into GTT (or keeping it `cpu_only` if requested or if GTT is full).
    #[cfg(windows)]
    pub(crate) fn migrate_vram_to_host(&self, chunk_id: u32, import_into_gtt: bool) -> Result<bool> {
        let _send = self.send_after();
        let ce = self
            .vram
            .copy_engine
            .as_ref()
            .ok_or(crate::Error::Invalid("no copy engine for VRAM migration"))?;
        let (old_kind, size, old_buf, old_mem, waits) = loop {
            let mut st = self.lock_state();
            let Some(c) = st.chunks.get(&chunk_id) else {
                return Ok(false);
            };
            if !c.device_local {
                return Ok(true);
            }
            if st.materializing.contains(&chunk_id) || st.busy_chunks.contains_key(&chunk_id) {
                let _st = self.idle.wait(st).unwrap();
                continue;
            }
            let info = (c.kind, c.size, c.buffer, c.memory);
            st.materializing.insert(chunk_id);
            *st.busy_chunks.entry(chunk_id).or_insert(0) += 1;
            let waits = self.submitted_waits();
            break (info.0, info.1, info.2, info.3, waits);
        };

        let finish_claim = |st: &mut State| {
            st.materializing.remove(&chunk_id);
            if let Some(n) = st.busy_chunks.get_mut(&chunk_id) {
                *n -= 1;
                if *n == 0 {
                    st.busy_chunks.remove(&chunk_id);
                }
            }
            self.idle.notify_all();
        };

        let backing = match crate::os::Backing::create_section_reserved(size) {
            Ok(b) => b,
            Err(e) => {
                let mut st = self.lock_state();
                finish_claim(&mut st);
                return Err(e);
            }
        };
        if let Err(e) = unsafe { backing.commit_host() } {
            unsafe { backing.close() };
            let mut st = self.lock_state();
            finish_claim(&mut st);
            return Err(e);
        }
        let dst_slice = unsafe { std::slice::from_raw_parts_mut(backing.host_ptr as *mut u8, size as usize) };
        if let Err(e) = ce.copy_range(&self.device, old_buf, 0, dst_slice, &waits) {
            unsafe { backing.close() };
            let mut st = self.lock_state();
            finish_claim(&mut st);
            return Err(e);
        }

        let imported = if import_into_gtt && crate::evict::now_ms() >= self.lock_state().import_retry_at {
            let try_kind = |k: Kind| unsafe {
                match self.import_host_backing(k, backing) {
                    Ok(raw) => Ok((raw, k)),
                    Err(crate::Error::OutOfMemory(_)) if k == Kind::Vram && self.has_kind(Kind::GttWriteCombined) => {
                        self.import_host_backing(Kind::GttWriteCombined, backing)
                            .map(|raw| (raw, Kind::GttWriteCombined))
                    }
                    Err(e) => Err(e),
                }
            };
            match try_kind(old_kind) {
                Ok(v) => Some(v),
                Err(crate::Error::OutOfMemory(_)) if self.reclaim_for_oom(Some(chunk_id), size) => {
                    match try_kind(old_kind) {
                        Ok(v) => Some(v),
                        Err(crate::Error::OutOfMemory(_)) => None,
                        Err(e) => {
                            unsafe { backing.close() };
                            let mut st = self.lock_state();
                            finish_claim(&mut st);
                            return Err(e);
                        }
                    }
                }
                Err(crate::Error::OutOfMemory(_)) => None,
                Err(e) => {
                    unsafe { backing.close() };
                    let mut st = self.lock_state();
                    finish_claim(&mut st);
                    return Err(e);
                }
            }
        } else {
            None
        };

        let mut st = self.lock_state();
        self.vram.held.fetch_sub(size, Relaxed);
        self.touch.clear_flag(chunk_id, crate::evict::TOUCH_VRAM);
        self.touch.record(chunk_id, 0);
        st.stats.vram_demotions += 1;

        let mappings: Vec<(usize, u64, u64, Vec<u32>)> = st
            .chunks
            .get(&chunk_id)
            .map(|c| {
                c.mappings
                    .iter()
                    .filter_map(|&ms| {
                        st.maps.get(&ms).filter(|m| !st.in_host(ms, m.len)).map(|m| {
                            (ms, m.len, m.chunk_off, m.recs.iter().map(|&(r, _, _)| r).collect())
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        if let Some((raw, got_kind)) = imported {
            {
                let c = st.chunks.get_mut(&chunk_id).expect("chunk held by busy_chunks");
                c.device_local = false;
                c.backing = backing;
                c.memory = raw.memory;
                c.buffer = raw.buffer;
                c.device_address = raw.device_address;
                c.kind = got_kind;
            }
            if got_kind != old_kind {
                st.by_kind[old_kind.index()].retain(|&x| x != chunk_id);
                st.by_kind[got_kind.index()].push(chunk_id);
                self.used[old_kind.index()].fetch_sub(size, Relaxed);
                self.used[got_kind.index()].fetch_add(size, Relaxed);
                st.stats.spills += 1;
                for p in st.pools.values_mut() {
                    for slot in &mut p.backing {
                        if let Some((cid, k)) = slot {
                            if *cid == chunk_id {
                                *k = got_kind;
                            }
                        }
                    }
                }
            }
            self.held[got_kind.index()].fetch_add(size, Relaxed);
            for (ms, len, chunk_off, recs) in mappings {
                for r in recs {
                    self.lookup.set_memory(r, vk::Handle::as_raw(raw.memory));
                }
                let _ = self.queue_bind(&mut st, ms, len, raw.memory, chunk_off);
            }
        } else {
            {
                let c = st.chunks.get_mut(&chunk_id).expect("chunk held by busy_chunks");
                c.device_local = false;
                c.backing = backing;
                c.memory = vk::DeviceMemory::null();
                c.buffer = vk::Buffer::null();
                c.device_address = 0;
            }
            st.cpu_only.insert(chunk_id);
            for (ms, len, _, recs) in mappings {
                for r in recs {
                    self.lookup.set_memory(r, 0);
                }
                let _ = self.queue_bind(&mut st, ms, len, vk::DeviceMemory::null(), 0);
            }
        }

        unsafe { self.bury_gpu_only(&mut st, None, old_buf, old_mem, size, true) };
        finish_claim(&mut st);
        drop(st);
        self.send(true);
        Ok(true)
    }

    #[cfg(not(windows))]
    pub(crate) fn migrate_vram_to_host(&self, _chunk_id: u32, _import_into_gtt: bool) -> Result<bool> {
        Ok(true)
    }

    /// Background sweep on `umem-binds` to demote cold or unviewed `device_local` chunks to
    /// `cpu_only` host RAM when card VRAM approaches budget (leaving headroom for render targets).
    #[cfg(windows)]
    pub(crate) fn maybe_reclaim_vram_background(&self) {
        if self.vram.held.load(Relaxed) == 0 {
            return;
        }
        let v = self.device_vram_budget();
        if v.heap_budget == 0 {
            return;
        }
        let v_eff = v.heap_usage.saturating_sub(self.vram.buried_bytes.load(Relaxed));
        let high = v.heap_budget.saturating_sub(VRAM_PRESSURE_HEADROOM_MIB * crate::MIB);
        let soft = v.heap_budget * 70 / 100;
        let (target_bytes, allow_viewed) = if v_eff > high {
            let low = v.heap_budget.saturating_sub(VRAM_HEADROOM_MIB * crate::MIB);
            (v_eff.saturating_sub(low), true)
        } else if v_eff > soft {
            (v_eff.saturating_sub(soft), false)
        } else {
            return;
        };

        let now = crate::evict::now_ms();
        let now_wrapped = now & crate::evict::TOUCH_TIME_MASK;
        let cur_frame = self.touch.present_gen();
        let cur_frame_wrapped = cur_frame & crate::evict::FRAME_WRAP_MASK;
        let allow_viewed = allow_viewed && !self.touch.evict_paused() && !self.order().has_unsubmitted_reader() && cur_frame > 0;
        let mut cands: Vec<(u8, u64, u32)> = {
            let st = crate::lockwait::lock(&self.state).unwrap();
            st.chunks
                .iter()
                .filter_map(|(&id, c)| {
                    if !c.device_local
                        || st.materializing.contains(&id)
                        || st.busy_chunks.contains_key(&id)
                    {
                        return None;
                    }
                    let t = self.touch.get(id);
                    if (t & crate::evict::TOUCH_PINNED) != 0 {
                        return None;
                    }
                    let last = t & crate::evict::TOUCH_TIME_MASK;
                    let age_ms = now_wrapped.wrapping_sub(last) & crate::evict::TOUCH_TIME_MASK;
                    let last_frame = (t & crate::evict::TOUCH_FRAME_MASK) >> crate::evict::TOUCH_FRAME_SHIFT;
                    let age_frames = cur_frame_wrapped.wrapping_sub(last_frame) & crate::evict::FRAME_WRAP_MASK;
                    if c.title_views == 0 {
                        Some((1u8, last, id))
                    } else if allow_viewed && age_ms >= 1000 && age_frames >= 4 {
                        Some((2u8, last, id))
                    } else {
                        None
                    }
                })
                .collect()
        };
        cands.sort_unstable();

        let (mut demoted, mut bytes) = (0u64, 0u64);
        for (_, _, cid) in cands {
            if demoted >= 16 || bytes >= target_bytes {
                break;
            }
            let sz = {
                let st = crate::lockwait::lock(&self.state).unwrap();
                st.chunks.get(&cid).map_or(0, |c| c.size)
            };
            if self.migrate_vram_to_host(cid, false).unwrap_or(false) {
                demoted += 1;
                bytes += sz;
            }
        }
        if demoted > 0 {
            let n = VRAM_DEMOTE_LOGS.fetch_add(demoted, Relaxed) + demoted;
            if n <= 8 || n % 64 < demoted {
                self.log(&format!(
                    "umem: VRAM pressure demote {demoted} chunks ({} MiB, VRAM {}/{} MiB)",
                    bytes >> 20,
                    v.heap_usage >> 20,
                    v.heap_budget >> 20
                ));
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use crate::{Config, Kind, Memory, MIB};
    use ash::vk;

    #[test]
    fn windows_gpu_only_pool_uses_device_vram_and_zero_gtt() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 16 * MIB, 4 * MIB).expect("create_pool");
        let gpu_va = crate::reserve(None, 4 * MIB).expect("reserve gpu view");

        m.pool_view_gpu_only(pool, 0, 4 * MIB, gpu_va, None)
            .expect("pool_view_gpu_only");
        assert_eq!(m.budget(Kind::GttCached).held, 0, "GTT must stay 0 when placed in card VRAM");
        assert_eq!(m.device_vram_budget().held, 4 * MIB, "card VRAM held should count the 4 MiB chunk");
        assert_eq!(m.stats().vram_chunks, 1);

        let loc = m.locate(gpu_va).expect("locate gpu_va");
        assert!(m.wait_binds(5_000_000_000));

        // Write a pattern from the GPU directly into the DEVICE_LOCAL chunk, then peek via read_backing.
        unsafe {
            let d = m.device();
            let q = d.get_device_queue(m.queue_family(), 0);
            let cp = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(m.queue_family()),
                    None,
                )
                .unwrap();
            let cb = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(cp)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .unwrap()[0];
            d.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .unwrap();
            d.cmd_fill_buffer(cb, loc.buffer, loc.offset + 256, 64, 0xA55A_3C96);
            let mb = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
            d.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[mb],
                &[],
                &[],
            );
            d.end_command_buffer(cb).unwrap();
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            m.queue_submit(q, &[cb], None, fence).unwrap();
            d.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            d.destroy_fence(fence, None);
            d.destroy_command_pool(cp, None);
        }

        let mut buf = [0u8; 16];
        m.read_backing(gpu_va + 256, &mut buf).expect("read_backing from VRAM");
        for chunk in buf.chunks_exact(4) {
            assert_eq!(u32::from_le_bytes(chunk.try_into().unwrap()), 0xA55A_3C96);
        }
        // read_backing must not demote the chunk.
        assert_eq!(m.device_vram_budget().held, 4 * MIB);

        m.unview(gpu_va, 4 * MIB).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
        assert_eq!(m.device_vram_budget().held, 0);
    }

    #[test]
    fn windows_vram_chunk_migrates_losslessly_on_cpu_pool_view() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let gpu_va = crate::reserve(None, 4 * MIB).expect("reserve gpu view");
        let cpu_va = crate::reserve(None, 4 * MIB).expect("reserve cpu view");

        m.pool_view_gpu_only(pool, 0, 4 * MIB, gpu_va, None)
            .expect("pool_view_gpu_only");
        assert_eq!(m.device_vram_budget().held, 4 * MIB);

        let loc = m.locate(gpu_va).expect("locate gpu_va");
        assert!(m.wait_binds(5_000_000_000));
        unsafe {
            let d = m.device();
            let q = d.get_device_queue(m.queue_family(), 0);
            let cp = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(m.queue_family()),
                    None,
                )
                .unwrap();
            let cb = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(cp)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .unwrap()[0];
            d.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .unwrap();
            d.cmd_fill_buffer(cb, loc.buffer, loc.offset, 4 * MIB, 0xCAFE_7788);
            let mb = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ);
            d.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[mb],
                &[],
                &[],
            );
            d.end_command_buffer(cb).unwrap();
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            m.queue_submit(q, &[cb], None, fence).unwrap();
            d.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            d.destroy_fence(fence, None);
            d.destroy_command_pool(cp, None);
        }

        // Mapping a CPU view migrates the entire 4 MiB chunk losslessly to GTT host RAM.
        m.pool_view(pool, 0, 4 * MIB, cpu_va).expect("cpu pool_view triggers migration");
        assert_eq!(m.device_vram_budget().held, 0, "VRAM released after migration");
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB, "chunk migrated into GTT");
        assert_eq!(m.stats().vram_demotions, 1);
        unsafe {
            assert_eq!((cpu_va as *const u32).read_volatile(), 0xCAFE_7788);
            assert_eq!(
                ((cpu_va + (4 * MIB as usize) - 4) as *const u32).read_volatile(),
                0xCAFE_7788
            );
            (cpu_va as *mut u32).write_volatile(0x1357_2468);
        }

        // The existing GPU view now points to the migrated host memory (`gpu_va` reads the CPU write).
        let mut peek = [0u8; 4];
        m.read_backing(gpu_va, &mut peek).expect("read_backing after migration");
        assert_eq!(u32::from_le_bytes(peek), 0x1357_2468);

        m.unview(cpu_va, 4 * MIB).expect("unview cpu");
        m.unview(gpu_va, 4 * MIB).expect("unview gpu");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_vram_pressure_demote_to_cpu_only_frees_vram_and_zero_gtt() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let gpu_va = crate::reserve(None, 4 * MIB).expect("reserve gpu view");

        m.pool_view_gpu_only(pool, 0, 4 * MIB, gpu_va, None)
            .expect("pool_view_gpu_only");
        let cid = crate::evict::chunk_from_backing(m.backing_of(gpu_va).unwrap().0).unwrap();

        let loc = m.locate(gpu_va).expect("locate gpu_va");
        assert!(m.wait_binds(5_000_000_000));
        unsafe {
            let d = m.device();
            let q = d.get_device_queue(m.queue_family(), 0);
            let cp = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(m.queue_family()),
                    None,
                )
                .unwrap();
            let cb = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(cp)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .unwrap()[0];
            d.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .unwrap();
            d.cmd_fill_buffer(cb, loc.buffer, loc.offset + 128, 32, 0x55AA_9911);
            d.end_command_buffer(cb).unwrap();
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            m.queue_submit(q, &[cb], None, fence).unwrap();
            d.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            d.destroy_fence(fence, None);
            d.destroy_command_pool(cp, None);
        }

        // Demote under pressure with `import_into_gtt = false`: 0 VRAM and 0 WDDM GTT, data kept in RAM.
        assert!(m.migrate_vram_to_host(cid, false).expect("demote to cpu_only"));
        assert_eq!(m.device_vram_budget().held, 0);
        assert_eq!(m.budget(Kind::GttCached).held, 0);
        assert!(m.locate(gpu_va).is_some(), "re-imports into GTT on subsequent GPU use");
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);

        let mut verify = [0u8; 4];
        m.read_backing(gpu_va + 128, &mut verify).expect("read_backing");
        assert_eq!(u32::from_le_bytes(verify), 0x55AA_9911);

        m.unview(gpu_va, 4 * MIB).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_vram_memory_of_migrates_and_pins() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let gpu_va = crate::reserve(None, 4 * MIB).expect("reserve gpu view");

        m.pool_view_gpu_only(pool, 0, 4 * MIB, gpu_va, None)
            .expect("pool_view_gpu_only");
        assert_eq!(m.device_vram_budget().held, 4 * MIB);

        let (_mem, off, rem, ty) = m.memory_of(gpu_va).expect("memory_of migrates to host and pins");
        assert_eq!(off, 0);
        assert_eq!(rem, 4 * MIB);
        assert_eq!(ty, m.memory_type(Kind::GttCached).unwrap());
        assert_eq!(m.device_vram_budget().held, 0);
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);

        let cid = crate::evict::chunk_from_backing(m.backing_of(gpu_va).unwrap().0).unwrap();
        let evicted = {
            let mut st = m.lock_state();
            m.evict_chunk_locked(&mut st, cid).unwrap()
        };
        assert!(evicted.is_none(), "chunk pinned by memory_of must not be evictable");

        m.unview(gpu_va, 4 * MIB).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
    }
}
