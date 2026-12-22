//! An open file and the widget that shows it.

use crate::buffer::{Buffer, Move, Sel};
use crate::commands::Cmd;
use crate::highlight::Highlights;
use crate::lang::{self, Lang};
use crate::theme::Theme;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Event, FontId, Galley, Id, Key, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use egui::text::{CCursor, LayoutJob, TextFormat};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const MAC: bool = cfg!(target_os = "macos");
/// Longer lines are cut on screen, never in the file.
const MAX_COLS: usize = 10_000;
const MINIMAP_WIDTH: f32 = 96.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    Added,
    Modified,
    /// Lines are missing just above this one.
    Deleted,
}

pub struct Doc {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub buf: Buffer,
    pub hl: Highlights,
    pub lang: &'static Lang,
    /// Shown in italics and replaced by the next file that is opened.
    pub preview: bool,
    /// Time of the file when it was last read or written.
    pub mtime: Option<SystemTime>,
    pub untitled: usize,
    pub view: View,
    /// Version of the file in the last commit.
    pub head: Option<String>,
    pub changes: Vec<(usize, Change)>,
    changes_for: Option<u64>,
}

#[derive(Default)]
pub struct View {
    pub scroll: egui::Vec2,
    /// Scroll to the cursor on the next frame; `true` centres it.
    pub reveal: Option<bool>,
    pub find: Vec<Range<usize>>,
    pub find_current: Option<usize>,
    drag: Drag,
    origin: Range<usize>,
    clicks: u32,
    last_click: Option<(f64, Pos2)>,
    active_at: f64,
    max_width: f32,
    preedit: String,
    /// Last text copied as a whole line.
    line_clip: Option<String>,
    minimap: Option<(MinimapKey, Arc<Mesh>)>,
}

type MinimapKey = (u64, usize, [i32; 4], bool, usize);

#[derive(Default, PartialEq, Clone, Copy)]
enum Drag {
    #[default]
    None,
    Text,
    ScrollY,
    ScrollX,
    Minimap,
}

pub struct Options<'a> {
    pub theme: &'a Theme,
    pub font_size: f32,
    pub minimap: bool,
    pub focused_window: bool,
}

impl Doc {
    pub fn new(id: u64, path: Option<PathBuf>, text: &str, theme: Arc<Theme>, tab_size: usize) -> Self {
        let buf = Buffer::new(text, tab_size);
        let hl = Highlights::new(path.as_deref(), &buf.rope, theme);
        let mtime = path.as_deref().and_then(modified);
        Self {
            id,
            lang: lang::of(path.as_deref()),
            path,
            buf,
            hl,
            preview: false,
            mtime,
            untitled: 0,
            view: View::default(),
            head: None,
            changes: vec![],
            changes_for: None,
        }
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => format!("Untitled-{}", self.untitled),
        }
    }

    /// Call after the path or the theme changes.
    pub fn refresh_syntax(&mut self, theme: Arc<Theme>) {
        self.lang = lang::of(self.path.as_deref());
        self.hl = Highlights::new(self.path.as_deref(), &self.buf.rope, theme);
        self.view.minimap = None;
    }

    pub fn set_head(&mut self, head: Option<String>) {
        self.head = head;
        self.changes_for = None;
    }

    /// Compares the text with the last commit for the marks beside the line numbers.
    fn update_changes(&mut self) {
        if self.changes_for == Some(self.buf.version()) {
            return;
        }
        self.changes_for = Some(self.buf.version());
        self.changes.clear();
        let Some(head) = &self.head else { return };
        if self.buf.line_count() > 20_000 || head.len() > 2_000_000 {
            return;
        }
        let now = self.buf.rope.to_string();
        let head = head.replace("\r\n", "\n");
        let diff = similar::TextDiff::configure().timeout(Duration::from_millis(40)).diff_lines(&head, &now);
        for op in diff.ops() {
            let new = op.new_range();
            match op.tag() {
                similar::DiffTag::Equal => {}
                similar::DiffTag::Insert => self.changes.extend(new.map(|l| (l, Change::Added))),
                similar::DiffTag::Replace => self.changes.extend(new.map(|l| (l, Change::Modified))),
                similar::DiffTag::Delete => self.changes.push((new.start, Change::Deleted)),
            }
        }
    }

    pub fn goto(&mut self, line: usize, col: usize) {
        let p = self.buf.pos_at(line, col);
        self.buf.set_sel(Sel::caret(p));
        self.view.reveal = Some(true);
    }

    pub fn select(&mut self, r: Range<usize>) {
        self.buf.set_sel(Sel::new(r.start, r.end));
        self.view.reveal = Some(true);
    }

    /// Runs a text command. Returns false if it is not one.
    pub fn run(&mut self, cmd: Cmd) -> bool {
        let b = &mut self.buf;
        match cmd {
            Cmd::Undo => { b.undo(); }
            Cmd::Redo => { b.redo(); }
            Cmd::SelectAll => { b.select_all(); return true; }
            Cmd::SelectLine => b.select_line(),
            Cmd::NextOccurrence => b.select_next_occurrence(),
            Cmd::AllOccurrences => b.select_all_occurrences(),
            Cmd::CursorAbove => b.add_cursor_vertical(false),
            Cmd::CursorBelow => b.add_cursor_vertical(true),
            Cmd::Comment => {
                if let Some((open, close)) = self.lang.comment { b.toggle_comment(open, close); }
            }
            Cmd::DeleteLine => b.delete_lines(),
            Cmd::MoveUp => b.move_lines(false),
            Cmd::MoveDown => b.move_lines(true),
            Cmd::CopyUp => b.copy_lines(false),
            Cmd::CopyDown => b.copy_lines(true),
            Cmd::LineBelow => b.insert_line(true),
            Cmd::LineAbove => b.insert_line(false),
            Cmd::Indent => b.indent_lines(),
            Cmd::Outdent => b.outdent_lines(),
            Cmd::JumpBracket => {
                if let Some((_, to)) = b.matching_bracket() { b.set_sel(Sel::caret(to)); }
            }
            _ => return false,
        }
        self.view.reveal = Some(false);
        true
    }
}

