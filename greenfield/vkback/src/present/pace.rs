//! EWMA present pacing (`VICTORY_PRESENT_PACE=0` shows every present as it arrives):
//! holds an unexpectedly early swapchain present briefly off the submission thread
//! so uneven submission batches present at a smoother cadence without delaying submits.

use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const NO_FRAME_NS: f64 = 250e6;
const SMOOTH: f64 = 8.0;
const SHARE: f64 = 0.97;
const HOLD_MOST: f64 = 0.6;
const LEAST_NS: f64 = 1e6;

pub(super) fn on() -> bool {
    !matches!(crate::envc!("VICTORY_PRESENT_PACE"), Ok("0"))
}

/// Computes hold duration in nanoseconds (0.0 => present immediately).
pub(super) fn hold(mean: &mut f64, gap: Option<f64>, ago: Option<f64>) -> f64 {
    match gap {
        Some(g) if g > 0.0 && g < NO_FRAME_NS => {
            *mean = if *mean == 0.0 { g } else { *mean + (g - *mean) / SMOOTH };
        }
        _ => {
            *mean = 0.0;
            return 0.0;
        }
    }
    let Some(ago) = ago else {
        return 0.0;
    };
    let h = (*mean * SHARE - ago).min(*mean * HOLD_MOST);
    if h < LEAST_NS { 0.0 } else { h }
}

pub(super) type PresentTask = Box<dyn FnOnce() + Send>;

struct Slot {
    due: Option<(Instant, PresentTask)>,
}

struct Shared {
    state: Mutex<PaceState>,
    slot: Mutex<Slot>,
    wake: Condvar,
}

#[derive(Default)]
struct PaceState {
    ready: Option<Instant>,
    shown: Option<Instant>,
    mean: f64,
}

pub(super) struct Pacer {
    shared: Arc<Shared>,
}

impl Pacer {
    pub(super) fn global() -> &'static Pacer {
        static PACER: OnceLock<Pacer> = OnceLock::new();
        PACER.get_or_init(|| {
            let shared = Arc::new(Shared {
                state: Mutex::new(PaceState::default()),
                slot: Mutex::new(Slot { due: None }),
                wake: Condvar::new(),
            });
            let bg = shared.clone();
            let _ = std::thread::Builder::new().name("vkback-pace".into()).spawn(move || {
                let mut g = bg.slot.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let Some((deadline, _)) = g.due.as_ref() else {
                        g = bg.wake.wait(g).unwrap_or_else(|e| e.into_inner());
                        continue;
                    };
                    let now = Instant::now();
                    if now < *deadline {
                        let wait = deadline.saturating_duration_since(now);
                        let (ng, _) = bg.wake.wait_timeout(g, wait).unwrap_or_else(|e| e.into_inner());
                        g = ng;
                        continue;
                    }
                    let (_, task) = g.due.take().unwrap();
                    drop(g);
                    task();
                    bg.state.lock().unwrap_or_else(|e| e.into_inner()).shown = Some(Instant::now());
                    g = bg.slot.lock().unwrap_or_else(|e| e.into_inner());
                }
            });
            Pacer { shared }
        })
    }

    /// Computes whether the current present arrived early and returns its wake deadline.
    /// Any previously held present is flushed synchronously first so swapchain order holds.
    pub(super) fn plan(&self, skip: bool) -> Option<Instant> {
        self.flush();
        if skip || !on() {
            return None;
        }
        let now = Instant::now();
        let delay_ns = {
            let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let gap = st.ready.replace(now).map(|t| now.saturating_duration_since(t).as_nanos() as f64);
            let ago = st.shown.map(|t| now.saturating_duration_since(t).as_nanos() as f64);
            hold(&mut st.mean, gap, ago)
        };
        (delay_ns > 0.0).then(|| now + Duration::from_nanos(delay_ns as u64))
    }

    pub(super) fn schedule(&self, deadline: Instant, present: PresentTask) {
        let mut slot = self.shared.slot.lock().unwrap_or_else(|e| e.into_inner());
        let old = slot.due.take().map(|(_, t)| t);
        slot.due = Some((deadline, present));
        self.shared.wake.notify_all();
        drop(slot);
        if let Some(old_task) = old {
            old_task();
            self.note_shown_now();
        }
    }

    pub(super) fn note_shown_now(&self) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).shown = Some(Instant::now());
    }

    pub(super) fn flush(&self) {
        let prev = self.shared.slot.lock().unwrap_or_else(|e| e.into_inner()).due.take().map(|(_, t)| t);
        if let Some(task) = prev {
            task();
            self.note_shown_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_gap_does_not_hold_but_early_alternation_holds() {
        let mut mean = 0.0;
        assert_eq!(hold(&mut mean, None, None), 0.0);
        for _ in 0..8 {
            assert_eq!(hold(&mut mean, Some(33e6), Some(33e6)), 0.0);
        }
        assert!((mean - 33e6).abs() < 1e3);
        let h = hold(&mut mean, Some(12e6), Some(12e6));
        assert!(h > LEAST_NS && h <= mean * HOLD_MOST);
    }

    #[test]
    fn long_pause_resets_mean() {
        let mut mean = 33e6;
        assert_eq!(hold(&mut mean, Some(NO_FRAME_NS + 1.0), Some(10e6)), 0.0);
        assert_eq!(mean, 0.0);
    }
}
