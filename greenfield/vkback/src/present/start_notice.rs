//! Lines shown in the startup top-center notice for the first 30 seconds of a run.

use std::sync::Mutex;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Build string shown in the startup notice and menu footer.
pub const BUILD: &str = concat!("v", env!("CARGO_PKG_VERSION"), "-vk");

/// Appends startup notice lines (rendered before the first frame finishes).
pub fn add(lines: &[&str]) {
    let mut g = LINES.lock().unwrap_or_else(|e| e.into_inner());
    g.extend(lines.iter().map(|s| (*s).to_owned()));
}

/// Returns queued notice lines in insertion order.
pub fn lines() -> Vec<String> {
    LINES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