pub fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

pub fn editor_id() -> Id {
    Id::unique("text-editor")
}

/// A line ready to paint. Tabs are drawn as spaces up to the next tab stop.
struct Line {
    galley: Arc<Galley>,
    /// Screen column of each character, only for lines that have tabs.
    cols: Option<Vec<usize>>,
}

impl Line {
    fn x(&self, col: usize) -> f32 {
        let c = self.cols.as_ref().map_or(col, |m| m[col.min(m.len() - 1)]);
        self.galley.pos_from_cursor(CCursor::new(c)).min.x
    }
    fn col(&self, x: f32) -> usize {
        let c = self.galley.cursor_from_pos(vec2(x.max(0.0), 1.0)).index.0;
        match &self.cols {
            None => c,
            Some(m) => {
                let i = m.partition_point(|v| *v < c);
                if i > 0 && i < m.len() && c - m[i - 1] < m[i] - c { i - 1 } else { i.min(m.len() - 1) }
            }
        }
    }
}

fn layout(painter: &egui::Painter, doc: &Doc, line: usize, font: &FontId, theme: &Theme) -> Line {
    let mut text = doc.buf.line_text(line);
    if text.len() > MAX_COLS {
        if let Some((i, _)) = text.char_indices().nth(MAX_COLS) { text.truncate(i); }
    }
    let format = |c| TextFormat { font_id: font.clone(), color: c, ..Default::default() };
    let mut job = LayoutJob { break_on_newline: false, ..Default::default() };
    job.wrap.max_width = f32::INFINITY;
    let mut cols = text.contains('\t').then(|| Vec::with_capacity(text.len() + 1));
    let mut at = 0;
    let mut v = 0;
    let mut push = |part: &str, color: Color32, job: &mut LayoutJob| {
        if let Some(cols) = &mut cols {
            let mut out = String::with_capacity(part.len());
            for c in part.chars() {
                cols.push(v);
                let n = if c == '\t' { doc.buf.tab_size - v % doc.buf.tab_size } else { 1 };
                if c == '\t' { out.extend(std::iter::repeat_n(' ', n)) } else { out.push(c) }
                v += n;
            }
            job.append(&out, 0.0, format(color));
        } else {
            job.append(part, 0.0, format(color));
        }
    };
    if let Some(spans) = doc.hl.spans(line) {
        for (n, color) in spans.iter() {
            let end = (at + *n as usize).min(text.len());
            // Colours can be a frame behind the text.
            if end <= at || !text.is_char_boundary(end) { break; }
            push(&text[at..end], *color, &mut job);
            at = end;
        }
    }
    if at < text.len() {
        push(&text[at..], theme.text, &mut job);
    }
    if let Some(c) = &mut cols { c.push(v); }
    Line { galley: painter.layout_job(job), cols }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, o: &Options) -> egui::Response {
    let t = o.theme;
    let rect = ui.available_rect_before_wrap();
    let id = editor_id();
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let font = FontId::monospace(o.font_size);
    let row_h = (o.font_size * 1.5).round();
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));

    // Layout: marks and line numbers, text, minimap, scroll bar.
    let digits = doc.buf.line_count().to_string().len().max(3) as f32;
    let gutter = (digits * char_w + 38.0).round();
    let show_map = o.minimap && rect.width() > 420.0;
    let bar_w = 14.0;
    let map_w = if show_map { MINIMAP_WIDTH } else { 0.0 };
    let text_rect = Rect::from_min_max(pos2(rect.left() + gutter, rect.top()), pos2(rect.right() - map_w - bar_w, rect.bottom()));
    let map_rect = Rect::from_min_max(pos2(text_rect.right(), rect.top()), pos2(text_rect.right() + map_w, rect.bottom()));
    let bar_rect = Rect::from_min_max(pos2(rect.right() - bar_w, rect.top()), rect.max);

    let focused = ui.memory(|m| m.has_focus(id));
    let before = (doc.buf.version(), doc.buf.primary());
    let now = ui.input(|i| i.time);
    if focused {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        let page = ((rect.height() / row_h) as usize).saturating_sub(1).max(1);
        keyboard(ui, doc, page, id);
    }

    let max_y = |doc: &Doc| (doc.buf.line_count() - 1) as f32 * row_h;
    let max_x = |doc: &Doc| (doc.view.max_width + 60.0 - text_rect.width()).max(0.0);

    // Mouse wheel.
    if resp.contains_pointer() {
        let d = ui.input(|i| i.smooth_scroll_delta());
        doc.view.scroll -= d;
    }
    doc.view.scroll.y = doc.view.scroll.y.clamp(0.0, max_y(doc));
    doc.view.scroll.x = doc.view.scroll.x.clamp(0.0, max_x(doc));

    mouse(ui, doc, &resp, &painter, &font, t, row_h, text_rect, map_rect, bar_rect, now);

    if (doc.buf.version(), doc.buf.primary()) != before {
        doc.view.active_at = now;
        if doc.view.reveal.is_none() && doc.view.drag == Drag::None {
            doc.view.reveal = Some(false);
        }
    }

    // Colours for what is visible come first, the rest is filled in over the next frames.
    doc.hl.sync(&doc.buf.rope);
    if let Some(center) = doc.view.reveal.take() {
        let line = doc.buf.line_of(doc.buf.primary().head);
        let y = line as f32 * row_h;
        let h = rect.height();
        let s = &mut doc.view.scroll.y;
        if center {
            if y < *s + row_h * 2.0 || y + row_h * 3.0 > *s + h { *s = y - h / 2.0 + row_h / 2.0; }
        } else if y < *s {
            *s = y;
        } else if y + row_h * 1.5 > *s + h {
            *s = y + row_h * 1.5 - h;
        }
        let l = layout(&painter, doc, line, &font, t);
        let x = l.x(doc.buf.line_col(doc.buf.primary().head).1);
        doc.view.max_width = doc.view.max_width.max(l.galley.size().x);
        let s = &mut doc.view.scroll.x;
        if x < *s + char_w * 2.0 { *s = (x - char_w * 6.0).max(0.0); }
        if x > *s + text_rect.width() - char_w * 4.0 { *s = x - text_rect.width() + char_w * 8.0; }
        doc.view.scroll.y = doc.view.scroll.y.clamp(0.0, max_y(doc));
    }
    let scroll = doc.view.scroll;
    let first = (scroll.y / row_h) as usize;
    let last = (((scroll.y + rect.height()) / row_h).ceil() as usize).min(doc.buf.line_count());
    let map_top = map_first(doc, rect, scroll.y / row_h) as usize;
    let map_end = if show_map { map_top + (rect.height() / 2.0) as usize + 2 } else { last };
    let more = doc.hl.show(first, last, Duration::from_millis(12)) | doc.hl.show(map_top.min(first), map_end.max(last), Duration::from_millis(4));
    if more {
        ui.request_repaint();
    }
    doc.update_changes();

    // ---- painting --------------------------------------------------------------
    painter.rect_filled(rect, 0.0, t.editor);
    let text_paint = painter.with_clip_rect(text_rect.expand2(vec2(2.0, 0.0)).intersect(rect));
    let line_y = |l: usize| rect.top() + l as f32 * row_h - scroll.y;
    let x0 = text_rect.left() - scroll.x;
    let lines: Vec<Line> = (first..last).map(|l| layout(&painter, doc, l, &font, t)).collect();
    let widest = lines.iter().map(|l| l.galley.size().x).fold(0.0, f32::max);
    doc.view.max_width = doc.view.max_width.max(widest);

    let main = doc.buf.primary();
    let (cur_line, _) = doc.buf.line_col(main.head);
    if focused && main.is_empty() && (first..last).contains(&cur_line) {
        let r = Rect::from_min_size(pos2(text_rect.left(), line_y(cur_line)), vec2(text_rect.width(), row_h));
        text_paint.rect_stroke(r.expand2(vec2(3.0, 0.0)), 0.0, Stroke::new(2.0, t.line_border), StrokeKind::Inside);
    }

    // Boxes behind text for a range of characters.
    let range_rects = |doc: &Doc, r: &Range<usize>, newline: bool| -> Vec<Rect> {
        let (a, b) = (doc.buf.line_of(r.start), doc.buf.line_of(r.end));
        (a.max(first)..(b + 1).min(last))
            .map(|l| {
                let ln = &lines[l - first];
                let s = if l == a { ln.x(r.start - doc.buf.pos_at(l, 0)) } else { 0.0 };
                let e = if l == b { ln.x(r.end - doc.buf.pos_at(l, 0)) } else { ln.galley.size().x + if newline { char_w * 0.6 } else { 0.0 } };
                Rect::from_min_max(pos2(x0 + s, line_y(l)), pos2(x0 + e.max(s), line_y(l) + row_h))
            })
            .collect()
    };

    let visible = doc.buf.pos_at(first, 0)..doc.buf.pos_at(last.saturating_sub(1), usize::MAX);
    // Other places with the selected word.
    if !main.is_empty() && doc.buf.sels.len() == 1 && main.range().len() < 100 && doc.view.find.is_empty() {
        let word = doc.buf.word_at(main.start());
        if word == main.range() {
            let needle = doc.buf.selected_text();
            if needle.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                let text = doc.buf.slice(visible.clone());
                let n = needle.chars().count();
                let mut chars = 0;
                let mut byte = 0;
                for (b, _) in text.match_indices(&needle) {
                    chars += text[byte..b].chars().count();
                    byte = b;
                    let r = visible.start + chars..visible.start + chars + n;
                    if doc.buf.word_at(r.start) == r && r != main.range() {
                        for q in range_rects(doc, &r, false) { text_paint.rect_filled(q, 2.0, t.same_word); }
                    }
                }
            }
        }
    }
    for s in doc.buf.sels.iter().filter(|s| !s.is_empty() && s.start() <= visible.end && s.end() >= visible.start) {
        let c = if focused { t.selection } else { t.selection.gamma_multiply(0.6) };
        for r in range_rects(doc, &s.range(), true) { text_paint.rect_filled(r, 2.0, c); }
    }
    let from = doc.view.find.partition_point(|r| r.end < visible.start);
    for (i, r) in doc.view.find.iter().enumerate().skip(from).take_while(|(_, r)| r.start <= visible.end) {
        if r.end > doc.buf.rope.len_chars() { break; }
        let c = if doc.view.find_current == Some(i) { t.find_current } else { t.find };
        for q in range_rects(doc, r, false) { text_paint.rect_filled(q, 2.0, c); }
    }

    // Indent guides.
    let cells = |l: usize| -> Option<usize> {
        let s = doc.buf.line_text(l);
        let n = s.chars().take_while(|c| c.is_whitespace()).count();
        (n < s.chars().count()).then(|| doc.buf.visual_col(l, n))
    };
    let tab = doc.buf.tab_size;
    let active = cells(cur_line).map(|c| c.saturating_sub(1) / tab);
    let mut above = (0..first).rev().take(200).find_map(cells).unwrap_or(0);
    let own: Vec<Option<usize>> = (first..last).map(cells).collect();
    for (i, c) in own.iter().enumerate() {
        // Blank lines continue the guides of the lines around them.
        let depth = c.unwrap_or_else(|| {
            let below = own[i..].iter().flatten().next().copied().unwrap_or(0);
            above.min(below)
        });
        if let Some(c) = c { above = *c; }
        for g in (0..depth).step_by(tab) {
            let x = (x0 + g as f32 * char_w).round() + 0.5;
            let near = active == Some(g / tab) && (first + i).abs_diff(cur_line) < 400;
            text_paint.vline(x, line_y(first + i)..=line_y(first + i) + row_h, Stroke::new(1.0, if near { t.guide_active } else { t.guide }));
        }
    }

    if focused && main.is_empty() {
        if let Some((a, b)) = doc.buf.matching_bracket() {
            for p in [a, b] {
                for r in range_rects(doc, &(p..p + 1), false) {
                    text_paint.rect_stroke(r.shrink2(vec2(0.0, 1.0)), 0.0, Stroke::new(1.0, t.bracket), StrokeKind::Inside);
                }
            }
        }
    }

    for (i, l) in lines.iter().enumerate() {
        let y = line_y(first + i) + (row_h - l.galley.size().y) / 2.0;
        text_paint.galley(pos2(x0, y), l.galley.clone(), t.text);
    }

    // Cursors.
    let since = now - doc.view.active_at;
    let on = (since / 0.53) as i64 % 2 == 0;
    let mut ime_rect = None;
    for s in doc.buf.sels.iter() {
        let (l, c) = doc.buf.line_col(s.head);
        if !(first..last).contains(&l) { continue; }
        let x = x0 + lines[l - first].x(c);
        let r = Rect::from_min_size(pos2(x.round() - 1.0, line_y(l)), vec2(2.0, row_h));
        if s.head == main.head {
            ime_rect = Some(r);
            if !doc.view.preedit.is_empty() {
                // Text still being composed, for example an accent waiting for its letter.
                let g = painter.layout_no_wrap(doc.view.preedit.clone(), font.clone(), t.text);
                let b = Rect::from_min_size(pos2(x, line_y(l)), vec2(g.size().x, row_h));
                text_paint.rect_filled(b, 0.0, t.input);
                text_paint.hline(b.x_range(), b.bottom() - 2.0, Stroke::new(1.0, t.text));
                text_paint.galley(pos2(x, line_y(l) + (row_h - g.size().y) / 2.0), g, t.text);
            }
        }
        if focused && on && o.focused_window { text_paint.rect_filled(r, 0.0, t.cursor); }
    }
    if focused && o.focused_window {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(0.53 - since % 0.53));
        if ui.memory(|m| m.owns_ime_events(id)) {
            let cursor_rect = ime_rect.unwrap_or(Rect::from_min_size(text_rect.min, vec2(1.0, row_h)));
            ui.ctx().output_mut(|out| {
                out.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: text_rect,
                    cursor_rect,
                    should_interrupt_composition: false,
                });
            });
        }
    }

    // Line numbers and change marks.
    let sel_lines: Vec<usize> = doc.buf.sels.iter().map(|s| doc.buf.line_of(s.head)).collect();
    for l in first..last {
        let c = if sel_lines.contains(&l) { t.line_no_active } else { t.line_no };
        painter.text(pos2(text_rect.left() - 22.0, line_y(l) + row_h / 2.0), egui::Align2::RIGHT_CENTER, l + 1, font.clone(), c);
    }
    for (l, c) in doc.changes.iter().filter(|(l, _)| (first..last).contains(l)) {
        let x = text_rect.left() - 13.0;
        match c {
            Change::Deleted => {
                let y = line_y(*l);
                painter.add(Shape::convex_polygon(vec![pos2(x, y - 4.0), pos2(x + 5.0, y), pos2(x, y + 4.0)], t.deleted, Stroke::NONE));
            }
            _ => {
                let col = if *c == Change::Added { t.added } else { t.accent };
                painter.rect_filled(Rect::from_min_size(pos2(x, line_y(*l)), vec2(3.0, row_h)), 0.0, col);
            }
        }
    }

    if show_map {
        minimap(ui, &painter, doc, t, map_rect, scroll.y / row_h, rect.height() / row_h, &resp);
    }
    if scroll.y > 0.0 {
        // A soft shadow under the tabs once the text has moved.
        for i in 0..4 {
            painter.hline(rect.x_range(), rect.top() + i as f32 + 0.5, Stroke::new(1.0, Color32::from_black_alpha((if t.dark { 60 } else { 18 }) / (i + 1))));
        }
    }

    // Scroll bars, with marks for cursors, matches and changes.
    painter.vline(bar_rect.left() + 0.5, bar_rect.y_range(), Stroke::new(1.0, t.border));
    let total = doc.buf.line_count().max(1) as f32;
    let mark = |l: usize, x: f32, w: f32, c: Color32| {
        let y = bar_rect.top() + l as f32 / total * bar_rect.height();
        painter.rect_filled(Rect::from_min_size(pos2(bar_rect.left() + x, y), vec2(w, 3.0)), 0.0, c);
    };
    for (l, c) in doc.changes.iter().take(3000) {
        mark(*l, 1.0, 3.0, match c { Change::Added => t.added, Change::Modified => t.accent, Change::Deleted => t.deleted });
    }
    for r in doc.view.find.iter().take(2000) { mark(doc.buf.line_of(r.start), 5.0, 5.0, t.find_current); }
    if let Some(h) = v_handle(doc, bar_rect, row_h) {
        let hot = doc.view.drag == Drag::ScrollY || (resp.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| bar_rect.contains(p)));
        if hot || resp.contains_pointer() {
            painter.rect_filled(h, 0.0, if hot { t.scroll } else { t.scroll.gamma_multiply(0.7) });
        }
    }
    mark(cur_line, 0.0, bar_w, t.line_no.gamma_multiply(0.8));
    if let Some(h) = h_handle(doc, text_rect) {
        if resp.contains_pointer() || doc.view.drag == Drag::ScrollX { painter.rect_filled(h, 0.0, t.scroll); }
    }
    resp
}

