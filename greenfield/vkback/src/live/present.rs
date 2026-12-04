//! The present step of [`Live`] (moved out of live.rs to keep it under the rule-4 line limit, 2026-11-29).
use super::*;

impl Live {
    pub(super) fn present(&mut self, resources: &[u64]) {
        // Debug trigger files are polled by `triggers.rs`, off this thread; take their bits once. A bit can come
        // from a stat made before this thread removed the file (the work can outlast the 20 ms poll), so each
        // use checks its file again; a probe frame in progress ends at the next present whatever the bits say.
        let tr = self.triggers.take();
        let gp_key = crate::hotkey::take(crate::hotkey::Action::GpuProf) > 0;
        let probe_key = crate::hotkey::take(crate::hotkey::Action::PixProbe) > 0;
        let arm = self.frec.at_present(self.stats.presents, self.busy_us, self.be.prof_snap());
        self.store_poll();
        let mark_rdc = self.mark();
        let now = std::time::Instant::now();
        if matches!(self.stats.presents, 1 | 2 | 3) {
            let gap = now.duration_since(self.frame_started).as_secs_f64() * 1e3;
            (self.log)(&format!("vkback live: present {} after {gap:.0} ms; profile: {}", self.stats.presents, self.be.prof_report()));
            self.frec.prof_cleared();
        }
        self.frame_ms.push(now.duration_since(self.frame_started).as_secs_f64() * 1e3);
        self.frame_started = now;
        if self.frame_ms.len() >= 60 || (now.duration_since(self.last_log).as_secs() >= 5 && !self.frame_ms.is_empty()) {
            self.last_log = now;
            let mut v = std::mem::take(&mut self.frame_ms);
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let med = v[v.len() / 2];
            let s = &self.stats;
            let line = format!(
                "vkback live: {:.1} fps, {:.1} ms/frame median ({:.1} ms/frame recording and submitting lists) | lists run {} dropped {} | presents {} shown {} | lag {} MB | pipelines built {} | textures {} empty {} refreshed {} ({} MB) | targets unresolved {} | issues {} | slots retried after a refusal {} | {}",
                1000.0 / med.max(0.001),
                med,
                self.gpu_ms / v.len() as f64,
                s.lists_run,
                s.dropped_lists,
                s.presents,
                s.shown,
                self.lag >> 20,
                self.be.pipelines_built(),
                s.textures_uploaded,
                s.textures_empty,
                self.be.refreshed.0,
                self.be.refreshed.1 >> 20,
                s.targets_unresolved,
                self.be.issues.len(),
                s.slots_retried, self.be.remade.report()
            );
            (self.log)(&line);
            (self.log)(&format!("  profile since the last line: {}", self.be.prof_report()));
            self.frec.prof_cleared();
            for line in crate::lat::thread_lines() {
                (self.log)(&line);
            }
            (self.log)(&format!("  events since the last line: slot-read {} list-call {} view-table {} other-call {}; replayed slot reads {} (slot cache hits {}, misses not a view {} of them {} index slots) list calls {}", self.ev_counts[0], self.ev_counts[1], self.ev_counts[2], self.ev_counts[3], self.ev_counts[4], self.ev_counts[6], self.ev_counts[7], self.ev_counts[8], self.ev_counts[5]));
            self.ev_counts = [0; 9];
            if let Some(t) = self.be.tm.as_ref() {
                let u = t.m.stats();
                (self.log)(&format!("  umem so far: {} mappings entered, {} runs of earlier mappings rewritten (span_of upkeep), {} sparse bind flushes ({} binds queued, {} sent after merging); evicted {} reimported {} vram {} demoted {}; lookups answered 'not mapped' for a mapping caught in a change {}; unviews left bound (UMEM_LAZY_UNBIND) {}, replaced by a bind {}, unbound later {}; stray-write detector checks {} (failed {}), changed while shown elsewhere {}, changed while shown nowhere {}; bind log lines dropped {}", u.maps_entered, u.run_updates, u.bind_flushes, u.binds_queued, u.binds_sent, u.chunks_evicted, u.chunks_reimported, u.vram_chunks, u.vram_demotions, u.lookup_busy, u.unbinds_left, u.unbinds_saved, u.unbinds_late, u.stale_checks, u.stale_checks_failed, u.stale_changed_viewed, u.stale_strays, umem::bindlog_dropped()));
            }
            (self.log)(&format!("  {}", crate::maporder::report()));
            if self.dedupe_check[0] > 0 {
                (self.log)(&format!("  dedupe check so far: {} reads left out by the PE side, {} would have changed the slot, {} would have touched a depth twin", self.dedupe_check[0], self.dedupe_check[1], self.dedupe_check[2]));
            }
            {
                let ss = &self.be.sync_stats;
                (self.log)(&format!("  sync so far: {} ops, {} epochs ({} by descriptor conflicts, {} prologues skipped), {} barriers ({} title, {} attachment), {} indirect clamps in {} prologues ({} checked in line), {} submits; {}", ss.ops, ss.epochs, ss.conflict_epochs, ss.skipped_prologues, ss.barriers, ss.title_barriers, ss.attachment_barriers, ss.clamps, ss.clamp_prologues, ss.clamp_verifies, self.be.submits, self.be.vk.report()));
            }
            (self.log)(&format!(
                "  view table: entries {} shapes {}; events applied {} unparsed {}; textures filled by the GPU {}; submissions held behind waits {}, waits passed unmet at a present {}, wait values unreadable {}, small reads from umem's backing (GPU-only views) {}",
                self.table.entries.len(),
                self.table.shapes.len(),
                self.table_events[0],
                self.table_events[1],
                self.be.gpu_filled,
                self.wait_stats.0,
                self.wait_stats.1,
                self.value_unreadable.get(),
                crate::selfread::backing_reads()
            ));
            {
                let [lin, sw, xor, other, xor_mem] = self.be.tex_tiling;
                let w = &self.be.texw;
                (self.log)(&format!("  textures watched {} (writes reported {}, textures marked {}, through another view {}); tiling: linear {lin} (in place {}) swizzled {sw} xor {xor} (from title memory {xor_mem}) other {other}; CPU detile errors {}; GPU fills with byte runs {} ({} runs); pipelines queued {} draws dropped being made {}; placed textures superseded {} filled again from lower levels {}; placed views at 0 {} (target answered {}, targets at 0 {}); images from a level above 0 {} replaced {}; views with a min LOD clamp {}; let go idle {} refused (VRAM budget) {}; refills refused {} (put off though written again {}, filled later {}, waiting now {})", w.len(), w.reports.0, w.reports.1, w.reports.2, self.be.tex_in_place, frame::texture::detile_errors(), self.be.byte_run_fills.0, self.be.byte_run_fills.1, self.be.pipe_stats.0, self.be.pipe_stats.1, self.be.placed_gone, self.be.held_refills, self.be.at_zero.0, self.be.at_zero.1, self.be.at_zero.2, self.be.base_images, self.be.base_replaced, self.be.min_lod_views, self.be.let_go.0, self.be.let_go.1, w.put_off.0, w.put_off.1, w.put_off.2, w.refused_now()));
                (self.log)(&self.be.life_report());
            }
            (self.log)(&format!("  shaders so far: cache entries unusable and made again {}; {}", crate::shader::cache_remade_report(), crate::xlate::report()));
            (self.log)(&format!("  {}", self.be.cfg.tools.report()));
            (self.log)(&format!("  memory: {}; {}; {}", self.be.mem_report(), self.be.hold_report(), self.be.store_report()));
            (self.log)(&format!("  pipeline state since the last line: {}", self.be.pstate.report()));
            for l in crate::notes::window_lines(&mut self.be.issues) {
                (self.log)(&l);
            }
            for l in umem::loud::summary().into_iter().chain(umem::timeline::summary()) {
                (self.log)(&l);
            }
            self.gpu_ms = 0.0;
        }
        if let Some(base) = crate::triggers::base() {
            // RenderDoc (ENABLE_VULKAN_RENDERDOC_CAPTURE=1): while `<shot>.rdc` exists, one frame
            // (present to present) is captured to `<shot>-rdc*.rdc`.
            let rdc = base.with_extension("rdc");
            if self.rdc_on {
                rdc_call(21, self.be.d.instance.handle());
                self.rdc_on = false;
                (self.log)("vkback live: RenderDoc frame captured");
                match crate::present::count_left(&rdc) {
                    Some(n) => {
                        let _ = std::fs::write(&rdc, n.to_string());
                        rdc_call(19, self.be.d.instance.handle());
                        self.rdc_on = true;
                    }
                    None => {
                        let _ = std::fs::remove_file(&rdc);
                    }
                }
            } else if let Some(n) = mark_rdc {
                // A mark (hotkey.rs) with the layer loaded: this frame, present to present.
                rdc_template(&format!("{}-mark{n}-rdc", base.display()));
                rdc_call(19, self.be.d.instance.handle());
                self.rdc_on = true;
            } else if tr & crate::triggers::RDC != 0 && rdc.exists() {
                if rdc_template(&format!("{}-rdc", base.display())) {
                    rdc_call(19, self.be.d.instance.handle());
                    self.rdc_on = true;
                } else {
                    let _ = std::fs::remove_file(&rdc);
                    (self.log)("vkback live: RenderDoc is not loaded (ENABLE_VULKAN_RENDERDOC_CAPTURE=1)");
                }
            }
            if tr & crate::triggers::SKIP != 0 {
                self.be.skip_file_at_present(&base, &mut |l| (self.log)(l));
            }
            self.toggles.at_present(&base, tr & crate::triggers::TOGGLE != 0, self.stats.presents, &mut |l| (self.log)(l));
            // `<shot>.texcheck`: the texture contents against title memory now (`texcheck`).
            let tc = base.with_extension("texcheck");
            if tr & crate::triggers::TEXCHECK != 0 && tc.exists() {
                let dir = base.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
                for line in self.be.tex_check(&dir) {
                    (self.log)(&line);
                }
                let _ = std::fs::remove_file(&tc);
            }
            // `<shot>.dump`: raw contents of the images it names by description (`dump`).
            let dp = base.with_extension("dump");
            if tr & crate::triggers::DUMP != 0 && let Ok(spec) = std::fs::read_to_string(&dp) {
                for line in self.be.dump_images(&base, &spec) {
                    (self.log)(&line);
                }
                let _ = std::fs::remove_file(&dp);
            }
            let flag = base.with_extension("trace");
            if let Some(mut t) = self.trace.take() {
                use std::io::Write;
                let _ = writeln!(t, "present: call {:x?} hints {:x?} last {:x?} -> {:?}", resources, self.present_hints, self.last_present, self.last_present.or_else(|| resources.first().copied()).and_then(|r| self.be.image_info(r)));
                for line in self.be.target_census() {
                    let _ = writeln!(t, "census {line}");
                }
                self.be.debug_ops(false);
                let _ = std::fs::remove_file(&flag);
            } else if tr & crate::triggers::TRACE != 0 && flag.exists() {
                self.trace = std::fs::File::create(base.with_extension("trace.txt")).ok();
                self.be.debug_ops(true);
                if let Some(t) = self.trace.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(t, "present source {:x?}; issues {:?}", resources, self.be.issues);
                }
            }
        }
        // `<shot>.gpuprof` or F6: GPU time of the next frame by op class and title pipeline (gpuprof.rs).
        // `VKB_FREC_ARM` (frec.rs): every frame of a window, reports kept for the slow ones only.
        let gp = crate::triggers::base().map(|b| b.with_extension("gpuprof"));
        let windowed = std::mem::take(&mut self.frec_window);
        if std::mem::take(&mut self.gpuprof) {
            let lines = self.be.gpu_prof_report();
            if !windowed || arm.keep_report {
                (self.log)(&format!("gpuprof: frame of present {} follows", self.stats.presents.saturating_sub(1)));
                for line in lines {
                    (self.log)(&line);
                }
            }
            if !windowed && let Some(gp) = &gp {
                let _ = std::fs::remove_file(gp);
            }
        }
        if arm.start || gp_key || (tr & crate::triggers::GPUPROF != 0 && gp.as_ref().is_some_and(|p| p.exists())) {
            self.be.gpu_prof_start();
            self.gpuprof = true;
            self.frec_window = arm.start;
        }
        // Per-op frames asked for through `<shot>.watch` or by the structure check (watch.rs, rtcheck.rs).
        if let Some(on) = crate::watch::frame_mode(self.trace.is_some()) {
            self.be.debug_ops(on);
        }
        // What the ExecuteIndirect clamp changed in the title's records since the last present (rule 32).
        self.be.present_no = self.stats.presents;
        for l in self.be.clamp_reports() {
            (self.log)(&l);
        }
        // Title memory reached by address past the title window, per shader (rule 32).
        if let Some(l) = self.be.past_report(self.stats.presents) {
            (self.log)(&l);
        }
        // `<shot>.probe` or F7: one frame's pixel history (pixprobe.rs), in per-op mode.
        if let Some(base) = crate::triggers::base() {
            if probe_key && self.be.probe.is_none() {
                let p = base.with_extension("probe");
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&p, "0.5 0.5 16\n");
                (self.log)(&format!("pixprobe: F7 requested screen-center probe ({})", p.display()));
            }
            if tr & crate::triggers::PROBE != 0 || probe_key || self.be.probe.is_some() {
                match self.be.probe_at_present(&base, &mut |l| (self.log)(l)) {
                    Some(true) => self.be.debug_ops(true),
                    Some(false) if self.trace.is_none() => self.be.debug_ops(false),
                    _ => {}
                }
            }
        } else if probe_key {
            (self.log)("pixprobe: F7 requires VKB_LIVE_SHOT (writes <shot>.probe.txt)");
        }
        // Select present planes BEFORE `self.be.trim()` clears `touched`/`drawn_targets`: base plane
        // (prefers drawn PresentX call resource, else newest drawn PRESENT hint) and optional
        // overlay plane (e.g. 4K UI/HUD transitioned after a 1080p 3D base plane).
        let hints = std::mem::take(&mut self.present_hints);
        let use_call_only = crate::envc!("VKB_PRESENT_CALL").ok().map(std::ffi::OsStr::new).is_some();
        let (base, overlay) = select_present_planes(
            &hints,
            resources,
            self.last_present,
            use_call_only,
            |r| self.be.was_drawn(r),
            |r| self.be.was_touched(r),
            |r| self.be.image_of(r).is_some(),
        );
        let base_drawn = base.is_some_and(|r| self.be.was_drawn(r));
        let ov_shape = overlay.and_then(|o| self.be.image_of(o).map(|(_, ow, oh, ofmt)| (o, ow, oh, ofmt)));
        if let Some(b) = base {
            self.last_present = Some(b);
            if let Some((_, w, h, fmt)) = self.be.image_of(b) {
                let key = (w, h, fmt, base_drawn, ov_shape.map(|(_, ow, oh, ofmt)| (ow, oh, ofmt)));
                if self.present_pick_logged != Some(key) {
                    self.present_pick_logged = Some(key);
                    let ov_desc = ov_shape.map_or_else(|| "none".to_string(), |(o, ow, oh, ofmt)| format!("{o:#x} ({ow}x{oh} {ofmt:?})"));
                    (self.log)(&format!(
                        "vkback live: present pick base={b:#x} ({w}x{h} {fmt:?}, drawn={base_drawn}) overlay={ov_desc} hints={hints:x?} call={resources:x?}"
                    ));
                }
            }
        }
        crate::rtcheck::present(self.stats.presents);
        self.be.trim();
        self.be.refresh_dirty();
        let t0 = crate::tick::Tick::now();
        self.be.flush_setup();
        self.be.pf("present: setup flush (incl. waiting for the submission thread)", t0);
        let t0 = crate::tick::Tick::now();
        let complete = self.be.pipelines_at_present(&mut *self.log);
        self.be.pf("present: pipelines (compile hold, collect, warm-up, sweep)", t0);
        let Some(src) = base else { return };
        let Some((img, w, h, fmt)) = self.be.image_of(src) else { return };
        let overlay_img = overlay.and_then(|o| self.be.image_of(o)).filter(|(oimg, ..)| *oimg != img);
        if self.lag > self.lag_limit || !complete {
            return;
        }
        let t0 = crate::tick::Tick::now();
        if self.be.show_title(img, w, h, fmt, overlay_img, self.busy_us, &mut *self.log) {
            self.stats.shown += 1;
        }
        self.be.pf("present: window show (acquire, record the blit)", t0);
    }
}

