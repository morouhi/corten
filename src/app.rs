//! The window: state, commands and layout.

use crate::assistant::{self, Assistants};
use crate::commands::{self, Cmd};
use crate::editor::{self, Doc};
use crate::git;
use crate::overlays::{FindBar, Modal, Palette};
use crate::panels::{Explorer, GitPanel, SearchPanel};
use crate::settings::{self, Session, Settings};
use crate::terminal::Terminal;
use crate::theme::{self, icon, Theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Frame, Margin, Panel, Rect, RichText, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub const NAME: &str = "Corten";
const MAC: bool = cfg!(target_os = "macos");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side { Explorer, Search, Git }

/// Results from background work.
pub enum Msg {
    Git(Option<git::Status>),
    GitDone(Result<String, String>),
    Head(u64, Option<String>),
    Files(PathBuf, Vec<String>),
    Picked(Pick, Option<PathBuf>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pick { File, Folder, SaveAs(u64, After) }

/// What to do once a file has been saved.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum After { Nothing, Close, Quit }

pub struct Toast { pub text: String, pub error: bool, pub until: f64 }

pub struct App {
    pub ctx: egui::Context,
    pub theme: Arc<Theme>,
    pub settings: Settings,
    pub folder: Option<PathBuf>,
    pub docs: Vec<Doc>,
    pub active: usize,
    pub next_id: u64,
    pub side: Side,
    pub side_open: bool,
    pub panel_open: bool,
    pub explorer: Explorer,
    pub search: SearchPanel,
    pub git_panel: GitPanel,
    pub git: Option<git::Status>,
    pub terminals: Vec<Terminal>,
    pub terminal: usize,
    pub assistants: Assistants,
    pub palette: Option<Palette>,
    pub find: FindBar,
    pub modal: Option<Modal>,
    pub toasts: Vec<Toast>,
    pub files: Arc<Vec<String>>,
    pub recent: Vec<PathBuf>,
    pub closed: Vec<PathBuf>,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    git_busy: bool,
    git_again: bool,
    /// Give the keyboard to the editor on the next frame.
    pub focus_editor: bool,
    pub focus_terminal: bool,
    scroll_to_tab: bool,
    was_focused: bool,
    last_poll: f64,
    may_quit: bool,
    picking: bool,
    /// Frames to wait after a dialog, which still holds the keyboard for a moment.
    dialog_wait: u8,
    title: String,
    git_sig: Option<[Option<std::time::SystemTime>; 3]>,
    git_at: f64,
    backup_sig: Vec<(u64, u64)>,
    backup_age: u8,
    /// As last written to disk.
    session: Session,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, args: Vec<PathBuf>) -> Self {
        let ctx = cc.egui_ctx.clone();
        theme::install_fonts(&ctx);
        // Grammars take a moment to unpack, so start before the first file needs them.
        std::thread::spawn(|| std::sync::LazyLock::force(&crate::highlight::SYNTAXES));
        let (settings, problem) = match Settings::load() { Ok(s) => (s, None), Err(e) => (Settings::default(), Some(e)) };
        let theme = Theme::named(&settings.theme);
        theme.apply(&ctx);
        let session = Session::load();
        let (tx, rx) = channel();
        let mut app = Self {
            ctx, theme, settings,
            folder: None, docs: vec![], active: 0, next_id: 1,
            side: Side::Explorer, side_open: !session.sidebar_hidden, panel_open: false,
            explorer: Explorer::default(), search: SearchPanel::default(), git_panel: GitPanel::default(), git: None,
            terminals: vec![], terminal: 0, assistants: Assistants::default(),
            palette: None, find: FindBar::default(), modal: None, toasts: vec![],
            files: Arc::default(), recent: session.recent.clone(), closed: vec![],
            tx, rx, git_busy: false, git_again: false,
            focus_editor: false, focus_terminal: false, scroll_to_tab: false, was_focused: true, last_poll: 0.0, may_quit: false, picking: false, dialog_wait: 0, title: String::new(), git_sig: None, git_at: 0.0, backup_sig: vec![], backup_age: 0, session: Session::default(),
        };
        if args.is_empty() {
            if let Some(f) = session.folder.filter(|f| f.is_dir()) {
                app.open_folder(f);
                app.explorer.expanded.extend(session.expanded.into_iter().filter(|p| p.is_dir()));
            }
            for f in session.files.iter().filter(|f| f.is_file()) { app.open_file(f, false); }
            app.active = session.active.min(app.docs.len().saturating_sub(1));
        } else {
            for a in args {
                let a = std::path::absolute(&a).unwrap_or(a);
                if a.is_dir() { app.open_folder(a) } else { app.open_or_create(&a) }
            }
        }
        let lost = crate::backup::take();
        for b in &lost { app.restore(b); }
        if !lost.is_empty() { app.toast("Restored your unsaved changes"); }
        if let Some(p) = problem { app.toast_error(p); }
        app
    }

    fn restore(&mut self, b: &crate::backup::Item) {
        let i = match &b.path {
            Some(p) if p.is_file() && self.open_file(p, false) => self.active,
            p => {
                self.add_doc(p.clone(), "");
                self.active
            }
        };
        let d = &mut self.docs[i];
        let n = d.buf.rope.len_chars();
        d.buf.apply(vec![(0..n, b.text.clone())], crate::buffer::EditKind::Other);
        d.buf.set_sel(crate::buffer::Sel::caret(0));
        d.view.reveal = None;
    }

    /// Keeps a copy of everything that is not saved yet.
    fn back_up(&mut self, closing: bool) {
        let dirty = self.docs.iter().filter(|d| d.buf.is_dirty() && d.buf.rope.len_bytes() < 20_000_000);
        let sig: Vec<(u64, u64)> = dirty.clone().map(|d| (d.id, d.buf.version())).collect();
        // Written again from time to time to show that this window is still open.
        self.backup_age += 1;
        if !closing && sig == self.backup_sig && (sig.is_empty() || self.backup_age < 3) { return; }
        self.backup_age = 0;
        self.backup_sig = sig;
        let items = dirty.map(|d| crate::backup::Item { path: d.path.clone(), text: d.buf.rope.to_string() }).collect();
        crate::backup::write(items, closing);
    }

    // ---- small helpers -----------------------------------------------------------

    pub fn doc(&mut self) -> Option<&mut Doc> {
        self.docs.get_mut(self.active)
    }
    pub fn toast(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), false);
    }
    pub fn toast_error(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), true);
    }
    fn push_toast(&mut self, text: String, error: bool) {
        let until = self.ctx.input(|i| i.time) + if error { 9.0 } else { 4.0 };
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, error, until });
        if self.toasts.len() > 4 { self.toasts.remove(0); }
    }
    /// Path relative to the open folder, for display.
    pub fn short(&self, p: &Path) -> String {
        self.folder.as_deref().and_then(|f| p.strip_prefix(f).ok()).unwrap_or(p).to_string_lossy().into_owned()
    }

    // ---- files -------------------------------------------------------------------

    pub fn open_folder(&mut self, dir: PathBuf) {
        self.recent.retain(|r| *r != dir);
        self.recent.insert(0, dir.clone());
        self.recent.truncate(8);
        self.explorer = Explorer::default();
        self.explorer.expanded.insert(dir.clone());
        self.search.clear();
        self.assistants.stop();
        self.git = None;
        self.files = Arc::default();
        self.folder = Some(dir);
        self.refresh_git();
        self.refresh_files();
    }

    pub fn open_or_create(&mut self, path: &Path) {
        if path.exists() {
            self.open_file(path, false);
        } else {
            let id = self.add_doc(Some(path.to_path_buf()), "");
            if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) { d.buf.mark_changed(); }
        }
    }

    /// Opens a file, or shows its tab if it is open already.
    pub fn open_file(&mut self, path: &Path, preview: bool) -> bool {
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(path)) {
            self.activate(i);
            if !preview { self.docs[i].preview = false; }
            return true;
        }
        let text = match read_text(path) {
            Ok(t) => t,
            Err(e) => {
                self.toast_error(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
                return false;
            }
        };
        if preview {
            if let Some(i) = self.docs.iter().position(|d| d.preview && !d.buf.is_dirty()) {
                self.docs.remove(i);
                if self.active > i || self.active >= self.docs.len() { self.active = self.active.saturating_sub(1); }
            }
        }
        let id = self.add_doc(Some(path.to_path_buf()), &text);
        if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) { d.preview = preview; }
        true
    }

    fn add_doc(&mut self, path: Option<PathBuf>, text: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut d = Doc::new(id, path, text, self.theme.clone(), self.settings.tab_size);
        if d.path.is_none() {
            d.untitled = (1..).find(|n| !self.docs.iter().any(|d| d.path.is_none() && d.untitled == *n)).unwrap_or(1);
        }
        let at = if self.docs.is_empty() { 0 } else { self.active + 1 };
        self.docs.insert(at, d);
        self.load_head(at);
        self.activate(at);
        id
    }

    pub fn activate(&mut self, i: usize) {
        if i != self.active && self.settings.auto_save { self.auto_save(self.active); }
        self.active = i;
        self.scroll_to_tab = true;
        self.focus_editor = true;
        self.find.stale = true;
        if let Some(p) = self.docs.get(i).and_then(|d| d.path.clone()) { self.explorer.reveal(&p, self.folder.as_deref()); }
    }

    fn load_head(&self, i: usize) {
        let (Some(g), Some(d)) = (&self.git, self.docs.get(i)) else { return };
        let Some(p) = d.path.clone().filter(|p| p.starts_with(&g.root)) else { return };
        let (root, id, tx, ctx) = (g.root.clone(), d.id, self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Head(id, git::head_text(&root, &p)));
            ctx.request_repaint();
        });
    }

    pub fn save(&mut self, i: usize, after: After) {
        let Some(d) = self.docs.get(i) else { return };
        let Some(path) = d.path.clone() else { return self.save_as(i, after) };
        if !d.buf.is_dirty() && path.exists() && editor::modified(&path) != d.mtime {
            // Nothing of ours to save, so take the newer file instead.
            self.check_disk();
            return self.after(self.docs[i].id, after);
        }
        // Someone else changed the file since it was read.
        if editor::modified(&path) != d.mtime && path.exists() && d.mtime.is_some() {
            let same = read_text(&path).is_ok_and(|t| t == d.buf.to_disk());
            if !same {
                self.active = i;
                self.modal = Some(Modal::Overwrite(d.id, after));
                return;
            }
        }
        self.write(i, after);
    }

    pub fn write(&mut self, i: usize, after: After) {
        let (trim, last) = (self.settings.trim_trailing_whitespace, self.settings.final_newline);
        let Some(d) = self.docs.get_mut(i) else { return };
        let Some(path) = d.path.clone() else { return };
        tidy(&mut d.buf, trim, last);
        if let Err(e) = std::fs::write(&path, d.buf.to_disk()) {
            return self.toast_error(format!("Could not save {}: {e}", path.display()));
        }
        d.mtime = editor::modified(&path);
        d.buf.mark_saved();
        d.preview = false;
        let id = d.id;
        if path == settings::settings_path() { self.reload_settings(); }
        self.refresh_git();
        self.explorer.stale = true;
        self.after(id, after);
    }

    fn after(&mut self, id: u64, after: After) {
        match after {
            After::Nothing => {}
            After::Close => self.close_now(id),
            After::Quit => self.request_quit(),
        }
    }

    pub fn save_as(&mut self, i: usize, after: After) {
        let Some(d) = self.docs.get(i) else { return };
        let mut dlg = rfd::AsyncFileDialog::new().set_file_name(d.title());
        if let Some(dir) = d.path.as_deref().and_then(Path::parent).or(self.folder.as_deref()) { dlg = dlg.set_directory(dir); }
        let id = d.id;
        self.pick(Pick::SaveAs(id, after), dlg.save_file());
    }

    /// Waits for a file dialog without blocking the window. The dialog itself is
    /// made by the caller, on the main thread, as macOS requires.
    fn pick(&mut self, kind: Pick, dialog: impl std::future::Future<Output = Option<rfd::FileHandle>> + Send + 'static) {
        if self.picking { return; }
        self.picking = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = pollster::block_on(dialog).map(|h| h.path().to_path_buf());
            let _ = tx.send(Msg::Picked(kind, r));
            ctx.request_repaint();
        });
    }

    fn picked(&mut self, kind: Pick, path: Option<PathBuf>) {
        self.picking = false;
        let Some(path) = path else { return };
        match kind {
            Pick::File => { self.open_file(&path, false); }
            Pick::Folder => self.open_folder(path),
            Pick::SaveAs(id, after) => {
                let theme = self.theme.clone();
                // The file being replaced may be open in another tab.
                if let Some(o) = self.docs.iter().position(|d| d.id != id && d.path.as_ref() == Some(&path)) {
                    let oid = self.docs[o].id;
                    self.close_now(oid);
                }
                let Some(i) = self.docs.iter().position(|d| d.id == id) else { return };
                self.docs[i].path = Some(path);
                self.docs[i].mtime = None;
                self.docs[i].refresh_syntax(theme);
                self.write(i, after);
                self.refresh_files();
            }
        }
    }

    fn auto_save(&mut self, i: usize) {
        if self.docs.get(i).is_some_and(|d| d.path.is_some() && d.buf.is_dirty()) { self.save(i, After::Nothing); }
    }

    pub fn close(&mut self, i: usize) {
        let Some(d) = self.docs.get(i) else { return };
        if d.buf.is_dirty() {
            self.modal = Some(Modal::Close(d.id));
            self.active = i;
        } else {
            self.close_now(d.id);
        }
    }

    pub fn close_now(&mut self, id: u64) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else { return };
        let d = self.docs.remove(i);
        if let Some(p) = d.path { self.closed.push(p); }
        if self.active > i || self.active >= self.docs.len() { self.active = self.active.saturating_sub(1); }
        self.find.stale = true;
        self.focus_editor = true;
        if let Some(p) = self.docs.get(self.active).and_then(|d| d.path.clone()) { self.explorer.reveal(&p, self.folder.as_deref()); }
    }

    fn request_quit(&mut self) {
        if self.docs.iter().any(|d| d.buf.is_dirty()) {
            self.modal = Some(Modal::Quit);
        } else {
            self.quit();
        }
    }
    pub fn quit(&mut self) {
        self.may_quit = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn save_session(&mut self) {
        let now = Session {
            folder: self.folder.clone(),
            files: self.docs.iter().filter_map(|d| d.path.clone()).collect(),
            active: self.docs.iter().take(self.active).filter(|d| d.path.is_some()).count(),
            expanded: self.explorer.expanded.iter().cloned().collect(),
            recent: self.recent.clone(),
            sidebar_hidden: !self.side_open,
        };
        if now != self.session { now.save(); self.session = now; }
    }

    /// A file or folder was renamed or moved.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let theme = self.theme.clone();
        for d in &mut self.docs {
            if let Some(rest) = d.path.as_ref().and_then(|p| p.strip_prefix(from).ok()) {
                d.path = Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) });
                d.refresh_syntax(theme.clone());
            }
        }
        self.refresh_files();
        self.refresh_git();
    }

    /// Picks up changes made by other programs.
    fn check_disk(&mut self) {
        let mut notes = vec![];
        for d in &mut self.docs {
            let Some(p) = &d.path else { continue };
            let m = editor::modified(p);
            if m.is_none() || m == d.mtime || d.buf.is_dirty() { continue; }
            if let Ok(t) = read_text(p) {
                if t != d.buf.to_disk() { d.buf.reload(&t); notes.push(d.id); }
                d.mtime = m;
            }
        }
        if !notes.is_empty() { self.find.stale = true; }
    }

    // ---- git and file index --------------------------------------------------------

    pub fn refresh_git(&mut self) {
        let Some(dir) = self.folder.clone() else { return };
        if self.git_busy { self.git_again = true; return; }
        self.git_busy = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Git(git::status(&dir)));
            ctx.request_repaint();
        });
    }

    /// Runs a git command in the background and reports how it went.
    pub fn git_run(&mut self, args: Vec<String>, done: &'static str) {
        let Some(root) = self.git.as_ref().map(|g| g.root.clone()) else { return };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.git_panel.busy = true;
        std::thread::spawn(move || {
            let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            let _ = tx.send(Msg::GitDone(git::run(&root, &a).map(|_| done.to_string())));
            ctx.request_repaint();
        });
    }

    pub fn refresh_files(&self) {
        let Some(dir) = self.folder.clone() else { return };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let list = crate::search::list_files(&dir, 100_000);
            let _ = tx.send(Msg::Files(dir, list));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Git(s) => {
                    self.git_busy = false;
                    let inside = |s: &git::Status| self.folder.as_ref().is_some_and(|f| f.starts_with(&s.root) || f.canonicalize().is_ok_and(|f| f.starts_with(&s.root)));
                    self.git = s.filter(inside);
                    for i in 0..self.docs.len() { self.load_head(i); }
                    if std::mem::take(&mut self.git_again) { self.refresh_git(); }
                }
                Msg::GitDone(r) => {
                    self.git_panel.busy = false;
                    match r {
                        Ok(t) => { 
                            if !t.is_empty() { self.toast(t); }
                            if self.git_panel.committing { self.git_panel.message.clear(); }
                        }
                        Err(e) => self.toast_error(e),
                    }
                    self.git_panel.committing = false;
                    self.refresh_git();
                }
                Msg::Head(id, t) => {
                    if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) { if d.head != t { d.set_head(t); } }
                }
                Msg::Files(dir, list) => if self.folder.as_ref() == Some(&dir) { self.files = Arc::new(list); },
                Msg::Picked(k, p) => self.picked(k, p),
            }
        }
    }

    // ---- terminals -----------------------------------------------------------------

    pub fn new_terminal(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        match Terminal::new(id, self.folder.as_deref(), None, &self.theme, self.ctx.clone()) {
            Ok(t) => {
                self.terminals.push(t);
                self.terminal = self.terminals.len() - 1;
                self.panel_open = true;
                self.focus_terminal = true;
            }
            Err(e) => self.toast_error(e),
        }
    }
    pub fn close_terminal(&mut self, i: usize) {
        if i < self.terminals.len() { self.terminals.remove(i); }
        if self.terminal >= i { self.terminal = self.terminal.saturating_sub(1); }
        if self.terminals.is_empty() { self.panel_open = false; self.focus_editor = true; } else { self.focus_terminal = true; }
    }

    // ---- settings ------------------------------------------------------------------

    pub fn set_theme(&mut self) {
        self.theme = Theme::named(&self.settings.theme);
        self.theme.apply(&self.ctx);
        for d in &mut self.docs { d.refresh_syntax(self.theme.clone()); }
    }
    fn reload_settings(&mut self) {
        match Settings::load() {
            Ok(s) => {
                let changed = s.theme != self.settings.theme;
                self.settings = s;
                if changed { self.set_theme(); }
            }
            Err(e) => self.toast_error(e),
        }
    }
    fn store_settings(&mut self) {
        if let Err(e) = self.settings.save() { self.toast_error(format!("Could not save settings: {e}")); }
        self.check_disk();
    }

    // ---- commands ------------------------------------------------------------------

    pub fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::NewFile => { self.add_doc(None, ""); }
            Cmd::OpenFile => {
                let mut d = rfd::AsyncFileDialog::new();
                if let Some(f) = &self.folder { d = d.set_directory(f); }
                self.pick(Pick::File, d.pick_file());
            }
            Cmd::OpenFolder => {
                let d = rfd::AsyncFileDialog::new();
                self.pick(Pick::Folder, d.pick_folder());
            }
            Cmd::CloseFolder => {
                self.folder = None;
                self.git = None;
                self.files = Arc::default();
                self.explorer = Explorer::default();
                self.search.clear();
                self.assistants.stop();
            }
            Cmd::Save => self.save(self.active, After::Nothing),
            Cmd::SaveAs => self.save_as(self.active, After::Nothing),
            Cmd::SaveAll => for i in 0..self.docs.len() { if self.docs[i].buf.is_dirty() && self.docs[i].path.is_some() { self.save(i, After::Nothing); } },
            Cmd::CloseTab => {
                if self.assistant_focused() { self.assistants.open = false; self.focus_editor = true; }
                else if self.terminal_focused() { self.close_terminal(self.terminal) } else { self.close(self.active) }
            }
            Cmd::ReopenTab => while let Some(p) = self.closed.pop() {
                if p.is_file() && !self.docs.iter().any(|d| d.path.as_ref() == Some(&p)) { self.open_file(&p, false); break; }
            },
            Cmd::Quit => self.request_quit(),
            Cmd::Palette => self.palette = Some(Palette::new(">")),
            Cmd::QuickOpen => { self.refresh_files(); self.palette = Some(Palette::new("")); }
            Cmd::GotoLine => if !self.docs.is_empty() { self.palette = Some(Palette::new(":")); },
            Cmd::NextTab => if !self.docs.is_empty() { self.activate((self.active + 1) % self.docs.len()); },
            Cmd::PrevTab => if !self.docs.is_empty() { self.activate((self.active + self.docs.len() - 1) % self.docs.len()); },
            Cmd::ToggleSidebar => self.side_open = !self.side_open,
            Cmd::TogglePanel | Cmd::ToggleTerminal => {
                if self.panel_open && (cmd == Cmd::TogglePanel || self.terminal_focused()) {
                    self.panel_open = false;
                    self.focus_editor = true;
                } else if self.terminals.is_empty() {
                    self.new_terminal();
                } else {
                    self.panel_open = true;
                    self.focus_terminal = true;
                }
            }
            Cmd::NewTerminal => self.new_terminal(),
            Cmd::ToggleAssistant => {
                if self.assistants.open && self.assistant_focused() {
                    self.assistants.open = false;
                    self.focus_editor = true;
                } else {
                    self.show_assistant(self.assistants.active);
                }
            }
            Cmd::OpenClaude => self.show_assistant(assistant::CLAUDE),
            Cmd::OpenCodex => self.show_assistant(1),
            Cmd::Mention => self.mention(),
            Cmd::ShowExplorer => self.show_side(Side::Explorer),
            Cmd::ShowGit => { self.show_side(Side::Git); self.refresh_git(); }
            Cmd::ShowSearch => {
                self.show_side(Side::Search);
                self.search.focus = true;
                if let Some(s) = self.doc().map(|d| d.buf.selected_text()).filter(|s| !s.is_empty() && !s.contains('\n')) { self.search.set(s); }
            }
            Cmd::ToggleTheme => {
                self.settings.theme = if self.theme.dark { "light".into() } else { "dark".into() };
                self.set_theme();
                self.store_settings();
            }
            Cmd::ToggleMinimap => { self.settings.minimap = !self.settings.minimap; self.store_settings(); }
            Cmd::FontBigger | Cmd::FontSmaller => {
                let d = if cmd == Cmd::FontBigger { 1.0 } else { -1.0 };
                self.settings.font_size = (self.settings.font_size + d).clamp(6.0, 60.0);
                self.store_settings();
            }
            Cmd::Settings => {
                let p = settings::settings_path();
                if !p.exists() { self.store_settings(); }
                self.open_file(&p, false);
            }
            Cmd::About => self.modal = Some(Modal::About),
            Cmd::Find | Cmd::Replace => {
                if self.docs.is_empty() { return; }
                let sel = self.doc().map(|d| d.buf.selected_text()).unwrap_or_default();
                self.find.show(sel, cmd == Cmd::Replace);
            }
            Cmd::FindNext | Cmd::FindPrev => {
                if !self.find.open {
                    let sel = self.doc().map(|d| d.buf.selected_text()).unwrap_or_default();
                    self.find.show(sel, false);
                }
                self.update_find();
                self.find_step(cmd == Cmd::FindNext);
            }
            _ => if let Some(d) = self.doc() { d.run(cmd); },
        }
    }

    fn show_side(&mut self, s: Side) {
        self.side = s;
        self.side_open = true;
    }
    fn show_assistant(&mut self, i: usize) {
        self.assistants.active = i;
        self.assistants.open = true;
        self.assistants.focus = true;
    }
    fn assistant_focused(&self) -> bool {
        self.assistants.open
            && self.assistants.sessions[self.assistants.active].term.as_ref().is_some_and(|t| self.ctx.memory(|m| m.has_focus(t.widget_id())))
    }

    /// Tells the assistant which file and lines are meant.
    fn mention(&mut self) {
        let (Some(root), Some(d)) = (self.folder.clone(), self.docs.get(self.active)) else { return };
        let Some(path) = d.path.clone() else { return self.toast("Save the file first, so that the assistant can read it.") };
        let s = d.buf.primary();
        let lines = (!s.is_empty()).then(|| {
            let (a, (b, col)) = (d.buf.line_of(s.start()), d.buf.line_col(s.end()));
            // A selection that ends at the start of a line does not include it.
            (a + 1, if col == 0 && b > a { b } else { b + 1 })
        });
        if d.buf.is_dirty() { self.toast("The assistant reads the saved file, without your latest changes."); }
        let i = self.assistants.active;
        self.assistants.sessions[i].pending = Some(assistant::mention(i, &root, &path, lines));
        self.show_assistant(i);
    }

    fn assistant_panel(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let r = ui.max_rect();
        let head = Rect::from_min_size(r.min, vec2(r.width(), 35.0));
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, t.border));
        let mut x = head.left() + 14.0;
        for (i, k) in assistant::KINDS.iter().enumerate() {
            let on = i == self.assistants.active;
            let g = ui.painter().layout_no_wrap(k.name.to_uppercase(), FontId::proportional(11.0), if on { t.text } else { t.dim });
            let b = Rect::from_min_size(pos2(x, head.top()), vec2(g.size().x, head.height()));
            let resp = ui.interact(b.expand2(vec2(7.0, 0.0)), ui.scope_id().with(("tab", i)), Sense::click());
            let c = if on || resp.hovered() { t.text } else { t.dim };
            if on { ui.painter().hline(b.x_range(), b.bottom() - 1.5, Stroke::new(1.5, t.accent)); }
            let y = b.center().y - g.size().y / 2.0;
            ui.painter().galley_with_override_text_color(pos2(x, y), g, c);
            if resp.clicked() { self.show_assistant(i); }
            x = b.right() + 18.0;
        }
        let (mut restart, mut mention, mut hide, mut install) = (false, false, false, false);
        let mut bx = head.right() - 18.0;
        for (n, ic, tip) in [(0, icon::CLOSE, "Hide Assistant"), (1, icon::RESTART, "New Conversation"), (2, icon::MENTION, "Mention File or Selection")] {
            if bx - 12.0 < x { break; }
            if icon_button(ui, Rect::from_center_size(pos2(bx, head.center().y), vec2(24.0, 24.0)), ic, tip, 14.0, t.dim, &t).clicked() {
                match n { 0 => hide = true, 1 => restart = true, _ => mention = true }
            }
            bx -= 26.0;
        }
        let i = self.assistants.active;
        let kind = &assistant::KINDS[i];
        let body = Rect::from_min_max(pos2(r.left(), head.bottom()), r.max);
        let Some(root) = self.folder.clone() else {
            let mut open = false;
            card(ui, body, &t, "Open a folder first", "The assistant works on the files of the open folder.", &[], &mut |ui| open = big(ui, &t, "Open Folder"));
            if open { self.run(Cmd::OpenFolder); }
            if hide { self.assistants.open = false; self.focus_editor = true; }
            return;
        };
        if let Some(c) = self.assistants.current().term.as_ref().and_then(|t| t.ended()) {
            let s = self.assistants.current();
            s.last_words = s.term.take().map(|t| t.last_lines(12)).unwrap_or_default();
            s.ended = Some(c);
        }
        if restart { let s = self.assistants.current(); s.term = None; s.ended = None; }
        if self.assistants.current().term.is_none() && self.assistants.current().ended.is_none() {
            let program = if i == assistant::CLAUDE { self.settings.claude_command.clone() } else { self.settings.codex_command.clone() };
            let id = self.next_id;
            self.next_id += 1;
            match Terminal::new(id, Some(&root), Some(&program), &t, self.ctx.clone()) {
                Ok(term) => { self.assistants.current().term = Some(term); self.assistants.focus = true; }
                Err(e) => { let s = self.assistants.current(); s.ended = Some(1); s.last_words = e; }
            }
        }
        let size = self.settings.terminal_font_size;
        let focus = take_focus(ui, &mut self.assistants.focus);
        let s = self.assistants.current();
        if let Some(term) = &mut s.term {
            if focus { ui.memory_mut(|m| m.request_focus(term.widget_id())); }
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| term.show(ui, &t, size));
            if let Some(p) = s.pending.take() {
                if !term.insert(&p) { s.pending = Some(p); ui.ctx().request_repaint_after(Duration::from_millis(200)); }
            }
        } else if let Some(code) = s.ended {
            s.pending = None;
            let (title, text) = if assistant::missing(code) {
                (format!("{} is not installed", kind.name), format!("Corten uses {}'s own command line program. You need an account with {} to use it. This is the official install command:", kind.maker, kind.maker))
            } else {
                (format!("{} has stopped", kind.name), "Start a new conversation to continue.".to_string())
            };
            let words = s.last_words.clone();
            let lines: &[&str] = if assistant::missing(code) { &[kind.install] } else if code != 0 && !words.is_empty() { &[&words] } else { &[] };
            card(ui, body, &t, &title, &text, lines, &mut |ui| {
                if assistant::missing(code) {
                    install = big(ui, &t, "Install in Terminal");
                    ui.add_space(6.0);
                    restart = ui.add_sized(vec2(ui.available_width(), 27.0), egui::Button::new("Try Again")).clicked();
                    ui.add_space(6.0);
                    ui.hyperlink_to("Read the instructions", kind.docs);
                } else {
                    restart = big(ui, &t, "New Conversation");
                }
            });
            if restart { self.assistants.current().ended = None; self.ctx.request_repaint(); }
        }
        if install {
            // Typed but not run: the user reads it and presses Enter.
            self.new_terminal();
            if let Some(term) = self.terminals.last_mut() { term.type_first = Some(kind.install.into()); }
            self.toast("Check the command in the terminal, then press Enter. When it is done, choose Try Again.");
        }
        if mention { self.mention(); }
        if hide { self.assistants.open = false; self.focus_editor = true; }
    }

    fn terminal_focused(&self) -> bool {
        self.terminals.get(self.terminal).is_some_and(|t| self.ctx.memory(|m| m.has_focus(t.widget_id())))
    }

    // ---- layout ----------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let r = ui.max_rect();
        let drag = ui.interact(r, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() && MAC { self.ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
        let menus: &[(&str, &[Option<Cmd>])] = &[
            ("File", &[Some(Cmd::NewFile), None, Some(Cmd::OpenFile), Some(Cmd::OpenFolder), None, Some(Cmd::Save), Some(Cmd::SaveAs), Some(Cmd::SaveAll), None, Some(Cmd::Settings), None, Some(Cmd::CloseTab), Some(Cmd::CloseFolder), Some(Cmd::Quit)]),
            ("Edit", &[Some(Cmd::Undo), Some(Cmd::Redo), None, Some(Cmd::Find), Some(Cmd::Replace), Some(Cmd::ShowSearch), None, Some(Cmd::Comment), Some(Cmd::Indent), Some(Cmd::Outdent), Some(Cmd::DeleteLine)]),
            ("Selection", &[Some(Cmd::SelectAll), Some(Cmd::SelectLine), None, Some(Cmd::CopyUp), Some(Cmd::CopyDown), Some(Cmd::MoveUp), Some(Cmd::MoveDown), None, Some(Cmd::CursorAbove), Some(Cmd::CursorBelow), Some(Cmd::NextOccurrence), Some(Cmd::AllOccurrences)]),
            ("View", &[Some(Cmd::Palette), None, Some(Cmd::ShowExplorer), Some(Cmd::ShowSearch), Some(Cmd::ShowGit), None, Some(Cmd::ToggleSidebar), Some(Cmd::TogglePanel), Some(Cmd::ToggleMinimap), Some(Cmd::ToggleTheme), None, Some(Cmd::FontBigger), Some(Cmd::FontSmaller)]),
            ("Go", &[Some(Cmd::QuickOpen), Some(Cmd::GotoLine), Some(Cmd::JumpBracket), None, Some(Cmd::NextTab), Some(Cmd::PrevTab)]),
            ("Terminal", &[Some(Cmd::NewTerminal), Some(Cmd::ToggleTerminal)]),
            ("Assistant", &[Some(Cmd::ToggleAssistant), None, Some(Cmd::OpenClaude), Some(Cmd::OpenCodex), None, Some(Cmd::Mention)]),
            ("Help", &[Some(Cmd::About)]),
        ];
        let mut chosen = None;
        let mut left = r;
        left.min.x += if MAC { 76.0 } else { 8.0 };
        ui.scope_builder(egui::UiBuilder::new().max_rect(left.shrink2(vec2(0.0, 5.0))), |ui| {
            ui.visuals_mut().widgets.inactive.fg_stroke.color = t.text;
            egui::MenuBar::new().style(|s: &mut egui::Style| { egui::containers::menu::menu_style(s); s.spacing.button_padding = vec2(8.0, 3.0); }).ui(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (name, items) in menus {
                    ui.menu_button(*name, |ui| {
                        ui.set_min_width(250.0);
                        for i in *items {
                            match i {
                                Some(c) => if menu_item(ui, &t, *c) { chosen = Some(*c); ui.close(); },
                                None => { ui.separator(); }
                            }
                        }
                    });
                }
            });
        });
        // Project name in the middle opens the file picker.
        let w = (r.width() * 0.32).clamp(180.0, 520.0);
        let menus_end = left.left() + 446.0;
        let c = Rect::from_center_size(pos2(r.center().x.max(menus_end + w / 2.0), r.center().y), vec2(w, 23.0));
        if c.right() < r.right() - 108.0 {
            let resp = ui.interact(c, ui.scope_id().with("center"), Sense::click()).on_hover_text(format!("Go to File ({})", commands::keys_text(Cmd::QuickOpen)));
            ui.painter().rect(c, 6.0, if resp.hovered() { t.hover } else { t.input.gamma_multiply(0.6) }, Stroke::new(1.0, t.input_border), egui::StrokeKind::Inside);
            let name = self.folder.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| NAME.into());
            let g = ui.painter().layout_no_wrap(name, FontId::proportional(12.0), t.dim);
            let x = c.center().x - (g.size().x + 18.0) / 2.0;
            ui.painter().text(pos2(x, c.center().y), Align2::LEFT_CENTER, icon::SEARCH, theme::icon_font(12.0), t.dim);
            ui.painter().galley(pos2(x + 18.0, c.center().y - g.size().y / 2.0), g, t.dim);
            if resp.clicked() { chosen = Some(Cmd::QuickOpen); }
        }
        let mut x = r.right() - 20.0;
        for (i, tip, cmd, on) in [(icon::SPARKLES, "Toggle Assistant Panel", Cmd::ToggleAssistant, self.assistants.open), (icon::PANEL_BOTTOM, "Toggle Panel", Cmd::TogglePanel, self.panel_open), (icon::PANEL_LEFT, "Toggle Side Bar", Cmd::ToggleSidebar, self.side_open)] {
            let b = Rect::from_center_size(pos2(x, r.center().y), vec2(26.0, 24.0));
            if icon_button(ui, b, i, tip, 15.0, if on { t.text } else { t.faint }, &t).clicked() {
                if cmd == Cmd::ToggleAssistant && on { self.assistants.open = false; self.focus_editor = true; } else { chosen = Some(cmd); }
            }
            x -= 28.0;
        }
        if let Some(c) = chosen { self.run(c); }
    }

    fn activity_bar(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let r = ui.max_rect();
        let changes = self.git.as_ref().map_or(0, |g| g.entries.len());
        for (i, (s, ic, tip, cmd)) in [
            (Side::Explorer, icon::FILES, "Explorer", Cmd::ShowExplorer),
            (Side::Search, icon::SEARCH, "Search", Cmd::ShowSearch),
            (Side::Git, icon::BRANCH, "Source Control", Cmd::ShowGit),
        ].into_iter().enumerate() {
            let b = Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * 48.0), vec2(r.width(), 48.0));
            let resp = ui.interact(b, ui.scope_id().with(i), Sense::click()).on_hover_text(format!("{tip} ({})", commands::keys_text(cmd)));
            let on = self.side == s && self.side_open;
            let c = if on || resp.hovered() { t.text } else { t.faint };
            ui.painter().text(b.center(), Align2::CENTER_CENTER, ic, theme::icon_font(22.0), c);
            if on { ui.painter().rect_filled(Rect::from_min_size(b.min, vec2(2.0, b.height())), 0.0, t.accent); }
            if s == Side::Git && changes > 0 {
                let p = b.center() + vec2(10.0, 9.0);
                let g = ui.painter().layout_no_wrap(changes.min(999).to_string(), FontId::proportional(9.5), t.on_accent);
                let w = (g.size().x + 8.0).max(16.0);
                ui.painter().rect_filled(Rect::from_center_size(p, vec2(w, 16.0)), 8.0, t.accent);
                ui.painter().galley(p - g.size() / 2.0, g, t.on_accent);
            }
            if resp.clicked() { if on { self.side_open = false } else { self.run(cmd) } }
        }
        let b = Rect::from_min_size(pos2(r.left(), r.bottom() - 48.0), vec2(r.width(), 48.0));
        let resp = ui.interact(b, ui.scope_id().with("settings"), Sense::click()).on_hover_text("Settings");
        ui.painter().text(b.center(), Align2::CENTER_CENTER, icon::SETTINGS, theme::icon_font(22.0), if resp.hovered() { t.text } else { t.faint });
        let mut chosen = None;
        egui::Popup::menu(&resp).align(egui::RectAlign::RIGHT_END).width(270.0).show(|ui| {
            ui.set_max_width(270.0);
            for c in [Cmd::Palette, Cmd::Settings, Cmd::ToggleTheme, Cmd::ToggleMinimap] { if menu_item(ui, &t, c) { chosen = Some(c); } }
        });
        if let Some(c) = chosen { self.run(c); }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let mut run = None;
        let mut eol = false;
        let mut indent = None;
        let branch = self.git.as_ref().map(|g| {
            let dirty = if g.entries.is_empty() { "" } else { "*" };
            let sync = if g.ahead + g.behind > 0 { format!("  {}↓ {}↑", g.behind, g.ahead) } else { String::new() };
            format!("{}{dirty}{sync}", g.branch)
        });
        let info = self.docs.get(self.active).map(|d| {
            let p = d.buf.primary();
            let (l, c) = d.buf.line_col(p.head);
            let c = d.buf.visual_col(l, c);
            let place = if d.buf.sels.len() > 1 { format!("{} selections", d.buf.sels.len()) }
                else if p.is_empty() { format!("Ln {}, Col {}", l + 1, c + 1) }
                else { format!("Ln {}, Col {} ({} selected)", l + 1, c + 1, p.range().len()) };
            (place, d.buf.use_tabs, d.buf.tab_size, d.buf.crlf, d.lang.name)
        });
        let item = |ui: &mut Ui, ic: &str, text: &str, tip: &str| -> egui::Response {
            let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(12.0), t.dim);
            let iw = if ic.is_empty() { 0.0 } else { 17.0 };
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + iw + 12.0, ui.available_height()), Sense::click());
            let c = if resp.hovered() { t.text } else { t.dim };
            if resp.hovered() { ui.painter().rect_filled(r, 0.0, t.hover); }
            if !ic.is_empty() { ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, ic, theme::icon_font(12.5), c); }
            ui.painter().galley_with_override_text_color(pos2(r.left() + 6.0 + iw, r.center().y - g.size().y / 2.0), g, c);
            resp.on_hover_text(tip)
        };
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.horizontal_centered(|ui| {
            if let Some(b) = &branch { if item(ui, icon::BRANCH, b, "Source Control").clicked() { run = Some(Cmd::ShowGit); } }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                if let Some((place, tabs, size, crlf, lang)) = &info {
                    item(ui, "", lang, "File type");
                    if item(ui, "", if *crlf { "CRLF" } else { "LF" }, "Change line endings").clicked() { eol = true; }
                    item(ui, "", "UTF-8", "Encoding");
                    let r = item(ui, "", &if *tabs { format!("Tab Size: {size}") } else { format!("Spaces: {size}") }, "Change indentation");
                    egui::Popup::menu(&r).show(|ui| {
                        for n in [2, 4, 8] { if ui.button(format!("Spaces: {n}")).clicked() { indent = Some((false, n)); } }
                        ui.separator();
                        for n in [2, 4, 8] { if ui.button(format!("Tab Size: {n}")).clicked() { indent = Some((true, n)); } }
                    });
                    if item(ui, "", place, "Go to Line").clicked() { run = Some(Cmd::GotoLine); }
                }
            });
        });
        if let Some(d) = self.doc() {
            if eol { d.buf.crlf = !d.buf.crlf; d.buf.mark_changed(); }
            if let Some((tabs, n)) = indent { d.buf.use_tabs = tabs; d.buf.tab_size = n; }
        }
        if let Some(c) = run { self.run(c); }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, t.tab_inactive);
        ui.painter().hline(full.x_range(), full.bottom() - 0.5, Stroke::new(1.0, t.border));
        let (mut open, mut close, mut keep, mut others) = (None, None, None, None);
        let mut swap = None;
        let scroll_to = std::mem::take(&mut self.scroll_to_tab);
        egui::ScrollArea::horizontal().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).auto_shrink([false, false]).show(ui, |ui| {
            // A normal wheel moves the tabs sideways.
            if ui.rect_contains_pointer(full) {
                let d = ui.input(|i| i.smooth_scroll_delta().y);
                if d != 0.0 { ui.scroll_with_delta(vec2(d, 0.0)); }
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let titles: Vec<String> = self.docs.iter().map(|d| d.title()).collect();
                for (i, d) in self.docs.iter().enumerate() {
                    let on = i == self.active;
                    let mut text = RichText::new(&titles[i]).size(13.0);
                    if d.preview { text = text.italics(); }
                    let mark = d.path.as_ref().and_then(|p| self.git.as_ref()?.marks.get(p));
                    let color = mark.map_or(if on { t.text } else { t.dim }, |m| mark_color(*m, &t));
                    let g = egui::WidgetText::from(text.color(color)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, FontId::proportional(13.0));
                    // Two files with the same name also show their folder.
                    let dir = (titles.iter().filter(|x| **x == titles[i]).count() > 1).then(|| d.path.as_ref()?.parent()?.file_name().map(|n| n.to_string_lossy().into_owned())).flatten();
                    let dg = dir.map(|s| ui.painter().layout_no_wrap(s, FontId::proportional(11.0), t.faint));
                    let w = g.size().x + 62.0 + dg.as_ref().map_or(0.0, |g| g.size().x + 6.0);
                    let (r, resp) = ui.allocate_exact_size(vec2(w, full.height()), Sense::click_and_drag());
                    let hover = resp.contains_pointer();
                    if on {
                        ui.painter().rect_filled(r, 0.0, t.editor);
                        ui.painter().hline(r.x_range(), r.top() + 0.75, Stroke::new(1.5, t.accent));
                        if scroll_to { ui.scroll_to_rect(r, None); }
                    } else if hover {
                        ui.painter().rect_filled(r.with_max_y(r.bottom() - 1.0), 0.0, t.editor.gamma_multiply(0.6));
                    }
                    ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, t.border));
                    badge(ui, pos2(r.left() + 19.0, r.center().y), d.lang, &t);
                    let gx = g.size().x;
                    ui.painter().galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, color);
                    if let Some(dg) = dg { ui.painter().galley(pos2(r.left() + 40.0 + gx, r.center().y - dg.size().y / 2.0 + 1.0), dg, t.faint); }
                    let b = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(20.0, 20.0));
                    let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| b.contains(p)) && hover;
                    if d.buf.is_dirty() && !over {
                        ui.painter().circle_filled(b.center(), 4.0, if on { t.text } else { t.dim });
                    } else if (on || hover)
                        && icon_button(ui, b, icon::CLOSE, "Close", 14.0, t.dim, &t).clicked() { close = Some(i); }
                    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) && !over { open = Some(i); }
                    if resp.double_clicked() { keep = Some(i); }
                    if resp.middle_clicked() { close = Some(i); }
                    if resp.dragged() {
                        // Dragging over another tab trades places with it.
                        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                            if p.x < r.left() - 12.0 && i > 0 { swap = Some((i, i - 1)); }
                            if p.x > r.right() + 12.0 && i + 1 < self.docs.len() { swap = Some((i, i + 1)); }
                        }
                    }
                    if let Some(p) = &d.path { resp.clone().on_hover_text(p.to_string_lossy()); }
                    resp.context_menu(|ui| {
                        if ui.button("Close").clicked() { close = Some(i); }
                        if ui.button("Close Others").clicked() { others = Some(i); }
                        if ui.button("Close Saved").clicked() { others = Some(usize::MAX); }
                        if let Some(p) = &d.path {
                            ui.separator();
                            if ui.button("Copy Path").clicked() { ui.ctx().copy_text(p.to_string_lossy().into_owned()); }
                        }
                    });
                }
            });
        });
        if let Some(i) = open { self.activate(i); self.scroll_to_tab = false; }
        if let Some((a, b)) = swap { self.docs.swap(a, b); self.active = b; }
        if let Some(i) = keep { self.docs[i].preview = false; }
        if let Some(i) = others {
            let ids: Vec<u64> = self.docs.iter().enumerate().filter(|(j, d)| *j != i && !d.buf.is_dirty()).map(|(_, d)| d.id).collect();
            for id in ids { self.close_now(id); }
        }
        if let Some(i) = close { self.close(i); }
    }

    fn breadcrumbs(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        ui.painter().rect_filled(ui.max_rect(), 0.0, t.editor);
        let Some(d) = self.docs.get(self.active) else { return };
        let Some(p) = &d.path else { return };
        let path = self.short(p);
        ui.horizontal_centered(|ui| {
            ui.add_space(16.0);
            ui.spacing_mut().item_spacing.x = 3.0;
            let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
            for (i, s) in parts.iter().enumerate() {
                if i > 0 { ui.label(RichText::new(icon::RIGHT).font(theme::icon_font(12.0)).color(t.faint)); }
                ui.label(RichText::new(*s).size(12.5).color(t.dim));
            }
        });
    }

    fn panel(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let r = ui.max_rect();
        let head = Rect::from_min_size(r.min, vec2(r.width(), 34.0));
        let label = ui.painter().text(pos2(r.left() + 20.0, head.center().y), Align2::LEFT_CENTER, "TERMINAL", FontId::proportional(11.0), t.text);
        ui.painter().hline(label.x_range(), head.bottom() - 6.0, Stroke::new(1.0, t.accent));
        let (mut add, mut kill, mut hide) = (false, None, false);
        let mut x = r.right() - 20.0;
        for (n, ic, tip) in [(0, icon::CLOSE, "Hide Panel"), (1, icon::TRASH, "Kill Terminal"), (2, icon::PLUS, "New Terminal")] {
            let b = Rect::from_center_size(pos2(x, head.center().y), vec2(24.0, 24.0));
            if icon_button(ui, b, ic, tip, 15.0, t.dim, &t).clicked() { match n { 0 => hide = true, 1 => kill = Some(self.terminal), _ => add = true } }
            x -= 28.0;
        }
        let mut body = Rect::from_min_max(pos2(r.left() + 6.0, head.bottom()), r.max);
        if self.terminals.len() > 1 {
            let list = Rect::from_min_max(pos2(r.right() - 130.0, head.bottom()), r.max);
            body.max.x = list.left();
            ui.painter().vline(list.left(), list.y_range(), Stroke::new(1.0, t.border));
            for (i, term) in self.terminals.iter().enumerate() {
                let row = Rect::from_min_size(list.min + vec2(1.0, i as f32 * 22.0), vec2(list.width() - 1.0, 22.0));
                let resp = ui.interact(row, ui.scope_id().with(("term", term.id)), Sense::click());
                if i == self.terminal { ui.painter().rect_filled(row, 0.0, t.selected); } else if resp.hovered() { ui.painter().rect_filled(row, 0.0, t.hover); }
                ui.painter().text(row.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, icon::TERMINAL, theme::icon_font(13.0), t.dim);
                ui.painter().text(row.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER, &term.name, FontId::proportional(12.5), t.text);
                if resp.clicked() { self.terminal = i; self.focus_terminal = true; }
                if resp.middle_clicked() { kill = Some(i); }
            }
        }
        if let Some(term) = self.terminals.get_mut(self.terminal) {
            if take_focus(ui, &mut self.focus_terminal) { ui.memory_mut(|m| m.request_focus(term.widget_id())); }
            let size = self.settings.terminal_font_size;
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| term.show(ui, &t, size));
        }
        if hide { self.panel_open = false; self.focus_editor = true; }
        if let Some(i) = kill { self.close_terminal(i); }
        if add { self.new_terminal(); }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let r = ui.max_rect();
        ui.painter().rect_filled(r, 0.0, t.editor);
        let mut run = None;
        let mut folder = None;
        let w = 430.0f32.min(r.width() - 32.0);
        let top = r.top() + (r.height() * 0.5 - 230.0).max(16.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.center().x - w / 2.0, top), vec2(w, r.bottom() - top))), |ui| {
            ui.label(RichText::new(NAME).font(theme::bold(30.0)).color(t.text));
            ui.label(RichText::new("A fast, open source code editor written in Rust").size(14.0).color(t.dim));
            ui.add_space(20.0);
            ui.label(RichText::new("Start").font(theme::bold(14.0)).color(t.text));
            ui.add_space(2.0);
            for (ic, name, c) in [(icon::FILE_PLUS, "New File...", Cmd::NewFile), (icon::FILE, "Open File...", Cmd::OpenFile), (icon::FOLDER, "Open Folder...", Cmd::OpenFolder), (icon::COMMAND, "Show All Commands", Cmd::Palette)] {
                let (row, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() { ui.painter().rect_filled(row.expand2(vec2(6.0, 0.0)), 4.0, t.hover); }
                let link = if t.dark { Color32::from_rgb(0x4d, 0xaa, 0xfc) } else { t.accent };
                ui.painter().text(row.left_center(), Align2::LEFT_CENTER, ic, theme::icon_font(15.0), link);
                ui.painter().text(row.left_center() + vec2(24.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), link);
                ui.painter().text(row.right_center(), Align2::RIGHT_CENTER, commands::keys_text(c), FontId::proportional(12.0), t.faint);
                if resp.clicked() { run = Some(c); }
            }
            if !self.recent.is_empty() {
                ui.add_space(16.0);
                ui.label(RichText::new("Recent").font(theme::bold(14.0)).color(t.text));
                ui.add_space(2.0);
                let home = dirs::home_dir();
                for p in self.recent.iter().take(5) {
                    let (row, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(p.to_string_lossy());
                    if resp.hovered() { ui.painter().rect_filled(row.expand2(vec2(6.0, 0.0)), 4.0, t.hover); }
                    let link = if t.dark { Color32::from_rgb(0x4d, 0xaa, 0xfc) } else { t.accent };
                    let n = ui.painter().text(row.left_center(), Align2::LEFT_CENTER, p.file_name().unwrap_or_default().to_string_lossy(), FontId::proportional(13.0), link);
                    let dir = p.parent().unwrap_or(p);
                    let dir = home.as_ref().and_then(|h| dir.strip_prefix(h).ok()).map_or(dir.to_string_lossy().into_owned(), |d| format!("~/{}", d.to_string_lossy()));
                    ui.painter().with_clip_rect(row).text(pos2(n.right() + 12.0, row.center().y), Align2::LEFT_CENTER, dir, FontId::proportional(12.0), t.dim);
                    if resp.clicked() { folder = Some(p.clone()); }
                }
            }
        });
        if let Some(f) = folder { if f.is_dir() { self.open_folder(f) } else { self.recent.retain(|r| *r != f); self.toast_error("That folder no longer exists."); } }
        if let Some(c) = run { self.run(c); }
    }

    fn main_area(&mut self, ui: &mut Ui) {
        if self.docs.is_empty() { return self.welcome(ui); }
        let none = Frame::NONE;
        Panel::top("tabs").exact_size(35.0).frame(none).show_separator_line(false).show(ui, |ui| self.tabs(ui));
        if self.docs.is_empty() { return self.welcome(ui); }
        Panel::top("crumbs").exact_size(22.0).frame(none).show_separator_line(false).show(ui, |ui| self.breadcrumbs(ui));
        self.update_find();
        let area = ui.available_rect_before_wrap();
        self.dialog_wait = if self.modal.is_some() { 2 } else { self.dialog_wait.saturating_sub(1) };
        if self.focus_editor && self.palette.is_none() && self.modal.is_none() {
            if self.dialog_wait == 0 {
                self.focus_editor = false;
                ui.memory_mut(|m| m.request_focus(editor::editor_id()));
            } else {
                self.ctx.request_repaint();
            }
        }
        let o = editor::Options { theme: &self.theme, font_size: self.settings.font_size, minimap: self.settings.minimap, focused_window: self.was_focused };
        if let Some(d) = self.docs.get_mut(self.active) {
            let was = d.buf.version();
            let resp = editor::show(ui, d, &o);
            if d.buf.version() != was { d.preview = false; self.find.stale = true; }
            let mut chosen = None;
            let mut clip = None;
            resp.context_menu(|ui| {
                ui.set_min_width(230.0);
                let b = &mut d.buf;
                if ui.button("Cut").clicked() { clip = Some(egui::ViewportCommand::RequestCut); }
                if ui.button("Copy").clicked() { clip = Some(egui::ViewportCommand::RequestCopy); }
                if ui.button("Paste").clicked() { clip = Some(egui::ViewportCommand::RequestPaste); }
                ui.separator();
                let _ = b;
                for c in [Cmd::Mention, Cmd::AllOccurrences, Cmd::Comment, Cmd::Palette] { if menu_item(ui, &self.theme, c) { chosen = Some(c); } }
            });
            if let Some(c) = clip { resp.request_focus(); self.ctx.send_viewport_cmd(c); }
            if let Some(c) = chosen { self.run(c); }
        }
        self.find_bar(ui, area);
    }

    fn draw_toasts(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() { return; }
        self.ctx.request_repaint_after(Duration::from_millis(250));
        let t = self.theme.clone();
        let screen = ui.max_rect();
        let mut gone = None;
        egui::Area::new(egui::Id::unique("toasts")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, vec2(-14.0, -34.0)).show(ui.ctx(), |ui| {
            ui.set_max_width(400.0f32.min(screen.width() - 40.0));
            for (i, n) in self.toasts.iter().enumerate() {
                Frame::NONE.fill(t.popup).stroke(Stroke::new(1.0, t.popup_border)).corner_radius(5.0).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let (ic, c) = if n.error { (icon::ERROR, t.error) } else { (icon::CHECK, t.added) };
                        ui.label(RichText::new(ic).font(theme::icon_font(15.0)).color(c));
                        ui.add(egui::Label::new(RichText::new(&n.text).color(t.text)).wrap());
                        if ui.add(egui::Button::new(RichText::new(icon::CLOSE).font(theme::icon_font(13.0)).color(t.dim)).frame(false)).clicked() { gone = Some(i); }
                    });
                });
            }
        });
        if let Some(i) = gone { self.toasts.remove(i); }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = self.ctx.clone();
        self.receive();

        // Files may have changed while another app was in front.
        let (now, focused, dropped, closing) = ctx.input(|i| (i.time, i.focused, i.raw.dropped_files.clone(), i.viewport().close_requested()));
        if focused && !self.was_focused || now - self.last_poll > 3.0 {
            self.last_poll = now;
            self.back_up(false);
            self.save_session();
            self.check_disk();
            self.explorer.stale = true;
            // Git may also have been used in the terminal. Its own files show that
            // at once; new and edited files are picked up a little later.
            let sig = self.git.as_ref().map(|g| ["index", "HEAD", "logs/HEAD"].map(|f| editor::modified(&g.root.join(".git").join(f))));
            if focused && (!self.was_focused || sig != self.git_sig || now - self.git_at > 10.0) {
                self.git_sig = sig;
                self.git_at = now;
                self.refresh_git();
            }
        }
        if !focused && self.was_focused && self.settings.auto_save { for i in 0..self.docs.len() { self.auto_save(i); } }
        self.was_focused = focused;
        if focused || !self.backup_sig.is_empty() { ctx.request_repaint_after(Duration::from_secs(3)); }
        for f in dropped {
            let p = f.path().to_path_buf();
            if p.is_dir() { self.open_folder(p) } else { self.open_file(&p, false); }
        }
        if closing && !self.may_quit
            && self.docs.iter().any(|d| d.buf.is_dirty()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.modal = Some(Modal::Quit);
            }

        if self.modal.is_none() {
            let editor = ctx.memory(|m| m.has_focus(editor::editor_id())) && self.palette.is_none();
            for c in commands::take_pressed(&ctx, editor, self.terminal_focused() || self.assistant_focused()) { self.run(c); }
        }
        // A finished shell closes its terminal.
        if let Some(i) = self.terminals.iter().position(|t| t.exited.load(std::sync::atomic::Ordering::Relaxed)) { self.close_terminal(i); }

        let t = self.theme.clone();
        let bar = Frame::NONE.fill(t.side);
        let line = |ui: &Ui, a: egui::Pos2, b: egui::Pos2| { ui.painter().line_segment([a, b], Stroke::new(1.0, t.border)); };
        Panel::top("title").exact_size(35.0).frame(bar).show_separator_line(false).show(ui, |ui| {
            let r = ui.max_rect();
            self.title_bar(ui);
            line(ui, r.left_bottom() - vec2(0.0, 0.5), r.right_bottom() - vec2(0.0, 0.5));
        });
        Panel::bottom("status").exact_size(23.0).frame(bar).show_separator_line(false).show(ui, |ui| {
            let r = ui.max_rect();
            line(ui, r.left_top() + vec2(0.0, 0.5), r.right_top() + vec2(0.0, 0.5));
            self.status_bar(ui);
        });
        Panel::left("activity").exact_size(48.0).resizable(false).frame(bar).show_separator_line(false).show(ui, |ui| {
            let r = ui.max_rect();
            line(ui, r.right_top() - vec2(0.5, 0.0), r.right_bottom() - vec2(0.5, 0.0));
            self.activity_bar(ui);
        });
        if self.side_open {
            Panel::left("side").default_size(260.0).size_range(170.0..=700.0).frame(bar).show(ui, |ui| {
                match self.side {
                    Side::Explorer => self.explorer_view(ui),
                    Side::Search => self.search_view(ui),
                    Side::Git => self.git_view(ui),
                }
                ui.take_available_space();
            });
        }
        if self.assistants.open {
            Panel::right("assistant").default_size(430.0).size_range(260.0..=1000.0).resizable(true).frame(bar).show(ui, |ui| {
                self.assistant_panel(ui);
                ui.take_available_space();
            });
        }
        if self.panel_open && !self.terminals.is_empty() {
            Panel::bottom("panel").default_size(230.0).size_range(90.0..=900.0).resizable(true).frame(bar).show(ui, |ui| { self.panel(ui); ui.take_available_space(); });
        }
        egui::CentralPanel::default().frame(Frame::NONE.fill(t.editor)).show(ui, |ui| self.main_area(ui));

        self.palette_view(ui);
        self.modal_view(ui);
        self.draw_toasts(ui);

        let title = match self.docs.get(self.active) {
            Some(d) => format!("{}{} - {NAME}", if d.buf.is_dirty() { "● " } else { "" }, d.title()),
            None => NAME.into(),
        };
        // Every window command causes another frame, so send this one only when it changes.
        if title != self.title { ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone())); self.title = title; }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save_session();
        // After "Don't Save" there is nothing to keep.
        if self.may_quit { crate::backup::write(vec![], true) } else { self.back_up(true) }
    }
}

