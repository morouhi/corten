//! Text buffer: a rope, one or more cursors, and undo history.
//!
//! This module knows nothing about the UI. Every position is a char index
//! into the rope. Snapshots are cheap because ropes share their nodes.

use ropey::Rope;
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// One cursor. `anchor == head` means there is no selected text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
    /// Column to return to when moving vertically through shorter lines.
    pub goal: Option<usize>,
}

impl Sel {
    pub fn caret(pos: usize) -> Self {
        Self { anchor: pos, head: pos, goal: None }
    }
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// Consecutive edits of the same kind are merged into one undo step.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum EditKind {
    Type,
    Delete,
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

#[derive(Clone)]
struct Snapshot {
    rope: Rope,
    sels: Vec<Sel>,
    id: u64,
}

pub struct Buffer {
    pub rope: Rope,
    /// Sorted, never overlapping, never empty.
    pub sels: Vec<Sel>,
    /// Index in `sels` of the cursor added last; the view follows it.
    pub primary: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    id: u64,
    next_id: u64,
    saved_id: u64,
    last_edit: Option<(EditKind, Instant)>,
    pub tab_size: usize,
    pub use_tabs: bool,
    pub crlf: bool,
}

const UNDO_LIMIT: usize = 2000;
const MERGE_WINDOW: Duration = Duration::from_millis(900);

impl Buffer {
    pub fn new(text: &str, tab_size: usize) -> Self {
        let crlf = text.contains("\r\n");
        let rope = if crlf { Rope::from_str(&text.replace("\r\n", "\n")) } else { Rope::from_str(text) };
        let (use_tabs, detected) = detect_indent(&rope);
        Self {
            rope,
            sels: vec![Sel::caret(0)],
            primary: 0,
            undo: vec![],
            redo: vec![],
            id: 0,
            next_id: 1,
            saved_id: 0,
            last_edit: None,
            tab_size: detected.unwrap_or(tab_size),
            use_tabs,
            crlf,
        }
    }

    // ---- state -------------------------------------------------------------

