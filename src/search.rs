//! Search across files, and fuzzy matching for the quick pickers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    pub fn compile(&self) -> Result<regex::Regex, String> {
        let mut p = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.word { p = format!(r"\b(?:{p})\b"); }
        regex::RegexBuilder::new(&p).case_insensitive(!self.case).multi_line(true).build().map_err(|e| {
            // The last line of the message says what is wrong.
            e.to_string().lines().last().unwrap_or("Invalid pattern").trim_start_matches("error: ").to_string()
        })
    }
    /// Text to put in place of a match. `$1` works only in regex mode.
    pub fn replacement(&self, re: &regex::Regex, found: &str, with: &str) -> String {
        if !self.regex { return with.to_string(); }
        re.replace(found, with).into_owned()
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub line: usize,
    /// Columns in chars.
    pub start: usize,
    pub end: usize,
    /// Part of the line around the match, and where the match sits in it in bytes.
    pub text: String,
    pub mark: (usize, usize),
}

pub struct FileHits {
    pub path: PathBuf,
    pub hits: Vec<Hit>,
}

pub const MAX_HITS: usize = 10_000;
const MAX_FILE: u64 = 8 * 1024 * 1024;

pub fn walker(root: &Path) -> ignore::WalkBuilder {
    let mut w = ignore::WalkBuilder::new(root);
    w.hidden(false).require_git(false).filter_entry(|e| {
        let n = e.file_name();
        n != ".git" && n != "node_modules" && n != ".DS_Store"
    });
    w
}

/// Starts a search in the background. It stops when `latest` no longer equals `id`.
pub fn start(root: PathBuf, re: regex::Regex, id: u64, latest: Arc<AtomicU64>, wake: impl Fn() + Send + 'static) -> Receiver<FileHits> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut total = 0;
        for e in walker(&root).sort_by_file_name(|a, b| a.cmp(b)).build().flatten() {
            if latest.load(Ordering::Relaxed) != id || total >= MAX_HITS { break; }
            if !e.file_type().is_some_and(|t| t.is_file()) || e.metadata().is_ok_and(|m| m.len() > MAX_FILE) { continue; }
            let Ok(bytes) = std::fs::read(e.path()) else { continue };
            if bytes[..bytes.len().min(8000)].contains(&0) { continue; }
            let Ok(text) = String::from_utf8(bytes) else { continue };
            let hits = in_text(&text, &re, MAX_HITS - total);
            if !hits.is_empty() {
                total += hits.len();
                if tx.send(FileHits { path: e.into_path(), hits }).is_err() { break; }
                wake();
            }
        }
        drop(tx);
        wake();
    });
    rx
}

fn in_text(text: &str, re: &regex::Regex, limit: usize) -> Vec<Hit> {
    let mut out = vec![];
    if !re.is_match(text) { return out; }
    for (line, l) in text.lines().enumerate() {
        for m in re.find_iter(l).filter(|m| !m.is_empty()) {
            if out.len() >= limit { return out; }
            // Keep a short window so that very long lines stay cheap to draw.
            let lead = l[..m.start()].char_indices().rev().nth(29).map_or(0, |(i, _)| i);
            let indent = l.len() - l.trim_start().len();
            let from = lead.max(indent.min(m.start()));
            let to = l[m.end()..].char_indices().nth(120).map_or(l.len(), |(i, _)| m.end() + i);
            let start = l[..m.start()].chars().count();
            let pre = if from > indent { "…" } else { "" };
            out.push(Hit {
                line,
                start,
                end: start + m.as_str().chars().count(),
                text: format!("{pre}{}", &l[from..to]).replace('\t', " "),
                mark: (m.start() - from + pre.len(), m.end() - from + pre.len()),
            });
        }
    }
    out
}

/// All files of a folder, for Go to File.
pub fn list_files(root: &Path, limit: usize) -> Vec<String> {
    walker(root)
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| e.path().strip_prefix(root).ok().map(|p| p.to_string_lossy().into_owned()))
        .take(limit)
        .collect()
}

/// Scores how well `query` fits `text`; `None` if its letters are not all there in order.
/// Also returns the matching char positions.
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() { return Some((0, vec![])); }
    let t: Vec<char> = text.chars().collect();
    let low: Vec<char> = t.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let name = t.iter().rposition(|c| matches!(c, '/' | '\\')).map_or(0, |i| i + 1);
    let run = |from: usize| -> Option<(i32, Vec<usize>)> {
        let (mut score, mut at, mut pos, mut prev) = (0, from, Vec::with_capacity(q.len()), None);
        for c in &q {
            let i = (at..low.len()).find(|i| low[*i] == *c)?;
            let start = i == 0 || matches!(t[i - 1], '/' | '\\' | '_' | '-' | ' ' | '.' | ':') || (t[i].is_uppercase() && t[i - 1].is_lowercase());
            score += if prev == Some(i.wrapping_sub(1)) { 12 } else { 1 } + if start { 14 } else { 0 } + if i >= name { 4 } else { 0 };
            score -= (i - at).min(5) as i32;
            pos.push(i);
            prev = Some(i);
            at = i + 1;
        }
        Some((score, pos))
    };
    // Prefer letters in the file name over the folders before it.
    let best = [run(name).map(|(s, p)| (s + 25, p)), run(0)].into_iter().flatten().max_by_key(|r| r.0)?;
    Some((best.0 - t.len() as i32 / 12, best.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_text_in_lines() {
        let re = Query { text: "foo".into(), ..Default::default() }.compile().unwrap();
        let h = in_text("  a Foo\nnone\né foo foo\n", &re, 100);
        assert_eq!(h.len(), 3);
        assert_eq!((h[0].line, h[0].start, h[0].end), (0, 4, 7));
        assert_eq!((h[1].line, h[1].start), (2, 2));
        for x in &h { assert_eq!(x.text[x.mark.0..x.mark.1].to_lowercase(), "foo"); }
        let long = format!("{}foo{}", "é".repeat(500), "x".repeat(500));
        let h = in_text(&long, &re, 100);
        assert_eq!(&h[0].text[h[0].mark.0..h[0].mark.1], "foo");
        assert!(h[0].text.len() < 400);
    }

    #[test]
    fn query_modes() {
        let q = |text: &str, case, word, regex| Query { text: text.into(), case, word, regex }.compile();
        assert!(!q("a.c", false, false, false).unwrap().is_match("abc"));
        assert!(q("a.c", false, false, true).unwrap().is_match("ABC"));
        assert!(!q("ab", true, true, false).unwrap().is_match("abc"));
        assert!(q("(", false, false, true).is_err());
        let q = Query { text: r"(\w+)=(\w+)".into(), regex: true, ..Default::default() };
        assert_eq!(q.replacement(&q.compile().unwrap(), "a=b", "$2=$1"), "b=a");
        let q = Query { text: "x".into(), ..Default::default() };
        assert_eq!(q.replacement(&q.compile().unwrap(), "x", "$1"), "$1", "plain text is used as it is");
    }

    #[test]
    fn fuzzy_order() {
        let rank = |q: &str, a: &str, b: &str| fuzzy(q, a).unwrap().0 > fuzzy(q, b).unwrap().0;
        assert!(fuzzy("xyz", "main.rs").is_none());
        assert!(rank("main", "src/main.rs", "maintenance/other/file.rs"));
        assert!(rank("edt", "src/editor.rs", "src/needed_text.rs"));
        assert!(rank("tt", "View: Toggle Terminal", "Settings"));
        assert_eq!(fuzzy("mr", "main.rs").unwrap().1, vec![0, 5]);
    }
}
