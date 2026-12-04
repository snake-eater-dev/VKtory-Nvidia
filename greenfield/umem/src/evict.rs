//! GPU memory eviction (dematerialization) for Windows lazy `umem` chunks.
//!
//! Each Windows lazy chunk separates its OS RAM/pagefile allocation (`SEC_RESERVE` section in
//! `Chunk::backing`) from its Vulkan WDDM shared-GPU-memory import (`vk::DeviceMemory` +
//! `vk::Buffer` + sparse title-window bindings). Evicting a chunk unbinds it from the title window,
//! clears `lookup`'s Vulkan handle (`memory = 0`), marks the chunk `cpu_only`, decrements `held`,
//! and buries only `(buffer, memory)` in the graveyard until earlier GPU work finishes. The CPU
//! views stay valid and writable in RAM; a future GPU lookup (`locate`, `locate_span`, `memory_of`)
//! re-imports the same `backing.host_ptr`.

use crate::{Kind, Memory, Result, State};
use ash::vk;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering::Relaxed};

/// Shift used to pack `(chunk_id + 1, chunk_offset)` into `RecordData::backing`.
/// Chunks are 4–64 MiB (< 64 GiB = `1 << 36`), so chunk offsets fit cleanly in the low 36 bits.
pub(crate) const BACKING_CHUNK_SHIFT: u32 = 36;

/// Stable backing identity for a chunk offset, independent of Vulkan `DeviceMemory` re-imports.
#[inline]
pub(crate) fn chunk_backing_id(chunk: u32) -> u64 {
    (u64::from(chunk) + 1) << BACKING_CHUNK_SHIFT
}

/// Extracts `chunk_id` from a synthetic `backing_id`, if valid.
#[inline]
pub(crate) fn chunk_from_backing(backing: u64) -> Option<u32> {
    let hi = backing >> BACKING_CHUNK_SHIFT;
    (hi > 0).then(|| (hi - 1) as u32)
}

/// Touch flag: bound or read persistently (`locate`, `locate_span`, `memory_of`).
pub(crate) const TOUCH_BUF: u64 = 1 << 63;
/// Touch flag: used for a one-shot transfer/upload (`locate_oneshot`, `locate_span_oneshot`).
pub(crate) const TOUCH_COPY: u64 = 1 << 62;
/// Touch flag: pinned for an in-place `VkImage` (`memory_of`).
pub(crate) const TOUCH_PINNED: u64 = 1 << 61;
/// Touch flag: chunk currently lives on pure `DEVICE_LOCAL` VRAM (`vram.rs`).
pub(crate) const TOUCH_VRAM: u64 = 1 << 60;
/// Bit shift where the 24-bit present frame generation sits inside each `TouchTable` entry.
pub(crate) const TOUCH_FRAME_SHIFT: u32 = 36;
pub(crate) const FRAME_WRAP_MASK: u64 = (1 << 24) - 1;
/// Bits 36..60 store the 24-bit frame generation of the last touch.
pub(crate) const TOUCH_FRAME_MASK: u64 = FRAME_WRAP_MASK << TOUCH_FRAME_SHIFT;
/// Low 36 bits store `now_ms()` of the last GPU lookup or materialization (~2.18 year wrap).
pub(crate) const TOUCH_TIME_MASK: u64 = (1 << 36) - 1;

#[inline]
fn pack_touch(frame: u64, ms: u64) -> u64 {
    ((frame & FRAME_WRAP_MASK) << TOUCH_FRAME_SHIFT) | (ms & TOUCH_TIME_MASK)
}

const SEG_BITS: u32 = 10;
const SEG_SIZE: usize = 1 << SEG_BITS;
const MAX_SEGS: usize = 64;

/// Lock-free per-chunk touch timestamp, frame generation, and usage-class table (`1024`-entry segments).
pub(crate) struct TouchTable {
    segs: [AtomicPtr<[AtomicU64; SEG_SIZE]>; MAX_SEGS],
    present_gen: AtomicU64,
    evict_paused: AtomicBool,
}

impl TouchTable {
    pub(crate) const fn new() -> Self {
        Self {
            segs: [const { AtomicPtr::new(std::ptr::null_mut()) }; MAX_SEGS],
            present_gen: AtomicU64::new(0),
            evict_paused: AtomicBool::new(false),
        }
    }