fn v_handle(doc: &Doc, bar: Rect, row_h: f32) -> Option<Rect> {
    let content = (doc.buf.line_count() - 1) as f32 * row_h + bar.height();
    if content <= bar.height() + 1.0 { return None; }
    let h = (bar.height() * bar.height() / content).max(24.0);
    let y = bar.top() + doc.view.scroll.y / (content - bar.height()) * (bar.height() - h);
    Some(Rect::from_min_size(pos2(bar.left() + 1.0, y), vec2(bar.width() - 1.0, h)))
}
fn h_handle(doc: &Doc, text: Rect) -> Option<Rect> {
    let content = doc.view.max_width + 60.0;
    if content <= text.width() { return None; }
    let w = (text.width() * text.width() / content).max(24.0);
    let x = text.left() + doc.view.scroll.x / (content - text.width()) * (text.width() - w);
    Some(Rect::from_min_size(pos2(x, text.bottom() - 11.0), vec2(w, 11.0)))
}

/// First line shown in the minimap, which scrolls more slowly than the text.
fn map_first(doc: &Doc, map: Rect, top: f32) -> f32 {
    let fit = map.height() / 2.0;
    let total = doc.buf.line_count() as f32;
    if total <= fit { 0.0 } else { (top / (total - 1.0).max(1.0) * (total - fit)).max(0.0) }
}

