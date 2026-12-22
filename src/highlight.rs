//! Syntax highlighting that keeps up with typing in large files.
//!
//! Lines are parsed in order within a time budget for each frame. After an edit
//! only the changed lines are parsed again, up to the point where the parser is
//! back in the state it had before.

use crate::theme::Theme;
use eframe::egui::Color32;
use ropey::Rope;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use syntect::highlighting::{HighlightIterator, HighlightState, Highlighter};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

pub static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Coloured runs of a line: length in bytes and colour.
pub type Spans = Arc<[(u32, Color32)]>;

type State = (ParseState, HighlightState);

const SAVE_EVERY: usize = 16;
const MAX_LINE: usize = 5_000;

pub struct Highlights {
    syntax: Option<&'static SyntaxReference>,
    theme: Arc<Theme>,
    rope: Rope,
    spans: Vec<Option<Spans>>,
    /// Parser state at the start of some lines.
    states: Vec<Option<Box<State>>>,
    /// Lines before this one are up to date.
    valid: usize,
    /// Where text has changed since the last full pass.
    dirty_end: usize,
    /// Lines up to here were up to date before the change.
    old_valid: usize,
    current: Option<Box<State>>,
    /// The grammar leaves most names plain, so colour them by their shape.
    guess: bool,
}

pub fn syntax_for(path: Option<&Path>, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = &*SYNTAXES;
    if let Some(p) = path {
        let name = p.file_name()?.to_string_lossy();
        let key = crate::lang::key(p);
        // Close relatives for types without a grammar of their own.
        let alias = match key.as_str() {
            "jsx" | "mjs" | "cjs" => "js",
            "mts" | "cts" => "ts",
            "jsonc" | "webmanifest" => "json",
            "mdx" => "md",
            "zsh" | "zshrc" | "bashrc" => "sh",
            "plist" => "xml",
            "conf" | "cfg" | "editorconfig" => "ini",
            k => k,
        };
        if let Some(s) = set.find_syntax_by_extension(&name).or_else(|| set.find_syntax_by_extension(alias)) {
            return Some(s);
        }
    }
    set.find_syntax_by_first_line(first_line)
}

impl Highlights {
    pub fn new(path: Option<&Path>, rope: &Rope, theme: Arc<Theme>) -> Self {
        let first = rope.line(0).to_string();
        let n = rope.len_lines();
        let syntax = syntax_for(path, &first);
        const PLAIN: &[&str] = &["Rust", "Java", "Kotlin", "Swift", "C#", "C++", "C", "Go", "Dart", "Python", "Scala"];
        Self {
            guess: syntax.is_some_and(|s| PLAIN.contains(&s.name.as_str())),
            syntax,
            theme,
            rope: rope.clone(),
            spans: vec![None; n],
            states: vec![None; n],
            valid: 0,
            dirty_end: 0,
            old_valid: 0,
            current: None,
        }
    }

    pub fn spans(&self, line: usize) -> Option<&Spans> {
        self.spans.get(line).and_then(|s| s.as_ref())
    }

    /// Notes what changed between the text seen last time and `rope`.
    pub fn sync(&mut self, rope: &Rope) {
        if self.syntax.is_none() || self.rope.is_instance(rope) {
            return;
        }
        let Some((start, old_end, new_end)) = changed_lines(&self.rope, rope) else {
            self.rope = rope.clone();
            return;
        };
        let new = new_end - start;
        self.spans.splice(start..old_end, std::iter::repeat_n(None, new));
        self.states.splice(start..old_end, std::iter::repeat_with(|| None).take(new));
        let shift = |l: usize| if l >= old_end { l + new_end - old_end } else { l.min(start) };
        // An earlier change that is still being parsed keeps its lines marked as dirty.
        let pending = self.old_valid > self.valid;
        self.dirty_end = if pending { shift(self.dirty_end.max(self.valid)).max(new_end) } else { new_end };
        self.old_valid = shift(self.valid.max(self.old_valid));
        self.rope = rope.clone();
        if start < self.valid {
            // Go back to the last line whose starting state is known.
            let mut at = start;
            while at > 0 && self.states.get(at).is_none_or(|s| s.is_none()) {
                at -= 1;
            }
            self.valid = at;
            self.current = self.states.get(at).cloned().flatten();
        }
    }

