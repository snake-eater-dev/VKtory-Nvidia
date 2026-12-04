//! OS virtual-memory, timing, and chunk-backing primitives for `umem`.
//!
//! - On Linux/Unix: dma-buf fds mapped at fixed title addresses with `mmap(MAP_FIXED | MAP_SHARED)`.
//! - On Windows: Win32 pagefile-backed sections (`CreateFileMappingW`) permanently mapped at a canonical
//!   host address (for `VK_EXT_external_memory_host` import and O(1) `read_backing`) and aliased at fixed
//!   title addresses via `MapViewOfFile3(..., MEM_REPLACE_PLACEHOLDER, ...)`, plus in-place import of
//!   already-committed `VirtualAlloc` allocations (`section == 0`).

use crate::{Error, Prot, Result};

#[cfg(unix)]
mod imp {
    use super::*;

    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Backing {
        pub fd: i32,
    }

    impl Backing {
        pub(crate) fn from_fd(fd: i32) -> Self {
            Backing { fd }
        }

        pub(crate) unsafe fn close(self) {
            unsafe { libc::close(self.fd) };
        }

        pub(crate) unsafe fn map_at(self, off: u64, len: u64, at: usize, prot: Prot) -> Result<()> {
            let _t = crate::span!("sys mmap");
            let p = unsafe {
                libc::mmap(
                    at as *mut _,
                    len as usize,
                    prot_bits(prot),
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    self.fd,
                    off as libc::off_t,
                )
            };
            if p == libc::MAP_FAILED {
                return Err(os_err());
            }
            Ok(())
        }

