//! Chunk creation, Windows host-memory import, and destruction (`Memory`).
//! Split out of `umem/src/lib.rs` to keep file size under policy limits.

use super::*;

impl Memory {
    pub(super) unsafe fn new_chunk(&self, st: &mut State, kind: Kind, size: u64, dedicated: bool) -> Result<u32> {
        let raw = self.make_chunk(kind, size)?;
        Ok(self.enter_chunk(st, kind, size, dedicated, raw))
    }

    /// A chunk's Vulkan objects (memory, buffer, device address, OS backing), made without the state lock.
    /// On Linux: exportable dma-buf BO; on Windows: Win32 section imported via VK_EXT_external_memory_host.
    pub(crate) unsafe fn make_chunk(&self, kind: Kind, size: u64) -> Result<RawChunk> {
        let _t = crate::span!("vk new_chunk");
        let _tag = memreport::tag(["umem chunk vram", "umem chunk gtt", "umem chunk gttwc"][kind.index()]);
        #[cfg(unix)]
        {
            let ty = self.types[kind.index()].ok_or(Error::NoMemoryType(kind))?;
            let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let mut exp = vk::ExportMemoryAllocateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default()
                .allocation_size(size).memory_type_index(ty).push_next(&mut exp).push_next(&mut flags), None)
                .map_err(|e| if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY || e == vk::Result::ERROR_OUT_OF_HOST_MEMORY
                    { Error::OutOfMemory(kind) } else { e.into() })?;
            let mut ext = vk::ExternalMemoryBufferCreateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            use vk::BufferUsageFlags as U;
            let buffer = match self.device.create_buffer(&vk::BufferCreateInfo::default().size(size)
                .usage(U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER
                    | U::UNIFORM_BUFFER | U::VERTEX_BUFFER | U::INDEX_BUFFER | U::INDIRECT_BUFFER
                    | U::STORAGE_TEXEL_BUFFER | U::UNIFORM_TEXEL_BUFFER)
                .push_next(&mut ext), None) {
                Ok(b) => b,
                Err(e) => { self.device.free_memory(memory, None); return Err(e.into()); }
            };
            let req = self.device.get_buffer_memory_requirements(buffer);
            let fail = |e: Error| { self.device.destroy_buffer(buffer, None); self.device.free_memory(memory, None); e };
            if req.memory_type_bits & (1 << ty) == 0 { return Err(fail(Error::NoMemoryType(kind))); }
            if let Err(e) = self.device.bind_buffer_memory(buffer, memory, 0) { return Err(fail(e.into())); }
            let da = self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
            let fd = match self.fdx.get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)) {
                Ok(fd) => fd,
                Err(e) => return Err(fail(e.into())),
            };
            Ok(RawChunk { memory, buffer, backing: os::Backing::from_fd(fd), device_address: da })
        }
        #[cfg(windows)]
        {
            let backing = os::Backing::create_section(size)?;
            match self.import_host_backing(kind, backing) {
                Ok(raw) => Ok(raw),
                Err(e) => { backing.close(); Err(e) }
            }
        }
    }

    #[cfg(windows)]
    pub(crate) unsafe fn make_lazy_chunk(&self, size: u64) -> Result<RawChunk> {
        let backing = os::Backing::create_section_reserved(size)?;
        Ok(RawChunk { memory: vk::DeviceMemory::null(), buffer: vk::Buffer::null(), backing, device_address: 0 })
    }

    #[cfg(windows)]
    pub(crate) unsafe fn import_host_backing(&self, kind: Kind, backing: os::Backing) -> Result<RawChunk> {
        let ty = self.types[kind.index()].ok_or(Error::NoMemoryType(kind))?;
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut imp = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT)
            .host_pointer(backing.host_ptr as *mut std::ffi::c_void);
        let memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default()
            .allocation_size(backing.size).memory_type_index(ty).push_next(&mut imp).push_next(&mut flags), None)
            .map_err(|e| if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY || e == vk::Result::ERROR_OUT_OF_HOST_MEMORY
                { Error::OutOfMemory(kind) } else { e.into() })?;
        let mut ext = vk::ExternalMemoryBufferCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
        use vk::BufferUsageFlags as U;
        let buffer = match self.device.create_buffer(&vk::BufferCreateInfo::default().size(backing.size)
            .usage(U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER
                | U::UNIFORM_BUFFER | U::VERTEX_BUFFER | U::INDEX_BUFFER | U::INDIRECT_BUFFER
                | U::STORAGE_TEXEL_BUFFER | U::UNIFORM_TEXEL_BUFFER)
            .push_next(&mut ext), None) {
            Ok(b) => b,
            Err(e) => { self.device.free_memory(memory, None); return Err(e.into()); }
        };
        let req = self.device.get_buffer_memory_requirements(buffer);
        let fail = |e: Error| { self.device.destroy_buffer(buffer, None); self.device.free_memory(memory, None); e };
        if req.memory_type_bits & (1 << ty) == 0 { return Err(fail(Error::NoMemoryType(kind))); }
        if let Err(e) = self.device.bind_buffer_memory(buffer, memory, 0) { return Err(fail(e.into())); }
        let da = self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
        Ok(RawChunk { memory, buffer, backing, device_address: da })
    }

    /// Windows: imports an already-committed `VirtualAlloc` range `[addr, addr + len)` in-place via
    /// `VK_EXT_external_memory_host`, splitting at `max_bo` if needed.
    #[cfg(windows)]
    pub(crate) unsafe fn alloc_existing_host(&self, st: &mut State, kind: Kind, addr: usize, len: u64) -> Result<(Kind, Vec<ExtentState>)> {
        let mut out: Vec<ExtentState> = Vec::new();
        let mut off = 0u64;
        while off < len {
            let n = (len - off).min(self.max_bo);
            let backing = os::Backing::existing(addr + off as usize, n);
            let raw = match self.import_host_backing(kind, backing) {
                Ok(r) => r,
                Err(e) => {
                    for x in out { self.used[kind.index()].fetch_sub(x.len, Relaxed); self.free_piece(st, x.chunk, x.chunk_off, x.len); }
                    return Err(e);
                }
            };
            let id = self.enter_chunk(st, kind, n, true, raw);
            st.chunks.get_mut(&id).unwrap().free.alloc(n, PAGE).unwrap();
            self.used[kind.index()].fetch_add(n, Relaxed);
            out.push(ExtentState { block_off: off, len: n, chunk: id, chunk_off: 0 });
            off += n;
        }
        Ok((kind, out))
    }

    /// Frees a chunk made by [`Self::make_chunk`] that was never booked (no mapping, bind or GPU use named it).
    pub(crate) unsafe fn free_raw_chunk(&self, raw: RawChunk) {
        if raw.buffer != vk::Buffer::null() { self.device.destroy_buffer(raw.buffer, None); }
        if raw.memory != vk::DeviceMemory::null() { self.device.free_memory(raw.memory, None); }
        raw.backing.close();
    }

    /// Books a chunk made by [`Self::make_chunk`] (under the state lock).
    pub(crate) fn enter_chunk(&self, st: &mut State, kind: Kind, size: u64, dedicated: bool, raw: RawChunk) -> u32 {
        let RawChunk { memory, buffer, backing, device_address: da } = raw;
        let id = st.next_chunk;
        st.next_chunk += 1;
        bindlog::line(format_args!("chunk new {id} mem={:#x} buf={:#x} da={da:#x} size={size:#x} {kind:?}",
            vk::Handle::as_raw(memory), vk::Handle::as_raw(buffer)));
        st.chunks.insert(id, Chunk { kind, memory, buffer, backing, size, device_address: da,
            free: FreeList::new(size), dedicated, pinned: false, from_pool: false, device_local: false, title_views: 0, mappings: BTreeSet::new() });
        self.touch.ensure(id);
        st.by_kind[kind.index()].push(id);
        if memory != vk::DeviceMemory::null() {
            self.held[kind.index()].fetch_add(size, Relaxed);
        }
        st.stats.chunks_created += 1;
        id
    }

    /// Books a pure `DEVICE_LOCAL` VRAM pool chunk (0 bytes of host GTT/RAM).
    #[cfg(windows)]
    pub(crate) fn enter_vram_chunk(&self, st: &mut State, kind: Kind, size: u64, raw: RawChunk) -> u32 {
        let RawChunk { memory, buffer, backing, device_address: da } = raw;
        let id = st.next_chunk;
        st.next_chunk += 1;
        bindlog::line(format_args!("chunk new {id} mem={:#x} buf={:#x} da={da:#x} size={size:#x} VRAM-pool",
            vk::Handle::as_raw(memory), vk::Handle::as_raw(buffer)));
        let mut free = FreeList::new(size);
        free.alloc(size, PAGE).unwrap();
        st.chunks.insert(id, Chunk { kind, memory, buffer, backing, size, device_address: da,
            free, dedicated: true, pinned: false, from_pool: true, device_local: true, title_views: 0, mappings: BTreeSet::new() });
        self.touch.ensure(id);
        self.touch.record(id, crate::evict::TOUCH_VRAM);
        st.by_kind[kind.index()].push(id);
        self.used[kind.index()].fetch_add(size, Relaxed);
        self.vram.held.fetch_add(size, Relaxed);
        st.stats.chunks_created += 1;
        st.stats.vram_chunks += 1;
        id
    }

    pub(super) unsafe fn destroy_chunk(&self, st: &mut State, id: u32) {
        self.unbind_stale(st, id, 0, u64::MAX);
        if let Some(c) = st.chunks.remove(&id) {
            st.cpu_only.remove(&id);
            bindlog::line(format_args!("chunk dead {id} da={:#x} size={:#x}", c.device_address, c.size));
            if c.device_local {
                self.bury_gpu_only(st, None, c.buffer, c.memory, c.size, true);
                self.vram.held.fetch_sub(c.size, Relaxed);
            } else if c.memory == vk::DeviceMemory::null() {
                // If Vulkan memory from an earlier eviction is still in the graveyard awaiting GPU
                // fences, attach `c.backing` so the OS mapping stays alive until `vkFreeMemory` runs.
                if let Some(dead) = st.graveyard.iter_mut().rev().find(|d| d.chunk_id == Some(id) && d.backing.is_none()) {
                    dead.backing = Some(c.backing);
                } else {
                    c.backing.close();
                }
            } else {
                self.bury(st, c.backing, c.buffer, c.memory, c.size);
                self.held[c.kind.index()].fetch_sub(c.size, Relaxed);
            }
            st.by_kind[c.kind.index()].retain(|&x| x != id);
            st.stats.chunks_freed += 1;
        }
    }
}