    /// Parses more lines, down to `until`. Returns true if there is work left.
    pub fn advance(&mut self, until: usize, budget: Duration) -> bool {
        let Some(syntax) = self.syntax else { return false };
        let until = until.min(self.spans.len());
        if self.valid >= until {
            return false;
        }
        let theme = self.theme.clone();
        let hl = Highlighter::new(&theme.syntax);
        let start = Instant::now();
        let mut state = match self.current.take() {
            Some(s) if self.valid > 0 => *s,
            _ => (ParseState::new(syntax), HighlightState::new(&hl, ScopeStack::new())),
        };
        while self.valid < until {
            let i = self.valid;
            if i >= self.dirty_end && i < self.old_valid {
                if let Some(old) = &self.states[i] {
                    if **old == state {
                        // From here on, nothing has changed.
                        self.valid = self.old_valid;
                        self.old_valid = 0;
                        self.dirty_end = 0;
                        let mut at = self.valid.min(self.spans.len().saturating_sub(1));
                        while self.states[at].is_none() && at > 0 { at -= 1; }
                        self.valid = self.valid.min(self.spans.len());
                        if self.valid < self.spans.len() {
                            self.valid = at;
                            self.current = self.states[at].clone();
                        }
                        return self.valid < until;
                    }
                }
            }
            if i.is_multiple_of(SAVE_EVERY) || self.states[i].is_some() {
                self.states[i] = Some(Box::new(state.clone()));
            }
            let line = self.rope.line(i);
            self.spans[i] = if line.len_bytes() > MAX_LINE {
                None
            } else {
                let text = line.to_string();
                match state.0.parse_line(&text, &SYNTAXES) {
                    Ok(ops) => {
                        let spans: Vec<_> = HighlightIterator::new(&mut state.1, &ops, &text, &hl)
                            .map(|(s, t)| (t.len() as u32, Color32::from_rgb(s.foreground.r, s.foreground.g, s.foreground.b)))
                            .filter(|(n, _)| *n > 0)
                            .collect();
                        Some(if self.guess { name_colours(&text, spans, &self.theme) } else { spans }.into())
                    }
                    Err(_) => None,
                }
            };
            self.valid += 1;
            if start.elapsed() > budget {
                break;
            }
        }
        self.current = Some(Box::new(state));
        self.valid < until
    }

    /// Colours the lines from `first` to `last`. Far below the part that is
    /// already parsed it starts a little above `first` instead of catching up,
    /// which is nearly always right and keeps jumps in huge files instant.
    pub fn show(&mut self, first: usize, last: usize, budget: Duration) -> bool {
        const NEAR: usize = 5_000;
        let last = last.min(self.spans.len());
        if last < self.valid + NEAR {
            return self.advance(last, budget);
        }
        let Some(syntax) = self.syntax else { return false };
        if (first..last).all(|l| self.spans[l].is_some() || self.rope.line(l).len_bytes() > MAX_LINE) {
            return false;
        }
        let (rope, theme) = (self.rope.clone(), self.theme.clone());
        let mut part = Self { syntax: Some(syntax), theme, rope: rope.clone(), spans: vec![], states: vec![], valid: 0, dirty_end: 0, old_valid: 0, current: None, guess: self.guess };
        let from = first.saturating_sub(60);
        let text = rope.slice(rope.line_to_char(from)..rope.line_to_char(last));
        part.rope = Rope::from(text);
        part.spans = vec![None; part.rope.len_lines()];
        part.states = vec![None; part.rope.len_lines()];
        part.advance(last - from, Duration::from_millis(60));
        for l in first..last {
            if self.spans[l].is_none() { self.spans[l] = part.spans[l - from].take(); }
        }
        false
    }

    #[cfg(test)]
    fn line_total(&self) -> usize {
        self.spans.len()
    }
}