        pub(crate) unsafe fn read_at(self, off: u64, out: &mut [u8]) -> Result<()> {
            let page = crate::lookup::PAGE;
            let (base, pre) = (off / page * page, (off % page) as usize);
            let _t = crate::span!("sys read_backing");
            let p = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    out.len() + pre,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    self.fd,
                    base as libc::off_t,
                )
            };
            if p == libc::MAP_FAILED {
                return Err(os_err());
            }
            unsafe {
                std::ptr::copy_nonoverlapping((p as *const u8).add(pre), out.as_mut_ptr(), out.len());
                libc::munmap(p, out.len() + pre);
            }
            Ok(())
        }
    }

    fn prot_bits(p: Prot) -> i32 {
        match p {
            Prot::None => libc::PROT_NONE,
            Prot::Read => libc::PROT_READ,
            Prot::ReadWrite => libc::PROT_READ | libc::PROT_WRITE,
        }
    }

    pub(crate) fn os_err() -> Error {
        Error::Os(std::io::Error::last_os_error())
    }

    pub(crate) unsafe fn map_none(at: usize, len: u64) {
        let _t = crate::span!("sys map_none");
        unsafe {
            libc::mmap(
                at as *mut _,
                len as usize,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_NORESERVE,
                -1,
                0,
            );
        }
    }

    pub(crate) unsafe fn protect(at: usize, len: usize, prot: Prot) -> Result<()> {
        let _t = crate::span!("sys mprotect");
        if unsafe { libc::mprotect(at as *mut _, len, prot_bits(prot)) } != 0 {
            return Err(os_err());
        }
        Ok(())
    }

    pub fn reserve(at: Option<usize>, len: u64) -> Result<usize> {
        let (hint, extra) = match at {
            Some(a) => (a, libc::MAP_FIXED_NOREPLACE),
            None => (0, 0),
        };
        let p = unsafe {
            libc::mmap(
                hint as *mut _,
                len as usize,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | extra,
                -1,
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return Err(os_err());
        }
        if let Some(a) = at {
            if p as usize != a {
                unsafe { libc::munmap(p, len as usize) };
                return Err(Error::Overlap);
            }
        }
        Ok(p as usize)
    }

    pub(crate) fn now_ns() -> u64 {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
    }

    pub(crate) fn hard_exit() -> ! {
        // SIGKILL, not abort(): under Wine a SIGABRT on a thread of the unix library goes into Wine's
        // own signal handler, which may turn it into an exception the title catches and runs on.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
        std::process::abort()
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MEM_COMMIT, MEM_PRESERVE_PLACEHOLDER, MEM_PRIVATE,
        MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE, MEM_RESERVE_PLACEHOLDER, MEMORY_BASIC_INFORMATION,
        MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile3, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
        SEC_RESERVE, UnmapViewOfFile, UnmapViewOfFile2, VirtualAlloc, VirtualAlloc2, VirtualFree,
        VirtualProtect, VirtualQuery,
    };
    const MEM_COALESCE_PLACEHOLDERS: u32 = 0x0000_0001;
    use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

    /// Win32 backing for one umem chunk:
    /// - `section != 0`: a pagefile-backed file mapping (`CreateFileMappingW`) mapped permanently at
    ///   `host_ptr` (for `VK_EXT_external_memory_host` and `read_at`) and aliasable at title addresses
    ///   via `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)`.
    /// - `section == 0`: an externally-owned `VirtualAlloc` range imported in-place via
    ///   `VK_EXT_external_memory_host` (`host_ptr == title_addr`); neither unmapped nor closed here.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Backing {
        pub section: usize,
        pub host_ptr: usize,
        pub size: u64,
        pub reserved: bool,
    }

    #[derive(Clone, Copy)]
    struct ViewEntry {
        len: usize,
        section: usize,
        off: u64,
        prot: Prot,
        reserved: bool,
    }

    fn views() -> std::sync::MutexGuard<'static, BTreeMap<usize, ViewEntry>> {
        static V: OnceLock<Mutex<BTreeMap<usize, ViewEntry>>> = OnceLock::new();
        V.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
    }

    fn win_prot(p: Prot) -> u32 {
        match p {
            Prot::None => PAGE_NOACCESS,
            Prot::Read => PAGE_READONLY,
            Prot::ReadWrite => PAGE_READWRITE,
        }
    }

    fn map_prot(p: Prot) -> u32 {
        match p {
            Prot::Read => PAGE_READONLY,
            // MapViewOfFile3 does not accept PAGE_NOACCESS directly; map RW then VirtualProtect(PAGE_NOACCESS).
            Prot::None | Prot::ReadWrite => PAGE_READWRITE,
        }
    }

    /// Ensures `[at, at + len)` is a single exact placeholder by splitting any larger leading or
    /// trailing placeholder at `at` and `at + len`, then coalescing sub-placeholders inside it.
    unsafe fn prepare_placeholder_range(at: usize, len: usize) {
        if len == 0 {
            return;
        }
        let end = at + len;
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let got = unsafe { VirtualQuery(at as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || mbi.State != MEM_RESERVE {
            return;
        }
        // On Windows, VirtualQuery reports a placeholder's base in AllocationBase and its end as
        // BaseAddress + RegionSize (BaseAddress itself is rounded from the queried address).
        let p_start = mbi.AllocationBase as usize;
        let p_end = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if p_start <= at && p_end >= end {
            if p_start < at || p_end > end {
                unsafe { VirtualFree(at as *mut c_void, len, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) };
            }
            return;
        }
        if p_end < end {
            if p_start < at {
                unsafe { VirtualFree(at as *mut c_void, p_end - at, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) };
            }
            let mut mbi_last = MEMORY_BASIC_INFORMATION::default();
            let got_last = unsafe { VirtualQuery((end - 1) as *const c_void, &mut mbi_last, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
            if got_last != 0 && mbi_last.State == MEM_RESERVE {
                // `VirtualQuery` returns the base of the trailing placeholder (not the queried page's
                // rounded `BaseAddress`) in `AllocationBase`, even after earlier splits created
                // separate placeholders in the same original reservation.
                let last_start = mbi_last.AllocationBase as usize;
                let last_end = (mbi_last.BaseAddress as usize).saturating_add(mbi_last.RegionSize);
                if last_start >= at && last_end > end {
                    unsafe { VirtualFree(last_start as *mut c_void, end - last_start, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) };
                }
            }
            unsafe { VirtualFree(at as *mut c_void, len, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS) };
        }
    }

    /// Maps `[off, off + len)` of Win32 `section` into a placeholder at `[at, at + len)`.
    /// When `commit_reserved` is true (a `SEC_RESERVE` section already materialized), commits the view's pages.
    unsafe fn map_section_into_placeholder(
        section: usize,
        off: u64,
        len: usize,
        at: usize,
        prot: Prot,
        commit_reserved: bool,
    ) -> Result<()> {
        let proc = unsafe { GetCurrentProcess() };
        unsafe { prepare_placeholder_range(at, len) };
        let view = unsafe {
            MapViewOfFile3(
                section as HANDLE,
                proc,
                at as *mut c_void,
                off,
                len,
                MEM_REPLACE_PLACEHOLDER,
                map_prot(prot),
                std::ptr::null_mut(),
                0,
            )
        };
        if view.Value as usize != at {
            return Err(os_err());
        }
        if commit_reserved {
            if unsafe { VirtualAlloc(at as *const c_void, len, MEM_COMMIT, map_prot(prot)) }.is_null() {
                let e = os_err();
                unsafe { UnmapViewOfFile2(proc, view, MEM_PRESERVE_PLACEHOLDER) };
                return Err(e);
            }
        }
        if prot == Prot::None {
            let mut old = 0u32;
            if unsafe { VirtualProtect(at as *const c_void, len, PAGE_NOACCESS, &mut old) } == 0 {
                let e = os_err();
                unsafe { UnmapViewOfFile2(proc, view, MEM_PRESERVE_PLACEHOLDER) };
                return Err(e);
            }
        }
        Ok(())
    }

    /// Removes every tracked `MapViewOfFile3` view overlapping `[at, at + len)`, turning them back
    /// into placeholders and re-mapping any edges outside `[at, at + len)`. Coalesces the vacated
    /// placeholders inside `[at, at + len)` into one placeholder when `coalesce` is true.
    unsafe fn clear_views_locked(v: &mut BTreeMap<usize, ViewEntry>, at: usize, len: usize, coalesce: bool) -> Result<()> {
        let end = at + len;
        let proc = unsafe { GetCurrentProcess() };
        let hits: Vec<(usize, ViewEntry)> = v
            .range(..end)
            .rev()
            .take_while(|(&s, e)| s + e.len > at)
            .map(|(&s, &e)| (s, e))
            .collect();
        if hits.is_empty() {
            return Ok(());
        }
        let mut unmapped_count = 0usize;
        for (vs, ve) in hits {
            let was_committed = if ve.reserved {
                let mut mbi = MEMORY_BASIC_INFORMATION::default();
                unsafe { VirtualQuery(vs as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) != 0 && mbi.State == MEM_COMMIT }
            } else {
                false
            };
            v.remove(&vs);
            let vend = vs + ve.len;
            let addr = MEMORY_MAPPED_VIEW_ADDRESS { Value: vs as *mut c_void };
            let ok = unsafe { UnmapViewOfFile2(proc, addr, MEM_PRESERVE_PLACEHOLDER) };
            if ok != 0 {
                unmapped_count += 1;
            }
            if vs < at {
                let left_len = at - vs;
                unsafe { map_section_into_placeholder(ve.section, ve.off, left_len, vs, ve.prot, was_committed) }?;
                v.insert(vs, ViewEntry { len: left_len, section: ve.section, off: ve.off, prot: ve.prot, reserved: ve.reserved });
            }
            if vend > end {
                let right_len = vend - end;
                let right_off = ve.off + (end - vs) as u64;
                unsafe { map_section_into_placeholder(ve.section, right_off, right_len, end, ve.prot, was_committed) }?;
                v.insert(end, ViewEntry { len: right_len, section: ve.section, off: right_off, prot: ve.prot, reserved: ve.reserved });
            }
        }
        if coalesce && unmapped_count > 0 {
            // Merge adjacent placeholders inside [at, at + len) (splitting boundary overhangs first)
            // so a single MapViewOfFile3 or VirtualFree(MEM_RELEASE) can cover the range cleanly.
            unsafe { prepare_placeholder_range(at, len) };
        }
        Ok(())
    }

    impl Backing {
        /// Creates a pagefile-backed Win32 section of `size` bytes and maps its canonical host pointer.
        pub(crate) fn create_section(size: u64) -> Result<Self> {
            Self::create_section_flags(size, PAGE_READWRITE, false)
        }

        /// Creates a `SEC_RESERVE` pagefile-backed Win32 section of `size` bytes (0 RAM, 0 pagefile
        /// commit charge, 0 WDDM GPU memory until [`Self::commit_host`] and Vulkan import run).
        pub(crate) fn create_section_reserved(size: u64) -> Result<Self> {
            Self::create_section_flags(size, PAGE_READWRITE | SEC_RESERVE, true)
        }

        fn create_section_flags(size: u64, fl_protect: u32, reserved: bool) -> Result<Self> {
            let hi = (size >> 32) as u32;
            let lo = size as u32;
            let sec = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), fl_protect, hi, lo, std::ptr::null()) };
            if sec.is_null() {
                return Err(os_err());
            }
            let view = unsafe {
                MapViewOfFile3(
                    sec,
                    GetCurrentProcess(),
                    std::ptr::null_mut(),
                    0,
                    size as usize,
                    0,
                    PAGE_READWRITE,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if view.Value.is_null() {
                let e = os_err();
                unsafe { CloseHandle(sec) };
                return Err(e);
            }
            Ok(Backing { section: sec as usize, host_ptr: view.Value as usize, size, reserved })
        }

        /// Commits the canonical `host_ptr` view of a `SEC_RESERVE` section before importing into Vulkan.
        pub(crate) unsafe fn commit_host(self) -> Result<()> {
            if !self.reserved {
                return Ok(());
            }
            if unsafe { VirtualAlloc(self.host_ptr as *const c_void, self.size as usize, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
                return Err(os_err());
            }
            Ok(())
        }

        /// Wraps an already-committed `VirtualAlloc` range at `host_ptr` (owned by the caller).
        pub(crate) fn existing(host_ptr: usize, size: u64) -> Self {
            Backing { section: 0, host_ptr, size, reserved: false }
        }

        /// Empty backing handle for pure `DEVICE_LOCAL` VRAM chunks (no host RAM mapping).
        pub(crate) const fn none() -> Self {
            Backing { section: 0, host_ptr: 0, size: 0, reserved: false }
        }

        pub(crate) unsafe fn close(self) {
            if self.section != 0 {
                let addr = MEMORY_MAPPED_VIEW_ADDRESS { Value: self.host_ptr as *mut c_void };
                unsafe {
                    UnmapViewOfFile(addr);
                    CloseHandle(self.section as HANDLE);
                }
            }
        }

        pub(crate) unsafe fn map_at(self, off: u64, len: u64, at: usize, prot: Prot) -> Result<()> {
            let _t = crate::span!("sys MapViewOfFile3");
            if self.section == 0 {
                // In-place VirtualAlloc block: already mapped at `at`; only apply requested protection.
                if prot != Prot::ReadWrite {
                    unsafe { protect(at, len as usize, prot) }?;
                }
                return Ok(());
            }
            if at % 65536 != 0 || off % 65536 != 0 {
                return Err(Error::Invalid("Windows MapViewOfFile3 requires 64 KiB aligned address and offset"));
            }
            let mut v = views();
            unsafe { clear_views_locked(&mut v, at, len as usize, false) }?;
            unsafe { map_section_into_placeholder(self.section, off, len as usize, at, prot, self.reserved) }?;
            v.insert(at, ViewEntry { len: len as usize, section: self.section, off, prot, reserved: self.reserved });
            Ok(())
        }

        /// Maps an unmaterialized `SEC_RESERVE` section into `[at, at + len)` WITHOUT committing its
        /// pages: first CPU access raises `EXCEPTION_ACCESS_VIOLATION` so `umem`'s VEH imports it on demand.
        pub(crate) unsafe fn map_at_lazy(self, off: u64, len: u64, at: usize) -> Result<()> {
            let _t = crate::span!("sys MapViewOfFile3 lazy");
            if at % 65536 != 0 || off % 65536 != 0 {
                return Err(Error::Invalid("Windows MapViewOfFile3 requires 64 KiB aligned address and offset"));
            }
            let mut v = views();
            unsafe { clear_views_locked(&mut v, at, len as usize, false) }?;
            unsafe { map_section_into_placeholder(self.section, off, len as usize, at, Prot::ReadWrite, false) }?;
            v.insert(at, ViewEntry { len: len as usize, section: self.section, off, prot: Prot::ReadWrite, reserved: true });
            Ok(())
        }

        pub(crate) unsafe fn read_at(self, off: u64, out: &mut [u8]) -> Result<()> {
            if off.checked_add(out.len() as u64).is_none_or(|e| e > self.size) {
                return Err(Error::Invalid("read_backing: range past chunk end"));
            }
            unsafe {
                std::ptr::copy_nonoverlapping((self.host_ptr as *const u8).add(off as usize), out.as_mut_ptr(), out.len());
            }
            Ok(())
        }
    }

    /// Invokes `f(sub_at, sub_len)` split along individual tracked `MapViewOfFile3` views overlapping
    /// `[at, at + len)`, filling any gaps directly. Win32 `VirtualAlloc(MEM_COMMIT)` and `VirtualProtect`
    /// fail with `ERROR_INVALID_ADDRESS` when a call spans across two adjacent mapped views.
    fn for_each_view_subrange(at: usize, len: usize, mut f: impl FnMut(usize, usize) -> Result<()>) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let end = at.saturating_add(len);
        let parts: Vec<(usize, usize)> = {
            let v = views();
            v.range(..end)
                .rev()
                .take_while(|(&s, e)| s + e.len > at)
                .map(|(&s, e)| {
                    let lo = s.max(at);
                    let hi = (s + e.len).min(end);
                    (lo, hi - lo)
                })
                .collect()
        };
        if parts.is_empty() {
            return f(at, len);
        }
        let mut cur = at;
        for (sub_at, sub_len) in parts.into_iter().rev() {
            if sub_at > cur {
                f(cur, sub_at - cur)?;
            }
            f(sub_at, sub_len)?;
            cur = sub_at + sub_len;
        }
        if cur < end {
            f(cur, end - cur)?;
        }
        Ok(())
    }

    /// Commits a mapped `SEC_RESERVE` section view at `[at, at + len)` read-write so CPU accesses succeed.
    pub(crate) unsafe fn commit_view(at: usize, len: u64) -> Result<()> {
        for_each_view_subrange(at, len as usize, |sub_at, sub_len| {
            if unsafe { VirtualAlloc(sub_at as *const c_void, sub_len, MEM_COMMIT, PAGE_READWRITE) }.is_null() {
                return Err(os_err());
            }
            Ok(())
        })
    }

    /// Whether `at` is currently committed and CPU-accessible (`PAGE_READWRITE`).
    pub(crate) fn is_committed_rw(at: usize) -> bool {
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let got = unsafe { VirtualQuery(at as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        got != 0 && mbi.State == MEM_COMMIT && (mbi.Protect & 0xff) == PAGE_READWRITE
    }

    /// Whether `[at, at + len)` is already committed private Win32 memory (`VirtualAlloc` commit, not a placeholder).
    pub(crate) fn is_committed_private(at: usize, len: u64) -> bool {
        let mut cur = at;
        let end = at + len as usize;
        while cur < end {
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let got = unsafe { VirtualQuery(cur as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
            if got == 0 || mbi.State != MEM_COMMIT || mbi.Type != MEM_PRIVATE || mbi.RegionSize == 0 {
                return false;
            }
            let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
            if next <= cur {
                return false;
            }
            cur = next;
        }
        true
    }

    pub(crate) fn os_err() -> Error {
        Error::Os(std::io::Error::last_os_error())
    }

    pub(crate) unsafe fn map_none(at: usize, len: u64) {
        let _t = crate::span!("sys UnmapViewOfFile2");
        let mut v = views();
        let _ = unsafe { clear_views_locked(&mut v, at, len as usize, true) };
    }

    pub(crate) unsafe fn protect(at: usize, len: usize, prot: Prot) -> Result<()> {
        let _t = crate::span!("sys VirtualProtect");
        let wp = win_prot(prot);
        for_each_view_subrange(at, len, |sub_at, sub_len| {
            let mut old = 0u32;
            if unsafe { VirtualProtect(sub_at as *const c_void, sub_len, wp, &mut old) } == 0 {
                return Err(os_err());
            }
            Ok(())
        })
    }

    pub fn reserve(at: Option<usize>, len: u64) -> Result<usize> {
        let base = at.map_or(std::ptr::null(), |a| a as *const c_void);
        let p = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                base,
                len as usize,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        if p.is_null() {
            return Err(if at.is_some() { Error::Overlap } else { os_err() });
        }
        if let Some(a) = at {
            if p as usize != a {
                unsafe { VirtualFree(p, 0, MEM_RELEASE) };
                return Err(Error::Overlap);
            }
        }
        Ok(p as usize)
    }

    pub(crate) fn now_ns() -> u64 {
        static FREQ: OnceLock<u64> = OnceLock::new();
        let freq = *FREQ.get_or_init(|| {
            let mut f = 0i64;
            unsafe { QueryPerformanceFrequency(&mut f) };
            (f as u64).max(1)
        });
        let mut c = 0i64;
        unsafe { QueryPerformanceCounter(&mut c) };
        ((c as u128) * 1_000_000_000u128 / (freq as u128)) as u64
    }

    pub(crate) fn hard_exit() -> ! {
        unsafe {
            TerminateProcess(GetCurrentProcess(), 99);
        }
        std::process::abort()
    }
}

pub use imp::reserve;
pub(crate) use imp::{Backing, hard_exit, map_none, now_ns, protect};
#[cfg(windows)]
pub(crate) use imp::{commit_view, is_committed_private, is_committed_rw};

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::System::Memory::{
        MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualFree, VirtualQuery,
    };

    #[test]
    fn win32_placeholder_split_coalesce_and_replace() {
        const MIB: usize = 1024 * 1024;
        let total = 4 * MIB;
        let base = reserve(None, total as u64).unwrap();
        let backing = imp::Backing::create_section_reserved(total as u64).unwrap();
        unsafe {
            backing.commit_host().unwrap();

            // 1. Interior split [1M..2M) out of [0..4M) and map into the exact placeholder.
            backing.map_at(0, MIB as u64, base + MIB, Prot::ReadWrite).unwrap();
            map_none(base + MIB, MIB as u64);

            // 2. Cross-placeholder range [0.5M..3M) spanning [0..1M), [1M..2M), [2M..4M):
            //    must split leading [0..0.5M) and trailing [3M..4M) without touching overhangs,
            //    leaving [0.5M..3M) as one 2.5 MiB placeholder ready for MapViewOfFile3.
            let span_at = base + MIB / 2;
            let span_len = 5 * (MIB / 2);
            backing.map_at(0, span_len as u64, span_at, Prot::ReadWrite).unwrap();
            map_none(span_at, span_len as u64);

            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            assert_ne!(VirtualQuery(span_at as *const c_void, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()), 0);
            assert_eq!(mbi.State, MEM_RESERVE);
            assert_eq!(mbi.AllocationBase as usize, span_at);
            assert_eq!(mbi.RegionSize, span_len);

            // 3. Mapping an exact placeholder again is a no-op split and succeeds.
            backing.map_at(0, span_len as u64, span_at, Prot::ReadWrite).unwrap();
            map_none(span_at, span_len as u64);

            // 4. Coalesce back to the full [0..4M) placeholder and verify before releasing.
            backing.map_at(0, total as u64, base, Prot::ReadWrite).unwrap();
            // Verify CPU visibility of a read/write across the full view before unmapping.
            std::ptr::write_volatile(base as *mut u32, 0x1234_5678);
            assert_eq!(std::ptr::read_volatile(base as *const u32), 0x1234_5678);
            map_none(base, total as u64);

            backing.close();
            assert_ne!(VirtualFree(base as *mut c_void, 0, MEM_RELEASE), 0);
        }
    }
}