#[allow(clippy::too_many_arguments)]
fn minimap(ui: &Ui, painter: &egui::Painter, doc: &mut Doc, t: &Theme, rect: Rect, top: f32, rows: f32, resp: &egui::Response) {
    let first = map_first(doc, rect, top);
    let start = first as usize;
    let count = (rect.height() / 2.0) as usize + 2;
    // Colours arrive over several frames, so count the ones that are ready.
    let ready = (start..(start + count).min(doc.buf.line_count())).filter(|l| doc.hl.spans(*l).is_some()).count();
    let key: MinimapKey = (doc.buf.version(), start, [rect.left() as i32, rect.top() as i32, rect.right() as i32, rect.bottom() as i32], t.dark, ready);
    if doc.view.minimap.as_ref().is_none_or(|m| m.0 != key) {
        let mut mesh = Mesh::default();
        let max = (rect.width() - 8.0) as usize;
        for (i, l) in (start..(start + count).min(doc.buf.line_count())).enumerate() {
            let y = rect.top() + i as f32 * 2.0;
            let line = doc.buf.rope.line(l);
            let spans = doc.hl.spans(l);
            let mut spans = spans.map(|s| s.iter()).into_iter().flatten();
            let (mut left, mut color) = spans.next().map_or((usize::MAX, t.text), |s| (s.0 as usize, s.1));
            let mut x = 0;
            let mut run: Option<(usize, Color32)> = None;
            let mut put = |a: usize, b: usize, c: Color32| {
                let r = Rect::from_min_max(pos2(rect.left() + 6.0 + a as f32, y), pos2(rect.left() + 6.0 + b as f32, y + 1.4));
                mesh.add_colored_rect(r, c.gamma_multiply(0.55));
            };
            for c in line.chars() {
                if x >= max || c == '\n' { break; }
                let gap = c.is_whitespace();
                if let Some((a, col)) = run { if gap || col != color { put(a, x, col); run = None; } }
                if !gap && run.is_none() { run = Some((x, color)); }
                x += if c == '\t' { doc.buf.tab_size - x % doc.buf.tab_size } else { 1 };
                left = left.saturating_sub(c.len_utf8());
                if left == 0 { if let Some(s) = spans.next() { left = s.0 as usize; color = s.1; } else { left = usize::MAX; color = t.text; } }
            }
            if let Some((a, col)) = run { put(a, x.min(max), col); }
        }
        doc.view.minimap = Some((key, Arc::new(mesh)));
    }
    let clip = painter.with_clip_rect(rect);
    if let Some((_, m)) = &doc.view.minimap { clip.add(Shape::Mesh(m.clone())); }
    let y = rect.top() + (top - start as f32) * 2.0;
    let slider = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), rows * 2.0));
    let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p)) && resp.contains_pointer();
    if over || doc.view.drag == Drag::Minimap {
        clip.rect_filled(slider, 0.0, t.scroll.gamma_multiply(if doc.view.drag == Drag::Minimap { 0.7 } else { 0.45 }));
    }
}

