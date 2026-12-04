//! The mapping operations (commit, views, pools, protection), with their system calls outside
//! the state lock.
//!
//! Each operation runs in three steps:
//! 1. Under the state lock: wait until no other operation has claimed its title range (or, for
//!    the ones that free memory, the chunks it frees and the ranges they are mapped at), do the
//!    bookkeeping that must come before the system call (allocate, carve what goes away and queue
//!    its unbinds), and claim the range and the chunks whose fds the call uses.
//! 2. Without the lock: mmap / map_none / mprotect.
//! 3. Under the lock again: publish what was mapped (lookup, binds) and drop the claim.
//!
//! *Why:* the title's mapping threads held the state lock through those calls; title threads
//! waited 14-16 s per 5 s summed for it in the streaming dip, and the renderer's short lock users
//! (`bind_wait`, and then the bounded-stores guard) waited behind them (streaming.md, hand-off 2). The kernel orders
//! mmap/munmap of one process on its mmap lock anyway; what this buys is that bookkeeping and
//! the renderer's short lock users no longer wait for a system call.
//!
//! What a claim keeps: two operations on overlapping title ranges run one after the other, in
//! the order they claimed (as under one lock), so the bookkeeping and the kernel's mappings agree;
//! a chunk is never freed (fd closed, `bury`) while a call maps its fd. Unchanged: the order of
//! bookkeeping and system call per operation (a view is entered in the lookup after its mmap
//! returned; an unview leaves the lookup and queues its unbind before its munmap), and the sparse
//! binds (queued at the same points, under the lock, `binds.rs`).
//!
//! Reference: no victory-gpu counterpart (the D3D12 path maps title memory through Wine's
//! sections, and Wine holds its `virtual_mutex` through mmap; that is the behaviour this
//! replaces). The D3D12 path's answer to the same contention was fewer calls (xmem.rs
//! `Section::window`, one kept view instead of one per DirectStorage write).

use crate::lockwait;
use crate::lookup::{PAGE, RecordData};
use crate::os::{self, Backing};
use crate::{Block, BlockState, Error, Extent, Kind, Mapping, Memory, Pool, PoolState, Prot, Result, State};
use crate::{WIN_SHIFT, WIN_SIZE};
use ash::vk;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::MutexGuard;

type Guard<'a> = MutexGuard<'a, State>;

/// What one operation claimed (`State::busy`, `State::busy_chunks`) until its system calls are done.
#[derive(Default)]
pub(crate) struct Claim {
    ranges: Vec<(usize, usize)>,
    chunks: Vec<u32>,
}

impl State {
    fn range_free(&self, s: usize, e: usize) -> bool {
        !self.busy.range(..e).next_back().is_some_and(|(_, &be)| be > s)
    }

    /// No claim on any of `chunks`, nor on a title range they are mapped at (looked up from the
    /// claims, a handful, not from every mapping).
    fn chunks_free(&self, chunks: &[u32]) -> bool {
        chunks.iter().all(|c| !self.busy_chunks.contains_key(c))
            && self.busy.iter().all(|(&s, &e)| {
                !self.maps.range(..e).rev().take_while(|(&ms, m)| ms + m.len as usize > s).any(|(_, m)| chunks.contains(&m.chunk))
            })
    }

    fn claim(&mut self, ranges: Vec<(usize, usize)>, chunks: Vec<u32>) -> Claim {
        for &(s, e) in &ranges {
            self.busy.insert(s, e);
        }
        for &c in &chunks {
            *self.busy_chunks.entry(c).or_insert(0) += 1;
        }
        Claim { ranges, chunks }
    }
}