/// Picks `(base, overlay)` display planes from this frame's `PresentX` plane resources (`resources`)
/// and PRESENT barriers (`hints`), separating real draws (`drawn`) from clears (`touched`).
fn select_present_planes(
    hints: &[u64],
    resources: &[u64],
    last: Option<u64>,
    use_call_only: bool,
    drawn: impl Fn(u64) -> bool,
    touched: impl Fn(u64) -> bool,
    has_img: impl Fn(u64) -> bool,
) -> (Option<u64>, Option<u64>) {
    if use_call_only {
        let base = resources
            .iter()
            .copied()
            .find(|&r| drawn(r) && has_img(r))
            .or_else(|| resources.iter().copied().find(|&r| touched(r) && has_img(r)))
            .or_else(|| resources.iter().copied().find(|&r| has_img(r)))
            .or_else(|| last.filter(|&r| has_img(r)));
        return (base, None);
    }
    let base = resources
        .iter()
        .copied()
        .find(|&r| drawn(r) && has_img(r))
        .or_else(|| hints.iter().copied().rev().find(|&r| drawn(r) && has_img(r)))
        .or_else(|| resources.iter().copied().find(|&r| touched(r) && has_img(r)))
        .or_else(|| hints.iter().copied().rev().find(|&r| touched(r) && has_img(r)))
        .or_else(|| hints.iter().copied().rev().find(|&r| has_img(r)))
        .or_else(|| resources.iter().copied().find(|&r| has_img(r)))
        .or_else(|| last.filter(|&r| has_img(r)));
    let overlay = base.and_then(|b| {
        resources
            .iter()
            .position(|&r| r == b)
            .and_then(|pos| resources[pos + 1..].iter().copied().find(|&r| r != b && has_img(r)))
            .or_else(|| {
                hints
                    .iter()
                    .rposition(|&r| r == b)
                    .and_then(|pos| hints[pos + 1..].iter().copied().rev().find(|&r| r != b && has_img(r)))
            })
            .or_else(|| {
                (resources.contains(&b) && !hints.contains(&b))
                    .then(|| hints.iter().copied().rev().find(|&r| r != b && drawn(r) && has_img(r)))
                    .flatten()
            })
    });
    (base, overlay)
}