#[allow(clippy::too_many_arguments)]
fn mouse(ui: &Ui, doc: &mut Doc, resp: &egui::Response, painter: &egui::Painter, font: &FontId, t: &Theme, row_h: f32, text: Rect, map: Rect, bar: Rect, now: f64) {
    let hover = ui.input(|i| i.pointer.hover_pos());
    let h_bar = h_handle(doc, text).map(|h| Rect::from_min_max(pos2(text.left(), h.top()), pos2(text.right(), h.bottom())));
    if let Some(p) = hover.filter(|_| resp.hovered()) {
        if text.contains(p) && !h_bar.is_some_and(|h| h.contains(p)) { ui.ctx().set_cursor_icon(CursorIcon::Text); }
    }
    let pos_of = |doc: &Doc, p: Pos2| {
        let l = (((p.y - text.top() + doc.view.scroll.y) / row_h).max(0.0) as usize).min(doc.buf.line_count() - 1);
        doc.buf.pos_at(l, layout(painter, doc, l, font, t).col(p.x - text.left() + doc.view.scroll.x))
    };
    let (pressed, down, mods, pointer) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers, i.pointer.interact_pos()));

    if pressed && resp.is_pointer_button_down_on() {
        let p = pointer.unwrap_or_default();
        resp.request_focus();
        if bar.contains(p) {
            doc.view.drag = Drag::ScrollY;
        } else if map.contains(p) {
            doc.view.drag = Drag::Minimap;
        } else if h_bar.is_some_and(|h| h.contains(p)) {
            doc.view.drag = Drag::ScrollX;
        } else {
            doc.view.drag = Drag::Text;
            let again = doc.view.last_click.is_some_and(|(at, q)| now - at < 0.4 && q.distance(p) < 5.0);
            doc.view.clicks = if again { doc.view.clicks % 3 + 1 } else { 1 };
            doc.view.last_click = Some((now, p));
            let at = pos_of(doc, p);
            // Line numbers select whole lines.
            if p.x < text.left() - 4.0 { doc.view.clicks = 3; }
            let r = unit(doc, at, doc.view.clicks);
            doc.view.origin = r.clone();
            if mods.shift && doc.view.clicks == 1 {
                let a = doc.buf.primary().anchor;
                doc.view.origin = a..a;
                doc.buf.set_sel(Sel::new(a, at));
            } else if mods.alt {
                doc.buf.add_cursor(Sel::new(r.start, r.end));
            } else {
                doc.buf.set_sel(Sel::new(r.start, r.end));
            }
        }
        doc.view.active_at = now;
    }
    // Middle click pastes the selection on Linux.
    let middle = ui.input(|i| i.events.iter().find_map(|e| match e {
        Event::MiddleClickPaste { pos, text } => Some((*pos, text.clone())),
        _ => None,
    }));
    if let Some((p, s)) = middle.filter(|(p, _)| text.contains(*p) && resp.contains_pointer()) {
        let at = pos_of(doc, p);
        doc.buf.set_sel(Sel::caret(at));
        doc.buf.paste(&s, false);
    }
    if !down {
        doc.view.drag = Drag::None;
        return;
    }
    let Some(p) = pointer else { return };
    match doc.view.drag {
        Drag::None => {}
        Drag::Text => {
            // Dragging past an edge scrolls.
            let over = if p.y < text.top() { p.y - text.top() } else { (p.y - text.bottom()).max(0.0) };
            let over_x = if p.x < text.left() { p.x - text.left() } else { (p.x - text.right()).max(0.0) };
            if resp.dragged() && (over != 0.0 || (over_x > 0.0 || (over_x < 0.0 && doc.view.scroll.x > 0.0))) {
                doc.view.scroll.y = (doc.view.scroll.y + over * 0.25).clamp(0.0, (doc.buf.line_count() - 1) as f32 * row_h);
                doc.view.scroll.x = (doc.view.scroll.x + over_x * 0.25).clamp(0.0, (doc.view.max_width + 60.0 - text.width()).max(0.0));
                ui.request_repaint();
            }
            if resp.dragged() && !mods.alt {
                let at = pos_of(doc, p);
                let r = unit(doc, at, doc.view.clicks);
                let o = doc.view.origin.clone();
                let sel = if at < o.start { Sel::new(o.end, r.start) } else { Sel::new(o.start, r.end.max(o.end)) };
                if sel.range() != doc.buf.primary().range() || sel.head != doc.buf.primary().head { doc.buf.set_sel(sel); }
            }
        }
        Drag::ScrollY => {
            if let Some(h) = v_handle(doc, bar, row_h) {
                let f = (p.y - bar.top() - h.height() / 2.0) / (bar.height() - h.height()).max(1.0);
                doc.view.scroll.y = f.clamp(0.0, 1.0) * (doc.buf.line_count() - 1) as f32 * row_h;
            }
        }
        Drag::ScrollX => {
            if let Some(h) = h_handle(doc, text) {
                let f = (p.x - text.left() - h.width() / 2.0) / (text.width() - h.width()).max(1.0);
                doc.view.scroll.x = f.clamp(0.0, 1.0) * (doc.view.max_width + 60.0 - text.width()).max(0.0);
            }
        }
        Drag::Minimap => {
            let rows = text.height() / row_h;
            let total = doc.buf.line_count() as f32;
            let fit = map.height() / 2.0;
            let line = if total <= fit { (p.y - map.top()) / 2.0 } else { (p.y - map.top()) / map.height() * total };
            doc.view.scroll.y = ((line - rows / 2.0) * row_h).clamp(0.0, (total - 1.0) * row_h);
        }
    }
}