    #[inline]
    pub(crate) fn note_present(&self) {
        self.present_gen.fetch_add(1, Relaxed);
    }

    #[inline]
    pub(crate) fn present_gen(&self) -> u64 {
        self.present_gen.load(Relaxed)
    }

    #[inline]
    pub(crate) fn set_evict_paused(&self, paused: bool) {
        self.evict_paused.store(paused, Relaxed);
    }

    #[inline]
    pub(crate) fn evict_paused(&self) -> bool {
        self.evict_paused.load(Relaxed)
    }

    fn slot(&self, id: u32) -> Option<&AtomicU64> {
        let idx = id as usize;
        let s = idx >> SEG_BITS;
        let ptr = self.segs.get(s)?.load(std::sync::atomic::Ordering::Acquire);
        if ptr.is_null() {
            return None;
        }
        // SAFETY: segments live for the lifetime of `TouchTable` (`&self` borrows `Memory`).
        Some(unsafe { &(&*ptr)[idx & (SEG_SIZE - 1)] })
    }

    /// Ensures the segment for chunk `id` exists and seeds its timestamp if zero.
    pub(crate) fn ensure(&self, id: u32) {
        let idx = id as usize;
        let s = idx >> SEG_BITS;
        let Some(cell) = self.segs.get(s) else { return };
        let mut ptr = cell.load(std::sync::atomic::Ordering::Acquire);
        if ptr.is_null() {
            let boxed = Box::new([const { AtomicU64::new(0) }; SEG_SIZE]);
            let raw = Box::into_raw(boxed);
            match cell.compare_exchange(
                std::ptr::null_mut(),
                raw,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            ) {
                Ok(_) => ptr = raw,
                Err(existing) => {
                    // SAFETY: `raw` lost the race and was never published.
                    unsafe { drop(Box::from_raw(raw)) };
                    ptr = existing;
                }
            }
        }
        // SAFETY: `ptr` points to an initialized `[AtomicU64; SEG_SIZE]` kept until `Drop`.
        let slot = unsafe { &(&*ptr)[idx & (SEG_SIZE - 1)] };
        let init = pack_touch(self.present_gen(), now_ms());
        let _ = slot.compare_exchange(0, init, Relaxed, Relaxed);
    }

    /// Records usage `flag` (`0`, `TOUCH_BUF`, `TOUCH_COPY`, or `TOUCH_PINNED`) and refreshes frame + `now_ms`.
    #[inline]
    pub(crate) fn record(&self, id: u32, flag: u64) {
        let Some(slot) = self.slot(id) else { return };
        let cur_frame = self.present_gen() & FRAME_WRAP_MASK;
        let now = now_ms() & TOUCH_TIME_MASK;
        let cur = slot.load(Relaxed);
        let old_frame = (cur & TOUCH_FRAME_MASK) >> TOUCH_FRAME_SHIFT;
        let old_ms = cur & TOUCH_TIME_MASK;
        if (cur & flag) == flag && old_frame == cur_frame && (now.wrapping_sub(old_ms) & TOUCH_TIME_MASK) < 16 {
            return;
        }
        let _ = slot.fetch_update(Relaxed, Relaxed, |v| {
            let vf = (v & TOUCH_FRAME_MASK) >> TOUCH_FRAME_SHIFT;
            let vm = v & TOUCH_TIME_MASK;
            let ms = if vf == cur_frame { vm.max(now) } else { now };
            let next = (v & !(TOUCH_FRAME_MASK | TOUCH_TIME_MASK)) | flag | pack_touch(cur_frame, ms);
            (next != v).then_some(next)
        });
    }

    /// Lock-free convenience wrapper that resolves `chunk_id` from `RecordData::backing`.
    #[inline]
    pub(crate) fn record_from_backing(&self, backing: u64, flag: u64) {
        if let Some(id) = chunk_from_backing(backing) {
            self.record(id, flag);
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: u32) -> u64 {
        self.slot(id).map_or(0, |s| s.load(Relaxed))
    }

    #[inline]
    pub(crate) fn clear_flag(&self, id: u32, flag: u64) {
        if let Some(slot) = self.slot(id) {
            slot.fetch_and(!flag, Relaxed);
        }
    }
}

impl Drop for TouchTable {
    fn drop(&mut self) {
        for s in &mut self.segs {
            let p = *s.get_mut();
            if !p.is_null() {
                // SAFETY: each non-null pointer came from `Box::into_raw` in `ensure`.
                unsafe { drop(Box::from_raw(p)) };
                *s.get_mut() = std::ptr::null_mut();
            }
        }
    }
}

/// Milliseconds since the first call (shared monotonic clock for `TouchTable` and retry backoff).
pub(crate) fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

#[cfg(windows)]
fn evict_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("UMEM_EVICT").map_or(true, |v| v.trim() != "0"))
}

