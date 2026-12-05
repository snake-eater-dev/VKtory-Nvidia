//! Pipelines skipped on purpose (`VKB_SKIP_FILE`, and `<VKB_LIVE_SHOT>.skip` during a run): to bisect a
//! wrong picture by pass, as RenderDoc replay of a world capture does not fit in RAM yet
//! (running-the-game.md). Entries are pipeline ids (the title's handles: valid within one run only) or
//! shader hashes (stable across runs): a pipeline is skipped if its id or any of its shaders is listed.

use crate::{HashSet, VulkanBackend};

/// The entries of a skip list: whitespace- or comma-separated, lower-case hex, `0x` and a `stage:` prefix dropped.
pub(crate) fn parse(t: &str) -> HashSet<String> {
    t.split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|x| !x.is_empty())
        .map(|x| x.rsplit(':').next().unwrap_or(x).trim_start_matches("0x").trim_start_matches("0X").to_ascii_lowercase())
        .collect()
}

/// Initial skip list merged from `VKB_SKIP_FILE` and `VICTORY_LEAVE_OUT`.
pub(crate) fn initial() -> HashSet<String> {
    let mut set = crate::envc!("VKB_SKIP_FILE")
        .ok()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse(&t))
        .unwrap_or_default();
    if let Ok(v) = crate::envc!("VICTORY_LEAVE_OUT") {
        set.extend(parse(&v));
    }
    set
}

#[cfg(test)]
mod parse_tests {
    use super::parse;

    #[test]
    fn parses_comma_and_whitespace_with_prefixes() {
        let s = parse("02384a60fda6f2d0, cs:0x731a39171b568298\n  ABCDEF ");
        assert!(s.contains("02384a60fda6f2d0"));
        assert!(s.contains("731a39171b568298"));
        assert!(s.contains("abcdef"));
        assert_eq!(s.len(), 3);
    }
}

impl VulkanBackend {
    /// `<shot>.skip`: the pipelines (hex ids) skipped from now on, replacing `VKB_SKIP_FILE`'s, for
    /// bisecting a wrong picture within one run (pass-level shots); an empty file skips none.
    pub(crate) fn skip_file_at_present(&mut self, base: &std::path::Path, log: &mut dyn FnMut(&str)) {
        let sk = base.with_extension("skip");
        if let Ok(t) = std::fs::read_to_string(&sk) {
            self.skip_pipes = parse(&t);
            log(&format!("vkback live: skipping {} pipelines from now on", self.skip_pipes.len()));
            let _ = std::fs::remove_file(&sk);
        }
    }

    /// Whether pipeline `id` is on the skip list (by id or by one of its shaders' hashes).
    pub(crate) fn skip_listed(&self, id: u64) -> bool {
        if self.skip_pipes.is_empty() && self.skip_hashes.is_empty() {
            return false;
        }
        if self.skip_pipes.contains(&format!("{id:x}")) {
            return true;
        }
        self.pipelines.get(&id).is_some_and(|p| {
            p.shaders.iter().any(|(_, i)| {
                self.cfg.shaders.get(*i as usize).is_some_and(|x| {
                    let h = x.1.to_ascii_lowercase();
                    self.skip_pipes.contains(&h) || self.skip_hashes.contains(&h)
                })
            })
        })
    }
}
