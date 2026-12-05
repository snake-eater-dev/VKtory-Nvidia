//! Which processors our own threads run on, where a processor has two kinds
//! of cores. `cpu_sets` and `keep_on_fast_cores` are fxceless/victory-fork's
//! (`framelog.rs`, commit 0b0074e0, GPL-3.0-or-later, as this).

/// The system's processor sets of group 0: each one's id, its efficiency
/// class (higher is faster) and its core (which two of them may share).
fn cpu_sets() -> Vec<(u32, u8, u8)> {
    cpu_sets_full().into_iter().map(|(id, class, _lp, core)| (id, class, core)).collect()
}

fn cpu_sets_full() -> Vec<(u32, u8, u8, u8)> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above; the buffer holds `bytes` bytes, aligned for the records.
    let ok = unsafe { GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), bytes, &mut bytes, GetCurrentProcess(), 0) };
    let mut sets = Vec::new();
    let mut at = 0usize;
    while ok != 0 && at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
        // SAFETY: a record inside the buffer; each says its own size.
        let info = unsafe { &*(buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        if info.Size == 0 {
            break;
        }
        // SAFETY: the record's type is CpuSet.
        let set = unsafe { &info.Anonymous.CpuSet };
        if set.Group == 0 {
            sets.push((set.Id, set.EfficiencyClass, set.LogicalProcessorIndex, set.CoreIndex));
        }
        at += info.Size as usize;
    }
    sets
}

fn last_level_caches() -> Vec<(usize, u32)> {
    use windows_sys::Win32::System::SystemInformation::{
        CACHE_RELATIONSHIP, GetLogicalProcessorInformationEx, RelationCache, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };
    let mut bytes = 0u32;
    // SAFETY: size query + buffer read.
    unsafe { GetLogicalProcessorInformationEx(RelationCache, std::ptr::null_mut(), &mut bytes) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: buffer aligned and sized for records.
    let ok = unsafe { GetLogicalProcessorInformationEx(RelationCache, buffer.as_mut_ptr().cast(), &mut bytes) };
    let (start, bytes) = (buffer.as_ptr().cast::<u8>(), bytes as usize);
    let body = std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
    let mut caches: Vec<(u8, usize, u32)> = Vec::new();
    let mut at = 0usize;
    while ok != 0 && at + body <= bytes {
        // SAFETY: record inside buffer.
        let (relationship, size) = unsafe {
            (start.add(at).cast::<i32>().read_unaligned(), start.add(at + 4).cast::<u32>().read_unaligned() as usize)
        };
        if size == 0 || at + size > bytes {
            break;
        }
        if relationship == RelationCache && size >= body + size_of::<CACHE_RELATIONSHIP>() {
            // SAFETY: cache relationship record inside buffer.
            let (cache, mask) = unsafe {
                let cache = start.add(at + body).cast::<CACHE_RELATIONSHIP>().read_unaligned();
                (cache, cache.Anonymous.GroupMask)
            };
            if mask.Group == 0 {
                caches.push((cache.Level, mask.Mask, cache.CacheSize));
            }
        }
        at += size;
    }
    let last = caches.iter().map(|c| c.0).max().unwrap_or(0);
    caches.into_iter().filter(|c| c.0 == last).map(|c| (c.1, c.2)).collect()
}

fn big_cache_of(sets: &[(u32, u8)], caches: &[(usize, u32)]) -> Vec<u32> {
    let most = caches.iter().map(|c| c.1).max().unwrap_or(0);
    let under = caches.iter().filter(|c| c.1 == most).fold(0usize, |all, c| all | c.0);
    let big: Vec<u32> = sets
        .iter()
        .filter(|s| u32::from(s.1) < usize::BITS && under >> s.1 & 1 != 0)
        .map(|s| s.0)
        .collect();
    if big.len() == sets.len() { Vec::new() } else { big }
}

fn split(sets: &[(u32, u8, u8, u8)], caches: &[(usize, u32)]) -> Option<(Vec<u32>, Vec<u32>)> {
    let classes: Vec<(u32, u8, u8)> = sets.iter().map(|s| (s.0, s.1, s.3)).collect();
    if !fast_of(&classes).is_empty() {
        return None;
    }
    let places: Vec<(u32, u8)> = sets.iter().map(|s| (s.0, s.2)).collect();
    let big = big_cache_of(&places, caches);
    let rest: Vec<u32> = places.iter().map(|p| p.0).filter(|id| !big.contains(id)).collect();
    (big.len() >= 16 && big.len() >= rest.len()).then_some((big, rest))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SubmitCore {
    Off,
    VcacheCore,
    OtherCore,
}

fn submit_core_mode() -> SubmitCore {
    static MODE: std::sync::OnceLock<SubmitCore> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("VICTORY_SUBMIT_CORE").ok().as_deref().map(str::trim) {
        Some("0") => SubmitCore::Off,
        Some("ccd1") | Some("other") => SubmitCore::OtherCore,
        _ => SubmitCore::VcacheCore,
    })
}

fn carve_core(sets: &[(u32, u8, u8, u8)], group: &[u32]) -> Option<(u32, Vec<u32>)> {
    let &(primary_id, _, _, core_idx) = sets.iter().find(|s| group.contains(&s.0))?;
    let others: Vec<u32> = sets
        .iter()
        .filter(|s| group.contains(&s.0) && s.3 != core_idx)
        .map(|s| s.0)
        .collect();
    (!others.is_empty()).then_some((primary_id, others))
}

fn halves() -> Option<&'static (Vec<u32>, Vec<u32>)> {
    static HALVES: std::sync::OnceLock<Option<(Vec<u32>, Vec<u32>)>> = std::sync::OnceLock::new();
    HALVES.get_or_init(|| split(&cpu_sets_full(), &last_level_caches())).as_ref()
}

static PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SUBMIT_SET: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Places the process on the X3D V-Cache CCD when `VICTORY_CACHE_CORES=1`.
#[allow(dead_code)]
pub(crate) fn place_process() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask, SetProcessDefaultCpuSets};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some((big, rest)) = halves() else {
            return;
        };
        let sets = cpu_sets_full();
        let mode = submit_core_mode();
        let (proc_sets, carved) = match mode {
            SubmitCore::VcacheCore => match carve_core(&sets, big) {
                Some((id, others)) => (others, Some(id)),
                None => (big.clone(), None),
            },
            SubmitCore::OtherCore => (big.clone(), carve_core(&sets, rest).map(|(id, _)| id)),
            SubmitCore::Off => (big.clone(), None),
        };
        let lps = sets.iter().filter(|s| proc_sets.contains(&s.0)).fold(0usize, |m, s| m | 1 << s.2);
        let every = sets.iter().fold(0usize, |m, s| m | 1 << s.2);
        let on = format!("{lps:#x}");
        if std::env::var_os("VICTORY_CACHE_CORES").is_none_or(|v| v != "1") {
            return;
        }
        let (mut ours, mut all) = (0usize, 0usize);
        // SAFETY: own process affinity query.
        if unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut ours, &mut all) } != 0 && ours & every != every {
            return;
        }
        // SAFETY: own process default CPU sets.
        if unsafe { SetProcessDefaultCpuSets(GetCurrentProcess(), proc_sets.as_ptr(), proc_sets.len() as u32) } == 0 {
            return;
        }
        if let Some(id) = carved {
            SUBMIT_SET.store(id, std::sync::atomic::Ordering::Release);
        }
        PLACED.store(true, std::sync::atomic::Ordering::Release);
        tracing::info!(
            on,
            others = rest.len(),
            submit_core = ?mode,
            submit_set = carved.unwrap_or(0),
            "process placed on larger last-level cache CCD (VICTORY_CACHE_CORES=1)"
        );
    });
}

/// The sets of the fastest class, if there are slower ones too.
fn fast_of(sets: &[(u32, u8, u8)]) -> Vec<u32> {
    let best = sets.iter().map(|c| c.1).max().unwrap_or(0);
    let fast: Vec<u32> = sets.iter().filter(|c| c.1 == best).map(|c| c.0).collect();
    if fast.len() == sets.len() { Vec::new() } else { fast }
}

/// The sets of one fast core of the last, and all the others, for
/// [`lane_core`]; `None` with fewer than six fast cores.
fn one_core(sets: &[(u32, u8, u8)]) -> Option<(Vec<u32>, Vec<u32>)> {
    let best = sets.iter().map(|c| c.1).max()?;
    let mut cores: Vec<u8> = sets.iter().filter(|c| c.1 == best).map(|c| c.2).collect();
    cores.sort_unstable();
    cores.dedup();
    let core = *cores.last().filter(|_| cores.len() >= 6)?;
    let of = |own: bool| sets.iter().filter(|c| (c.2 == core) == own).map(|c| c.0).collect();
    Some((of(true), of(false)))
}

/// Whether the submitting thread has a fast core to itself, as far as this
/// process goes (`VICTORY_LANE_CORE=1`): nothing else of it runs on the
/// core's two threads. It was the one a frame waited for (94 % of it in a
/// street), and shared its core's units with whatever ran beside it.
fn lane_core() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_LANE_CORE").is_some_and(|v| v == "1"))
}

/// Threads that asked: a handle of each, and whether it is the submitting one.
static ASKED: std::sync::Mutex<Vec<(usize, bool)>> = std::sync::Mutex::new(Vec::new());