/// Takes a request for the keyboard. While a click is being handled it waits for
/// the next frame, because a click elsewhere takes the keyboard away again.
fn take_focus(ui: &Ui, wanted: &mut bool) -> bool {
    if *wanted && ui.input(|i| i.pointer.any_released() || i.pointer.any_pressed()) {
        ui.ctx().request_repaint();
        return false;
    }
    std::mem::take(wanted)
}

/// A message with something to do about it, in place of a panel's contents.
fn card(ui: &mut Ui, area: Rect, t: &Theme, title: &str, text: &str, code: &[&str], actions: &mut dyn FnMut(&mut Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(area.shrink2(vec2(20.0, 22.0))), |ui| {
        ui.add(egui::Label::new(RichText::new(title).font(theme::bold(14.5)).color(t.text)).wrap());
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(text).color(t.dim)).wrap());
        for c in code {
            ui.add_space(8.0);
            Frame::NONE.fill(t.editor).stroke(Stroke::new(1.0, t.border)).corner_radius(4.0).inner_margin(Margin::same(9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(*c).monospace().size(12.0).color(t.text)).wrap().selectable(true));
            });
        }
        ui.add_space(12.0);
        actions(ui);
    });
}
fn big(ui: &mut Ui, t: &Theme, text: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).color(t.on_accent)).fill(t.accent).stroke(Stroke::NONE).corner_radius(3.0);
    ui.add_sized(vec2(ui.available_width(), 27.0), b).clicked()
}

