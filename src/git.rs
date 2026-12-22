//! Source control through the `git` command.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// State in the index and in the working tree, as in `git status --short`.
    pub index: char,
    pub work: char,
}

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub root: PathBuf,
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub upstream: bool,
    pub entries: Vec<Entry>,
    /// Letter for each changed file, and for folders with changes inside.
    pub marks: HashMap<PathBuf, char>,
}

impl Entry {
    pub fn staged(&self) -> bool {
        !matches!(self.index, ' ' | '?' | '!') && !self.conflict()
    }
    pub fn unstaged(&self) -> bool {
        self.work != ' ' || self.conflict()
    }
    fn conflict(&self) -> bool {
        self.index == 'U' || self.work == 'U' || (self.index == 'A' && self.work == 'A') || (self.index == 'D' && self.work == 'D')
    }
    pub fn letter(&self, staged: bool) -> char {
        if self.conflict() { return '!'; }
        match if staged { self.index } else { self.work } { '?' => 'U', c => c }
    }
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    // A repository's own settings must not start programs just because it was opened.
    c.arg("-c").arg("core.fsmonitor=false").arg("-c").arg("core.quotepath=false").current_dir(dir);
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

pub fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(dir).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("Could not start git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err })
    }
}

pub fn status(dir: &Path) -> Option<Status> {
    let root = PathBuf::from(run(dir, &["rev-parse", "--show-toplevel"]).ok()?.trim_end_matches(['\n', '\r']));
    let text = run(&root, &["status", "--porcelain=v1", "-z", "-b", "--untracked-files=all"]).ok()?;
    let mut s = parse(&text, &root);
    if s.branch.is_empty() {
        s.branch = run(&root, &["rev-parse", "--short", "HEAD"]).unwrap_or_default().trim().to_string();
    }
    Some(s)
}

fn parse(text: &str, root: &Path) -> Status {
    let mut s = Status { root: root.to_path_buf(), ..Default::default() };
    let mut it = text.split('\0');
    while let Some(p) = it.next() {
        if let Some(head) = p.strip_prefix("## ") {
            let head = head.strip_prefix("No commits yet on ").unwrap_or(head);
            let (names, counts) = head.split_once(" [").unwrap_or((head, ""));
            let (branch, up) = names.split_once("...").map_or((names, false), |(b, _)| (b, true));
            // "HEAD (no branch)" means a single commit is checked out.
            if !branch.starts_with("HEAD (") { s.branch = branch.to_string(); }
            s.upstream = up;
            for c in counts.trim_end_matches(']').split(", ") {
                if let Some(n) = c.strip_prefix("ahead ") { s.ahead = n.parse().unwrap_or(0); }
                if let Some(n) = c.strip_prefix("behind ") { s.behind = n.parse().unwrap_or(0); }
            }
            continue;
        }
        let mut c = p.chars();
        let (Some(index), Some(work), Some(' ')) = (c.next(), c.next(), c.next()) else { continue };
        let path = root.join(c.as_str());
        if matches!(index, 'R' | 'C') { it.next(); } // the old name
        let e = Entry { path: path.clone(), index, work };
        let letter = if e.unstaged() { e.letter(false) } else { e.letter(true) };
        s.marks.insert(path.clone(), letter);
        for dir in path.ancestors().skip(1).take_while(|d| *d != root) {
            s.marks.entry(dir.to_path_buf()).or_insert(letter);
        }
        s.entries.push(e);
    }
    s.entries.sort_by(|a, b| a.path.cmp(&b.path));
    s
}

/// The file as it is in the last commit.
pub fn head_text(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    run(root, &["show", &format!("HEAD:{rel}")]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_status() {
        let root = Path::new("/r");
        let s = parse("## main...origin/main [ahead 2, behind 1]\0 M src/a.rs\0?? new file.txt\0R  b.rs\0old.rs\0A  c.rs\0", root);
        assert_eq!((s.branch.as_str(), s.ahead, s.behind, s.upstream), ("main", 2, 1, true));
        assert_eq!(s.entries.len(), 4);
        assert_eq!(s.marks[Path::new("/r/src/a.rs")], 'M');
        assert_eq!(s.marks[Path::new("/r/src")], 'M');
        assert_eq!(s.marks[Path::new("/r/new file.txt")], 'U');
        assert!(s.entries.iter().find(|e| e.path.ends_with("b.rs")).unwrap().staged());
        assert_eq!(parse("## No commits yet on dev\0", root).branch, "dev");
    }

    #[test]
    fn works_with_a_real_repository() {
        let d = std::env::temp_dir().join(format!("corten-git-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| run(&d, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.email", "t@example.com"]);
        g(&["config", "user.name", "T"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "first"]);
        std::fs::write(d.join("a.txt"), "two\n").unwrap();
        let s = status(&d).unwrap();
        assert_eq!(s.branch, "main");
        assert!(s.entries[0].unstaged() && !s.entries[0].staged());
        assert_eq!(head_text(&s.root, &s.root.join("a.txt")).as_deref(), Some("one\n"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