impl Memory {
    #[track_caller]
    pub(crate) fn lock_state(&self) -> Guard<'_> {
        lockwait::lock(&self.state).unwrap()
    }

    /// Waits (the lock released meanwhile) until `clear` holds; the wait is timed as a lock wait.
    #[track_caller]
    fn wait_for<'a>(&'a self, mut st: Guard<'a>, clear: impl Fn(&State) -> bool) -> Guard<'a> {
        while !clear(&st) {
            let t0 = std::time::Instant::now();
            st = self.idle.wait(st).unwrap();
            lockwait::add(t0.elapsed());
        }
        st
    }

    fn unclaim(&self, st: &mut State, c: Claim) {
        for (s, _) in c.ranges {
            st.busy.remove(&s);
        }
        for ch in c.chunks {
            if let Some(n) = st.busy_chunks.get_mut(&ch) {
                *n -= 1;
                if *n == 0 {
                    st.busy_chunks.remove(&ch);
                }
            }
        }
        self.idle.notify_all();
    }

    /// Step 3 of the unmapping operations: replace the removed pieces mapped for the CPU by reservations
    /// (a GPU-only piece has nothing mapped), then drop the claim. Contiguous CPU pieces are merged first
    /// so Windows coalesces adjacent sub-placeholders back into one placeholder.
    fn finish_unmap(&self, removed: &[(usize, u64, bool)], c: Claim) {
        let mut cpu_ranges: Vec<(usize, u64)> = removed.iter().filter(|r| r.2).map(|&(a, l, _)| (a, l)).collect();
        cpu_ranges.sort_unstable_by_key(|&(a, _)| a);
        let mut merged: Vec<(usize, u64)> = Vec::with_capacity(cpu_ranges.len());
        for (a, l) in cpu_ranges {
            if let Some(last) = merged.last_mut() {
                if last.0.saturating_add(last.1 as usize) == a {
                    last.1 += l;
                    continue;
                }
            }
            merged.push((a, l));
        }
        for (a, l) in merged {
            unsafe { os::map_none(a, l) };
        }
        let mut st = self.lock_state();
        self.unclaim(&mut st, c);
    }

    #[cfg(windows)]
    unsafe fn make_lazy_extents(&self, len: u64, chunk_size: u64) -> Result<Vec<(u64, u64, crate::RawChunk)>> {
        let mut out = Vec::new();
        let mut off = 0u64;
        while off < len {
            let n = (len - off).min(chunk_size);
            match self.make_lazy_chunk(n) {
                Ok(raw) => out.push((off, n, raw)),
                Err(e) => {
                    for (_, _, raw) in out {
                        self.free_raw_chunk(raw);
                    }
                    return Err(e);
                }
            }
            off += n;
        }
        Ok(out)
    }

    /// Allocate `len` bytes of `kind` and map them at exactly `addr`.
    ///
    /// The range must be address space the caller owns (e.g. from [`crate::reserve`]
    /// or committed through Wine first); whatever is there is replaced. It
    /// must not overlap memory this library already maps. If `kind` is
    /// `Vram` and VRAM is full, the block is placed in `GttWriteCombined`
    /// (see `Block::kind`) and the spill is logged.
    pub fn commit(&self, kind: Kind, addr: usize, len: u64) -> Result<Block> {
        self.commit_prot(kind, addr, len, Prot::ReadWrite)
    }

    /// `commit` with an initial CPU protection (the title often commits as
    /// no-access and opens it later with `protect`). The kind never depends on it.
    pub fn commit_prot(&self, kind: Kind, addr: usize, len: u64, prot: Prot) -> Result<Block> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        let requested = kind;
        let kind = self.cfg.force_kind.unwrap_or(kind);
        Self::check_range(addr, len)?;
        let end = addr + len as usize;
        let st = self.lock_state();
        let mut st = self.wait_for(st, |st| st.range_free(addr, end));
        let held = crate::span!("held commit_prot");
        if st.maps.range(..end).next_back().map(|(&s, m)| s + m.len as usize > addr).unwrap_or(false) {
            return Err(Error::Overlap);
        }
        #[cfg(windows)]
        let existing_host = os::is_committed_private(addr, len);
        #[cfg(not(windows))]
        let existing_host = false;
        #[cfg(windows)]
        let lazy_chunk = if !existing_host && prot == Prot::ReadWrite && addr % 65536 == 0 && len % 65536 == 0 {
            self.cfg.lazy_commit_chunk.map(|cs| (cs.min(self.max_bo).max(65536) / 65536) * 65536)
        } else {
            None
        };
        #[cfg(not(windows))]
        let lazy_chunk: Option<u64> = None;

        let (kind_got, extents, claim) = if let Some(cs) = lazy_chunk {
            #[cfg(windows)]
            {
                crate::lazy::register(self);
                let mut claim = st.claim(vec![(addr, end)], vec![]);
                drop(held);
                drop(st);
                let raw_chunks = match unsafe { self.make_lazy_extents(len, cs) } {
                    Ok(v) => v,
                    Err(e) => {
                        let mut st = self.lock_state();
                        self.unclaim(&mut st, claim);
                        return Err(e);
                    }
                };
                st = self.lock_state();
                let mut extents = Vec::with_capacity(raw_chunks.len());
                for (off, n, raw) in raw_chunks {
                    let id = self.enter_chunk(&mut st, kind, n, true, raw);
                    st.chunks.get_mut(&id).unwrap().free.alloc(n, PAGE).unwrap();
                    self.used[kind.index()].fetch_add(n, Relaxed);
                    *st.busy_chunks.entry(id).or_insert(0) += 1;
                    claim.chunks.push(id);
                    extents.push(crate::ExtentState { block_off: off, len: n, chunk: id, chunk_off: 0 });
                }
                (kind, extents, claim)
            }
            #[cfg(not(windows))]
            {
                let _ = cs;
                unreachable!()
            }
        } else {
            let (kind_got, extents) = unsafe {
                if existing_host {
                    #[cfg(windows)]
                    {
                        self.alloc_existing_host(&mut st, kind, addr, len)?
                    }
                    #[cfg(not(windows))]
                    unreachable!()
                } else {
                    match self.alloc_extents(&mut st, kind, len) {
                        Ok(e) => (kind, e),
                        Err(Error::OutOfMemory(_)) if kind == Kind::Vram && self.has_kind(Kind::GttWriteCombined) => {
                            st.stats.spills += 1;
                            self.log(&format!("VRAM full ({} MiB held), spilling {} KiB commit at {addr:#x} to GTT write-combined",
                                self.held[0].load(Relaxed) >> 20, len >> 10));
                            (Kind::GttWriteCombined, self.alloc_extents(&mut st, Kind::GttWriteCombined, len)?)
                        }
                        Err(e) => return Err(e),
                    }
                }
            };
            let claim = st.claim(vec![(addr, end)], extents.iter().map(|x| x.chunk).collect());
            drop(held);
            (kind_got, extents, claim)
        };
        let id = st.next_block;
        st.next_block += 1;
        let backings: Vec<Backing> = extents.iter().map(|x| st.chunks[&x.chunk].backing).collect();
        let lazy_commit = lazy_chunk.is_some();
        drop(st);

        let mut mapped = 0;
        let mut res = Ok(());
        for (x, &backing) in extents.iter().zip(&backings) {
            let r = if lazy_commit {
                #[cfg(windows)]
                { unsafe { backing.map_at_lazy(x.chunk_off, x.len, addr + x.block_off as usize) } }
                #[cfg(not(windows))]
                unreachable!()
            } else {
                unsafe { backing.map_at(x.chunk_off, x.len, addr + x.block_off as usize, prot) }
            };
            if let Err(e) = r {
                res = Err(e);
                break;
            }
            mapped += 1;
        }
        if res.is_err() && mapped > 0 {
            let mapped_len: u64 = extents.iter().take(mapped).map(|x| x.len).sum();
            unsafe { os::map_none(addr, mapped_len) };
        }

        let mut st = self.lock_state();
        let _held = crate::span!("held commit_prot");
        self.unclaim(&mut st, claim);
        if let Err(e) = res {
            for x in extents {
                self.used[kind_got.index()].fetch_sub(x.len, Relaxed);
                unsafe { self.free_piece(&mut st, x.chunk, x.chunk_off, x.len) };
            }
            return Err(e);
        }
        st.blocks.insert(id, BlockState { kind: kind_got, extents: Vec::new(), mappings: BTreeSet::new() });
        let mut out = Vec::new();
        for x in &extents {
            self.insert_mapping(&mut st, addr + x.block_off as usize, x.len, id, x.chunk, x.chunk_off, true, true)?;
            let c = &st.chunks[&x.chunk];
            let (memory, memory_offset) = (c.memory, x.chunk_off);
            let t = (addr + x.block_off as usize) as u64;
            let w = st.windows[&(t >> WIN_SHIFT)];
            let (buffer, buffer_offset, device_address) = (w.buffer, t & (WIN_SIZE - 1), w.da + (t & (WIN_SIZE - 1)));
            out.push(Extent { block_offset: x.block_off, len: x.len, memory, memory_offset, buffer, buffer_offset, device_address });
        }
        st.blocks.get_mut(&id).unwrap().extents = extents;
        Ok(Block { id, kind: kind_got, requested, addr, len, extents: out })
    }

    /// Step 2 and 3 of the mapping operations: map each piece `(dst, len, chunk, chunk_off, backing, lazy)`
    /// read-write (`cpu`; a GPU-only view maps nothing), then enter the ones mapped (in order, up to the
    /// first failure) and drop the claim.
    fn map_pieces(&self, block: u64, pieces: &[(usize, u64, u32, u64, Backing, bool)], claim: Claim, pool: bool, cpu: bool) -> Result<()> {
        let mut res = Ok(());
        let mut mapped = if cpu { 0 } else { pieces.len() };
        for &(dst, len, _, chunk_off, backing, lazy) in pieces.iter().take_while(|_| cpu) {
            let r = if lazy {
                #[cfg(windows)]
                { unsafe { backing.map_at_lazy(chunk_off, len, dst) } }
                #[cfg(not(windows))]
                { unsafe { backing.map_at(chunk_off, len, dst, Prot::ReadWrite) } }
            } else {
                unsafe { backing.map_at(chunk_off, len, dst, Prot::ReadWrite) }
            };
            if let Err(e) = r {
                res = Err(e);
                break;
            }
            mapped += 1;
        }
        let mut st = self.lock_state();
        let _held = if pool { crate::span!("held pool_view") } else { crate::span!("held view") };
        self.unclaim(&mut st, claim);
        for &(dst, len, chunk, chunk_off, _, lazy) in &pieces[..mapped] {
            // A CPU view replaced by a GPU-only one leaves its old CPU mapping behind; the callers unview
            // first (victory-hle xmem `hide`), so that is our own bookkeeping gone wrong (rule 32).
            let unbind = st.chunks[&chunk].memory == ash::vk::DeviceMemory::null();
            let old = self.carve(&mut st, dst, dst + len as usize, unbind)?;
            if !cpu && old.iter().any(|r| r.2) {
                crate::loud::fail("umem: GPU-only view over a CPU-mapped range (its CPU mapping stays)", || format!("{dst:#x}+{len:#x}"));
            }
            // A chunk kept CPU-only (GPU memory full, lazy.rs `cpu_only_fallback`) has its CPU views committed too.
            #[cfg(windows)]
            if cpu && lazy && (st.chunks[&chunk].memory != ash::vk::DeviceMemory::null() || st.cpu_only.contains(&chunk)) {
                if let Err(e) = unsafe { os::commit_view(dst, len) } {
                    res = Err(e);
                }
            }
            let _ = lazy;
            self.insert_mapping(&mut st, dst, len, block, chunk, chunk_off, true, cpu)?;
        }
        res
    }

    /// Show `[offset, offset+len)` of `block` at `at`, replacing whatever
    /// this library mapped there. 4 KiB granularity. The GPU sees the same
    /// bytes at the same buffer offsets (see `gpu_address_of`).
    pub fn view(&self, block: &Block, offset: u64, len: u64, at: usize) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        Self::check_range(at, len)?;
        if offset % PAGE != 0 || offset.checked_add(len).map_or(true, |e| e > block.len) {
            return Err(Error::Invalid("view outside block / unaligned offset"));
        }
        let st = self.lock_state();
        let mut st = self.wait_for(st, |st| {
            st.range_free(at, at + len as usize)
                && st.blocks.get(&block.id).is_none_or(|bs| !bs.extents.iter().any(|x| st.materializing.contains(&x.chunk)))
        });
        let held = crate::span!("held view");
        let Some(bs) = st.blocks.get(&block.id) else { return Err(Error::UnknownBlock) };
        let mut pieces = vec![];
        for x in &bs.extents {
            let lo = offset.max(x.block_off);
            let hi = (offset + len).min(x.block_off + x.len);
            if lo >= hi {
                continue;
            }
            let c = &st.chunks[&x.chunk];
            let lazy = c.memory == ash::vk::DeviceMemory::null();
            pieces.push((at + (lo - offset) as usize, hi - lo, x.chunk, x.chunk_off + (lo - x.block_off), c.backing, lazy));
        }
        let claim = st.claim(vec![(at, at + len as usize)], pieces.iter().map(|p| p.2).collect());
        drop(held);
        drop(st);
        self.map_pieces(block.id, &pieces, claim, false, true)
    }

    /// Drop our mappings in `[at, at+len)`; the range stays reserved (PROT_NONE).
    pub fn unview(&self, at: usize, len: u64) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        Self::check_range(at, len)?;
        let end = at + len as usize;
        let st = self.lock_state();
        let mut st = self.wait_for(st, |st| st.range_free(at, end));
        let held = crate::span!("held unview");
        st.lazy_now = crate::binds::lazy_unbind_on();
        let removed = self.carve(&mut st, at, end, true);
        st.lazy_now = false;
        let removed = removed?;
        let claim = st.claim(vec![(at, end)], vec![]);
        drop(held);
        drop(st);
        self.finish_unmap(&removed, claim);
        Ok(())
    }

    /// Carves every mapping of `chunks` (queueing their unbinds) and claims the removed ranges; the
    /// caller frees the chunks next, still under the lock, and calls `finish_unmap` after it.
    fn carve_chunks(&self, st: &mut State, chunks: &[u32]) -> Result<(Vec<(usize, u64, bool)>, Claim)> {
        let mut hits: Vec<(usize, u64)> = Vec::new();
        for &cid in chunks {
            if let Some(c) = st.chunks.get(&cid) {
                for &s in &c.mappings {
                    if let Some(m) = st.maps.get(&s) {
                        hits.push((s, m.len));
                    }
                }
            }
        }
        let mut removed = vec![];
        for (s, l) in hits {
            removed.extend(self.carve(st, s, s + l as usize, true)?);
        }
        let claim = st.claim(removed.iter().map(|&(a, l, _)| (a, a + l as usize)).collect(), vec![]);
        Ok((removed, claim))
    }

    /// Unmap the block and all its views (ranges stay reserved), free its
    /// memory. The caller guarantees the GPU is done with it.
    pub fn decommit(&self, block: &Block) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        let st = self.lock_state();
        let chunks_of = |st: &State| st.blocks.get(&block.id).map(|b| b.extents.iter().map(|x| x.chunk).collect::<Vec<_>>());
        let mut st = self.wait_for(st, |st| chunks_of(st).is_none_or(|c| st.chunks_free(&c)));
        let held = crate::span!("held decommit");
        let bs = st.blocks.get(&block.id).ok_or(Error::UnknownBlock)?;
        let starts: Vec<usize> = bs.mappings.iter().copied().collect();
        let mut removed = vec![];
        for s in starts {
            if let Some(len) = st.maps.get(&s).map(|m| m.len) {
                removed.extend(self.carve(&mut st, s, s + len as usize, true)?);
            }
        }
        let claim = st.claim(removed.iter().map(|&(a, l, _)| (a, a + l as usize)).collect(), vec![]);
        let bs = st.blocks.remove(&block.id).unwrap();
        for x in bs.extents {
            let ck = st.chunks.get(&x.chunk).map_or(bs.kind, |c| c.kind);
            self.used[ck.index()].fetch_sub(x.len, Relaxed);
            unsafe { self.free_piece(&mut st, x.chunk, x.chunk_off, x.len) };
        }
        drop(held);
        drop(st);
        self.finish_unmap(&removed, claim);
        Ok(())
    }

    /// Change the CPU protection of `[addr, addr+len)` without moving memory.
    /// Only the parts this library maps are touched; GPU access is unaffected.
    pub fn protect(&self, addr: usize, len: u64, prot: Prot) -> Result<()> {
        Self::check_range(addr, len)?;
        if prot != Prot::None {
            match self.ensure_materialized_range(addr, len) {
                // GPU memory full: the refused chunks' CPU views were committed instead (lazy.rs
                // `cpu_only_fallback`), so their protection can still change.
                Err(Error::OutOfMemory(_)) => {}
                other => { other?; }
            }
        }
        let (s, e) = (addr, addr + len as usize);
        let st = self.lock_state();
        let mut st = self.wait_for(st, |st| st.range_free(s, e));
        let held = crate::span!("held protect");
        // (A GPU-only view has no CPU mapping to protect: an mprotect there would change the caller's reservation.)
        let parts: Vec<(usize, usize)> = st.maps.range(..e).rev().take_while(|(&ms, m)| ms + m.len as usize > s)
            .filter(|(_, m)| m.cpu && !(prot == Prot::None && st.chunks[&m.chunk].memory == ash::vk::DeviceMemory::null() && !st.cpu_only.contains(&m.chunk)))
            .map(|(&ms, m)| (ms.max(s), (ms + m.len as usize).min(e))).collect();
        let claim = st.claim(vec![(s, e)], vec![]);
        drop(held);
        drop(st);
        let mut res = Ok(());
        for (a, b) in parts {
            if let Err(e) = unsafe { os::protect(a, b - a, prot) } {
                res = Err(e);
                break;
            }
        }
        let mut st = self.lock_state();
        self.unclaim(&mut st, claim);
        res
    }

    /// Reads `out.len()` bytes at title address `at` from the memory behind umem's mappings, whether the
    /// range is mapped for the CPU or not (a GPU-only view, [`Self::pool_view_gpu_only`], has no CPU
    /// mapping). Each piece through a temporary read-only mapping of its chunk, under the state lock: for
    /// the few reads where reading the address itself failed (vkback selfread.rs `peek_small`, GPU wait
    /// values the GPU writes into GPU-only pages). Err if any byte is not in one of umem's mappings.
    pub fn read_backing(&self, at: usize, out: &mut [u8]) -> Result<()> {
        let mut done = 0;
        while done < out.len() {
            let st = self.lock_state();
            let a = at + done;
            let Some((&ms, m)) = st.maps.range(..=a).next_back().filter(|(&ms, m)| a < ms + m.len as usize) else {
                return Err(Error::Invalid("read_backing: address not in a umem mapping"));
            };
            let n = (out.len() - done).min(ms + m.len as usize - a);
            let off = m.chunk_off + (a - ms) as u64;
            let c = &st.chunks[&m.chunk];
            #[cfg(windows)]
            if c.device_local {
                let cid = m.chunk;
                drop(st);
                self.read_vram_chunk_range(cid, off, &mut out[done..done + n])?;
                done += n;
                continue;
            }
            if c.memory == ash::vk::DeviceMemory::null() && !st.cpu_only.contains(&m.chunk) {
                // Untouched lazy chunk: all pages are zero.
                out[done..done + n].fill(0);
            } else {
                // SAFETY: reads `n` bytes from our own chunk backing.
                unsafe { c.backing.read_at(off, &mut out[done..done + n]) }?;
            }
            done += n;
        }
        Ok(())
    }

    /// A physical page pool of `size` bytes of `kind`, backed on demand in
    /// `chunk_size` buffer objects (e.g. 2-64 MiB) the first time a view
    /// shows them. Nothing is allocated here.
    pub fn create_pool(&self, kind: Kind, size: u64, chunk_size: u64) -> Result<Pool> {
        if size == 0 || chunk_size == 0 || chunk_size % PAGE != 0 || chunk_size > self.max_bo || size % chunk_size != 0 {
            return Err(Error::Invalid("pool size must be a multiple of a 4 KiB-aligned chunk size <= max_bo"));
        }
        let mut st = self.lock_state();
        let block = st.next_block;
        st.next_block += 1;
        st.blocks.insert(block, BlockState { kind, extents: Vec::new(), mappings: BTreeSet::new() });
        let id = block;
        st.pools.insert(id, PoolState { block, kind, size, chunk_size, backing: vec![None; (size / chunk_size) as usize] });
        Ok(Pool(id))
    }

    /// Show `[offset, offset+len)` of the pool at `at`. Chunks not yet backed
    /// are allocated now, in the pool's kind (spilling VRAM to GTT write-combined
    /// when full; the kind is recorded per chunk, see `pool_chunk_kind`).
    ///
    /// The allocation runs without the state lock: the missing chunks are made (`make_chunk`,
    /// ~0.7 ms each), then the lock is taken again and they are entered where the backing is
    /// still missing. A chunk another caller backed meanwhile is freed unused. *Why:* in the
    /// streaming phase `vk new_chunk` was 1,177 of the 1,438 ms per 5 s the lock was held in
    /// pool_view, and the title's mapping threads waited 934 ms at this lock (stream4 m1-old).
    pub fn pool_view(&self, pool: Pool, offset: u64, len: u64, at: usize) -> Result<()> {
        self.pool_view_as(pool, offset, len, at, None)
    }

    /// [`Self::pool_view_as`] for the GPU alone: the range is bound in the title window, nothing is
    /// mapped for the CPU (whatever reservation the caller has there stays). For views in the title's
    /// GPU-only view spaces (console protection 0x800: no CPU access on the console either, victory-hle
    /// viewspace.rs): each CPU view was an mmap now and a map_none at its unview, ~5-15k a second in the
    /// boat stream-in (boat30-3). Our own writers reach such pages through the pool window; a CPU read
    /// of one goes through [`Self::read_backing`].
    pub fn pool_view_gpu_only(&self, pool: Pool, offset: u64, len: u64, at: usize, want: Option<Kind>) -> Result<()> {
        self.pool_view_with(pool, offset, len, at, want, false)
    }

    /// [`Self::pool_view`], with the kind for the chunks this view backs (`None`: the pool's kind). The caller
    /// knows how the title reaches the pages through this view (victory-hle viewspace.rs: a GPU-only or
    /// write-combined view space asks for VRAM, a cached CPU one for GTT cached); a chunk keeps the kind it
    /// was first backed in. VRAM spills to GTT write-combined when full, as for the pool's own kind.
    pub fn pool_view_as(&self, pool: Pool, offset: u64, len: u64, at: usize, want: Option<Kind>) -> Result<()> {
        self.pool_view_with(pool, offset, len, at, want, true)
    }

    fn pool_view_with(&self, pool: Pool, offset: u64, len: u64, at: usize, want: Option<Kind>, cpu: bool) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        Self::check_range(at, len)?;
        // Chunks made outside the lock for this view: (pool chunk index, objects, kind got, device_local).
        let mut made: Vec<(usize, crate::RawChunk, Kind, bool)> = Vec::new();
        let result = loop {
            let st = self.lock_state();
            let mut st = self.wait_for(st, |st| {
                if !st.range_free(at, at + len as usize) {
                    return false;
                }
                if let Some(p) = st.pools.get(&pool.0) {
                    if offset % PAGE == 0 && offset.checked_add(len).is_some_and(|e| e <= p.size) {
                        let (first, last) = ((offset / p.chunk_size) as usize, ((offset + len - 1) / p.chunk_size) as usize);
                        if (first..=last).any(|i| p.backing[i].is_some_and(|(c, _)| st.materializing.contains(&c))) {
                            return false;
                        }
                    }
                }
                true
            });
            let held = crate::span!("held pool_view");
            let Some(p) = st.pools.get(&pool.0) else { break Err(Error::UnknownBlock) };
            let (size, cs, block, kind) = (p.size, p.chunk_size, p.block, want.unwrap_or(p.kind));
            if offset % PAGE != 0 || offset.checked_add(len).map_or(true, |e| e > size) {
                break Err(Error::Invalid("pool view outside pool / unaligned offset"));
            }
            let host = st.in_host(at, len);
            let lazy_ok = cfg!(windows) && cpu;
            if lazy_ok {
                crate::lazy::register(self);
            }
            let (first, last) = ((offset / cs) as usize, ((offset + len - 1) / cs) as usize);
            let missing: Vec<usize> = (first..=last)
                .filter(|&i| st.pools[&pool.0].backing[i].is_none() && !made.iter().any(|m| m.0 == i))
                .collect();
            if !missing.is_empty() {
                drop(held);
                drop(st);
                let res = if lazy_ok {
                    #[cfg(windows)]
                    { unsafe { self.make_pool_chunks_lazy(&missing, kind, cs) }.map(|v| v.into_iter().map(|(i, r, k)| (i, r, k, false)).collect()) }
                    #[cfg(not(windows))]
                    { unsafe { self.make_pool_chunks(&missing, kind, cs, false) } }
                } else {
                    unsafe { self.make_pool_chunks(&missing, kind, cs, !cpu) }
                };
                match res {
                    Ok(mut m) => { made.append(&mut m); continue; }
                    Err(e) => break Err(e),
                }
            }
            for (idx, raw, got, is_vram) in std::mem::take(&mut made) {
                if st.pools[&pool.0].backing[idx].is_some() {
                    // Backed by another caller while this one allocated: never named, freed as is.
                    unsafe { self.free_raw_chunk(raw) };
                    continue;
                }
                let c = if is_vram {
                    #[cfg(windows)]
                    { self.enter_vram_chunk(&mut st, got, cs, raw) }
                    #[cfg(not(windows))]
                    { unreachable!() }
                } else {
                    let c = self.enter_chunk(&mut st, got, cs, true, raw);
                    if got != kind {
                        st.stats.spills += 1;
                    }
                    let ch = st.chunks.get_mut(&c).unwrap();
                    ch.from_pool = true;
                    ch.free.alloc(cs, PAGE).unwrap();
                    self.used[got.index()].fetch_add(cs, Relaxed);
                    c
                };
                st.pools.get_mut(&pool.0).unwrap().backing[idx] = Some((c, got));
            }
            #[cfg(windows)]
            if cpu {
                let to_migrate: Vec<(u32, bool)> = (first..=last)
                    .filter_map(|i| st.pools[&pool.0].backing[i].map(|(c, _)| c))
                    .filter(|c| st.chunks[c].device_local)
                    .map(|c| (c, !host || st.chunks[&c].title_views > 0))
                    .collect();
                if !to_migrate.is_empty() {
                    drop(held);
                    drop(st);
                    let mut err = Ok(());
                    for (cid, import_gtt) in to_migrate {
                        if let Err(e) = self.migrate_vram_to_host(cid, import_gtt) {
                            err = Err(e);
                            break;
                        }
                    }
                    if let Err(e) = err { break Err(e); }
                    continue;
                }
            }
            #[cfg(windows)]
            if lazy_ok && host {
                let to_cpu: Vec<u32> = (first..=last)
                    .filter_map(|i| st.pools[&pool.0].backing[i].map(|(c, _)| c))
                    .filter(|c| st.chunks[c].memory == ash::vk::DeviceMemory::null() && !st.cpu_only.contains(c))
                    .collect();
                if !to_cpu.is_empty() {
                    drop(held);
                    drop(st);
                    self.ensure_cpu_only_chunks(&to_cpu)?;
                    continue;
                }
            }
            if !lazy_ok {
                let to_mat: Vec<u32> = (first..=last)
                    .filter_map(|i| st.pools[&pool.0].backing[i].map(|(c, _)| c))
                    .filter(|c| st.chunks[c].memory == ash::vk::DeviceMemory::null())
                    .collect();
                if !to_mat.is_empty() {
                    drop(held);
                    drop(st);
                    if let Err(e) = self.materialize_chunks(&to_mat) {
                        break Err(e);
                    }
                    continue;
                }
            }
            let mut pieces = vec![];
            let mut lo = offset;
            while lo < offset + len {
                let idx = (lo / cs) as usize;
                let hi = (offset + len).min((idx as u64 + 1) * cs);
                let chunk = st.pools[&pool.0].backing[idx].expect("pool chunk backed above").0;
                let c = &st.chunks[&chunk];
                let lazy = c.memory == ash::vk::DeviceMemory::null();
                pieces.push((at + (lo - offset) as usize, hi - lo, chunk, lo - idx as u64 * cs, c.backing, lazy));
                lo = hi;
            }
            let claim = st.claim(vec![(at, at + len as usize)], pieces.iter().map(|p| p.2).collect());
            drop(held);
            drop(st);
            break self.map_pieces(block, &pieces, claim, true, cpu);
        };
        // Chunks left over from a failed attempt: never booked.
        for (_, raw, _, _) in made {
            unsafe { self.free_raw_chunk(raw) };
        }
        result
    }

    /// Windows: creates `SEC_RESERVE` lazy chunks (no Vulkan allocation until first touch).
    #[cfg(windows)]
    unsafe fn make_pool_chunks_lazy(&self, missing: &[usize], kind: Kind, size: u64) -> Result<Vec<(usize, crate::RawChunk, Kind)>> {
        let mut made = Vec::with_capacity(missing.len());
        for &idx in missing {
            match self.make_lazy_chunk(size) {
                Ok(raw) => made.push((idx, raw, kind)),
                Err(e) => {
                    for (_, raw, _) in made {
                        self.free_raw_chunk(raw);
                    }
                    return Err(e);
                }
            }
        }
        Ok(made)
    }

    /// Makes the pool chunks `missing` (indices) of `size` bytes in `kind`, without the state lock:
    /// a VRAM pool spills to GTT write-combined when VRAM is full. On failure the ones made are freed.
    unsafe fn make_pool_chunks(&self, missing: &[usize], kind: Kind, size: u64, gpu_only: bool) -> Result<Vec<(usize, crate::RawChunk, Kind, bool)>> {
        let mut made = Vec::with_capacity(missing.len());
        for &idx in missing {
            #[cfg(windows)]
            if gpu_only {
                let pending_vram = made.iter().filter(|m: &&(usize, crate::RawChunk, Kind, bool)| m.3).count() as u64 * size;
                if self.can_use_device_vram(size + pending_vram) {
                    if let Ok(raw) = self.make_vram_chunk(size) {
                        made.push((idx, raw, kind, true));
                        continue;
                    }
                }
            }
            #[cfg(not(windows))]
            let _ = gpu_only;
            // `can_grow` reads `held`, which counts a chunk once it is entered, so the chunks this call
            // made already count here. (Callers allocating at the same time can still pass
            // `vram_limit` by the chunks in flight, one view's worth each; the driver's heap budget,
            // the other test, counts the memory at once.)
            let pending = made.iter().filter(|m: &&(usize, crate::RawChunk, Kind, bool)| !m.3 && m.2 == kind).count() as u64 * size;
            let try_kind = |k: Kind| -> Result<crate::RawChunk> {
                match self.make_chunk(k, size) {
                    Ok(r) => Ok(r),
                    #[cfg(windows)]
                    Err(Error::OutOfMemory(_)) if self.reclaim_for_oom(None, size) => self.make_chunk(k, size),
                    Err(e) => Err(e),
                }
            };
            let got = if self.can_grow(kind, size + pending) {
                try_kind(kind).map(|r| (r, kind))
            } else {
                Err(Error::OutOfMemory(kind))
            };
            let got = match got {
                Err(Error::OutOfMemory(_)) if kind == Kind::Vram && self.has_kind(Kind::GttWriteCombined) => {
                    self.log(&format!("VRAM full ({} MiB held), spilling pool chunk {idx} ({} MiB) to GTT write-combined",
                        self.held[0].load(Relaxed) >> 20, size >> 20));
                    try_kind(Kind::GttWriteCombined).map(|r| (r, Kind::GttWriteCombined))
                }
                other => other,
            };
            match got {
                Ok((raw, k)) => made.push((idx, raw, k, false)),
                Err(e) => {
                    for (_, raw, _, _) in made {
                        self.free_raw_chunk(raw);
                    }
                    return Err(e);
                }
            }
        }
        Ok(made)
    }

    /// Kind of the physical chunk holding pool offset `offset`, if backed yet.
    pub fn pool_chunk_kind(&self, pool: Pool, offset: u64) -> Option<Kind> {
        let st = self.lock_state();
        let p = st.pools.get(&pool.0)?;
        p.backing.get((offset / p.chunk_size) as usize).copied().flatten().map(|b| b.1)
    }

    /// Give back the backing of pool chunks fully inside `[offset, offset+len)`
    /// (their views everywhere are unmapped, ranges stay reserved).
    /// The caller guarantees the GPU is done with them.
    pub fn pool_release(&self, pool: Pool, offset: u64, len: u64) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        let st = self.lock_state();
        let cs = st.pools.get(&pool.0).ok_or(Error::UnknownBlock)?.chunk_size;
        let (first, last) = ((offset + cs - 1) / cs, (offset + len) / cs);
        let backed = |st: &State| -> Vec<u32> {
            st.pools.get(&pool.0).map_or(vec![], |p| (first..last).filter_map(|i| p.backing.get(i as usize).copied().flatten().map(|b| b.0)).collect())
        };
        let mut st = self.wait_for(st, |st| st.chunks_free(&backed(st)));
        let held = crate::span!("held pool_release");
        let p = st.pools.get_mut(&pool.0).ok_or(Error::UnknownBlock)?;
        let taken: Vec<(u32, Kind)> = (first..last).filter_map(|i| p.backing.get_mut(i as usize).and_then(|b| b.take())).collect();
        let (removed, claim) = self.carve_chunks(&mut st, &taken.iter().map(|t| t.0).collect::<Vec<_>>())?;
        for (c, k) in taken {
            self.used[k.index()].fetch_sub(cs, Relaxed);
            unsafe { self.destroy_chunk(&mut st, c) };
        }
        drop(held);
        drop(st);
        self.finish_unmap(&removed, claim);
        Ok(())
    }

    /// Destroy a pool: unmap all its views and free its backing.
    pub fn destroy_pool(&self, pool: Pool) -> Result<()> {
        let _send = self.send_after(); // binds this prepared go out after the lock (binds.rs `send`)
        let st = self.lock_state();
        let backed = |st: &State| -> Vec<u32> { st.pools.get(&pool.0).map_or(vec![], |p| p.backing.iter().flatten().map(|b| b.0).collect()) };
        let mut st = self.wait_for(st, |st| st.chunks_free(&backed(st)));
        let held = crate::span!("held destroy_pool");
        let p = st.pools.remove(&pool.0).ok_or(Error::UnknownBlock)?;
        let taken: Vec<(u32, Kind)> = p.backing.into_iter().flatten().collect();
        let (removed, claim) = self.carve_chunks(&mut st, &taken.iter().map(|t| t.0).collect::<Vec<_>>())?;
        for (c, k) in taken {
            self.used[k.index()].fetch_sub(p.chunk_size, Relaxed);
            unsafe { self.destroy_chunk(&mut st, c) };
        }
        st.blocks.remove(&p.block);
        drop(held);
        drop(st);
        self.finish_unmap(&removed, claim);
        Ok(())
    }
}

