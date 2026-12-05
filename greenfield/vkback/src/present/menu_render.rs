//! 2-column `1180x700` renderer & hit-box collector for the F1 Settings Menu.

use super::canvas::{Canvas, Face, border_px, opacity_to_bg_alpha, shadow_px, theme, ui_scale};
use super::i18n::text_or_key as tr;
use super::menu_items::Page;

pub const BOX_W: f32 = 1180.0;
pub const BOX_H: f32 = 700.0;
pub const LIST_LEFT: f32 = 36.0;
pub const LIST_RIGHT: f32 = 674.0;
pub const LIST_TOP: f32 = 140.0;
pub const ROW_H: f32 = 44.0;
pub const VISIBLE_ROWS: usize = 9;
pub const ABOUT_LEFT: f32 = 714.0;
pub const BUTTONS_TOP: f32 = 556.0;
pub const BUTTON_H: f32 = 34.0;

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub at: (u32, u32),
    pub pct: u32,
}

impl Layout {
    pub fn fit(screen_w: u32, screen_h: u32) -> Self {
        let base_pct = ui_scale(screen_h);
        let max_w_pct = (screen_w.saturating_sub(32) as f32 / BOX_W * 100.0).max(50.0);
        let max_h_pct = (screen_h.saturating_sub(32) as f32 / BOX_H * 100.0).max(50.0);
        let eff = ((base_pct as f32).min(max_w_pct).min(max_h_pct)).round().max(50.0) as u32;
        let k = eff as f32 / 100.0;
        let w = (BOX_W * k).round().max(1.0) as u32;
        let h = (BOX_H * k).round().max(1.0) as u32;
        Self {
            width: w,
            height: h,
            at: (screen_w.saturating_sub(w) / 2, screen_h.saturating_sub(h) / 2),
            pct: eff,
        }
    }

    pub fn k(self) -> f32 {
        self.width as f32 / BOX_W
    }
}

#[derive(Default)]
pub struct Hits {
    pub tabs: Vec<(usize, [u32; 4])>,
    pub prev_tab: Option<[u32; 4]>,
    pub next_tab: Option<[u32; 4]>,
    /// `(row_idx, bbox, optional_left_arrow_x_range)`
    pub rows: Vec<(usize, [u32; 4], Option<(u32, u32)>)>,
}

pub enum RenderRow {
    Toggle {
        label: String,
        value: String,
        on: bool,
        color: u32,
        restart_star: bool,
    },
    Choice {
        label: String,
        value: String,
        color: u32,
        restart_star: bool,
        place: Option<(usize, usize)>,
    },
    Bind {
        label: String,
        value: String,
        waiting: bool,
    },
    Action {
        text: String,
        color: u32,
        is_button: bool,
    },
    Static {
        text: String,
        value: String,
        color: u32,
    },
}

pub struct RenderView {
    pub title: String,
    pub hint: String,
    pub tab_idx: Option<usize>,
    pub sub_help: String,
    pub lead: Option<String>,
    pub rows: Vec<RenderRow>,
    pub scroll: usize,
    pub picked: usize,
    pub about_heading: String,
    pub about_lines: Vec<String>,
    pub about_live: Option<bool>,
    pub about_current: Option<String>,
    pub note: String,
    pub build_tag: String,
}

fn words_of(text: &str) -> Vec<(&str, bool)> {
    let wide = |ch: char| ('\u{3000}'..='\u{9FFF}').contains(&ch) || ('\u{FF00}'..='\u{FFEF}').contains(&ch);
    let closing = |ch: char| "，。、：；！？）」』】〉》".contains(ch);
    let mut out: Vec<(&str, bool)> = Vec::new();
    for word in text.split_whitespace() {
        let mut spaced = true;
        let mut start = 0;
        let mut last: Option<usize> = None;
        for (at, ch) in word.char_indices() {
            if wide(ch) {
                if start < at {
                    out.push((&word[start..at], spaced));
                    last = Some(start);
                    spaced = false;
                }
                let end = at + ch.len_utf8();
                match last {
                    Some(from) if closing(ch) => {
                        if let Some(piece) = out.last_mut() {
                            piece.0 = &word[from..end];
                        }
                    }
                    _ => {
                        out.push((&word[at..end], spaced));
                        last = Some(at);
                    }
                }
                spaced = false;
                start = end;
            }
        }
        if start < word.len() {
            out.push((&word[start..], spaced));
        }
    }
    out
}

