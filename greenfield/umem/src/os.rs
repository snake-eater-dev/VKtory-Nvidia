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
        UnmapViewOfFile, UnmapViewOfFile2, VirtualAlloc2, VirtualFree, VirtualProtect, VirtualQuery,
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
    }

    #[derive(Clone, Copy)]
    struct ViewEntry {
        len: usize,
        section: usize,
        off: u64,
        prot: Prot,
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

    /// Maps `[off, off + len)` of Win32 `section` into a placeholder at `[at, at + len)`.
    unsafe fn map_section_into_placeholder(section: usize, off: u64, len: usize, at: usize, prot: Prot) -> Result<()> {
        let proc = unsafe { GetCurrentProcess() };
        // First coalesce adjacent placeholders inside [at, at + len), then split any surrounding
        // larger placeholder around [at, at + len); each fails harmlessly if not needed.
        unsafe {
            VirtualFree(at as *mut c_void, len, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS);
            VirtualFree(at as *mut c_void, len, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
        }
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
            v.remove(&vs);
            let vend = vs + ve.len;
            let addr = MEMORY_MAPPED_VIEW_ADDRESS { Value: vs as *mut c_void };
            let ok = unsafe { UnmapViewOfFile2(proc, addr, MEM_PRESERVE_PLACEHOLDER) };
            if ok != 0 {
                unmapped_count += 1;
            }
            if vs < at {
                let left_len = at - vs;
                unsafe { map_section_into_placeholder(ve.section, ve.off, left_len, vs, ve.prot) }?;
                v.insert(vs, ViewEntry { len: left_len, section: ve.section, off: ve.off, prot: ve.prot });
            }
            if vend > end {
                let right_len = vend - end;
                let right_off = ve.off + (end - vs) as u64;
                unsafe { map_section_into_placeholder(ve.section, right_off, right_len, end, ve.prot) }?;
                v.insert(end, ViewEntry { len: right_len, section: ve.section, off: right_off, prot: ve.prot });
            }
        }
        if coalesce && unmapped_count > 0 {
            // Merge adjacent placeholders inside [at, at + len) so a single MapViewOfFile3 can cover the whole range.
            unsafe {
                VirtualFree(at as *mut c_void, len, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS);
            }
        }
        Ok(())
    }

    impl Backing {
        /// Creates a pagefile-backed Win32 section of `size` bytes and maps its canonical host pointer.
        pub(crate) fn create_section(size: u64) -> Result<Self> {
            let hi = (size >> 32) as u32;
            let lo = size as u32;
            let sec = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, hi, lo, std::ptr::null()) };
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
            Ok(Backing { section: sec as usize, host_ptr: view.Value as usize, size })
        }

        /// Wraps an already-committed `VirtualAlloc` range at `host_ptr` (owned by the caller).
        pub(crate) fn existing(host_ptr: usize, size: u64) -> Self {
            Backing { section: 0, host_ptr, size }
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
            unsafe { clear_views_locked(&mut v, at, len as usize, true) }?;
            unsafe { map_section_into_placeholder(self.section, off, len as usize, at, prot) }?;
            v.insert(at, ViewEntry { len: len as usize, section: self.section, off, prot });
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
        let mut old = 0u32;
        if unsafe { VirtualProtect(at as *const c_void, len, win_prot(prot), &mut old) } == 0 {
            return Err(os_err());
        }
        Ok(())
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
pub(crate) use imp::is_committed_private;