/// What the threads of the process, and those that asked, are told now
/// ([`lane_core`], which may have changed).
pub(crate) fn settle() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessDefaultCpuSets, SetThreadSelectedCpuSets};
    if stage() == 0 {
        return;
    }
    let sets = cpu_sets();
    let fast = fast_of(&sets);
    let one = one_core(&sets).filter(|_| lane_core());
    let others: &[u32] = one.as_ref().map_or(&[], |o| &o.1);
    let null = std::ptr::null::<u32>();
    // SAFETY: our own process and the system's own set ids (none: all).
    unsafe {
        let at = if others.is_empty() { null } else { others.as_ptr() };
        SetProcessDefaultCpuSets(GetCurrentProcess(), at, others.len() as u32);
    }
    let helpers: Vec<u32> = match &one {
        Some((own, _)) => fast.iter().copied().filter(|id| !own.contains(id)).collect(),
        None => fast.clone(),
    };
    for &(thread, lane) in ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let sets = match &one {
            Some((own, _)) if lane => own,
            _ => &helpers,
        };
        // SAFETY: a handle kept open, and the system's own set ids.
        unsafe { SetThreadSelectedCpuSets(thread as _, sets.as_ptr(), sets.len() as u32) };
    }
    tracing::info!(on = one.is_some(), core = ?one.as_ref().map(|o| &o.0), "the submitting thread has a core of its own (VICTORY_LANE_CORE)");
}

/// `VICTORY_FAST_CORES`: 0: no thread asks; 1: the threads a frame waits for
/// one by one; 2 (the default): the threads they share their work with too;
/// 3: those that work beside the rest as well (lists translated, descriptors
/// made): more threads by then than the fast cores run at a time, while the
/// slow ones stood idle.
fn stage() -> u32 {
    static STAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *STAGE.get_or_init(|| std::env::var("VICTORY_FAST_CORES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}



/// [`keep_on_fast_cores`] for one of many threads whose work is ahead of what
/// a frame waits for.
pub(crate) fn keep_many_on_fast_cores(what: &str) {
    place_process();
    ask(what, 3);
}

fn ask(what: &str, from: u32) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, OpenThread, THREAD_SET_LIMITED_INFORMATION,
    };
    if stage() < from {
        return;
    }
    static FAST: std::sync::OnceLock<(Vec<u32>, usize)> = std::sync::OnceLock::new();
    let (fast, of) = FAST.get_or_init(|| {
        let sets = cpu_sets();
        (fast_of(&sets), sets.len())
    });
    // All alike (or nothing known): nothing to ask for.
    if fast.is_empty() {
        return;
    }
    // SAFETY: our own thread; the handle stays open.
    let thread = unsafe { OpenThread(THREAD_SET_LIMITED_INFORMATION, 0, GetCurrentThreadId()) };
    if thread.is_null() {
        tracing::warn!(what, error = %std::io::Error::last_os_error(), "the thread could not be kept on the fast cores");
        return;
    }
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).push((thread as usize, what == "victory-submit"));
    settle();
    tracing::info!(what, fast = fast.len(), of, "the thread is kept on the fast cores (VICTORY_FAST_CORES=0: not)");
}

/// The logical processors the defaults of our thread pools were tuned on.
const TUNED_ON: usize = 24;

/// A pool's default thread count: `tuned`, the count tuned on [`TUNED_ON`]
/// logical processors, scaled to this machine's (rounded up), at least
/// `least` and never above `tuned`. Tuned on 24, some forty threads of
/// ours waited beside the title's own; on 16 they took cores the title's
/// recording threads wanted. A pool's own switch still sets it outright.
pub(crate) fn scaled(tuned: usize, least: usize) -> usize {
    scaled_for(tuned, least, std::thread::available_parallelism().map_or(TUNED_ON, |n| n.get()))
}

fn scaled_for(tuned: usize, least: usize, processors: usize) -> usize {
    (tuned * processors).div_ceil(TUNED_ON).clamp(least.min(tuned), tuned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_defaults_scale_with_the_processors() {
        // Tuned on 24: as tuned there and above.
        assert_eq!(scaled_for(8, 1, 24), 8);
        assert_eq!(scaled_for(8, 1, 64), 8);
        // 16 logical processors (a Ryzen 5800X).
        assert_eq!(scaled_for(8, 1, 16), 6);
        assert_eq!(scaled_for(6, 1, 16), 4);
        assert_eq!(scaled_for(4, 1, 16), 3);
        // Never below the least.
        assert_eq!(scaled_for(6, 2, 2), 2);
        assert_eq!(scaled_for(4, 1, 1), 1);
    }

}