    pub fn is_dirty(&self) -> bool {
        self.id != self.saved_id
    }
    pub fn mark_saved(&mut self) {
        self.saved_id = self.id;
        self.last_edit = None;
    }
    /// Marks the text as different from the file, for example after a line ending change.
    pub fn mark_changed(&mut self) {
        self.id = self.next_id;
        self.next_id += 1;
    }
    /// Changes whenever the text changes.
    pub fn version(&self) -> u64 {
        self.id
    }
    /// The text as it should be written to disk.
    pub fn to_disk(&self) -> String {
        let s = self.rope.to_string();
        if self.crlf { s.replace('\n', "\r\n") } else { s }
    }
    pub fn primary(&self) -> Sel {
        self.sels[self.primary.min(self.sels.len() - 1)]
    }
    pub fn slice(&self, r: Range<usize>) -> String {
        self.rope.slice(r).to_string()
    }
    pub fn selected_text(&self) -> String {
        self.slice(self.primary().range())
    }
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }
    pub fn line_of(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.rope.len_chars()))
    }
    /// Line and column, both starting from zero.
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let l = self.line_of(pos);
        (l, pos.min(self.rope.len_chars()) - self.rope.line_to_char(l))
    }
    /// Length of a line in chars, without its line break.
    pub fn line_len(&self, line: usize) -> usize {
        let l = self.rope.line(line);
        let n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' { n - 1 } else { n }
    }
    pub fn line_text(&self, line: usize) -> String {
        let s = self.rope.line_to_char(line);
        self.slice(s..s + self.line_len(line))
    }
    pub fn pos_at(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }
    fn char_at(&self, pos: usize) -> Option<char> {
        self.rope.get_char(pos)
    }
    fn char_before(&self, pos: usize) -> Option<char> {
        pos.checked_sub(1).and_then(|p| self.rope.get_char(p))
    }
    pub fn indent_unit(&self) -> String {
        if self.use_tabs { "\t".into() } else { " ".repeat(self.tab_size) }
    }
    fn line_indent(&self, line: usize) -> String {
        self.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    // ---- selections ----------------------------------------------------------

    pub fn set_sel(&mut self, sel: Sel) {
        self.set_sels(vec![sel], 0);
    }

    /// Replaces all cursors, then sorts them and merges the ones that touch.
    pub fn set_sels(&mut self, mut sels: Vec<Sel>, primary: usize) {
        let max = self.rope.len_chars();
        for s in &mut sels {
            s.anchor = s.anchor.min(max);
            s.head = s.head.min(max);
        }
        if sels.is_empty() {
            sels.push(Sel::caret(0));
        }
        let main = sels[primary.min(sels.len() - 1)];
        sels.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Sel> = Vec::with_capacity(sels.len());
        for s in sels {
            if let Some(last) = out.last_mut() {
                let overlap = s.start() < last.end()
                    || (s.start() == last.end() && (s.is_empty() || last.is_empty()));
                if overlap {
                    let (a, b) = (last.start().min(s.start()), last.end().max(s.end()));
                    let forward = last.head >= last.anchor && s.head >= s.anchor;
                    let goal = last.goal;
                    *last = if forward { Sel::new(a, b) } else { Sel::new(b, a) };
                    last.goal = goal;
                    continue;
                }
            }
            out.push(s);
        }
        self.primary = out
            .iter()
            .position(|s| s.start() <= main.start() && s.end() >= main.end())
            .unwrap_or(out.len() - 1);
        self.sels = out;
        // Moving the cursor ends the current undo step.
        self.last_edit = None;
    }

    pub fn select_all(&mut self) {
        self.set_sel(Sel::new(0, self.rope.len_chars()));
    }

    /// Back to a single cursor. Returns false if there was nothing to collapse.
    pub fn collapse(&mut self) -> bool {
        let p = self.primary();
        if self.sels.len() > 1 {
            self.set_sel(p);
            true
        } else if !p.is_empty() {
            self.set_sel(Sel::caret(p.head));
            true
        } else {
            false
        }
    }

    pub fn move_cursors(&mut self, m: Move, extend: bool) {
        let p = self.primary;
        let sels = self
            .sels
            .iter()
            .map(|s| {
                // Left and right first collapse a selection to its edge.
                if !extend && !s.is_empty() {
                    match m {
                        Move::Left => return Sel::caret(s.start()),
                        Move::Right => return Sel::caret(s.end()),
                        _ => {}
                    }
                }
                let (head, goal) = self.target(*s, m);
                Sel { anchor: if extend { s.anchor } else { head }, head, goal }
            })
            .collect();
        self.set_sels(sels, p);
    }

    fn target(&self, s: Sel, m: Move) -> (usize, Option<usize>) {
        let h = s.head;
        let len = self.rope.len_chars();
        match m {
            Move::Left => (self.prev_grapheme(h), None),
            Move::Right => (self.next_grapheme(h), None),
            Move::WordLeft => (self.word_left(h), None),
            Move::WordRight => (self.word_right(h), None),
            Move::LineStart => {
                let (l, c) = self.line_col(h);
                let first = self.line_indent(l).chars().count();
                let first = if first == self.line_len(l) { 0 } else { first };
                (self.pos_at(l, if c == first { 0 } else { first }), None)
            }
            Move::LineEnd => {
                let l = self.line_of(h);
                (self.pos_at(l, usize::MAX), None)
            }
            Move::DocStart => (0, None),
            Move::DocEnd => (len, None),
            Move::Up | Move::Down | Move::PageUp(_) | Move::PageDown(_) => {
                let (l, c) = self.line_col(h);
                let goal = s.goal.unwrap_or_else(|| self.visual_col(l, c));
                let last = self.line_count() - 1;
                let to = match m {
                    Move::Up if l == 0 => return (0, Some(goal)),
                    Move::Down if l == last => return (len, Some(goal)),
                    Move::Up => l - 1,
                    Move::Down => l + 1,
                    Move::PageUp(n) => l.saturating_sub(n),
                    Move::PageDown(n) => (l + n).min(last),
                    _ => unreachable!(),
                };
                (self.pos_at(to, self.col_from_visual(to, goal)), Some(goal))
            }
        }
    }

    /// Column counted in screen cells, where a tab fills up to `tab_size`.
    pub fn visual_col(&self, line: usize, col: usize) -> usize {
        let mut v = 0;
        for c in self.rope.line(line).chars().take(col) {
            v += if c == '\t' { self.tab_size - v % self.tab_size } else { 1 };
        }
        v
    }
    fn col_from_visual(&self, line: usize, goal: usize) -> usize {
        let mut v = 0;
        for (i, c) in self.rope.line(line).chars().take(self.line_len(line)).enumerate() {
            let w = if c == '\t' { self.tab_size - v % self.tab_size } else { 1 };
            if v + w > goal {
                return if goal - v > w / 2 { i + 1 } else { i };
            }
            v += w;
        }
        self.line_len(line)
    }

    fn prev_grapheme(&self, pos: usize) -> usize {
        if pos == 0 {
            return 0;
        }
        let (l, c) = self.line_col(pos);
        if c == 0 {
            return pos - 1;
        }
        // Long lines only need a small window.
        let from = pos - c.min(32);
        let text = self.slice(from..pos);
        let n = text.graphemes(true).next_back().map_or(1, |g| g.chars().count());
        debug_assert!(self.line_of(pos - n) == l);
        pos - n
    }
    fn next_grapheme(&self, pos: usize) -> usize {
        let len = self.rope.len_chars();
        if pos >= len {
            return len;
        }
        let (l, c) = self.line_col(pos);
        let rest = self.line_len(l).saturating_sub(c);
        if rest == 0 {
            return pos + 1;
        }
        let text = self.slice(pos..pos + rest.min(32));
        pos + text.graphemes(true).next().map_or(1, |g| g.chars().count())
    }
    fn word_left(&self, mut p: usize) -> usize {
        while let Some(c) = self.char_before(p) {
            if class(c) != Class::Space { break; }
            p -= 1;
            if c == '\n' && self.char_before(p) != Some('\n') { break; }
        }
        if let Some(k) = self.char_before(p).map(class).filter(|k| *k != Class::Space) {
            while self.char_before(p).map(class) == Some(k) { p -= 1; }
        }
        p
    }
    fn word_right(&self, mut p: usize) -> usize {
        let start = p;
        while let Some(c) = self.char_at(p) {
            if class(c) != Class::Space { break; }
            if c == '\n' && p > start { return p; }
            p += 1;
        }
        if let Some(k) = self.char_at(p).map(class).filter(|k| *k != Class::Space) {
            while self.char_at(p).map(class) == Some(k) { p += 1; }
        }
        p
    }

    /// The word, run of symbols or run of spaces around a position.
    pub fn word_at(&self, pos: usize) -> Range<usize> {
        let l = self.line_of(pos);
        let (ls, le) = (self.pos_at(l, 0), self.pos_at(l, usize::MAX));
        let right = (pos < le).then(|| self.char_at(pos).map(class)).flatten();
        let left = (pos > ls).then(|| self.char_before(pos).map(class)).flatten();
        let k = match (right, left) {
            (Some(Class::Word), _) | (_, Some(Class::Word)) => Class::Word,
            (Some(k), _) | (None, Some(k)) => k,
            _ => return pos..pos,
        };
        let (mut a, mut b) = (pos, pos);
        while a > ls && self.char_before(a).map(class) == Some(k) { a -= 1; }
        while b < le && self.char_at(b).map(class) == Some(k) { b += 1; }
        a..b
    }

    pub fn select_line(&mut self) {
        let p = self.primary;
        let sels = self
            .sels
            .iter()
            .map(|s| {
                let a = self.pos_at(self.line_of(s.start()), 0);
                let l = self.line_of(s.end());
                let b = if l + 1 < self.line_count() { self.pos_at(l + 1, 0) } else { self.rope.len_chars() };
                Sel::new(a, b)
            })
            .collect();
        self.set_sels(sels, p);
    }

    pub fn add_cursor(&mut self, sel: Sel) {
        let mut sels = self.sels.clone();
        // Clicking an existing cursor removes it.
        if sels.len() > 1 && sel.is_empty() {
            if let Some(i) = sels.iter().position(|s| s.is_empty() && s.head == sel.head) {
                sels.remove(i);
                let last = sels.len() - 1;
                return self.set_sels(sels, last);
            }
        }
        sels.push(sel);
        let last = sels.len() - 1;
        self.set_sels(sels, last);
    }

    pub fn add_cursor_vertical(&mut self, down: bool) {
        let edge = if down { *self.sels.last().unwrap() } else { self.sels[0] };
        let line = self.line_of(edge.head);
        if (down && line + 1 >= self.line_count()) || (!down && line == 0) {
            return;
        }
        let (head, goal) = self.target(edge, if down { Move::Down } else { Move::Up });
        self.add_cursor(Sel { anchor: head, head, goal });
    }

    /// Selects the word under the cursor, or adds the next match of the selection.
    pub fn select_next_occurrence(&mut self) {
        if self.sels.iter().any(|s| s.is_empty()) {
            let p = self.primary;
            let sels = self
                .sels
                .iter()
                .map(|s| {
                    if s.is_empty() { let w = self.word_at(s.head); Sel::new(w.start, w.end) } else { *s }
                })
                .collect();
            return self.set_sels(sels, p);
        }
        let needle = self.selected_text();
        let hits = self.find_literal(&needle);
        let from = self.primary().end();
        let taken: Vec<_> = self.sels.iter().map(|s| s.range()).collect();
        let next = hits
            .iter()
            .filter(|h| h.start >= from)
            .chain(hits.iter().filter(|h| h.start < from))
            .find(|h| !taken.contains(h));
        if let Some(h) = next {
            self.add_cursor(Sel::new(h.start, h.end));
        }
    }

    pub fn select_all_occurrences(&mut self) {
        if self.primary().is_empty() {
            let w = self.word_at(self.primary().head);
            self.set_sel(Sel::new(w.start, w.end));
        }
        let needle = self.selected_text();
        let at = self.primary().start();
        let hits = self.find_literal(&needle);
        if !hits.is_empty() {
            let p = hits.iter().position(|h| h.start == at).unwrap_or(0);
            self.set_sels(hits.iter().map(|h| Sel::new(h.start, h.end)).collect(), p);
        }
    }

    fn find_literal(&self, needle: &str) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return vec![];
        }
        let text = self.rope.to_string();
        let n = needle.chars().count();
        text.match_indices(needle)
            .map(|(b, _)| { let c = self.rope.byte_to_char(b); c..c + n })
            .collect()
    }

    /// Every match of a pattern, up to `limit`.
    pub fn find(&self, re: &regex::Regex, limit: usize) -> Vec<Range<usize>> {
        let text = self.rope.to_string();
        re.find_iter(&text)
            .filter(|m| !m.is_empty())
            .take(limit)
            .map(|m| self.rope.byte_to_char(m.start())..self.rope.byte_to_char(m.end()))
            .collect()
    }

    // ---- editing -------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        Snapshot { rope: self.rope.clone(), sels: self.sels.clone(), id: self.id }
    }

    /// Applies edits that are sorted and do not overlap. Cursors move with the
    /// text; callers that need them elsewhere set them afterwards.
    pub fn apply(&mut self, edits: Vec<(Range<usize>, String)>, kind: EditKind) {
        if edits.iter().all(|(r, s)| r.is_empty() && s.is_empty()) {
            return;
        }
        let now = Instant::now();
        let merge = kind != EditKind::Other
            && matches!(self.last_edit, Some((k, t)) if k == kind && now - t < MERGE_WINDOW)
            && self.id != self.saved_id;
        if !merge {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        for (r, s) in edits.iter().rev() {
            self.rope.remove(r.clone());
            self.rope.insert(r.start, s);
        }
        let map = |p: usize| map_pos(&edits, p);
        let sels = self
            .sels
            .iter()
            .map(|s| Sel::new(map(s.anchor), map(s.head)))
            .collect();
        let p = self.primary;
        self.set_sels(sels, p);
        self.mark_changed();
        self.last_edit = Some((kind, now));
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(self.snapshot());
        self.restore(s);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(self.snapshot());
        self.restore(s);
        true
    }
    fn restore(&mut self, s: Snapshot) {
        self.rope = s.rope;
        let last = s.sels.len() - 1;
        self.set_sels(s.sels, last);
        self.id = s.id;
    }

    /// Replaces the whole text, keeping the cursor near its place and undo working.
    pub fn reload(&mut self, text: &str) {
        let (l, c) = self.line_col(self.primary().head);
        self.crlf = text.contains("\r\n");
        let text = text.replace("\r\n", "\n");
        self.apply(vec![(0..self.rope.len_chars(), text)], EditKind::Other);
        self.set_sel(Sel::caret(self.pos_at(l, c)));
        self.mark_saved();
    }

    /// Replaces each selection with a string made for it.
    fn replace_sels(&mut self, kind: EditKind, f: impl Fn(usize, &Sel) -> String) {
        let edits = self.sels.iter().enumerate().map(|(i, s)| (s.range(), f(i, s))).collect();
        self.apply(edits, kind);
        self.carets_to_end();
    }
    fn carets_to_end(&mut self) {
        let keep = self.last_edit;
        let p = self.primary;
        self.set_sels(self.sels.iter().map(|s| Sel::caret(s.end())).collect(), p);
        self.last_edit = keep;
    }

    /// Inserts text as typed: closes brackets and quotes, types over closers.
    pub fn type_text(&mut self, text: &str) {
        let mut it = text.chars();
        if let (Some(c), None) = (it.next(), it.next()) {
            if let Some(close) = closer(c) {
                if self.sels.iter().all(|s| !s.is_empty()) {
                    // Wrap the selection and keep it selected.
                    let old = self.sels.clone();
                    let edits = old
                        .iter()
                        .flat_map(|s| [(s.start()..s.start(), c.to_string()), (s.end()..s.end(), close.to_string())])
                        .collect();
                    let p = self.primary;
                    self.apply(edits, EditKind::Other);
                    let sels = old
                        .iter()
                        .enumerate()
                        .map(|(i, s)| { let d = 2 * i + 1; Sel::new(s.anchor + d, s.head + d) })
                        .collect();
                    self.set_sels(sels, p);
                    return;
                }
            }
            let none_selected = self.sels.iter().all(|s| s.is_empty());
            if none_selected && is_closer(c) && self.sels.iter().all(|s| self.char_at(s.head) == Some(c)) {
                let keep = self.last_edit;
                self.move_cursors(Move::Right, false);
                self.last_edit = keep;
                return;
            }
            if let Some(close) = closer(c) {
                let ok = none_selected
                    && self.sels.iter().all(|s| {
                        let next_ok = self.char_at(s.head).is_none_or(|n| n.is_whitespace() || is_closer(n) || n == ';' || n == ',');
                        // An apostrophe after a letter is part of a word, not a quote.
                        let prev_ok = c != close || self.char_before(s.head).is_none_or(|p| class(p) != Class::Word && p != c);
                        next_ok && prev_ok
                    });
                if ok {
                    self.replace_sels(EditKind::Type, |_, _| format!("{c}{close}"));
                    let keep = self.last_edit;
                    let p = self.primary;
                    self.set_sels(self.sels.iter().map(|s| Sel::caret(s.head - 1)).collect(), p);
                    self.last_edit = keep;
                    return;
                }
            }
            // A closing brace on an otherwise blank line moves back one level.
            if none_selected && matches!(c, '}' | ']' | ')') {
                let edits: Vec<_> = self
                    .sels
                    .iter()
                    .map(|s| {
                        let (l, col) = self.line_col(s.head);
                        let blank = col > 0 && self.line_indent(l).chars().count() == self.line_len(l);
                        let back = if blank { self.outdent_width(l).min(col) } else { 0 };
                        (s.head - back..s.head, c.to_string())
                    })
                    .collect();
                self.apply(edits, EditKind::Type);
                self.carets_to_end();
                return;
            }
        }
        self.replace_sels(EditKind::Type, |_, _| text.to_string());
    }

    pub fn paste(&mut self, text: &str, whole_line: bool) {
        let text = text.replace("\r\n", "\n");
        if whole_line && self.sels.iter().all(|s| s.is_empty()) {
            // A line copied without a selection goes above the current line.
            let mut edits: Vec<(Range<usize>, String)> = vec![];
            for s in &self.sels {
                let at = self.pos_at(self.line_of(s.head), 0);
                if edits.last().is_none_or(|e| e.0.start != at) {
                    edits.push((at..at, text.clone()));
                }
            }
            return self.apply(edits, EditKind::Other);
        }
        let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
        if self.sels.len() > 1 && lines.len() == self.sels.len() {
            self.replace_sels(EditKind::Other, |i, _| lines[i].to_string());
        } else {
            self.replace_sels(EditKind::Other, |_, _| text.clone());
        }
    }

    /// Text for the clipboard, and whether it is a whole line copied without a selection.
    pub fn copy_text(&self) -> (String, bool) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let t = self.line_blocks().iter().map(|b| b.clone().map(|l| self.line_text(l) + "\n").collect::<String>()).collect();
            (t, true)
        } else {
            let parts: Vec<_> = self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.slice(s.range())).collect();
            (parts.join("\n"), false)
        }
    }

    pub fn delete_selection_or_line(&mut self) {
        if self.sels.iter().all(|s| s.is_empty()) {
            self.delete_lines();
        } else {
            self.replace_sels(EditKind::Other, |_, _| String::new());
        }
    }

    pub fn backspace(&mut self, m: Move) {
        let ranges = self.sels.iter().map(|s| {
            if !s.is_empty() { return s.range(); }
            let h = s.head;
            match m {
                Move::Left => {
                    let (l, col) = self.line_col(h);
                    let (prev, next) = (self.char_before(h), self.char_at(h));
                    if prev.is_some() && prev.and_then(closer) == next && next.is_some() {
                        return h - 1..h + 1;
                    }
                    let ind = self.line_indent(l);
                    if col > 0 && col <= ind.chars().count() && ind.chars().take(col).all(|c| c == ' ') {
                        let step = if col % self.tab_size == 0 { self.tab_size } else { col % self.tab_size };
                        return h - step..h;
                    }
                    self.prev_grapheme(h)..h
                }
                Move::LineStart => {
                    let a = self.pos_at(self.line_of(h), 0);
                    if a == h { h.saturating_sub(1)..h } else { a..h }
                }
                _ => self.target(*s, m).0..h,
            }
        }).collect();
        self.delete_ranges(ranges);
    }

    pub fn delete_forward(&mut self, m: Move) {
        let len = self.rope.len_chars();
        let ranges = self.sels.iter().map(|s| {
            if !s.is_empty() { return s.range(); }
            let t = self.target(*s, m).0;
            if t == s.head { s.head..(s.head + 1).min(len) } else { s.head..t }
        }).collect();
        self.delete_ranges(ranges);
    }

    fn delete_ranges(&mut self, ranges: Vec<Range<usize>>) {
        // Neighbouring cursors can ask for overlapping ranges.
        let mut end = 0;
        let edits = ranges
            .into_iter()
            .map(|r| {
                let a = r.start.max(end);
                let b = r.end.max(a);
                end = b;
                (a..b, String::new())
            })
            .collect();
        self.apply(edits, EditKind::Delete);
    }

    pub fn newline(&mut self, colon_indents: bool) {
        let unit = self.indent_unit();
        let mut back = vec![];
        let edits: Vec<_> = self
            .sels
            .iter()
            .map(|s| {
                let (l, col) = self.line_col(s.start());
                let indent: String = self.line_indent(l).chars().take(col).collect();
                let before = self.slice(self.pos_at(l, 0)..s.start());
                let prev = before.trim_end().chars().next_back();
                let opens = matches!(prev, Some('{' | '[' | '(')) || (colon_indents && prev == Some(':'));
                let between = opens && matches!((prev, self.char_at(s.end())), (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')')));
                let mut t = format!("\n{indent}");
                if opens { t += &unit; }
                if between { t += &format!("\n{indent}"); }
                back.push(if between { indent.chars().count() + 1 } else { 0 });
                (s.range(), t)
            })
            .collect();
        self.apply(edits, EditKind::Other);
        let p = self.primary;
        let sels = self.sels.iter().zip(&back).map(|(s, b)| Sel::caret(s.end() - b)).collect();
        self.set_sels(sels, p);
    }

    /// Runs of lines touched by the cursors, each run once.
    fn line_blocks(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        for s in &self.sels {
            let a = self.line_of(s.start());
            let mut b = self.line_of(s.end());
            // A selection that stops at the start of a line does not include it.
            if b > a && self.pos_at(b, 0) == s.end() { b -= 1; }
            match out.last_mut() {
                Some(r) if a <= r.end => r.end = r.end.max(b + 1),
                _ => out.push(a..b + 1),
            }
        }
        out
    }

    pub fn tab(&mut self) {
        let multi = self.sels.iter().any(|s| self.line_of(s.start()) != self.line_of(s.end()));
        if multi {
            self.indent_lines();
        } else if self.use_tabs {
            self.replace_sels(EditKind::Type, |_, _| "\t".into());
        } else {
            let widths: Vec<_> = self
                .sels
                .iter()
                .map(|s| { let (l, c) = self.line_col(s.start()); self.tab_size - self.visual_col(l, c) % self.tab_size })
                .collect();
            self.replace_sels(EditKind::Type, |i, _| " ".repeat(widths[i]));
        }
    }

    pub fn indent_lines(&mut self) {
        let unit = self.indent_unit();
        let edits: Vec<_> = self
            .line_blocks()
            .into_iter()
            .flatten()
            .filter(|l| self.line_len(*l) > 0)
            .map(|l| { let p = self.pos_at(l, 0); (p..p, unit.clone()) })
            .collect();
        let starts: Vec<_> = self.sels.iter().map(|s| s.start()).collect();
        let old = self.sels.clone();
        self.apply(edits, EditKind::Other);
        // Keep the start of a selection at the start of its line.
        let p = self.primary;
        let fixed = self.sels.iter().zip(old.iter().zip(&starts)).map(|(n, (o, st))| {
            let mut n = *n;
            if !o.is_empty() && self.line_col(n.start()).1 == unit.chars().count() && self.sels.len() == old.len() {
                let _ = st;
                let a = n.start() - unit.chars().count();
                if n.anchor < n.head { n.anchor = a } else { n.head = a }
            }
            n
        }).collect();
        self.set_sels(fixed, p);
    }

    fn outdent_width(&self, line: usize) -> usize {
        let ind = self.line_indent(line);
        if ind.starts_with('\t') { 1 } else { ind.chars().take_while(|c| *c == ' ').count().min(self.tab_size) }
    }

    pub fn outdent_lines(&mut self) {
        let edits = self
            .line_blocks()
            .into_iter()
            .flatten()
            .map(|l| { let p = self.pos_at(l, 0); (p..p + self.outdent_width(l), String::new()) })
            .collect();
        self.apply(edits, EditKind::Other);
    }

    pub fn toggle_comment(&mut self, open: &str, close: Option<&str>) {
        let lines: Vec<usize> = self.line_blocks().into_iter().flatten().filter(|l| !self.line_text(*l).trim().is_empty()).collect();
        if lines.is_empty() {
            return;
        }
        let commented = lines.iter().all(|l| {
            let t = self.line_text(*l);
            t.trim_start().starts_with(open) && close.is_none_or(|c| t.trim_end().ends_with(c))
        });
        let mut edits = vec![];
        let col = lines.iter().map(|l| self.line_indent(*l).chars().count()).min().unwrap_or(0);
        for l in lines {
            let t = self.line_text(l);
            let ind = self.line_indent(l).chars().count();
            let trimmed_end = t.trim_end().chars().count();
            if commented {
                let a = self.pos_at(l, ind);
                let rest: String = t.chars().skip(ind).collect();
                let n = open.chars().count() + usize::from(rest[open.len()..].starts_with(' '));
                edits.push((a..a + n, String::new()));
                if let Some(c) = close {
                    let e = self.pos_at(l, trimmed_end);
                    let mut n2 = c.chars().count();
                    let inner: String = t.trim_end().strip_suffix(c).unwrap_or("").into();
                    if inner.ends_with(' ') && e - n2 > a + n { n2 += 1; }
                    edits.push((e - n2..e, String::new()));
                }
            } else {
                let a = self.pos_at(l, col);
                edits.push((a..a, format!("{open} ")));
                if let Some(c) = close {
                    let e = self.pos_at(l, trimmed_end);
                    edits.push((e..e, format!(" {c}")));
                }
            }
        }
        self.apply(edits, EditKind::Other);
    }

    pub fn delete_lines(&mut self) {
        let last = self.line_count() - 1;
        let edits: Vec<_> = self
            .line_blocks()
            .into_iter()
            .map(|b| {
                if b.end <= last {
                    (self.pos_at(b.start, 0)..self.pos_at(b.end, 0), String::new())
                } else {
                    let a = if b.start == 0 { 0 } else { self.pos_at(b.start - 1, usize::MAX) };
                    (a..self.rope.len_chars(), String::new())
                }
            })
            .collect();
        self.apply(edits, EditKind::Other);
    }

    pub fn move_lines(&mut self, down: bool) {
        let blocks = self.line_blocks();
        let count = self.line_count();
        if (down && blocks.last().is_some_and(|b| b.end >= count)) || (!down && blocks[0].start == 0) {
            return;
        }
        let old = self.sels.clone();
        let mut edits = vec![];
        let mut shifts: Vec<(Range<usize>, isize)> = vec![];
        for b in &blocks {
            let block: Vec<_> = b.clone().map(|l| self.line_text(l)).collect();
            let other = if down { b.end } else { b.start - 1 };
            let moved = self.line_text(other);
            let (first, last) = if down { (b.start, other) } else { (other, b.end - 1) };
            let mut all = block;
            if down { all.insert(0, moved.clone()) } else { all.push(moved.clone()) }
            edits.push((self.pos_at(first, 0)..self.pos_at(last, usize::MAX), all.join("\n")));
            let d = moved.chars().count() as isize + 1;
            shifts.push((self.pos_at(b.start, 0)..self.pos_at(b.end - 1, usize::MAX) + 1, if down { d } else { -d }));
        }
        // Two blocks separated by one line would both use that line.
        if edits.windows(2).any(|w| w[1].0.start < w[0].0.end) {
            return;
        }
        let p = self.primary;
        self.apply(edits, EditKind::Other);
        let shift = |pos: usize| shifts.iter().find(|(r, _)| r.contains(&pos) || r.end == pos).map_or(pos, |(_, d)| (pos as isize + d) as usize);
        let sels = old.iter().map(|s| {
            let d = shift(s.start()) as isize - s.start() as isize;
            Sel::new((s.anchor as isize + d) as usize, (s.head as isize + d) as usize)
        }).collect();
        self.set_sels(sels, p);
    }

    pub fn copy_lines(&mut self, down: bool) {
        let old = self.sels.clone();
        let blocks = self.line_blocks();
        let mut edits = vec![];
        let mut added = 0;
        let mut shift = vec![];
        for b in &blocks {
            let t: Vec<_> = b.clone().map(|l| self.line_text(l)).collect();
            let t = t.join("\n") + "\n";
            let at = self.pos_at(b.start, 0);
            let n = t.chars().count();
            edits.push((at..at, t));
            shift.push((at, added + if down { n } else { 0 }));
            added += n;
        }
        let p = self.primary;
        self.apply(edits, EditKind::Other);
        let sels = old
            .iter()
            .map(|s| {
                let d = shift.iter().rev().find(|(a, _)| *a <= s.start()).map_or(0, |x| x.1);
                Sel::new(s.anchor + d, s.head + d)
            })
            .collect();
        self.set_sels(sels, p);
    }

    pub fn insert_line(&mut self, below: bool) {
        let mut edits = vec![];
        let mut back = vec![];
        for b in self.line_blocks() {
            let l = if below { b.end - 1 } else { b.start };
            let ind = self.line_indent(l);
            let at = self.pos_at(l, if below { usize::MAX } else { 0 });
            if below { edits.push((at..at, format!("\n{ind}"))) } else { edits.push((at..at, format!("{ind}\n"))) }
            back.push(usize::from(!below));
        }
        let mut delta = 0;
        let sels = edits
            .iter()
            .zip(back)
            .map(|((r, t), b)| { delta += t.chars().count(); Sel::caret(r.start + delta - b) })
            .collect();
        self.apply(edits, EditKind::Other);
        self.set_sels(sels, 0);
    }

    /// The bracket next to the cursor and the one it pairs with.
    pub fn matching_bracket(&self) -> Option<(usize, usize)> {
        let h = self.primary().head;
        let at = |p: usize| self.char_at(p).filter(|c| "()[]{}".contains(*c));
        let (pos, c) = at(h).map(|c| (h, c)).or_else(|| h.checked_sub(1).and_then(|p| at(p).map(|c| (p, c))))?;
        let (open, close, forward) = match c {
            '(' => ('(', ')', true), '[' => ('[', ']', true), '{' => ('{', '}', true),
            ')' => ('(', ')', false), ']' => ('[', ']', false), _ => ('{', '}', false),
        };
        const REACH: usize = 200_000;
        let mut depth = 0i32;
        if forward {
            for (i, x) in self.rope.chars_at(pos).take(REACH).enumerate() {
                if x == open { depth += 1 } else if x == close { depth -= 1 }
                if depth == 0 { return Some((pos, pos + i)); }
            }
        } else {
            let mut it = self.rope.chars_at(pos + 1);
            for i in 0..REACH {
                let x = it.prev()?;
                if x == close { depth += 1 } else if x == open { depth -= 1 }
                if depth == 0 { return Some((pos, pos - i)); }
            }
        }
        None
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Class { Space, Word, Punct }

fn class(c: char) -> Class {
    if c.is_whitespace() { Class::Space } else if c.is_alphanumeric() || c == '_' { Class::Word } else { Class::Punct }
}
fn closer(c: char) -> Option<char> {
    Some(match c { '(' => ')', '[' => ']', '{' => '}', '"' => '"', '\'' => '\'', '`' => '`', _ => return None })
}
fn is_closer(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '"' | '\'' | '`')
}