/// Colours names the grammar left plain: `Type`, `CONSTANT` and `call(`.
fn name_colours(text: &str, spans: Vec<(u32, Color32)>, theme: &Theme) -> Vec<(u32, Color32)> {
    let mut out: Vec<(u32, Color32)> = Vec::with_capacity(spans.len());
    let mut at = 0;
    for (n, color) in spans {
        let end = at + n as usize;
        if color != theme.text || !text.is_char_boundary(at) || !text.is_char_boundary(end) {
            out.push((n, color));
            at = end;
            continue;
        }
        let part = &text[at..end];
        let mut done = 0;
        let mut it = part.char_indices().peekable();
        while let Some((a, c)) = it.next() {
            if !(c.is_alphabetic() || c == '_') { continue; }
            let mut b = a + c.len_utf8();
            while let Some((i, _)) = it.next_if(|(_, c)| c.is_alphanumeric() || *c == '_') { b = i + part[i..].chars().next().map_or(0, char::len_utf8); }
            let word = &part[a..b];
            let kind = if c.is_uppercase() {
                Some(if word.len() > 1 && !word.contains(|c: char| c.is_lowercase()) { theme.names[1] } else { theme.names[0] })
            } else if text[at + b..].starts_with('(') {
                Some(theme.names[2])
            } else {
                None
            };
            if let Some(k) = kind {
                if a > done { out.push(((a - done) as u32, color)); }
                out.push(((b - a) as u32, k));
                done = b;
            }
        }
        if done < part.len() { out.push(((part.len() - done) as u32, color)); }
        at = end;
    }
    out
}

