//! Lazy-backing registration and non-guarded write-fault retry state for `watch`.
//! Split out of `watch.rs` to keep file size within policy limits.

/// Registers the handler that takes writes to guarded blocks, once, ahead
/// of the crash reporter's.
static LAZY_FAULT: std::sync::OnceLock<fn(usize) -> bool> = std::sync::OnceLock::new();

/// Registers the lazy-backing fault handler (Windows `umem::handle_fault`) so `safecopy` reads
/// and writes of unmaterialized pool pages materialize them instead of failing the copy.
pub fn set_lazy_fault(f: fn(usize) -> bool) {
    let _ = LAZY_FAULT.set(f);
}

pub(super) fn try_lazy_fault(at: usize) -> bool {
    LAZY_FAULT.get().is_some_and(|f| f(at))
}

/// Whether a write fault that finds its block guarded no more asks Windows
/// whether the address is writable before retrying the write
/// (`VICTORY_FAULT_ASK=1`: always call `VirtualQuery`, as before; off by
/// default: retry once via [`again`] first to avoid a 0.3-0.4 ms Windows
/// address-space lock stall).
pub(super) fn fault_asks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FAULT_ASK").is_some_and(|v| v == "1"))
}

thread_local! {
    /// The address this thread's last write fault was sent back to without a
    /// `VirtualQuery` ([`again`]), how often in a row, and when last.
    static AGAIN: std::cell::Cell<(usize, u32, Option<std::time::Instant>)> =
        const { std::cell::Cell::new((0, 0, None)) };
}

/// Whether this thread's write to `at`, which faulted on a block that is no
/// longer in `PROTECTED`, is retried once without calling `VirtualQuery`: up
/// to `most` times in a row for the same address within 1 ms; after that
/// returns `false` so the caller queries Windows as before (real read-only
/// faults still reach `writable(at)` / the crash handler immediately after).
pub(super) fn again(at: usize, most: u32) -> bool {
    const NEAR: std::time::Duration = std::time::Duration::from_millis(1);
    let now = std::time::Instant::now();
    let (last, times, when) = AGAIN.get();
    let times = if last == at && when.is_some_and(|when| now.duration_since(when) < NEAR) {
        times
    } else {
        0
    };
    if times >= most {
        AGAIN.set((at, times, Some(now)));
        return false;
    }
    AGAIN.set((at, times + 1, Some(now)));
    true
}
