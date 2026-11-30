//! The words each descriptor slot last resolved to a view with (live's slot cache), by address.
//!
//! A hash map of slot addresses cost a cache miss per lookup, about six million a second in the
//! world (live3-cpu p9: 29 % of the renderer thread in one load). Slots are 16 or 32 bytes apart
//! and a draw reads neighbouring ones, so the cache is paged: a 4 KiB page of title memory is one
//! array of 256 entries, and the last page used is kept at hand.

use crate::fx::FxMap;

const PAGE: u64 = 4096;
const STEP: u64 = 16;
const PER_PAGE: usize = (PAGE / STEP) as usize;

/// A value per slot address, paged (see the module). `T::default()` is "nothing".
pub struct Paged<T: Copy + Default + PartialEq> {
    pages: FxMap<u64, Box<[T; PER_PAGE]>>,
    /// Slots not on the 16-byte grid (none expected).
    odd: FxMap<u64, T>,
    last: Option<(u64, *mut [T; PER_PAGE])>,
}

impl<T: Copy + Default + PartialEq> Default for Paged<T> {
    fn default() -> Self {
        Paged { pages: Default::default(), odd: Default::default(), last: None }
    }
}

// SAFETY: `last` points into a box owned by `pages`; the map is used by one thread at a time.
unsafe impl<T: Copy + Default + PartialEq + Send> Send for Paged<T> {}

/// The slot cache: the words each slot last resolved to a view with.
pub type SlotCache = Paged<[u32; 3]>;

/// Cached unresolved (non-view) slot: its 3 raw words and the `ViewTable` generation when it
/// failed to resolve (`table_gen == 0` is empty). Any view-table update bumps `table_gen`,
/// invalidating every cached miss in O(1) without scanning pages (ROADMAP: cache "not a view"
/// index slots).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct MissSlot {
    pub words: [u32; 3],
    pub epoch: u64,
}

pub type MissCache = Paged<MissSlot>;

impl<T: Copy + Default + PartialEq> Paged<T> {
    #[inline]
    fn page(&mut self, page: u64, make: bool) -> Option<&mut [T; PER_PAGE]> {
        if let Some((p, ptr)) = self.last {
            if p == page {
                // SAFETY: boxes in `pages` are not moved or freed while `last` names them.
                return Some(unsafe { &mut *ptr });
            }
        }
        let b = if make { self.pages.entry(page).or_insert_with(|| Box::new([T::default(); PER_PAGE])) } else { self.pages.get_mut(&page)? };
        let ptr: *mut [T; PER_PAGE] = &mut **b;
        self.last = Some((page, ptr));
        // SAFETY: as above.
        Some(unsafe { &mut *ptr })
    }

    /// Whether `words` are what the slot at `addr` holds in the cache. (Words of all zeros are
    /// never cached: a view's first word is its tag.)
    #[inline]
    pub fn holds(&mut self, addr: u64, words: T) -> bool {
        if addr % STEP != 0 {
            return self.odd.get(&addr) == Some(&words);
        }
        let i = ((addr % PAGE) / STEP) as usize;
        self.page(addr / PAGE, false).is_some_and(|p| p[i] == words)
    }

    pub fn insert(&mut self, addr: u64, words: T) {
        if addr % STEP != 0 {
            self.odd.insert(addr, words);
            return;
        }
        let i = ((addr % PAGE) / STEP) as usize;
        if let Some(p) = self.page(addr / PAGE, true) {
            p[i] = words;
        }
    }

    pub fn remove(&mut self, addr: u64) {
        if addr % STEP != 0 {
            self.odd.remove(&addr);
            return;
        }
        let i = ((addr % PAGE) / STEP) as usize;
        if let Some(p) = self.page(addr / PAGE, false) {
            p[i] = T::default();
        }
    }

    /// The value at `addr` (`T::default()` when none).
    #[inline]
    pub fn get(&mut self, addr: u64) -> T {
        if addr % STEP != 0 {
            return self.odd.get(&addr).copied().unwrap_or_default();
        }
        let i = ((addr % PAGE) / STEP) as usize;
        self.page(addr / PAGE, false).map_or(T::default(), |p| p[i])
    }
}

/// One bit per view-heap slot index below a fixed count. A `HashSet<u32>` of up to 2^21 indices
/// was 13 % of the renderer thread in the world (perf-2 p3: `buffer_slots.remove` in every
/// `write_view`, ~53,000 a frame, a cache miss each); this is 256 KiB for 2^21 slots.
pub struct SlotBits {
    words: Box<[u64]>,
}

impl SlotBits {
    pub fn new(count: u64) -> Self {
        SlotBits { words: vec![0u64; count.div_ceil(64) as usize].into_boxed_slice() }
    }

    /// Sets bit `index`; indices past the count are ignored (callers check against it first).
    #[inline]
    pub fn insert(&mut self, index: u32) {
        if let Some(w) = self.words.get_mut((index / 64) as usize) {
            *w |= 1 << (index % 64);
        }
    }

    /// Whether bit `index` is set.
    #[inline]
    pub fn contains(&self, index: u32) -> bool {
        self.words.get((index / 64) as usize).is_some_and(|w| w & (1 << (index % 64)) != 0)
    }

    /// Clears bit `index` and says whether it was set.
    #[inline]
    pub fn remove(&mut self, index: u32) -> bool {
        let Some(w) = self.words.get_mut((index / 64) as usize) else { return false };
        let m = 1 << (index % 64);
        let was = *w & m != 0;
        *w &= !m;
        was
    }
}

#[cfg(test)]
mod bits_tests {
    use super::SlotBits;

    #[test]
    fn insert_remove() {
        let mut b = SlotBits::new(1 << 21);
        assert!(!b.remove(5));
        b.insert(5);
        assert!(b.contains(5) && !b.contains(4) && !b.contains(1 << 21));
        b.insert((1 << 21) - 1);
        b.insert(1 << 21); // past the count: ignored
        assert!(b.remove(5));
        assert!(!b.remove(5));
        assert!(b.remove((1 << 21) - 1));
        assert!(!b.remove(1 << 21));
    }

    #[test]
    fn miss_cache_invalidates_on_word_change_or_table_gen_bump() {
        use super::{MissCache, MissSlot};
        let mut mc = MissCache::default();
        let addr = 0x1_0000_0040;
        let w1 = [0x11, 0x22, 0x33];
        let w2 = [0x11, 0x22, 0x34];
        assert!(!mc.holds(addr, MissSlot { words: w1, epoch: 1 }));
        mc.insert(addr, MissSlot { words: w1, epoch: 1 });
        assert!(mc.holds(addr, MissSlot { words: w1, epoch: 1 }));
        assert!(!mc.holds(addr, MissSlot { words: w2, epoch: 1 }), "changed words must miss");
        assert!(!mc.holds(addr, MissSlot { words: w1, epoch: 2 }), "view-table gen bump must miss");
        mc.remove(addr);
        assert!(!mc.holds(addr, MissSlot { words: w1, epoch: 1 }));
    }
}