#[cfg(windows)]
static EVICT_LOG_COUNT: AtomicU64 = AtomicU64::new(0);

impl Memory {
    /// Ensures chunk `chunk_id` is materialized and marks it pinned (`c.pinned = true`) so it
    /// is never evicted while an in-place Vulkan image is bound to its `vk::DeviceMemory`.
    pub(crate) fn pin_chunk(&self, chunk_id: u32) -> Result<bool> {
        loop {
            let mut st = self.lock_state();
            let Some(c) = st.chunks.get_mut(&chunk_id) else {
                return Ok(false);
            };
            if c.memory == vk::DeviceMemory::null() {
                drop(st);
                if !self.materialize_chunk(chunk_id)? {
                    return Ok(false);
                }
                continue;
            }
            c.pinned = true;
            self.touch.record(chunk_id, TOUCH_PINNED | TOUCH_BUF);
            return Ok(true);
        }
    }

    /// Dematerializes chunk `chunk_id` on the GPU while keeping its OS backing and CPU views intact.
    /// Returns `Some((size, after, reader_after))` when evicted, or `None` if ineligible.
    #[cfg(all(windows, test))]
    pub(crate) fn evict_chunk_locked(&self, st: &mut State, chunk_id: u32) -> Result<Option<(u64, u64, u64)>> {
        let (cnt, bytes, after, reader_after) = self.evict_chunks_locked(st, &[(1, 0, chunk_id)], 1, u64::MAX, u8::MAX)?;
        Ok((cnt > 0).then_some((bytes, after, reader_after)))
    }

    /// Dematerializes up to `max_chunks` / `target_bytes` eligible candidates (`tier <= max_tier`)
    /// using a single scan of `st.maps` and a single prepared `vkQueueBindSparse` batch.
    #[cfg(windows)]
    pub(crate) fn evict_chunks_locked(
        &self,
        st: &mut State,
        cands: &[(u8, u64, u32)],
        max_chunks: u64,
        target_bytes: u64,
        max_tier: u8,
    ) -> Result<(u64, u64, u64, u64)> {
        let mut victims: Vec<(u32, Kind, u64, vk::Buffer, vk::DeviceMemory)> = Vec::new();
        let mut victim_set = std::collections::HashSet::new();
        let mut total_bytes = 0u64;

        for &(tier, _, chunk_id) in cands {
            if tier > max_tier {
                break;
            }
            if victims.len() as u64 >= max_chunks || total_bytes >= target_bytes {
                break;
            }
            if victim_set.contains(&chunk_id) {
                continue;
            }
            let Some(c) = st.chunks.get(&chunk_id) else {
                continue;
            };
            if c.memory == vk::DeviceMemory::null()
                || c.pinned
                || c.device_local
                || c.backing.section == 0
                || st.materializing.contains(&chunk_id)
                || st.busy_chunks.contains_key(&chunk_id)
                || (self.touch.get(chunk_id) & TOUCH_PINNED) != 0
            {
                continue;
            }
            victim_set.insert(chunk_id);
            total_bytes += c.size;
            victims.push((chunk_id, c.kind, c.size, c.buffer, c.memory));
        }
        if victims.is_empty() {
            return Ok((0, 0, 0, 0));
        }

        for &(cid, _, _, _, _) in &victims {
            self.unbind_stale(st, cid, 0, u64::MAX);
        }

        let mut to_unbind: Vec<(usize, u64, Vec<u32>)> = Vec::new();
        for &(cid, _, _, _, _) in &victims {
            if let Some(c) = st.chunks.get(&cid) {
                for &ms in &c.mappings {
                    if let Some(m) = st.maps.get(&ms).filter(|m| !st.in_host(ms, m.len)) {
                        to_unbind.push((ms, m.len, m.recs.iter().map(|&(r, _, _)| r).collect()));
                    }
                }
            }
        }

        for &(ms, len, _) in &to_unbind {
            self.queue_bind(st, ms, len, vk::DeviceMemory::null(), 0)?;
        }
        for (_, _, recs) in to_unbind {
            for r in recs {
                self.lookup.set_memory(r, 0);
            }
        }

        let evicted_chunks = victims.len() as u64;
        for &(cid, kind, size, _, _) in &victims {
            let c = st.chunks.get_mut(&cid).unwrap();
            c.memory = vk::DeviceMemory::null();
            c.buffer = vk::Buffer::null();
            c.device_address = 0;
            st.cpu_only.insert(cid);
            self.held[kind.index()].fetch_sub(size, Relaxed);
            st.stats.chunks_evicted += 1;
        }

        // One sparse flush batch for the entire eviction group so GPU unbinds do not serialize.
        let (after, reader_after) = self.prepare_forced_and_stamp(st);
        for (cid, _, size, old_buf, old_mem) in victims {
            // SAFETY: each chunk is un-pinned, has no live sparse bindings once `after` passes, and
            // retains `c.backing` until `destroy_chunk` or `reap_all`.
            unsafe { self.bury_gpu_only_at(st, Some(cid), old_buf, old_mem, size, false, after, reader_after) };
        }
        Ok((evicted_chunks, total_bytes, after, reader_after))
    }