// ---- shared widgets ----------------------------------------------------------------------

pub fn menu_item(ui: &mut Ui, t: &Theme, c: Cmd) -> bool {
    let title = commands::entry(c).title;
    let title = title.split_once(": ").map_or(title, |x| x.1);
    ui.add(egui::Button::new(title).right_text(RichText::new(commands::keys_text(c)).size(12.0).color(t.dim)).min_size(vec2(ui.available_width(), 0.0))).clicked()
}

pub fn icon_button(ui: &Ui, r: Rect, ic: &str, tip: &str, size: f32, color: Color32, t: &Theme) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with((tip, r.left() as i32, r.top() as i32)), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 4.0, t.selected); }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic, theme::icon_font(size), if resp.hovered() { t.text } else { color });
    resp.on_hover_text(tip)
}

/// The small coloured mark for a file type.
pub fn badge(ui: &Ui, c: egui::Pos2, l: &crate::lang::Lang, t: &Theme) {
    if l.badge.is_empty() {
        ui.painter().text(c, Align2::CENTER_CENTER, icon::FILE, theme::icon_font(13.0), t.dim);
    } else {
        let size = match l.badge.chars().count() { 1 => 12.5, 2 => 10.5, _ => 8.5 };
        ui.painter().text(c, Align2::CENTER_CENTER, l.badge, theme::bold(size), l.color(t.dark));
    }
}