impl Memory {
    /// Enter a mapping into the lookup (and queue its bind), coalescing with an immediately
    /// preceding contiguous mapping over the same chunk/window/CPU-mode so per-page 64 KiB views
    /// do not trigger quadratic `set_runs_before` walks or inflate `st.maps`.
    pub(crate) fn insert_mapping(&self, st: &mut State, start: usize, len: u64, block: u64, chunk: u32, chunk_off: u64, bind: bool, cpu: bool) -> Result<()> {
        let _t = crate::span!("book insert_mapping");
        let host_only = st.in_host(start, len);
        let tail_run = st
            .maps
            .get(&(start + len as usize))
            .filter(|n| n.chunk == chunk && n.chunk_off == chunk_off + len)
            .map_or(0, |n| n.run);
        let same_win = (start as u64) >> WIN_SHIFT == (start as u64 + len - 1) >> WIN_SHIFT;

        if same_win {
            let prev_start_opt = st
                .maps
                .range(..start)
                .next_back()
                .filter(|&(&ps, p)| {
                    ps + p.len as usize == start
                        && p.block == block
                        && p.chunk == chunk
                        && p.chunk_off + p.len == chunk_off
                        && p.cpu == cpu
                        && st.in_host(ps, p.len) == host_only
                        && ((ps as u64) >> WIN_SHIFT) == ((start as u64) >> WIN_SHIFT)
                        && (host_only || p.recs.len() == 1)
                })
                .map(|(&ps, _)| ps);
            if let Some(prev_start) = prev_start_opt {
                let new_len = st.maps[&prev_start].len + len;
                let new_run = new_len + tail_run;
                if !host_only {
                    let rec = st.maps[&prev_start].recs[0].0;
                    self.lookup.extend(rec, start as u64, len, new_len, new_run).map_err(Error::Invalid)?;
                    st.maps.get_mut(&prev_start).unwrap().recs[0].2 = new_len;
                }
                crate::timeline::mapped(start as u64, len);
                if bind && !host_only {
                    let mem = st.chunks[&chunk].memory;
                    if mem != vk::DeviceMemory::null() {
                        let _q = crate::span!("book queue_bind");
                        self.queue_bind(st, start, len, mem, chunk_off)?;
                    }
                }
                {
                    let prev = st.maps.get_mut(&prev_start).unwrap();
                    prev.len = new_len;
                    prev.run = new_run;
                }
                st.stats.maps_entered += 1;
                self.set_runs_before(st, prev_start);
                self.check_reach(st, start, len);
                return Ok(());
            }
        }

        let mut recs = Vec::new();
        // The run goes on into the mapping that follows if it is the chunk's next bytes (a run is always committed
        // memory in one chunk: `memory_of`; `locate_span` looks further only for a view longer than it).
        let run = len + tail_run;
        if !host_only {
            let (mut s, e) = (start as u64, start as u64 + len);
            while s < e {
                let idx = s >> WIN_SHIFT;
                let hi = e.min((idx + 1) << WIN_SHIFT);
                let w = self.window(st, idx)?;
                // (A mapping across a window boundary gives its second record the mapping's run, an
                // overestimate by the first record's length; `locate_span` cuts at the window's end.)
                let c = &st.chunks[&chunk];
                let off = chunk_off + (s - start as u64);
                let mem_raw = vk::Handle::as_raw(c.memory);
                let backing_da = crate::evict::chunk_backing_id(chunk) + off;
                let _l = crate::span!("book lookup insert");
                let rec = self.lookup.insert(RecordData { start: s, len: hi - s, buffer: vk::Handle::as_raw(w.buffer),
                    buffer_offset: s - (idx << WIN_SHIFT), device_base: w.da, run, backing: backing_da,
                    memory: mem_raw, memory_off: off, memory_size: c.size, kind: c.kind.index() as u64 }).map_err(Error::Invalid)?;
                recs.push((rec, s, hi - s));
                s = hi;
            }
        }
        crate::timeline::mapped(start as u64, len);
        if bind && !host_only {
            let mem = st.chunks[&chunk].memory;
            if mem != vk::DeviceMemory::null() {
                let _q = crate::span!("book queue_bind");
                self.queue_bind(st, start, len, mem, chunk_off)?;
            }
        }
        st.maps.insert(start, Mapping { len, block, recs, chunk, chunk_off, run, cpu });
        if let Some(c) = st.chunks.get_mut(&chunk) {
            c.mappings.insert(start);
            if !host_only {
                c.title_views += 1;
            }
        }
        st.stats.maps_entered += 1;
        self.set_runs_before(st, start);
        st.blocks.get_mut(&block).unwrap().mappings.insert(start);
        self.check_reach(st, start, len);
        Ok(())
    }

    /// Brings the `run` of the mappings that end at `at` (and of those that run into them) up to
    /// date after the mappings from `at` on changed.
    pub(crate) fn set_runs_before(&self, st: &mut State, at: usize) {
        let _t = crate::span!("book set_runs_before");
        let mut next = st.maps.get(&at).map(|m| (m.chunk, m.chunk_off, m.run));
        let mut at = at;
        loop {
            let Some((&ms, m)) = st.maps.range(..at).next_back() else { return };
            if ms + m.len as usize != at {
                return;
            }
            let run = m.len + match next { Some((c, off, r)) if c == m.chunk && off == m.chunk_off + m.len => r, _ => 0 };
            if run == m.run {
                return;
            }
            let m = st.maps.get_mut(&ms).unwrap();
            m.run = run;
            for &(r, _, _) in &m.recs {
                self.lookup.set_run(r, run);
            }
            next = Some((m.chunk, m.chunk_off, run));
            st.stats.run_updates += 1;
            at = ms;
        }
    }
}