/// What one, two or three clicks select.
fn unit(doc: &Doc, at: usize, clicks: u32) -> Range<usize> {
    match clicks {
        2 => doc.buf.word_at(at),
        3 => {
            let l = doc.buf.line_of(at);
            let end = if l + 1 < doc.buf.line_count() { doc.buf.pos_at(l + 1, 0) } else { doc.buf.rope.len_chars() };
            doc.buf.pos_at(l, 0)..end
        }
        _ => at..at,
    }
}

fn keyboard(ui: &Ui, doc: &mut Doc, page: usize, id: Id) {
    let events = ui.input(|i| i.events.clone());
    let owns_ime = ui.memory(|m| m.owns_ime_events(id));
    for ev in events {
        match ev {
            Event::Text(s) if !s.is_empty() && s != "\n" && s != "\r" => doc.buf.type_text(&s),
            Event::Copy | Event::Cut => {
                let (s, line) = doc.buf.copy_text();
                doc.view.line_clip = line.then(|| s.clone());
                ui.ctx().copy_text(s);
                if ev == Event::Cut { doc.buf.delete_selection_or_line(); }
            }
            Event::Paste(s) => {
                let line = doc.view.line_clip.as_ref() == Some(&s.replace("\r\n", "\n"));
                doc.buf.paste(&s, line);
            }
            Event::Ime(e) if owns_ime => match e {
                egui::ImeEvent::Preedit { text, .. } => doc.view.preedit = text,
                egui::ImeEvent::Commit(s) => {
                    doc.view.preedit.clear();
                    if !s.is_empty() && s != "\n" && s != "\r" { doc.buf.type_text(&s); }
                }
                egui::ImeEvent::DeleteSurrounding { before_chars, .. } => {
                    for _ in 0..before_chars { doc.buf.backspace(Move::Left); }
                }
                #[allow(deprecated)]
                _ => {}
            },
            Event::Key { key, pressed: true, modifiers: m, .. } => key_press(doc, key, m, page),
            _ => {}
        }
    }
}

