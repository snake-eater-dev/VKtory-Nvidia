//! Windows first-touch lazy Vulkan import for `umem` pool chunks.
//!
//! On Windows, WDDM caps Shared System GPU Memory (`memoryHeaps[1]`) at 50% of physical RAM
//! (~7.96 GiB on a 16 GB machine). The title reserves and maps its entire 6.2 GB `TileHeap` pool
//! into virtual address space at boot even though 0 MB is used at boot and only ~2.2 GB is touched
//! in-world. Backing pool chunks as `SEC_RESERVE` sections (0 bytes of RAM, pagefile commit, and
//! WDDM GPU memory) and importing each chunk via `VK_EXT_external_memory_host` on first CPU fault
//! (VEH) or first GPU reference keeps WDDM usage strictly proportional to touched memory.

use crate::{Error, Kind, Memory, Result, State};
use ash::vk;
use std::sync::atomic::Ordering::Relaxed;

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::{Once, OnceLock, RwLock};
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };

    fn registry() -> &'static RwLock<Vec<usize>> {
        static REG: OnceLock<RwLock<Vec<usize>>> = OnceLock::new();
        REG.get_or_init(|| RwLock::new(Vec::new()))
    }

    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let addr = r.ExceptionInformation[1];
        let guard = registry().read().unwrap_or_else(|e| e.into_inner());
        for &ptr in guard.iter() {
            // SAFETY: registered while `Memory` is alive and removed under `write()` in `Memory::drop`.
            let mem = unsafe { &*(ptr as *const Memory) };
            if mem.handle_fault(addr) {
                return EXCEPTION_CONTINUE_EXECUTION;
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    pub(crate) fn register(mem: &Memory) {
        static VEH: Once = Once::new();
        VEH.call_once(|| unsafe {
            AddVectoredExceptionHandler(1, Some(on_fault));
        });
        let ptr = mem as *const Memory as usize;
        {
            let r = registry().read().unwrap_or_else(|e| e.into_inner());
            if r.contains(&ptr) {
                return;
            }
        }
        let mut w = registry().write().unwrap_or_else(|e| e.into_inner());
        if !w.contains(&ptr) {
            w.push(ptr);
        }
    }

    pub(crate) fn unregister(mem: &Memory) {
        let ptr = mem as *const Memory as usize;
        let mut w = registry().write().unwrap_or_else(|e| e.into_inner());
        w.retain(|&p| p != ptr);
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;
    pub(crate) fn register(_mem: &Memory) {}
    pub(crate) fn unregister(_mem: &Memory) {}
}

pub(crate) use win::{register, unregister};

impl Memory {
    /// Handles a CPU `EXCEPTION_ACCESS_VIOLATION` at `addr`: if `addr` lies in a lazy `umem`
    /// mapping, materializes its chunk (commits Win32 backing, imports via
    /// `VK_EXT_external_memory_host`, binds all title views, commits CPU views) and returns `true`.
    #[cfg(windows)]
    pub fn handle_fault(&self, addr: usize) -> bool {
        let Some(d) = self.lookup.get(addr as u64) else {
            return false;
        };
        if d.memory != 0 {
            // Another thread may have materialized the chunk right as this thread faulted;
            // only claim the fault if the page is now committed RW (leave watch.rs guards alone).
            return crate::os::is_committed_rw(addr);
        }
        match self.ensure_materialized_at(addr) {
            Ok(true) => crate::os::is_committed_rw(addr),
            Ok(false) => false,
            // The driver refused the import (GPU memory full): `materialize_chunk` committed the chunk's CPU
            // views instead (`cpu_only_fallback`, which logs), so the title's access goes on.
            Err(Error::OutOfMemory(_)) => crate::os::is_committed_rw(addr),
            Err(e) => {
                self.log(&format!("umem: lazy materialize failed at {addr:#x}: {e}"));
                false
            }
        }
    }

    #[cfg(not(windows))]
    pub fn handle_fault(&self, _addr: usize) -> bool {
        false
    }

    /// Ensures the chunk backing `addr` is imported into Vulkan and its CPU views are committed.
    /// Returns `Ok(true)` if `addr` is in a `umem` mapping (now materialized), `Ok(false)` if not mapped.
    pub fn ensure_materialized_at(&self, addr: usize) -> Result<bool> {
        let chunk_id = {
            let st = self.lock_state();
            let Some((&ms, m)) = st.maps.range(..=addr).next_back() else {
                return Ok(false);
            };
            if addr >= ms + m.len as usize {
                return Ok(false);
            }
            if st.chunks[&m.chunk].memory != vk::DeviceMemory::null() {
                return Ok(true);
            }
            m.chunk
        };
        self.materialize_chunk(chunk_id)
    }

    /// Ensures every lazy `umem` mapping overlapping `[start, start + len)` is materialized.
    /// Returns `Ok(true)` if at least one lazy chunk was materialized (or was already mapped & RW).
    /// A chunk the driver refused (GPU memory full) does not stop the walk: the others are still
    /// materialized, then `Err(OutOfMemory)` reports it (its CPU views are committed: `cpu_only_fallback`).
    pub fn ensure_materialized_range(&self, start: usize, len: u64) -> Result<bool> {
        let end = (start as u64).saturating_add(len.max(1));
        let mut at = start as u64;
        let mut touched = false;
        let mut refused = None;
        while at < end {
            match self.lookup.get_or_gap(at) {
                Ok(d) => {
                    if d.memory == 0 {
                        match self.ensure_materialized_at(at as usize) {
                            Ok(true) => touched = true,
                            Ok(false) => {}
                            Err(Error::OutOfMemory(k)) => refused = Some(k),
                            Err(e) => return Err(e),
                        }
                    }
                    at = d.start.saturating_add(d.len).max(at + 1);
                }
                Err(next) => {
                    if next <= at {
                        break;
                    }
                    at = next;
                }
            }
        }
        match refused {
            Some(k) => Err(Error::OutOfMemory(k)),
            None => Ok(touched),
        }
    }

    /// Materializes every lazy chunk in `ids` (for GPU-only or `host_range` pool views).
    pub(crate) fn materialize_chunks(&self, ids: &[u32]) -> Result<()> {
        for &id in ids {
            self.materialize_chunk(id)?;
        }
        Ok(())
    }

    /// Commits a lazy chunk's Win32 `SEC_RESERVE` backing, imports it into Vulkan, updates all
    /// `lookup` records and CPU views of that chunk, and queues its sparse binds.
    #[cfg(windows)]
    pub(crate) fn materialize_chunk(&self, chunk_id: u32) -> Result<bool> {
        let _send = self.send_after();
        let (kind, backing, size, skipped) = loop {
            let mut st = self.lock_state();
            let Some(c) = st.chunks.get(&chunk_id) else {
                return Ok(false);
            };
            if c.memory != vk::DeviceMemory::null() {
                return Ok(true);
            }
            if st.materializing.contains(&chunk_id) || st.busy_chunks.contains_key(&chunk_id) {
                st = self.idle.wait(st).unwrap();
                continue;
            }
            // The driver refused an import a moment ago (GPU memory full): no import this time. A chunk
            // refused before answers at once (the GPU lookups that ask again would each pay for a failing
            // vkAllocateMemory); a new one is still committed for the CPU below (`cpu_only_fallback`).
            let skipped = crate::evict::now_ms() < st.import_retry_at;
            if skipped && st.cpu_only.contains(&chunk_id) {
                return Err(Error::OutOfMemory(c.kind));
            }
            let info = (c.kind, c.backing, c.size, skipped);
            st.materializing.insert(chunk_id);
            *st.busy_chunks.entry(chunk_id).or_insert(0) += 1;
            break info;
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

        let committed = unsafe { backing.commit_host() };
        let host_ok = committed.is_ok();
        let try_import = |kind: Kind| unsafe {
            match self.import_host_backing(kind, backing) {
                Ok(raw) => Ok((raw, kind)),
                Err(Error::OutOfMemory(_)) if kind == Kind::Vram && self.has_kind(Kind::GttWriteCombined) => {
                    self.import_host_backing(Kind::GttWriteCombined, backing)
                        .map(|raw| (raw, Kind::GttWriteCombined))
                }
                Err(e) => Err(e),
            }
        };
        let imported = match committed {
            Err(e) => Err(e),
            Ok(()) if skipped => Err(Error::OutOfMemory(kind)),
            Ok(()) => match try_import(kind) {
                Err(Error::OutOfMemory(_)) if self.reclaim_for_oom(Some(chunk_id), size) => try_import(kind),
                other => other,
            },
        };

        let (raw, got_kind) = match imported {
            Ok(v) => v,
            Err(e) => {
                let mut st = self.lock_state();
                if host_ok && matches!(e, Error::OutOfMemory(_)) {
                    if !skipped {
                        st.import_retry_at = crate::evict::now_ms() + IMPORT_BACKOFF_MS;
                    }
                    self.cpu_only_fallback(&mut st, chunk_id);
                }
                finish_claim(&mut st);
                return Err(e);
            }
        };

        let mut st = self.lock_state();
        let was_cpu_only = st.cpu_only.remove(&chunk_id);
        if was_cpu_only {
            st.stats.chunks_reimported += 1;
            let n = CPU_ONLY_RECOVERED.fetch_add(1, Relaxed) + 1;
            if n <= 8 || n % 64 == 0 {
                self.log(&format!("umem: chunk {chunk_id} kept CPU-only before is in GPU memory now ({n} so far)"));
            }
        }
        self.touch.record(chunk_id, 0);
        let old_kind = {
            let c = st.chunks.get_mut(&chunk_id).expect("chunk held by busy_chunks");
            let old = c.kind;
            c.kind = got_kind;
            c.memory = raw.memory;
            c.buffer = raw.buffer;
            c.device_address = raw.device_address;
            old
        };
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

        let mappings: Vec<(usize, u64, u64, bool, Vec<(u32, u64, u64)>)> = st
            .chunks
            .get(&chunk_id)
            .map(|c| {
                c.mappings
                    .iter()
                    .filter_map(|&ms| st.maps.get(&ms).map(|m| (ms, m.len, m.chunk_off, m.cpu, m.recs.clone())))
                    .collect()
            })
            .unwrap_or_default();

        let mut view_err = Ok(());
        for (ms, len, chunk_off, cpu, recs) in mappings {
            if cpu && !was_cpu_only {
                if let Err(e) = unsafe { crate::os::commit_view(ms, len) } {
                    view_err = Err(e);
                }
            }
            if !st.in_host(ms, len) {
                for (r, _, _) in recs {
                    self.lookup.set_memory(r, vk::Handle::as_raw(raw.memory));
                }
                if let Err(e) = self.queue_bind(&mut st, ms, len, raw.memory, chunk_off) {
                    view_err = Err(e);
                }
            }
        }
        finish_claim(&mut st);
        view_err.map(|()| true)
    }

    #[cfg(not(windows))]
    pub(crate) fn materialize_chunk(&self, _chunk_id: u32) -> Result<bool> {
        Ok(true)
    }

    /// Commits Win32 backing and existing CPU views for `ids` without importing into Vulkan
    /// (used for `host_range` pool views that no GPU shader reads directly).
    #[cfg(windows)]
    pub(crate) fn ensure_cpu_only_chunks(&self, ids: &[u32]) -> Result<()> {
        for &chunk_id in ids {
            self.ensure_cpu_only_chunk(chunk_id)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn ensure_cpu_only_chunk(&self, chunk_id: u32) -> Result<()> {
        let backing = loop {
            let mut st = self.lock_state();
            let Some(c) = st.chunks.get(&chunk_id) else {
                return Ok(());
            };
            let backing = c.backing;
            if c.memory != vk::DeviceMemory::null() || st.cpu_only.contains(&chunk_id) {
                return Ok(());
            }
            if st.materializing.contains(&chunk_id) || st.busy_chunks.contains_key(&chunk_id) {
                let _st = self.idle.wait(st).unwrap();
                continue;
            }
            st.materializing.insert(chunk_id);
            *st.busy_chunks.entry(chunk_id).or_insert(0) += 1;
            break backing;
        };
        let committed = unsafe { backing.commit_host() };
        let mut st = self.lock_state();
        if committed.is_ok() && st.chunks.get(&chunk_id).is_some_and(|c| c.memory == vk::DeviceMemory::null()) {
            st.cpu_only.insert(chunk_id);
            let views: Vec<(usize, u64)> = st
                .chunks
                .get(&chunk_id)
                .map(|c| {
                    c.mappings
                        .iter()
                        .filter_map(|&ms| st.maps.get(&ms).filter(|m| m.cpu).map(|m| (ms, m.len)))
                        .collect()
                })
                .unwrap_or_default();
            for (ms, len) in views {
                let _ = unsafe { crate::os::commit_view(ms, len) };
            }
        }
        st.materializing.remove(&chunk_id);
        if let Some(n) = st.busy_chunks.get_mut(&chunk_id) {
            *n -= 1;
            if *n == 0 {
                st.busy_chunks.remove(&chunk_id);
            }
        }
        self.idle.notify_all();
        committed
    }

    /// The driver refused to import lazy chunk `chunk_id` (WDDM's shared GPU memory is full): commits its
    /// CPU views anyway, so the title's CPU reads and writes go on instead of faulting with nothing to take
    /// the fault, and books it in `State::cpu_only`. The GPU sees no memory there (nothing is bound: it
    /// reads zeros) until a later import succeeds: the GPU lookups (`locate`, `memory_of`, `backing_of`)
    /// try again, at most once per `IMPORT_BACKOFF_MS` while the driver keeps refusing. The section's
    /// pages stay the same, so what the title wrote meanwhile is there once imported. Views mapped after
    /// this are committed by `map_pieces`.
    #[cfg(windows)]
    fn cpu_only_fallback(&self, st: &mut State, chunk_id: u32) {
        if !st.cpu_only.insert(chunk_id) {
            return;
        }
        let views: Vec<(usize, u64)> = st
            .chunks
            .get(&chunk_id)
            .map(|c| {
                c.mappings
                    .iter()
                    .filter_map(|&ms| st.maps.get(&ms).filter(|m| m.cpu).map(|m| (ms, m.len)))
                    .collect()
            })
            .unwrap_or_default();
        let failed = views.iter().filter(|&&(ms, len)| unsafe { crate::os::commit_view(ms, len) }.is_err()).count();
        let n = CPU_ONLY_FALLBACKS.fetch_add(1, Relaxed) + 1;
        if n <= 8 || n % 64 == 0 || failed > 0 {
            let held_mb: u64 = self.held.iter().map(|h| h.load(Relaxed)).sum::<u64>() >> 20;
            self.log(&format!(
                "umem: GPU memory full ({held_mb} MiB held): chunk {chunk_id} kept CPU-only, the GPU reads zeros there until an import succeeds ({n} chunks so far, {} back in GPU memory; views that failed to commit {failed})",
                CPU_ONLY_RECOVERED.load(Relaxed)
            ));
        }
    }
}

/// After the driver refuses an import for lack of memory, no lazy import is tried for this long
/// (`State::import_retry_at`; chunks touched meanwhile are kept CPU-only, `Memory::cpu_only_fallback`).
#[cfg(windows)]
const IMPORT_BACKOFF_MS: u64 = 250;
/// Chunks kept CPU-only so far, and of them the ones imported later (for the log lines only).
#[cfg(windows)]
static CPU_ONLY_FALLBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(windows)]
static CPU_ONLY_RECOVERED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn windows_lazy_pool_exceeds_wddm_cap_and_materializes_on_first_touch() {
        use crate::{Config, Kind, Memory, GIB, MIB};
        use ash::vk;

        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        // Reserve 10 GiB pool (exceeds 7.96 GiB WDDM shared GPU heap on 16 GB RAM!) in 4 MiB chunks.
        let pool_bytes = 10 * GIB;
        let view_bytes = 256 * MIB; // 64 chunks of 4 MiB
        let pool = m.create_pool(Kind::GttCached, pool_bytes, 4 * MIB).expect("create_pool");
        let base = crate::reserve(Some(0x10_0000_0000usize), view_bytes)
            .or_else(|_| crate::reserve(None, view_bytes))
            .expect("reserve placeholder");

        // Map 256 MiB view: must allocate 0 bytes of Vulkan device memory!
        m.pool_view(pool, 0, view_bytes, base).expect("lazy pool_view");
        assert_eq!(m.budget(Kind::GttCached).held, 0, "lazy pool_view must not import Vulkan memory");

        // read_backing on an untouched chunk must return zeros without materializing it.
        let mut z = [0xAAu8; 64];
        m.read_backing(base + (100 * MIB) as usize, &mut z).expect("read_backing untouched");
        assert_eq!(z, [0u8; 64]);
        assert_eq!(m.budget(Kind::GttCached).held, 0, "read_backing must not materialize untouched chunk");

        // CPU first-touch write to chunk #10 (at +40 MiB): triggers VEH -> imports ONLY that 4 MiB chunk!
        let p10 = (base + (40 * MIB) as usize) as *mut u32;
        unsafe {
            p10.write_volatile(0xCAFE_BABEu32);
            assert_eq!(p10.read_volatile(), 0xCAFE_BABEu32);
        }
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB, "exactly one 4 MiB chunk imported on CPU touch");

        // Verify GPU sees the bytes written to chunk #10 through the sparse title window!
        let loc = m.locate(p10 as usize).expect("locate materialized chunk #10");
        let (wait_tl, wait_val) = m.bind_wait().unwrap_or((vk::Semaphore::null(), 0));
        let dev = m.device();
        unsafe {
            let staging_buf = dev
                .create_buffer(&vk::BufferCreateInfo::default().size(4096).usage(vk::BufferUsageFlags::TRANSFER_DST), None)
                .unwrap();
            let req = dev.get_buffer_memory_requirements(staging_buf);
            let mp = m.instance().get_physical_device_memory_properties(m.physical_device());
            let host_ty = (0..mp.memory_type_count)
                .find(|&i| {
                    req.memory_type_bits & (1 << i) != 0
                        && mp.memory_types[i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)
                })
                .unwrap();
            let staging_mem = dev
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(host_ty), None)
                .unwrap();
            dev.bind_buffer_memory(staging_buf, staging_mem, 0).unwrap();

            let cp = dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(m.queue_family()), None).unwrap();
            let cb = dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(cp).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1)).unwrap()[0];
            dev.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
            dev.cmd_copy_buffer(cb, loc.buffer, staging_buf, &[vk::BufferCopy { src_offset: loc.offset, dst_offset: 0, size: 4 }]);
            dev.end_command_buffer(cb).unwrap();

            let q = dev.get_device_queue(m.queue_family(), 0);
            let cbs = [cb];
            let waits = [wait_tl];
            let wvals = [wait_val];
            let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
            let mut tsi = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wvals);
            let si = if wait_val > 0 {
                vk::SubmitInfo::default().wait_semaphores(&waits).wait_dst_stage_mask(&stages).command_buffers(&cbs).push_next(&mut tsi)
            } else {
                vk::SubmitInfo::default().command_buffers(&cbs)
            };
            dev.queue_submit(q, &[si], vk::Fence::null()).unwrap();
            dev.queue_wait_idle(q).unwrap();

            let ptr = dev.map_memory(staging_mem, 0, 4, vk::MemoryMapFlags::empty()).unwrap() as *const u32;
            assert_eq!(ptr.read_volatile(), 0xCAFE_BABEu32, "RTX 3070 read back lazily materialized chunk");
            dev.unmap_memory(staging_mem);
            dev.destroy_command_pool(cp, None);
            dev.destroy_buffer(staging_buf, None);
            dev.free_memory(staging_mem, None);
        }

        // GPU-first touch on chunk #50 (at +200 MiB) via locate(): imports chunk #50 and makes CPU view RW.
        let p50 = (base + (200 * MIB) as usize) as *mut u32;
        assert!(m.locate(p50 as usize).is_some());
        assert_eq!(m.budget(Kind::GttCached).held, 8 * MIB, "GPU-first locate imported chunk #50");
        unsafe {
            p50.write_volatile(0x1234_5678u32);
            assert_eq!(p50.read_volatile(), 0x1234_5678u32);
        }

        m.destroy_pool(pool).expect("destroy_pool");
        assert_eq!(m.budget(Kind::GttCached).held, 0, "all lazy and materialized chunks freed");
    }

    #[cfg(windows)]
    #[test]
    fn windows_lazy_commit_imports_only_touched_chunks_and_coalesces_on_decommit() {
        use crate::{Config, Kind, Memory, MIB};
        use ash::vk;
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

        let mut cfg = Config::default();
        cfg.lazy_commit_chunk = Some(4 * MIB);
        let m = Memory::new(cfg).expect("umem::Memory::new");

        // Non-multiple of 4 MiB (19 MiB = 4x 4 MiB + 1x 3 MiB tail, like the title's 2,199 MiB heap).
        let bytes = 19 * MIB;
        let base = crate::reserve(Some(0x18_0000_0000usize), bytes)
            .or_else(|_| crate::reserve(None, bytes))
            .expect("reserve placeholder");

        let blk = m.commit(Kind::Vram, base, bytes).expect("lazy commit");
        assert_eq!(blk.extents.len(), 5, "4x 4 MiB + 1x 3 MiB tail");
        assert_eq!(m.budget(Kind::Vram).held, 0, "lazy commit must not import Vulkan memory upfront");

        // Untouched read_backing returns zeros without materializing.
        let mut z = [0x55u8; 64];
        m.read_backing(base + (17 * MIB) as usize, &mut z).expect("read_backing untouched tail");
        assert_eq!(z, [0u8; 64]);
        assert_eq!(m.budget(Kind::Vram).held, 0);

        // CPU first-touch on chunk #2 (+8 MiB): VEH imports only that 4 MiB chunk.
        let p2 = (base + (8 * MIB) as usize) as *mut u32;
        unsafe {
            p2.write_volatile(0xDEAD_BEEFu32);
            assert_eq!(p2.read_volatile(), 0xDEAD_BEEFu32);
        }
        assert_eq!(m.budget(Kind::Vram).held, 4 * MIB);

        // Verify GPU reads the lazily materialized chunk through the sparse window.
        let loc = m.locate(p2 as usize).expect("locate chunk #2");
        let (wait_tl, wait_val) = m.bind_wait().unwrap_or((vk::Semaphore::null(), 0));
        let dev = m.device();
        unsafe {
            let staging_buf = dev
                .create_buffer(&vk::BufferCreateInfo::default().size(4096).usage(vk::BufferUsageFlags::TRANSFER_DST), None)
                .unwrap();
            let req = dev.get_buffer_memory_requirements(staging_buf);
            let mp = m.instance().get_physical_device_memory_properties(m.physical_device());
            let host_ty = (0..mp.memory_type_count)
                .find(|&i| {
                    req.memory_type_bits & (1 << i) != 0
                        && mp.memory_types[i as usize]
                            .property_flags
                            .contains(vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)
                })
                .unwrap();
            let staging_mem = dev
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(host_ty), None)
                .unwrap();
            dev.bind_buffer_memory(staging_buf, staging_mem, 0).unwrap();
            let cp = dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(m.queue_family()), None).unwrap();
            let cb = dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(cp).level(vk::CommandBufferLevel::PRIMARY).command_buffer_count(1)).unwrap()[0];
            dev.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
            dev.cmd_copy_buffer(cb, loc.buffer, staging_buf, &[vk::BufferCopy { src_offset: loc.offset, dst_offset: 0, size: 4 }]);
            dev.end_command_buffer(cb).unwrap();
            let q = dev.get_device_queue(m.queue_family(), 0);
            let cbs = [cb];
            let waits = [wait_tl];
            let wvals = [wait_val];
            let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
            let mut tsi = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wvals);
            let si = if wait_val > 0 {
                vk::SubmitInfo::default().wait_semaphores(&waits).wait_dst_stage_mask(&stages).command_buffers(&cbs).push_next(&mut tsi)
            } else {
                vk::SubmitInfo::default().command_buffers(&cbs)
            };
            dev.queue_submit(q, &[si], vk::Fence::null()).unwrap();
            dev.queue_wait_idle(q).unwrap();
            let ptr = dev.map_memory(staging_mem, 0, 4, vk::MemoryMapFlags::empty()).unwrap() as *const u32;
            assert_eq!(ptr.read_volatile(), 0xDEAD_BEEFu32, "GPU read back lazy commit chunk #2");
            dev.unmap_memory(staging_mem);
            dev.destroy_command_pool(cp, None);
            dev.destroy_buffer(staging_buf, None);
            dev.free_memory(staging_mem, None);
        }

        // GPU-first touch on the 3 MiB tail chunk (+17 MiB): imports only that 3 MiB chunk.
        let p_tail = (base + (17 * MIB) as usize) as *mut u32;
        assert!(m.locate(p_tail as usize).is_some());
        assert_eq!(m.budget(Kind::Vram).held, 7 * MIB);
        unsafe {
            p_tail.write_volatile(0xCAFE_1234u32);
            assert_eq!(p_tail.read_volatile(), 0xCAFE_1234u32);
        }

        // Decommit frees all chunks and coalesces all 5 sub-placeholders so VirtualFree(MEM_RELEASE) succeeds.
        m.decommit(&blk).expect("decommit lazy block");
        assert_eq!(m.budget(Kind::Vram).held, 0);
        assert_ne!(unsafe { VirtualFree(base as *mut std::ffi::c_void, 0, MEM_RELEASE) }, 0, "coalesced placeholder released cleanly");
    }

    #[cfg(windows)]
    #[test]
    fn windows_placeholder_split_and_coalesce_overlapping_views() {
        use crate::{Config, KIB, Kind, Memory, MIB};
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
        const MEM_COALESCE_PLACEHOLDERS: u32 = 0x0000_0001;

        let mut cfg = Config::default();
        cfg.full_features = true;
        let m = Memory::new(cfg).expect("umem::Memory::new with full_features");
        if m.is_nvidia() {
            assert!(m.has_device_fault(), "RTX GPU should enable VK_EXT_device_fault");
        }

        let len = 2 * MIB;
        let base = crate::reserve(None, len).expect("reserve 2 MiB placeholder");
        m.host_range(base, len);
        let pool = m.create_pool(Kind::GttCached, 4 * MIB, 4 * MIB).expect("create_pool");

        // 1. Right overhang (reproduces 20261201-110525): 64 KiB mapped at +0, then 128 KiB overlapping at +0.
        m.pool_view(pool, 0, 64 * KIB, base).expect("map [0, 64K)");
        unsafe { (base as *mut u32).write_volatile(0x1122_3344) };
        m.pool_view(pool, 0, 128 * KIB, base).expect("remap [0, 128K) over right boundary placeholder");
        unsafe {
            assert_eq!((base as *const u32).read_volatile(), 0x1122_3344);
            ((base + (64 * KIB) as usize) as *mut u32).write_volatile(0xDEAD_C0DE);
            assert_eq!(((base + (64 * KIB) as usize) as *const u32).read_volatile(), 0xDEAD_C0DE);
        }

        // 2. Left overhang: 64 KiB mapped at +256K, then 128 KiB mapped at +192K..+320K.
        let a256 = base + (256 * KIB) as usize;
        let a192 = base + (192 * KIB) as usize;
        m.pool_view(pool, 256 * KIB, 64 * KIB, a256).expect("map [256K, 320K)");
        unsafe { (a256 as *mut u32).write_volatile(0x5566_7788) };
        m.pool_view(pool, 192 * KIB, 128 * KIB, a192).expect("remap [192K, 320K) over left boundary placeholder");
        unsafe { assert_eq!((a256 as *const u32).read_volatile(), 0x5566_7788) };

        // 3. Both-ends overhang: 64 KiB mapped at +512K, then 192 KiB mapped at +448K..+640K.
        let a512 = base + (512 * KIB) as usize;
        let a448 = base + (448 * KIB) as usize;
        m.pool_view(pool, 512 * KIB, 64 * KIB, a512).expect("map [512K, 576K)");
        unsafe { (a512 as *mut u32).write_volatile(0x99AA_BBCC) };
        m.pool_view(pool, 448 * KIB, 192 * KIB, a448).expect("remap [448K, 640K) over both boundary placeholders");
        unsafe { assert_eq!((a512 as *const u32).read_volatile(), 0x99AA_BBCC) };

        m.unview(base, len).expect("unview [0, 2M)");
        m.destroy_pool(pool).expect("destroy_pool");
        unsafe {
            VirtualFree(base as *mut std::ffi::c_void, len as usize, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS);
            assert_ne!(VirtualFree(base as *mut std::ffi::c_void, 0, MEM_RELEASE), 0, "coalesced 2 MiB placeholder released");
        }
    }

    /// GPU memory full (run 20261202-071309: WDDM refused the import, the title's write faulted with
    /// nothing to take it): the chunk is kept CPU-only, then imported once the driver takes it again.
    #[cfg(windows)]
    #[test]
    fn windows_refused_import_keeps_the_chunk_cpu_only_and_imports_it_later() {
        use crate::{Config, Kind, Memory, MIB};

        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let view = 16 * MIB;
        let pool = m.create_pool(Kind::GttCached, view, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, view).expect("reserve placeholder");
        m.pool_view(pool, 0, view, base).expect("lazy pool_view");

        // As if the driver had just refused an import.
        m.lock_state().import_retry_at = crate::evict::now_ms() + 60_000;
        let p = (base + (4 * MIB) as usize) as *mut u32;
        unsafe {
            p.write_volatile(0x1234_5678);
            assert_eq!(p.read_volatile(), 0x1234_5678, "the CPU write goes on");
        }
        assert_eq!(m.budget(Kind::GttCached).held, 0, "no import while the driver refuses");
        assert_eq!(m.lock_state().cpu_only.len(), 1, "the touched chunk is kept CPU-only");
        assert!(m.locate(p as usize).is_none(), "no GPU memory behind a CPU-only chunk");
        let mut b = [0u8; 4];
        m.read_backing(p as usize, &mut b).expect("read_backing CPU-only");
        assert_eq!(u32::from_ne_bytes(b), 0x1234_5678, "read_backing reads the CPU-only pages, not zeros");
        // Another view of the same chunk mapped meanwhile is committed for the CPU at once.
        let other = crate::reserve(None, 4 * MIB).expect("reserve second placeholder");
        m.pool_view(pool, 4 * MIB, 4 * MIB, other).expect("second view of the CPU-only chunk");
        assert!(crate::os::is_committed_rw(other), "a new view of a CPU-only chunk is committed");

        // The driver takes imports again: the next GPU lookup imports the chunk with what was written.
        m.lock_state().import_retry_at = 0;
        assert!(m.locate(p as usize).is_some(), "imported on the next GPU lookup");
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);
        assert!(m.lock_state().cpu_only.is_empty());
        unsafe { assert_eq!(p.read_volatile(), 0x1234_5678) };

        m.unview(other, 4 * MIB).expect("unview second");
        m.unview(base, view).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
        assert_eq!(m.budget(Kind::GttCached).held, 0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_coalesced_per_page_lazy_views_commit_and_unview_cleanly() {
        use crate::{Config, Kind, Memory, KIB, MIB};

        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 4 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 16 * 64 * KIB).expect("reserve 1 MiB");

        // Map 16 contiguous 64 KiB pages one by one (matching xmem #110's per-page map_view).
        for i in 0..16u64 {
            let off = i * 64 * KIB;
            m.pool_view(pool, off, 64 * KIB, base + off as usize).expect("per-page pool_view");
        }
        assert_eq!(m.lock_state().maps.len(), 1, "contiguous per-page views must coalesce into 1 st.maps entry");
        assert_eq!(m.stats().run_updates, 0, "coalescing must eliminate quadratic set_runs_before rewrites");
        assert_eq!(
            m.locate_span(base, 16 * 64 * KIB).unwrap().remaining,
            16 * 64 * KIB,
            "lookup run covers all 16 coalesced pages"
        );

        // Lazy commit & CPU writes across all 16 Win32 views must succeed (for_each_view_subrange).
        for i in 0..16usize {
            let p = (base + i * (64 * KIB as usize)) as *mut u64;
            unsafe { p.write_volatile(0xFACE_0000 + i as u64) };
        }
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);

        // Unviewing a middle 64 KiB page splits the coalesced mapping cleanly without disturbing neighbors.
        m.unview(base + 5 * (64 * KIB as usize), 64 * KIB).expect("unview middle page");
        assert_eq!(m.lock_state().maps.len(), 2);
        assert!(m.locate(base + 5 * (64 * KIB as usize)).is_none());
        assert_eq!(unsafe { ((base + 4 * (64 * KIB as usize)) as *const u64).read_volatile() }, 0xFACE_0004);
        assert_eq!(unsafe { ((base + 6 * (64 * KIB as usize)) as *const u64).read_volatile() }, 0xFACE_0006);

        m.unview(base, 5 * 64 * KIB).expect("unview left");
        m.unview(base + 6 * (64 * KIB as usize), 10 * 64 * KIB).expect("unview right");
        assert!(m.lock_state().maps.is_empty());
        assert_eq!(m.lock_state().chunks.values().map(|c| c.title_views).sum::<u32>(), 0);
        m.destroy_pool(pool).expect("destroy_pool");
    }
}