    #[cfg(windows)]
    #[allow(clippy::too_many_arguments)]
    fn collect_evict_candidates(
        &self,
        st: &State,
        now: u64,
        cur_frame: u64,
        exclude: Option<u32>,
        allow_tier3: bool,
        allow_tier4: bool,
        min_idle_t2: u64,
        min_idle_t3: u64,
        min_frames_t2: u64,
        min_frames_t3: u64,
    ) -> Vec<(u8, u64, u32)> {
        let cur_frame_wrapped = cur_frame & FRAME_WRAP_MASK;
        let now_wrapped = now & TOUCH_TIME_MASK;
        let mut out = Vec::new();
        for (&id, c) in &st.chunks {
            if Some(id) == exclude
                || c.memory == vk::DeviceMemory::null()
                || c.pinned
                || c.device_local
                || c.backing.section == 0
                || st.materializing.contains(&id)
                || st.busy_chunks.contains_key(&id)
            {
                continue;
            }
            let t = self.touch.get(id);
            if t & TOUCH_PINNED != 0 {
                continue;
            }
            let last_frame = (t & TOUCH_FRAME_MASK) >> TOUCH_FRAME_SHIFT;
            let last_ms = t & TOUCH_TIME_MASK;
            let age_ms = now_wrapped.wrapping_sub(last_ms) & TOUCH_TIME_MASK;
            let age_frames = cur_frame_wrapped.wrapping_sub(last_frame) & FRAME_WRAP_MASK;
            let frames_ok_t2 = cur_frame == 0 || age_frames >= min_frames_t2;
            let frames_ok_t3 = cur_frame == 0 || age_frames >= min_frames_t3;
            let is_buf = t & TOUCH_BUF != 0;
            let is_copy = t & TOUCH_COPY != 0;

            let tier = if c.title_views == 0 {
                Some(1u8)
            } else if c.from_pool && is_copy && !is_buf && age_ms >= min_idle_t2 && frames_ok_t2 {
                Some(2u8)
            } else if allow_tier3 && c.from_pool && age_ms >= min_idle_t3 && frames_ok_t3 {
                Some(if c.kind == Kind::GttCached { 3u8 } else { 4u8 })
            } else if allow_tier4 && !c.from_pool && age_ms >= min_idle_t3 && frames_ok_t3 {
                Some(if c.kind == Kind::GttCached { 5u8 } else { 6u8 })
            } else {
                None
            };
            if let Some(tr) = tier {
                out.push((tr, pack_touch(last_frame, last_ms), id));
            }
        }
        out.sort_unstable();
        out
    }