pub fn wrapped(c: &mut Canvas, text: &str, face: Face, room: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for (word, spaced) in words_of(text) {
        let tried = match (line.is_empty(), spaced) {
            (true, _) => word.to_owned(),
            (false, true) => format!("{line} {word}"),
            (false, false) => format!("{line}{word}"),
        };
        if !line.is_empty() && c.text_size(&tried, face).0 > room {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = tried;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

pub fn render_hits(view: &RenderView, layout: &Layout, opacity_pct: u32) -> Option<(Vec<u32>, Hits)> {
    let k = layout.k();
    let mut c = Canvas::new(layout.width, layout.height)?;
    let mut hits = Hits::default();
    let p = |v: f32| v * k;
    let px = |v: f32| (v * k).round() as i32;
    let sh = shadow_px(layout.pct);
    let font = |size: f32, bold: bool| Face::ui(((size * k).round() as u32).max(8), bold);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| [
        p(x0).round().max(0.0) as u32,
        p(y0).round().max(0.0) as u32,
        p(x1).round().max(0.0) as u32,
        p(y1).round().max(0.0) as u32,
    ];
    let hair = p(1.0).max(1.0);
    let alpha = opacity_to_bg_alpha(opacity_pct);

    c.clear(theme::BG, alpha);
    c.shade((0.0, 0.0, p(BOX_W), p(BOX_H)), theme::BG, theme::ROW_HI, 0.35, 0.45);
    c.stroke_border(border_px(layout.pct), theme::BORDER);
    c.shade((0.0, 0.0, p(BOX_W), p(4.0)), theme::PINK, theme::CYAN, 1.0, 1.0);

    // Header title + close hint
    c.text_mid(px(36.0), px(44.0), &view.title, font(30.0, true), theme::TEXT, false, sh);
    c.text_mid(px(BOX_W - 36.0), px(44.0), &view.hint, font(14.0, false), theme::MUTED, true, sh);

    // Tabs row or subview help line
    let (tab_top, tab_bottom) = (78.0, 112.0);
    let tab_mid = px((tab_top + tab_bottom) * 0.5);
    if let Some(tab) = view.tab_idx {
        let small = font(13.0, true);
        for (idx, (x0, key)) in [(30.0, "Q"), (BOX_W - 60.0, "E")].iter().enumerate() {
            c.round_rect((p(*x0), p(tab_top + 6.0), p(*x0 + 30.0), p(tab_bottom - 6.0)), p(5.0), theme::LABEL, theme::LABEL, 0.9, None);
            let kw = c.text_size(key, small).0;
            c.text_mid(px(*x0 + 15.0) - kw / 2, tab_mid, key, small, theme::BG, false, 0);
            let r = rect(*x0, tab_top, *x0 + 30.0, tab_bottom);
            if idx == 0 {
                hits.prev_tab = Some(r);
            } else {
                hits.next_tab = Some(r);
            }
        }
        let n = Page::ALL.len();
        let (first, last) = (70.0, BOX_W - 70.0);
        let each = (last - first) / n as f32;
        let tfont = font(14.5, true);
        for (i, page) in Page::ALL.iter().enumerate() {
            let name = page.label();
            let (x0, x1) = (first + i as f32 * each, first + (i + 1) as f32 * each);
            let tw = c.text_size(name, tfont).0;
            let cx = px((x0 + x1) * 0.5) - tw / 2;
            if i == tab {
                c.round_rect((p(x0 + 2.0), p(tab_top), p(x1 - 2.0), p(tab_bottom)), p(7.0), theme::PINK, theme::CYAN, 1.0, None);
                c.text_mid(cx, tab_mid, name, tfont, theme::BG, false, 0);
            } else {
                c.text_mid(cx, tab_mid, name, tfont, theme::LABEL, false, sh);
                if i + 1 < n && i + 1 != tab {
                    c.shade((p(x1) - hair * 0.5, p(tab_top + 9.0), p(x1) + hair * 0.5, p(tab_bottom - 9.0)), theme::MUTED, theme::MUTED, 0.5, 0.5);
                }
            }
            hits.tabs.push((i, rect(x0, tab_top, x1, tab_bottom)));
        }
    } else {
        c.text_mid(px(36.0), tab_mid, &view.sub_help, font(15.0, false), theme::MUTED, false, sh);
    }
    c.shade((p(LIST_LEFT), p(124.0), p(BOX_W - LIST_LEFT), p(124.0) + hair), theme::PINK, theme::CYAN, 0.8, 0.8);

    // Rows + action buttons split
    let list_indices: Vec<usize> = view
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (!matches!(r, RenderRow::Action { is_button: true, .. })).then_some(i))
        .collect();
    let button_indices: Vec<usize> = view
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| matches!(r, RenderRow::Action { is_button: true, .. }).then_some(i))
        .collect();

    let mut slot = usize::from(view.lead.is_some());
    if let Some(lead) = &view.lead {
        c.text_mid(px(LIST_LEFT + 16.0), px(LIST_TOP + ROW_H * 0.5), lead, font(18.0, false), theme::AMBER, false, sh);
    }

    for &i in list_indices.iter().skip(view.scroll) {
        if slot >= VISIBLE_ROWS {
            break;
        }
        let picked = view.picked == i;
        let top = LIST_TOP + slot as f32 * ROW_H;
        let mid = px(top + ROW_H * 0.5);
        slot += 1;
        if picked {
            c.shade((p(LIST_LEFT), p(top + 1.0), p(LIST_RIGHT), p(top + ROW_H - 1.0)), theme::PINK, theme::CYAN, 0.42, 0.08);
            c.shade((p(LIST_LEFT), p(top + 1.0), p(LIST_LEFT + 4.0), p(top + ROW_H - 1.0)), theme::PINK, theme::PINK, 1.0, 1.0);
        } else {
            c.shade((p(LIST_LEFT), p(top + ROW_H) - hair, p(LIST_RIGHT), p(top + ROW_H)), theme::BORDER, theme::BORDER, 0.65, 0.65);
        }
        let face = font(18.0, picked);
        let ink = if picked { theme::TEXT } else { theme::LABEL };
        let label_x = px(LIST_LEFT + 16.0);
        let right = LIST_RIGHT - 16.0;
        let mut back = None;
        let val_left = match &view.rows[i] {
            RenderRow::Toggle { value, on, color, .. } => {
                let (x0, x1) = (right - 48.0, right);
                let (t0, t1) = (top + ROW_H * 0.5 - 12.0, top + ROW_H * 0.5 + 12.0);
                if *on {
                    c.round_rect((p(x0), p(t0), p(x1), p(t1)), p(12.0), theme::PINK, theme::CYAN, 1.0, None);
                    c.round_rect((p(x1 - 21.0), p(t0 + 3.0), p(x1 - 3.0), p(t1 - 3.0)), p(9.0), theme::TEXT, theme::TEXT, 1.0, None);
                } else {
                    c.round_rect((p(x0), p(t0), p(x1), p(t1)), p(12.0), theme::MUTED, theme::MUTED, 0.2, None);
                    c.round_rect((p(x0), p(t0), p(x1), p(t1)), p(12.0), theme::MUTED, theme::MUTED, 1.0, Some(p(1.5)));
                    c.round_rect((p(x0 + 4.0), p(t0 + 4.0), p(x0 + 20.0), p(t1 - 4.0)), p(8.0), theme::MUTED, theme::MUTED, 1.0, None);
                }
                px(x0 - 12.0) - c.text_mid(px(x0 - 12.0), mid, value, face, *color, true, sh)
            }
            RenderRow::Choice { value, color, place, .. } => {
                c.text_mid(px(right), mid, ">", face, *color, true, sh);
                c.text_mid(px(right - 26.0), mid, "<", face, *color, true, sh);
                back = Some((p(right - 42.0) as u32, p(right - 14.0) as u32));
                let mut end = px(right - 46.0);
                if let Some((at, of)) = place {
                    let count = format!("{at}/{of}");
                    end -= c.text_mid(end, mid, &count, font(13.0, false), if picked { theme::LABEL } else { theme::MUTED }, true, sh) + px(10.0);
                }
                let shown = c.fitted(value, face, px(290.0)).into_owned();
                end - c.text_mid(end, mid, &shown, face, *color, true, sh)
            }
            RenderRow::Bind { value, waiting, .. } => {
                let txt = if *waiting { tr("menu.bind.press_key") } else { value.as_str() };
                let col = if *waiting { theme::AMBER } else if value == "NONE" { theme::MUTED } else { theme::CYAN };
                let shown = c.fitted(txt, face, px(290.0)).into_owned();
                px(right) - c.text_mid(px(right), mid, &shown, face, col, true, sh)
            }
            RenderRow::Static { value, color, .. } => {
                let shown = c.fitted(value, face, px(300.0)).into_owned();
                px(right) - c.text_mid(px(right), mid, &shown, face, *color, true, sh)
            }
            RenderRow::Action { .. } => px(right),
        };
        let room = val_left - px(14.0) - label_x;
        match &view.rows[i] {
            RenderRow::Toggle { label, restart_star, .. } | RenderRow::Choice { label, restart_star, .. } => {
                let name = if *restart_star { format!("{label} *") } else { label.clone() };
                let shown = c.fitted(&name, face, room).into_owned();
                c.text_mid(label_x, mid, &shown, face, ink, false, sh);
            }
            RenderRow::Bind { label, .. } => {
                let shown = c.fitted(label, face, room).into_owned();
                c.text_mid(label_x, mid, &shown, face, ink, false, sh);
            }
            RenderRow::Static { text, .. } => {
                let shown = c.fitted(text, face, room).into_owned();
                c.text_mid(label_x, mid, &shown, face, ink, false, sh);
            }
            RenderRow::Action { text, color, .. } => {
                let shown = c.fitted(text, font(18.0, true), px(LIST_RIGHT - LIST_LEFT - 32.0)).into_owned();
                c.text_mid(label_x, mid, &shown, font(18.0, true), *color, false, sh);
            }
        }
        hits.rows.push((i, rect(LIST_LEFT, top, LIST_RIGHT, top + ROW_H), back));
    }

    if list_indices.len() > VISIBLE_ROWS {
        let (top, height) = (LIST_TOP, VISIBLE_ROWS as f32 * ROW_H);
        c.round_rect((p(LIST_RIGHT + 6.0), p(top), p(LIST_RIGHT + 9.0), p(top + height)), p(1.5), theme::BORDER, theme::BORDER, 1.0, None);
        let part = height * VISIBLE_ROWS as f32 / list_indices.len() as f32;
        let at = top + height * view.scroll as f32 / list_indices.len() as f32;
        c.round_rect((p(LIST_RIGHT + 5.0), p(at), p(LIST_RIGHT + 10.0), p(at + part)), p(2.5), theme::PINK, theme::CYAN, 1.0, None);
    }

    // Bottom pill action buttons
    let bface = font(14.0, true);
    let (mut bx, mut by) = (LIST_LEFT + 6.0, BUTTONS_TOP);
    for i in button_indices {
        let RenderRow::Action { text, color, .. } = &view.rows[i] else { continue };
        let bw = c.text_size(text, bface).0 as f32 / k + 28.0;
        if bx + bw > BOX_W - LIST_LEFT && bx > LIST_LEFT + 6.0 {
            (bx, by) = (LIST_LEFT + 6.0, by + BUTTON_H + 8.0);
        }
        let (x0, x1, y0, y1) = (bx, bx + bw, by, by + BUTTON_H);
        let bmid = px(by + BUTTON_H * 0.5);
        if view.picked == i {
            c.round_rect((p(x0), p(y0), p(x1), p(y1)), p(BUTTON_H * 0.5), theme::PINK, theme::CYAN, 1.0, None);
            c.text_mid(px(x0 + 14.0), bmid, text, bface, theme::BG, false, 0);
        } else {
            c.round_rect((p(x0), p(y0), p(x1), p(y1)), p(BUTTON_H * 0.5), *color, *color, 0.9, Some(p(1.5)));
            c.text_mid(px(x0 + 14.0), bmid, text, bface, *color, false, sh);
        }
        hits.rows.push((i, rect(x0, y0, x1, y1), None));
        bx = x1 + 9.0;
    }

    // Right column: About description panel
    let right = px(BOX_W - 36.0);
    let left = px(ABOUT_LEFT);
    let head = font(22.0, true);
    let mut top = px(140.0);
    for line in wrapped(&mut c, &view.about_heading, head, right - left) {
        let lh = c.text_size(&line, head).1;
        c.text_mid(left, top + lh / 2, &line, head, theme::TEXT, false, sh);
        top += lh + px(2.0);
    }
    top += px(8.0);
    c.shade((left as f32, top as f32, right as f32, top as f32 + hair), theme::PINK, theme::CYAN, 0.9, 0.9);
    top += px(14.0);
    let body = font(16.0, false);
    for paragraph in &view.about_lines {
        for line in wrapped(&mut c, paragraph, body, right - left) {
            let lh = c.text_size(&line, body).1;
            c.text_mid(left, top + lh / 2, &line, body, theme::LABEL, false, sh);
            top += lh + px(3.0);
        }
    }
    top += px(10.0);
    if let Some(live) = view.about_live {
        let (said, col) = if live {
            (tr("menu.look.applies_now"), theme::MINT)
        } else {
            (tr("menu.look.applies_next_start"), theme::AMBER)
        };
        let lh = c.text_size(said, body).1;
        c.text_mid(left, top + lh / 2, said, body, col, false, sh);
        top += lh + px(4.0);
    }
    if let Some(cur) = &view.about_current {
        let label = tr("menu.look.now");
        let space = if label.ends_with('\u{FF1A}') { "" } else { " " };
        let said = c.fitted(&format!("{label}{space}{cur}"), body, right - left).into_owned();
        let lh = c.text_size(&said, body).1;
        c.text_mid(left, top + lh / 2, &said, body, theme::CYAN, false, sh);
    }

    // Footer divider, note, build version
    let foot = font(14.0, false);
    c.shade((p(LIST_LEFT), p(652.0), p(BOX_W - LIST_LEFT), p(652.0) + hair), theme::BORDER, theme::BORDER, 1.0, 1.0);
    let build_w = c.text_mid(px(BOX_W - 36.0), px(674.0), &view.build_tag, foot, theme::LABEL, true, sh);
    let note_room = px(BOX_W - 36.0) - build_w - px(24.0) - px(LIST_LEFT);
    let note = c.fitted(&view.note, foot, note_room.max(40)).into_owned();
    let note_col = if view.note.to_ascii_uppercase().contains("ENTER") || view.note.to_ascii_uppercase().contains("SAVE") {
        theme::AMBER
    } else {
        theme::MUTED
    };
    c.text_mid(px(LIST_LEFT), px(674.0), &note, foot, note_col, false, sh);

    Some((c.pack_premul_rgba(), hits))
}
