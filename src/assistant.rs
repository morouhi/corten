//! The panel for AI coding assistants.
//!
//! Each assistant is its maker's own command line program, running in a
//! terminal inside the open folder. Corten adds the panel, helps to install the
//! program and passes on which lines are selected. It never sees any account
//! details and sends nothing by itself.

use crate::terminal::Terminal;
use std::path::Path;

pub struct Kind {
    pub name: &'static str,
    pub maker: &'static str,
    pub install: &'static str,
    pub docs: &'static str,
}

pub static KINDS: [Kind; 2] = [
    Kind {
        name: "Claude Code",
        maker: "Anthropic",
        install: if cfg!(windows) { "powershell -c \"irm https://claude.ai/install.ps1 | iex\"" } else { "curl -fsSL https://claude.ai/install.sh | bash" },
        docs: "https://code.claude.com/docs/en/quickstart",
    },
    Kind {
        name: "Codex",
        maker: "OpenAI",
        install: "npm install -g @openai/codex",
        docs: "https://github.com/openai/codex",
    },
];
pub const CLAUDE: usize = 0;

#[derive(Default)]
pub struct Session {
    pub term: Option<Terminal>,
    /// Exit code, once the program has stopped.
    pub ended: Option<i32>,
    /// What it printed last, which often says why it stopped.
    pub last_words: String,
    /// Text to insert as soon as the program is ready for input.
    pub pending: Option<String>,
}

#[derive(Default)]
pub struct Assistants {
    pub open: bool,
    pub active: usize,
    pub focus: bool,
    pub sessions: [Session; 2],
}

impl Assistants {
    /// Sessions belong to a folder, so they stop when it is closed.
    pub fn stop(&mut self) {
        self.sessions = Default::default();
    }
    pub fn current(&mut self) -> &mut Session {
        &mut self.sessions[self.active]
    }
}

/// How the shell reports a program it cannot find.
pub fn missing(code: i32) -> bool {
    code == 127 || (cfg!(windows) && (code == 1 || code == 9009))
}

/// Names a file, and lines counted from one, in the way each assistant reads it.
pub fn mention(kind: usize, root: &Path, file: &Path, lines: Option<(usize, usize)>) -> String {
    let path = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
    let range = |sep: &str| match lines {
        Some((a, b)) if a == b => format!("{sep}{a}"),
        Some((a, b)) => format!("{sep}{a}-{b}"),
        None => String::new(),
    };
    // Control characters in a file name must not reach the program as keys.
    let path: String = path.chars().filter(|c| !c.is_control()).collect();
    if kind == CLAUDE && !path.contains(' ') { format!("@{path}{} ", range("#")) } else { format!("{path}{} ", range(":")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions() {
        let (r, f) = (Path::new("/p"), Path::new("/p/src/app.ts"));
        assert_eq!(mention(CLAUDE, r, f, Some((5, 10))), "@src/app.ts#5-10 ");
        assert_eq!(mention(CLAUDE, r, f, None), "@src/app.ts ");
        assert_eq!(mention(1, r, f, Some((5, 5))), "src/app.ts:5 ");
        assert_eq!(mention(CLAUDE, r, Path::new("/p/a\rb"), None), "@ab ");
    }
}