    /// Periodic background eviction called on `umem-binds` whenever GTT usage exceeds watermarks.
    #[cfg(windows)]
    pub(crate) fn maybe_reclaim_background(&self) {
        let now = now_ms();
        let last = self.last_reclaim_ms.load(Relaxed);
        if now.saturating_sub(last) < 200 {
            return;
        }
        if self.last_reclaim_ms.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
            return;
        }
        self.maybe_reclaim_vram_background();
        if !evict_enabled() {
            return;
        }
        let mut g = self.budget(Kind::GttCached);
        if g.heap_budget == 0 {
            return;
        }
        // Reap any completed graveyard entries before judging pressure so finished evictions are
        // reflected before choosing new victims.
        if self.buried_bytes.load(Relaxed) > 0 {
            let freed = {
                let mut st = crate::lockwait::lock(&self.state).unwrap();
                self.reap(&mut st)
            };
            if freed > 0 {
                g = self.budget(Kind::GttCached);
            }
        }
        let eff = g.heap_usage.saturating_sub(self.buried_bytes.load(Relaxed));
        let soft = g.heap_budget * 65 / 100;
        if eff <= soft {
            return;
        }
        let tier2 = g.heap_budget * 78 / 100;
        let low = tier2;
        let high = g.heap_budget * 86 / 100;
        let crit = g.heap_budget * 92 / 100;
        let cur_frame = self.touch.present_gen();
        let paused = self.touch.evict_paused();

        // While the renderer is stalled compiling pipelines, wall-clock time keeps advancing even
        // though frames are not progressing: restrict background eviction to unviewed Tier 1 chunks.
        let (allow_t3, allow_t4, max_tier, min_t2, min_t3, min_f2, min_f3, max_chunks, target_bytes) = if paused {
            (false, false, 1u8, u64::MAX, u64::MAX, u64::MAX, u64::MAX, 16u64, eff.saturating_sub(soft).min(64 * crate::MIB))
        } else if eff >= crit {
            (true, true, 6u8, 500, 3_000, 6, 30, 32u64, eff.saturating_sub(low).min(128 * crate::MIB))
        } else if eff >= high {
            (true, false, 4u8, 2_000, 15_000, 30, 180, 16u64, eff.saturating_sub(low).min(64 * crate::MIB))
        } else if eff >= tier2 {
            (false, false, 2u8, 5_000, u64::MAX, 60, u64::MAX, 16u64, eff.saturating_sub(soft).min(64 * crate::MIB))
        } else {
            // Between 65% and 78%: proactively reclaim unviewed / host-only chunks (Tier 1) only.
            (false, false, 1u8, u64::MAX, u64::MAX, u64::MAX, u64::MAX, 16u64, eff.saturating_sub(soft).min(64 * crate::MIB))
        };

