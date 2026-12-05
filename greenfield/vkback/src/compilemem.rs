//! Commit-budget admission guard for background Vulkan pipeline compilation
//! (`VICTORY_COMPILE_MEMORY=0` turns admission checks off).
//!
//! Vulkan pipeline compilation (`vkCreateGraphicsPipelines` on SPIR-V) uses
//! far less scratch memory per thread (~128 MB) than an in-process DXIL->PTX
//! compiler, and whole-process `PrivateUsage` deltas are noisy during live
//! title loading. So we keep full parallelism under normal commit headroom and
//! only throttle when Windows free commit drops near `COMMIT_FLOOR`.

use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;
const PER_WORKER_ESTIMATE: u64 = 128 * MB;
const COMMIT_FLOOR: u64 = 1536 * MB;
const WAIT_WORKER: Duration = Duration::from_millis(500);
const WAIT_OTHER: Duration = Duration::from_millis(100);

fn enabled() -> bool {
    !matches!(crate::envc!("VICTORY_COMPILE_MEMORY"), Ok("0"))
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Figures {
    pub(crate) free_commit: u64,
    pub(crate) free_physical: u64,
}

#[cfg(windows)]
pub(crate) fn figures_now() -> Option<Figures> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: zeroed Windows output struct with exact `dwLength`.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) == 0 {
            return None;
        }
        Some(Figures {
            free_commit: status.ullAvailPageFile,
            free_physical: status.ullAvailPhys,
        })
    }
}

#[cfg(not(windows))]
pub(crate) fn figures_now() -> Option<Figures> {
    None
}

#[derive(Default)]
struct State {
    active: u32,
}

struct Gate {
    state: Mutex<State>,
    free: Condvar,
}

fn gate() -> &'static Gate {
    static GATE: OnceLock<Gate> = OnceLock::new();
    GATE.get_or_init(|| Gate { state: Mutex::new(State::default()), free: Condvar::new() })
}

fn admit(active: u32, figs: Figures) -> bool {
    if active == 0 {
        return true;
    }
    let projected_commit = u64::from(active + 1).saturating_mul(PER_WORKER_ESTIMATE);
    figs.free_commit.saturating_sub(projected_commit) >= COMMIT_FLOOR
}

pub(crate) struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        let mut g = gate().state.lock().unwrap_or_else(|e| e.into_inner());
        g.active = g.active.saturating_sub(1);
        gate().free.notify_all();
    }
}

/// Acquires permission to start a pipeline compile, throttling only when
/// Windows free commit drops near `COMMIT_FLOOR`.
pub(crate) fn enter(worker: bool) -> Guard {
    let enforce = enabled();
    let deadline = Instant::now() + if worker { WAIT_WORKER } else { WAIT_OTHER };
    let mut g = gate().state.lock().unwrap_or_else(|e| e.into_inner());
    if enforce {
        loop {
            let Some(figs) = figures_now() else { break };
            if admit(g.active, figs) || Instant::now() >= deadline {
                break;
            }
            static THROTTLED: std::sync::Once = std::sync::Once::new();
            THROTTLED.call_once(|| {
                eprintln!(
                    "vkback: throttling parallel pipeline compiles under low Windows commit (free_commit={} MB, floor={} MB)",
                    figs.free_commit >> 20,
                    COMMIT_FLOOR >> 20
                );
            });
            let left = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(100));
            let (ng, _) = gate().free.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
    }
    g.active += 1;
    Guard
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_compile_always_admitted_and_headroom_scales() {
        let tight = Figures { free_commit: 512 * MB, free_physical: 256 * MB };
        assert!(admit(0, tight));
        assert!(!admit(1, tight));

        let plenty = Figures { free_commit: 8192 * MB, free_physical: 4096 * MB };
        assert!(admit(15, plenty));
    }
}