pub fn mark_color(m: char, t: &Theme) -> Color32 {
    match m { 'U' | 'A' => t.added, 'D' => t.deleted, '!' => t.error, _ => t.modified }
}

pub fn read_text(p: &Path) -> Result<String, String> {
    let m = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if m.len() > 200 * 1024 * 1024 { return Err("the file is larger than 200 MB".into()); }
    let b = std::fs::read(p).map_err(|e| e.to_string())?;
    // Opening these as text and saving them again would damage them.
    if b[..b.len().min(8000)].contains(&0) { return Err("this is a binary file".into()); }
    String::from_utf8(b).map_err(|_| "the file is not UTF-8 text".into())
}

/// Optional clean-up before saving, as normal edits that can be undone.
fn tidy(b: &mut crate::buffer::Buffer, trim: bool, last: bool) {
    let mut edits = vec![];
    if trim {
        for l in 0..b.line_count() {
            let s = b.line_text(l);
            let keep = s.trim_end().chars().count();
            if keep < s.chars().count() { edits.push((b.pos_at(l, keep)..b.pos_at(l, usize::MAX), String::new())); }
        }
    }
    let n = b.rope.len_chars();
    if last && n > 0 && b.rope.char(n - 1) != '\n' { edits.push((n..n, "\n".into())); }
    if !edits.is_empty() {
        let sels = b.sels.clone();
        let p = b.primary;
        b.apply(edits, crate::buffer::EditKind::Other);
        if !trim { b.set_sels(sels, p); }
    }
}