/// The lines that differ: start, end in the old text, end in the new text.
/// Unchanged parts are skipped quickly because both ropes share them in memory.
fn changed_lines(old: &Rope, new: &Rope) -> Option<(usize, usize, usize)> {
    let (la, lb) = (old.len_bytes(), new.len_bytes());
    let mut pre = 0;
    {
        let (mut a, mut b) = (old.chunks().map(str::as_bytes), new.chunks().map(str::as_bytes));
        let (mut x, mut y) = (a.next(), b.next());
        while let (Some(p), Some(q)) = (x, y) {
            let same = p.as_ptr() == q.as_ptr() && p.len() == q.len();
            let n = if same { p.len() } else { p.iter().zip(q).take_while(|(i, j)| i == j).count() };
            pre += n;
            if n < p.len().min(q.len()) { break; }
            x = if n == p.len() { a.next() } else { Some(&p[n..]) };
            y = if n == q.len() { b.next() } else { Some(&q[n..]) };
        }
    }
    if pre == la && pre == lb {
        return None;
    }
    let max_suf = la.min(lb) - pre;
    let mut suf = 0;
    {
        let (mut a, _, _, _) = old.chunks_at_byte(la);
        let (mut b, _, _, _) = new.chunks_at_byte(lb);
        // The iterators start at the last chunk; step past it to walk back from the end.
        while a.next().is_some() {}
        while b.next().is_some() {}
        let (mut x, mut y) = (a.prev().map(str::as_bytes), b.prev().map(str::as_bytes));
        while let (Some(p), Some(q)) = (x, y) {
            if suf >= max_suf { break; }
            let same = p.as_ptr() == q.as_ptr() && p.len() == q.len();
            let n = if same { p.len() } else { p.iter().rev().zip(q.iter().rev()).take_while(|(i, j)| i == j).count() };
            suf += n;
            if n < p.len().min(q.len()) { break; }
            x = if n == p.len() { a.prev().map(str::as_bytes) } else { Some(&p[..p.len() - n]) };
            y = if n == q.len() { b.prev().map(str::as_bytes) } else { Some(&q[..q.len() - n]) };
        }
    }
    let suf = suf.min(max_suf);
    let start = new.byte_to_line(pre);
    let (old_last, new_last) = (old.byte_to_line(la - suf), new.byte_to_line(lb - suf));
    Some((start, old_last + 1, new_last + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colours(h: &Highlights) -> Vec<Option<Vec<(u32, Color32)>>> {
        h.spans.iter().map(|s| s.as_ref().map(|s| s.to_vec())).collect()
    }
    fn fresh(rope: &Rope, t: &Arc<Theme>) -> Highlights {
        let mut h = Highlights::new(Some(Path::new("a.rs")), rope, t.clone());
        while h.advance(usize::MAX, Duration::from_secs(5)) {}
        h
    }

    #[test]
    fn languages_have_grammars() {
        println!("{} grammars", SYNTAXES.syntaxes().len());
        for f in ["a.rs", "a.ts", "a.tsx", "a.jsx", "a.php", "a.dart", "a.py", "a.toml", "a.vue", "a.kt", "a.swift", "Dockerfile", "a.css", "a.json", "a.yml", ".env", ".gitignore", "a.go"] {
            assert!(syntax_for(Some(Path::new(f)), "").is_some(), "{f}");
        }
    }

    #[test]
    fn colours_names_by_shape() {
        let t = Theme::named("dark");
        let rope = Rope::from_str("let é: String = Planet::orbit(MAX_é, x);\n");
        let h = fresh(&rope, &t);
        let text = rope.to_string();
        let mut at = 0;
        let mut found = vec![];
        for (n, c) in h.spans(0).unwrap().iter() {
            let end = at + *n as usize;
            found.push((text[at..end].to_string(), *c));
            at = end;
        }
        assert_eq!(at, text.len(), "spans cover the whole line");
        for (w, c) in [("String", t.names[0]), ("Planet", t.names[0]), ("orbit", t.names[2])] {
            assert!(found.contains(&(w.into(), c)), "{w}: {found:?}");
        }
    }

    /// Typing at the top and jumping to the end of a very large file must stay quick.
    #[test]
    fn large_files_stay_fast() {
        let t = Theme::named("dark");
        let mut rope = Rope::from_str(&"    let value = call(1, \"text\"); // note\n".repeat(200_000));
        let mut h = Highlights::new(Some(Path::new("a.rs")), &rope, t);
        let start = Instant::now();
        h.show(199_000, 199_060, Duration::from_millis(12));
        assert!(h.spans(199_010).is_some());
        for i in 0..50 {
            rope.insert(rope.line_to_char(100) + i, "x");
            h.sync(&rope);
            h.show(80, 140, Duration::from_millis(12));
        }
        assert!(h.spans(100).is_some());
        println!("took {:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    }

    #[test]
    fn finds_changed_lines() {
        let a = Rope::from_str("one\ntwo\nthree\nfour\n");
        let mut b = a.clone();
        b.insert(5, "X");
        assert_eq!(changed_lines(&a, &b), Some((1, 2, 2)));
        let mut c = a.clone();
        c.insert(4, "new\n");
        let (s, o, n) = changed_lines(&a, &c).unwrap();
        assert_eq!(n as isize - o as isize, 1);
        assert!(s <= 1);
        assert_eq!(changed_lines(&a, &a.clone()), None);
    }

    /// Edits must give the same colours as starting again from nothing.
    #[test]
    fn edits_match_a_full_pass() {
        let t = Theme::named("dark");
        let mut rope = Rope::from_str(&"fn main() {\n    let s = \"text\"; // note\n    /* block */ call(1, 'é');\n}\n".repeat(120));
        let mut h = fresh(&rope, &t);
        let mut seed = 7u64;
        let mut rnd = |n: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as usize % n };
        let bits = ["/*", "*/", "\"", "\n", "let x = 1;\n", "é", "// c\n", "}"];
        for step in 0..400 {
            let at = rnd(rope.len_chars());
            if step % 3 == 0 {
                rope.remove(at..(at + rnd(60)).min(rope.len_chars()));
            } else {
                rope.insert(at, bits[rnd(bits.len())]);
            }
            h.sync(&rope);
            assert_eq!(h.line_total(), rope.len_lines());
            // Sometimes another edit arrives before parsing has finished.
            if step % 4 == 0 { h.advance(rnd(rope.len_lines()), Duration::from_secs(5)); continue; }
            while h.advance(usize::MAX, Duration::from_secs(5)) {}
            let (a, b) = (colours(&h), colours(&fresh(&rope, &t)));
            assert_eq!(a.iter().zip(&b).position(|(x, y)| x != y), None, "step {step}");
        }
    }
}