/// Where a position ends up after a set of edits.
fn map_pos(edits: &[(Range<usize>, String)], p: usize) -> usize {
    let mut delta = 0isize;
    for (r, s) in edits {
        if r.start > p { break; }
        let n = s.chars().count() as isize;
        if p >= r.end {
            delta += n - r.len() as isize;
        } else {
            return (r.start as isize + delta + n) as usize;
        }
    }
    (p as isize + delta) as usize
}

/// Looks at the first lines to see whether a file uses tabs or spaces.
fn detect_indent(rope: &Rope) -> (bool, Option<usize>) {
    let (mut tabs, mut spaces) = (0, 0);
    let mut steps = [0usize; 9];
    let mut prev = 0usize;
    for l in rope.lines().take(1000) {
        let mut n = 0usize;
        let mut it = l.chars();
        match it.next() {
            Some('\t') => { tabs += 1; continue; }
            Some(' ') => {
                n = 1;
                let mut end = None;
                for c in it { if c == ' ' { n += 1 } else { end = Some(c); break; } }
                // Skip blank lines and the body of block comments.
                if matches!(end, None | Some('\n') | Some('*')) { continue; }
                spaces += 1;
            }
            Some('\n') | None => continue,
            _ => {}
        }
        let d = n.abs_diff(prev);
        if (2..=8).contains(&d) { steps[d] += 1; }
        prev = n;
    }
    if tabs > spaces {
        return (true, None);
    }
    let best = [2usize, 4, 8, 3, 6].into_iter().max_by_key(|i| (steps[*i], std::cmp::Reverse(*i)));
    (false, best.filter(|b| steps[*b] > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` marks a cursor, `<` and `>` mark the anchor and head of a selection.
    fn buf(s: &str) -> Buffer {
        let (mut text, mut sels, mut anchor, mut n) = (String::new(), vec![], None, 0);
        for c in s.chars() {
            match c {
                '|' => sels.push(Sel::caret(n)),
                '<' => anchor = Some(n),
                '>' => sels.push(Sel::new(anchor.take().unwrap(), n)),
                _ => { text.push(c); n += 1; }
            }
        }
        let mut b = Buffer::new(&text, 4);
        b.tab_size = 4;
        b.use_tabs = false;
        b.set_sels(sels, 0);
        b
    }
    fn show(b: &Buffer) -> String {
        let mut marks: Vec<(usize, char)> = vec![];
        for s in &b.sels {
            if s.is_empty() { marks.push((s.head, '|')) } else { marks.push((s.anchor, '<')); marks.push((s.head, '>')) }
        }
        marks.sort_by_key(|m| m.0);
        let mut out: Vec<char> = b.rope.chars().collect();
        for (p, c) in marks.into_iter().rev() { out.insert(p, c); }
        out.into_iter().collect()
    }
    macro_rules! check {
        ($start:expr, $f:expr, $end:expr) => {{
            let mut b = buf($start);
            #[allow(clippy::redundant_closure_call)]
            ($f)(&mut b);
            assert_eq!(show(&b), $end);
            // Every edit can be undone completely.
            while b.undo() {}
            assert_eq!(b.rope.to_string(), buf($start).rope.to_string());
        }};
    }

    #[test]
    fn typing() {
        check!("a|b", |b: &mut Buffer| b.type_text("x"), "ax|b");
        check!("a|b|", |b: &mut Buffer| b.type_text("x"), "ax|bx|");
        check!("|", |b: &mut Buffer| b.type_text("("), "(|)");
        check!("(|)", |b: &mut Buffer| b.type_text(")"), "()|");
        check!("don|", |b: &mut Buffer| b.type_text("'"), "don'|");
        check!("a <bc> d", |b: &mut Buffer| b.type_text("\""), "a \"<bc>\" d");
        check!("<ab> <cd>", |b: &mut Buffer| b.type_text("("), "(<ab>) (<cd>)");
        check!("{\n    |", |b: &mut Buffer| b.type_text("}"), "{\n}|");
    }

    #[test]
    fn newlines() {
        check!("    a|", |b: &mut Buffer| b.newline(false), "    a\n    |");
        check!("fn a() {|}", |b: &mut Buffer| b.newline(false), "fn a() {\n    |\n}");
        check!("if x:|", |b: &mut Buffer| b.newline(true), "if x:\n    |");
        check!("a|\nb|", |b: &mut Buffer| b.newline(false), "a\n|\nb\n|");
        check!("  a|", |b: &mut Buffer| b.insert_line(true), "  a\n  |");
        check!("x\n  a|", |b: &mut Buffer| b.insert_line(false), "x\n  |\n  a");
    }

    #[test]
    fn deleting() {
        check!("ab|c", |b: &mut Buffer| b.backspace(Move::Left), "a|c");
        check!("(|)", |b: &mut Buffer| b.backspace(Move::Left), "|");
        check!("        |x", |b: &mut Buffer| b.backspace(Move::Left), "    |x");
        check!("foo bar|", |b: &mut Buffer| b.backspace(Move::WordLeft), "foo |");
        check!("|", |b: &mut Buffer| b.backspace(Move::Left), "|");
        check!("a|\nb", |b: &mut Buffer| b.delete_forward(Move::Right), "a|b");
        check!("a|", |b: &mut Buffer| b.delete_forward(Move::Right), "a|");
        check!("e\u{301}|", |b: &mut Buffer| b.backspace(Move::Left), "|");
        check!("a\nb|\nc", |b: &mut Buffer| b.delete_lines(), "a\n|c");
        check!("a\nb|", |b: &mut Buffer| b.delete_lines(), "a|");
        check!("a|", |b: &mut Buffer| b.delete_lines(), "|");
    }

    #[test]
    fn lines() {
        check!("a\nb|\nc", |b: &mut Buffer| b.move_lines(false), "b|\na\nc");
        check!("a\nb|\nc", |b: &mut Buffer| b.move_lines(true), "a\nc\nb|");
        check!("a|\nb", |b: &mut Buffer| b.move_lines(false), "a|\nb");
        check!("ab\nc|", |b: &mut Buffer| b.move_lines(false), "c|\nab");
        check!("a|\nb", |b: &mut Buffer| b.copy_lines(true), "a\na|\nb");
        check!("a|\nb", |b: &mut Buffer| b.copy_lines(false), "a|\na\nb");
        check!("a\n|b", |b: &mut Buffer| b.outdent_lines(), "a\n|b");
        check!("    a|", |b: &mut Buffer| b.outdent_lines(), "a|");
        check!("<a\nb>", |b: &mut Buffer| b.tab(), "<    a\n    b>");
        check!("a|", |b: &mut Buffer| b.tab(), "a   |");
    }

    #[test]
    fn comments() {
        check!("  a|\n    b", |b: &mut Buffer| b.toggle_comment("//", None), "  // a|\n    b");
        check!("<  a\n    b>", |b: &mut Buffer| b.toggle_comment("//", None), "<  // a\n  //   b>");
        check!("  // a|", |b: &mut Buffer| b.toggle_comment("//", None), "  a|");
        check!("|//a", |b: &mut Buffer| b.toggle_comment("//", None), "|a");
        let mut b = buf("<p>|");
        b = { b.set_sel(Sel::caret(0)); b };
        b.toggle_comment("<!--", Some("-->"));
        assert_eq!(b.rope.to_string(), "<!-- p -->");
        b.toggle_comment("<!--", Some("-->"));
        assert_eq!(b.rope.to_string(), "p");
    }

    #[test]
    fn movement() {
        check!("foo bar|", |b: &mut Buffer| b.move_cursors(Move::WordLeft, false), "foo |bar");
        check!("|foo bar", |b: &mut Buffer| b.move_cursors(Move::WordRight, false), "foo| bar");
        check!("  a|b", |b: &mut Buffer| b.move_cursors(Move::LineStart, false), "  |ab");
        check!("  |ab", |b: &mut Buffer| b.move_cursors(Move::LineStart, false), "|  ab");
        check!("abcd|\nx\nabcd", |b: &mut Buffer| { b.move_cursors(Move::Down, false); b.move_cursors(Move::Down, false) }, "abcd\nx\nabcd|");
        check!("a|bc", |b: &mut Buffer| b.move_cursors(Move::Right, true), "a<b>c");
        check!("<abc>", |b: &mut Buffer| b.move_cursors(Move::Left, false), "|abc");
    }

    #[test]
    fn many_cursors() {
        check!("fo|o x foo foo", |b: &mut Buffer| { b.select_next_occurrence(); b.select_next_occurrence() }, "<foo> x <foo> foo");
        check!("fo|o foo", |b: &mut Buffer| { b.select_all_occurrences(); b.type_text("z") }, "z| z|");
        check!("ab|\nab", |b: &mut Buffer| b.add_cursor_vertical(true), "ab|\nab|");
        check!("|\n|", |b: &mut Buffer| b.paste("1\n2", false), "1|\n2|");
        check!("a|b|c", |b: &mut Buffer| b.backspace(Move::WordLeft), "|c");
    }

    #[test]
    fn clipboard_and_undo() {
        assert_eq!(buf("ab|\nc").copy_text(), ("ab\n".into(), true));
        check!("a\nb|", |b: &mut Buffer| b.paste("x\n", true), "a\nx\nb|");
        let mut b = buf("|");
        for c in ["a", "b", "c"] { b.type_text(c); }
        assert!(b.is_dirty());
        b.undo();
        assert_eq!(b.rope.to_string(), "", "fast typing is one undo step");
        assert!(!b.is_dirty(), "undoing to the saved text clears the unsaved mark");
        b.redo();
        assert_eq!(b.rope.to_string(), "abc");
    }

    #[test]
    fn brackets() {
        assert_eq!(buf("|(a(b))").matching_bracket(), Some((0, 5)));
        assert_eq!(buf("(a(b))|").matching_bracket(), Some((5, 0)));
        assert_eq!(buf("|(a").matching_bracket(), None);
    }

    #[test]
    fn line_endings_and_indent() {
        let b = Buffer::new("a\r\nb\r\n", 4);
        assert_eq!(b.rope.to_string(), "a\nb\n");
        assert_eq!(b.to_disk(), "a\r\nb\r\n");
        assert_eq!(Buffer::new("a:\n  b:\n    c\n", 4).tab_size, 2);
        assert!(Buffer::new("a\n\tb\n", 4).use_tabs);
    }
}