        let (evicted_chunks, evicted_bytes) = {
            let mut st = crate::lockwait::lock(&self.state).unwrap();
            let cands = self.collect_evict_candidates(&st, now, cur_frame, None, allow_t3, allow_t4, min_t2, min_t3, min_f2, min_f3);
            match self.evict_chunks_locked(&mut st, &cands, max_chunks, target_bytes, max_tier) {
                Ok((cnt, bytes, _, _)) => (cnt, bytes),
                Err(_) => (0, 0),
            }
        };
        if evicted_chunks > 0 {
            self.send(true);
            let n = EVICT_LOG_COUNT.fetch_add(evicted_chunks, Relaxed) + evicted_chunks;
            if n <= 8 || n % 64 < evicted_chunks {
                self.log(&format!(
                    "umem: background evict {evicted_chunks} chunks ({} MiB, GTT {}/{} MiB)",
                    evicted_bytes >> 20,
                    g.heap_usage >> 20,
                    g.heap_budget >> 20,
                ));
            }
        }
    }

    /// Synchronous reclaim called when Vulkan refuses a host import with `OutOfMemory`.
    /// First reaps already-idle graveyard entries, then evicts cold chunks and waits safely.
    #[cfg(windows)]
    pub(crate) fn reclaim_for_oom(&self, exclude: Option<u32>, want_bytes: u64) -> bool {
        if !evict_enabled() {
            return false;
        }
        let now = now_ms();
        let cur_frame = self.touch.present_gen();
        let (freed1, evicted_chunks, max_after, max_reader_after) = {
            let mut st = crate::lockwait::lock(&self.state).unwrap();
            let freed1 = self.reap(&mut st);
            if freed1 >= want_bytes {
                return true;
            }
            let target = (want_bytes * 8).max(32 * crate::MIB).min(128 * crate::MIB);
            let cands = self.collect_evict_candidates(&st, now, cur_frame, exclude, true, true, 0, 250, 2, 4);
            let first = self.evict_chunks_locked(&mut st, &cands, 64, target, 6);
            let res = match first {
                Ok((0, _, _, _)) => {
                    let all_cands = self.collect_evict_candidates(&st, now, cur_frame, exclude, true, true, 0, 250, 1, 1);
                    self.evict_chunks_locked(&mut st, &all_cands, 64, target, 6)
                }
                other => other,
            };
            match res {
                Ok((cnt, _, ma, mra)) => (freed1, cnt, ma, mra),
                Err(_) => (freed1, 0, 0, 0),
            }
        };
        if evicted_chunks == 0 {
            return freed1 > 0;
        }
        self.send(true);
        let _waited = self.wait_for_reap_safe(max_after, max_reader_after, 100_000_000);
        let freed2 = {
            let mut st = crate::lockwait::lock(&self.state).unwrap();
            self.reap(&mut st)
        };
        freed1 + freed2 > 0
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{Config, Kind, Memory, MIB};
    use ash::vk;

    #[test]
    fn windows_evict_unviewed_pool_chunk_frees_vulkan_and_preserves_data() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 16 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 4 * MIB).expect("reserve placeholder");
        m.pool_view(pool, 0, 4 * MIB, base).expect("lazy pool_view");

        let p = base as *mut u64;
        unsafe { p.write_volatile(0xDEAD_BEEF_CAFE_0001) };
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);

        let cid = chunk_from_backing(m.backing_of(base).unwrap().0).expect("chunk id");
        m.unview(base, 4 * MIB).expect("unview");
        assert!(m.wait_binds(5_000_000_000));

        let (views, evicted) = {
            let mut st = m.lock_state();
            let v = st.chunks[&cid].title_views;
            (v, m.evict_chunk_locked(&mut st, cid).unwrap().expect("evict"))
        };
        assert_eq!(views, 0);
        let (sz, after, reader_after) = evicted;
        assert_eq!(sz, 4 * MIB);
        assert_eq!(m.budget(Kind::GttCached).held, 0);
        assert_eq!(m.stats().chunks_evicted, 1);
        m.send(true);
        assert!(m.wait_for_reap_safe(after, reader_after, 5_000_000_000));
        let (freed, in_cpu_only) = {
            let mut st = m.lock_state();
            let f = m.reap(&mut st);
            (f, st.cpu_only.contains(&cid))
        };
        assert_eq!(freed, 4 * MIB);
        assert!(in_cpu_only);
        assert_eq!(m.buried(), 0);

        // Map a new title view over the same pool chunk: data must still be there, and locate re-imports it.
        m.pool_view(pool, 0, 4 * MIB, base).expect("re-view");
        assert_eq!(unsafe { p.read_volatile() }, 0xDEAD_BEEF_CAFE_0001);
        assert_eq!(m.budget(Kind::GttCached).held, 0, "cpu re-view after eviction avoids eager import");
        assert!(m.locate(base).is_some(), "GPU locate re-imports chunk");
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);
        assert_eq!(m.stats().chunks_reimported, 1);

        m.unview(base, 4 * MIB).expect("unview final");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_evict_lru_tiers_prefer_unviewed_then_copy_then_buf_and_skip_pinned() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 16 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 16 * MIB).expect("reserve 16 MiB");
        m.pool_view(pool, 0, 16 * MIB, base).expect("lazy pool_view");

        let addrs = [base, base + 4 * MIB as usize, base + 8 * MIB as usize, base + 12 * MIB as usize];
        for &a in &addrs {
            unsafe { (a as *mut u32).write_volatile(0x11) };
        }
        assert_eq!(m.budget(Kind::GttCached).held, 16 * MIB);

        let c_unviewed = chunk_from_backing(m.backing_of(addrs[0]).unwrap().0).unwrap();
        let c_copy = chunk_from_backing(m.backing_of(addrs[1]).unwrap().0).unwrap();
        let c_buf = chunk_from_backing(m.backing_of(addrs[2]).unwrap().0).unwrap();
        let c_pin = chunk_from_backing(m.backing_of(addrs[3]).unwrap().0).unwrap();

        m.unview(addrs[0], 4 * MIB).expect("unview chunk 0");
        assert!(m.locate_oneshot(addrs[1]).is_some());
        assert!(m.locate(addrs[2]).is_some());
        assert!(m.memory_of(addrs[3]).is_some());

        let cands = {
            let st = m.lock_state();
            m.collect_evict_candidates(&st, now_ms() + 10_000, 0, None, true, true, 0, 0, 0, 0)
        };
        let ids: Vec<(u8, u32)> = cands.into_iter().map(|(t, _, id)| (t, id)).collect();
        assert_eq!(ids, vec![(1, c_unviewed), (2, c_copy), (3, c_buf)]);
        assert!(!ids.iter().any(|&(_, id)| id == c_pin), "pinned chunk must be skipped");

        m.unview(addrs[1], 12 * MIB).expect("unview rest");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_host_range_pool_view_stays_cpu_only_and_zero_wddm() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let host_win = crate::reserve(None, 4 * MIB).expect("reserve host_range");
        m.host_range(host_win, 4 * MIB);

        let binds_before = m.stats().binds_queued;
        m.pool_view(pool, 0, 4 * MIB, host_win).expect("pool_view in host_range");
        assert_eq!(m.budget(Kind::GttCached).held, 0, "host_range must not consume WDDM shared memory");
        assert_eq!(m.stats().binds_queued, binds_before, "host_range must not queue sparse binds");
        assert!(!m.is_mapped(host_win), "host_range is excluded from title lookup");

        unsafe { ((host_win + 64) as *mut u64).write_volatile(0xCAFE_1234_5678_9ABC) };
        let title_win = crate::reserve(None, 4 * MIB).expect("reserve title view");
        m.pool_view(pool, 0, 4 * MIB, title_win).expect("title pool_view");
        assert_eq!(m.budget(Kind::GttCached).held, 0, "title view over cpu_only stays CPU-only until GPU locate");
        assert!(m.locate(title_win).is_some(), "GPU locate imports chunk");
        assert_eq!(m.budget(Kind::GttCached).held, 4 * MIB);
        assert_eq!(unsafe { ((title_win + 64) as *const u64).read_volatile() }, 0xCAFE_1234_5678_9ABC);

        m.unview(title_win, 4 * MIB).expect("unview title");
        m.unview(host_win, 4 * MIB).expect("unview host");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_evict_then_destroy_while_buried_keeps_backing_alive() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let mut ti = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let reader = unsafe {
            m.device().create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut ti), None)
        }
        .expect("timeline sem");
        m.set_reader_timeline(reader);
        m.reader_reserve(5);

        let pool = m.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 4 * MIB).expect("reserve placeholder");
        m.pool_view(pool, 0, 4 * MIB, base).expect("lazy pool_view");
        unsafe { (base as *mut u32).write_volatile(0x4242) };
        let cid = chunk_from_backing(m.backing_of(base).unwrap().0).unwrap();

        let (_sz, after, _reader_after) = {
            let mut st = m.lock_state();
            m.evict_chunk_locked(&mut st, cid).unwrap().expect("evict while reader reserved")
        };
        m.send(true);
        assert!(m.wait_for_reap_safe(after, 0, 5_000_000_000), "sparse unbind batch must complete");
        assert!(m.buried() >= 1, "buried GPU memory waits on reader timeline 5");

        // Destroying the pool while its evicted GPU memory is still in the graveyard must attach
        // `c.backing` to the Dead entry rather than closing it before `vkFreeMemory`.
        m.unview(base, 4 * MIB).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
        assert_eq!(m.buried(), 1, "Dead entry stays in graveyard with attached OS backing");

        // Safe wait returns false without deadlocking while reader_reserved (5) > reader_submitted (0).
        assert!(!m.wait_for_reap_safe(after, 5, 1_000_000));

        // Complete the reader timeline and reap: frees Vulkan memory then closes OS backing.
        unsafe {
            m.device()
                .signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(reader).value(5))
                .expect("signal reader");
        }
        let freed = {
            let mut st = m.lock_state();
            m.reap(&mut st)
        };
        assert_eq!(freed, 4 * MIB);
        assert_eq!(m.buried(), 0);
        m.set_reader_timeline(vk::Semaphore::null());
        unsafe { m.device().destroy_semaphore(reader, None) };
    }

    #[test]
    fn windows_batch_evict_uses_single_sparse_flush() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 16 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 16 * MIB).expect("reserve 16 MiB");
        m.pool_view(pool, 0, 16 * MIB, base).expect("lazy pool_view");
        for i in 0..4usize {
            let a = base + i * (4 * MIB as usize);
            unsafe { (a as *mut u64).write_volatile(0xABCD_0000 + i as u64) };
        }
        assert!(m.wait_binds(5_000_000_000));
        let flushes_before = m.stats().bind_flushes;

        let cands: Vec<(u8, u64, u32)> = (0..4usize)
            .map(|i| {
                let cid = chunk_from_backing(m.backing_of(base + i * (4 * MIB as usize)).unwrap().0).unwrap();
                (2u8, i as u64, cid)
            })
            .collect();

        let (cnt, bytes, after, reader_after) = {
            let mut st = m.lock_state();
            m.evict_chunks_locked(&mut st, &cands, 64, u64::MAX, 6).expect("batch evict")
        };
        assert_eq!(cnt, 4);
        assert_eq!(bytes, 16 * MIB);
        assert_eq!(m.stats().chunks_evicted, 4);
        assert_eq!(m.stats().bind_flushes, flushes_before + 1, "all 4 chunk unbinds must share 1 sparse flush");
        assert_eq!(m.budget(Kind::GttCached).held, 0);

        m.send(true);
        assert!(m.wait_for_reap_safe(after, reader_after, 5_000_000_000));
        let freed = {
            let mut st = m.lock_state();
            m.reap(&mut st)
        };
        assert_eq!(freed, 16 * MIB);

        m.unview(base, 16 * MIB).expect("unview");
        m.destroy_pool(pool).expect("destroy_pool");
    }

    #[test]
    fn windows_evict_respects_frame_age_and_stall_pause() {
        let m = Memory::new(Config::default()).expect("umem::Memory::new");
        let pool = m.create_pool(Kind::GttCached, 16 * MIB, 4 * MIB).expect("create_pool");
        let base = crate::reserve(None, 8 * MIB).expect("reserve 8 MiB");
        m.pool_view(pool, 0, 8 * MIB, base).expect("lazy pool_view");

        // Touch both chunks so they materialize at frame 0, then advance to frame 10 and touch chunk 1.
        unsafe {
            (base as *mut u32).write_volatile(0x11);
            ((base + 4 * MIB as usize) as *mut u32).write_volatile(0x22);
        }
        let c_unviewed = chunk_from_backing(m.backing_of(base).unwrap().0).unwrap();
        let c_buf = chunk_from_backing(m.backing_of(base + 4 * MIB as usize).unwrap().0).unwrap();
        m.unview(base, 4 * MIB).expect("unview chunk 0");

        for _ in 0..10 {
            m.note_present();
        }
        assert!(m.locate(base + 4 * MIB as usize).is_some());

        // Advance to frame 11: even if wall-clock age looks large, `min_frames_t3 = 5` keeps `c_buf` safe.
        m.note_present();
        let cands_f11 = {
            let st = m.lock_state();
            m.collect_evict_candidates(&st, now_ms() + 60_000, m.touch.present_gen(), None, true, true, 0, 0, 5, 5)
        };
        assert_eq!(cands_f11.iter().map(|c| (c.0, c.2)).collect::<Vec<_>>(), vec![(1, c_unviewed)]);

        // Advance to frame 15 (`age_frames == 5`): now `c_buf` becomes eligible.
        for _ in 0..4 {
            m.note_present();
        }
        let cands_f15 = {
            let st = m.lock_state();
            m.collect_evict_candidates(&st, now_ms() + 60_000, m.touch.present_gen(), None, true, true, 0, 0, 5, 5)
        };
        assert_eq!(cands_f15.iter().map(|c| (c.0, c.2)).collect::<Vec<_>>(), vec![(1, c_unviewed), (3, c_buf)]);

        // Pause flag transitions and Tier 1 availability while paused.
        m.set_evict_paused(true);
        assert!(m.touch.evict_paused());
        let paused_cands = {
            let st = m.lock_state();
            m.collect_evict_candidates(&st, now_ms() + 60_000, m.touch.present_gen(), None, false, false, u64::MAX, u64::MAX, u64::MAX, u64::MAX)
        };
        assert_eq!(paused_cands.iter().map(|c| (c.0, c.2)).collect::<Vec<_>>(), vec![(1, c_unviewed)]);
        m.set_evict_paused(false);
        assert!(!m.touch.evict_paused());

        m.unview(base + 4 * MIB as usize, 4 * MIB).expect("unview rest");
        m.destroy_pool(pool).expect("destroy_pool");
    }
}