fn key_press(doc: &mut Doc, key: Key, m: egui::Modifiers, page: usize) {
    if !doc.view.preedit.is_empty() {
        return;
    }
    let word = if MAC { m.alt } else { m.ctrl };
    let line = MAC && m.mac_cmd;
    let b = &mut doc.buf;
    let go = match key {
        Key::ArrowLeft => Some(if line { Move::LineStart } else if word { Move::WordLeft } else { Move::Left }),
        Key::ArrowRight => Some(if line { Move::LineEnd } else if word { Move::WordRight } else { Move::Right }),
        Key::ArrowUp => Some(if line { Move::DocStart } else { Move::Up }),
        Key::ArrowDown => Some(if line { Move::DocEnd } else { Move::Down }),
        Key::Home => Some(if m.command { Move::DocStart } else { Move::LineStart }),
        Key::End => Some(if m.command { Move::DocEnd } else { Move::LineEnd }),
        Key::PageUp => Some(Move::PageUp(page)),
        Key::PageDown => Some(Move::PageDown(page)),
        // The usual macOS text shortcuts.
        Key::A if MAC && m.ctrl => Some(Move::LineStart),
        Key::E if MAC && m.ctrl => Some(Move::LineEnd),
        _ => None,
    };
    if let Some(go) = go {
        return b.move_cursors(go, m.shift);
    }
    match key {
        Key::Backspace => b.backspace(if line { Move::LineStart } else if word { Move::WordLeft } else { Move::Left }),
        Key::Delete => b.delete_forward(if line { Move::LineEnd } else if word { Move::WordRight } else { Move::Right }),
        Key::K if MAC && m.ctrl => b.delete_forward(Move::LineEnd),
        Key::Enter if !m.command => b.newline(doc.lang.colon),
        Key::Tab if !m.ctrl && !m.command => if m.shift { b.outdent_lines() } else { b.tab() },
        Key::Escape => { b.collapse(); }
        _ => {}
    }
}
