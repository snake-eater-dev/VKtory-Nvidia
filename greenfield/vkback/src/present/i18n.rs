//! In-process HUD & menu localization (`VICTORY_MENU_LANGUAGE`) with live language switching.

use std::borrow::Cow;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

pub const LANGUAGE: &str = "VICTORY_MENU_LANGUAGE";

#[derive(Clone, Copy)]
struct Catalog {
    tag: &'static str,
    aliases: &'static [&'static str],
    messages: &'static [(&'static str, &'static str)],
}

impl Catalog {
    fn message(&self, key: &str) -> Option<&'static str> {
        let index = self.messages.binary_search_by_key(&key, |&(k, _)| k).ok()?;
        Some(self.messages[index].1)
    }
}

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

static INIT_ONCE: OnceLock<()> = OnceLock::new();
static SELECTED_IDX: AtomicUsize = AtomicUsize::new(ENGLISH);

fn find_idx(tag: &str) -> Option<usize> {
    let tag = tag.trim().split(['.', '@']).next().unwrap_or_default();
    let tag = if tag.contains('_') { Cow::Owned(tag.replace('_', "-")) } else { Cow::Borrowed(tag) };
    let mut candidate = tag.as_ref();
    loop {
        if let Some(i) = CATALOGS
            .iter()
            .position(|l| l.tag.eq_ignore_ascii_case(candidate) || l.aliases.iter().any(|a| a.eq_ignore_ascii_case(candidate)))
        {
            return Some(i);
        }
        (candidate, _) = candidate.rsplit_once('-')?;
    }
}

pub fn set_language(tag: &str) {
    let idx = if tag.trim().is_empty() || tag.eq_ignore_ascii_case("auto") || tag.eq_ignore_ascii_case("system") {
        system_languages().iter().find_map(|t| find_idx(t)).unwrap_or(ENGLISH)
    } else {
        find_idx(tag).unwrap_or(ENGLISH)
    };
    SELECTED_IDX.store(idx, Relaxed);
}

pub fn initialize() {
    INIT_ONCE.get_or_init(|| {
        let env_val = std::env::var(LANGUAGE).ok().filter(|v| !v.trim().is_empty());
        let saved = if env_val.is_some() {
            None
        } else {
            super::settings::load_settings_map().get(LANGUAGE).cloned()
        };
        let pick = env_val.or(saved).unwrap_or_default();
        set_language(&pick);
    });
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, names: *mut u16, size: *mut u32) -> i32;
    }
    const MUI_LANGUAGE_NAME: u32 = 8;
    let (mut count, mut size) = (0, 0);
    // SAFETY: null buffer queries required UTF-16 length.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) } == 0 {
        return Vec::new();
    }
    let mut names = vec![0u16; size as usize];
    // SAFETY: allocated buffer matches queried `size`.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return Vec::new();
    }
    names.split(|&u| u == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .into_iter()
        .collect()
}

pub fn text(key: &str) -> &'static str {
    initialize();
    let idx = SELECTED_IDX.load(Relaxed);
    CATALOGS
        .get(idx)
        .and_then(|c| c.message(key))
        .or_else(|| CATALOGS[ENGLISH].message(key))
        .unwrap_or("")
}

/// Returns `key` unchanged if not present in the catalog.
pub fn text_or_key(key: &str) -> &str {
    let s = text(key);
    if s.is_empty() { key } else { s }
}

pub fn format(key: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;
    let mut message = text_or_key(key);
    let mut out = String::with_capacity(message.len());
    while let Some((before, rest)) = message.split_once('{') {
        out.push_str(before);
        if let Some((index, after)) = rest.split_once('}')
            && let Ok(index) = index.parse::<usize>()
            && let Some(value) = args.get(index)
        {
            write!(out, "{value}").unwrap();
            message = after;
        } else {
            out.push('{');
            message = rest;
        }
    }
    out.push_str(message);
    out
}