#[cfg(test)]
mod tests {
    use super::select_present_planes;

    #[test]
    fn series_s_intro_picks_drawn_4k_when_1080p_only_cleared() {
        let hints = [0x1080, 0x4000];
        let call = [0x1080];
        let picked = select_present_planes(&hints, &call, None, false, |r| r == 0x4000, |_| true, |_| true);
        assert_eq!(picked, (Some(0x4000), None));
    }

    #[test]
    fn series_s_world_picks_1080p_base_and_4k_ui_overlay() {
        let hints = [0x1080, 0x4000];
        let call = [0x1080];
        let picked = select_present_planes(&hints, &call, None, false, |r| r == 0x1080, |_| true, |_| true);
        assert_eq!(picked, (Some(0x1080), Some(0x4000)));
    }

    #[test]
    fn series_x_single_4k_plane_has_no_overlay() {
        let picked = select_present_planes(&[0x4000], &[0x4000], None, false, |r| r == 0x4000, |_| true, |_| true);
        assert_eq!(picked, (Some(0x4000), None));
    }

    #[test]
    fn multi_plane_call_picks_base_plus_overlay_when_drawn_else_drawn_plane_only() {
        let both = select_present_planes(&[0x4000], &[0x1080, 0x4000], None, false, |r| r == 0x1080 || r == 0x4000, |_| true, |_| true);
        assert_eq!(both, (Some(0x1080), Some(0x4000)));
        let ui_only = select_present_planes(&[0x1080, 0x4000], &[0x1080, 0x4000], None, false, |r| r == 0x4000, |_| true, |_| true);
        assert_eq!(ui_only, (Some(0x4000), None));
    }

    #[test]
    fn call_only_ignores_hints_and_disables_overlay() {
        let picked = select_present_planes(&[0x1080, 0x4000], &[0x1080, 0x4000], Some(0x9999), true, |r| r == 0x1080, |_| true, |_| true);
        assert_eq!(picked, (Some(0x1080), None));
    }

    #[test]
    fn falls_back_to_last_present_when_empty() {
        let picked = select_present_planes(&[], &[], Some(0x1080), false, |_| false, |_| false, |r| r == 0x1080);
        assert_eq!(picked, (Some(0x1080), None));
    }
}
