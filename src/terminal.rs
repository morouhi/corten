//! The terminal panel: a real shell in a pseudo terminal.

use crate::theme::Theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Event, FontId, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

const MAC: bool = cfg!(target_os = "macos");
const SCROLLBACK: usize = 5_000;

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// Answers the questions programs ask the terminal and keeps its title.
struct Replies {
    writer: Writer,
    /// Text and background colour, for programs that ask.
    colors: [Color32; 2],
    title: String,
}

impl Replies {
    fn send(&self, s: &str) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(s.as_bytes()).and_then(|_| w.flush());
        }
    }
}

impl vt100::Callbacks for Replies {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title).into_owned();
    }
    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        let i = match params { [b"10", b"?"] => 0, [b"11", b"?"] => 1, _ => return };
        let c = self.colors[i];
        self.send(&format!("\x1b]{};rgb:{:02x}{:02x}/{:02x}{:02x}/{:02x}{:02x}\x1b\\", 10 + i, c.r(), c.r(), c.g(), c.g(), c.b(), c.b()));
    }
    fn unhandled_csi(&mut self, s: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        let p = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c, p) {
            (None, 'n', 5) => self.send("\x1b[0n"),
            (None, 'n', 6) => {
                let (r, col) = s.cursor_position();
                self.send(&format!("\x1b[{};{}R", r + 1, col + 1));
            }
            (None, 'c', _) => self.send("\x1b[?1;2c"),
            _ => {}
        }
    }
}

pub struct Terminal {
    pub id: u64,
    pub name: String,
    parser: Arc<Mutex<vt100::Parser<Replies>>>,
    master: Box<dyn MasterPty + Send>,
    writer: Writer,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pub exited: Arc<AtomicBool>,
    code: Arc<AtomicI32>,
    /// Runs one program instead of a shell; Shift+Enter then starts a new line.
    program: bool,
    size: (u16, u16),
    /// Typed for the user once the shell shows its prompt.
    pub type_first: Option<String>,
    /// Selected cells as (line counted from the top of the history, column).
    selection: Option<((i64, u16), (i64, u16))>,
    wheel: f32,
}

fn shell() -> String {
    if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into())
    } else {
        std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| if MAC { "/bin/zsh".into() } else { "/bin/sh".into() })
    }
}

impl Terminal {
    /// Opens a shell, or runs `program` through it so that it finds the user's PATH.
    pub fn new(id: u64, dir: Option<&Path>, program: Option<&str>, t: &Theme, ctx: egui::Context) -> Result<Self, String> {
        let size = (24u16, 80u16);
        let pair = native_pty_system()
            .openpty(PtySize { rows: size.0, cols: size.1, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| e.to_string())?;
        let sh = shell();
        let mut cmd = CommandBuilder::new(&sh);
        if !cfg!(windows) { cmd.arg("-l"); }
        if let Some(p) = program {
            if cfg!(windows) { cmd.args(["/D", "/C"]); } else { cmd.args(["-i", "-c"]); }
            cmd.arg(p);
            // Apps opened from the Finder get a short PATH, so add the usual places.
            if let (false, Some(home)) = (cfg!(windows), dirs::home_dir()) {
                let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
                cmd.env("PATH", format!("{path}:{}:/opt/homebrew/bin:/usr/local/bin", home.join(".local/bin").display()));
            }
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "corten");
        if std::env::var("LANG").is_err() && !cfg!(windows) { cmd.env("LANG", "en_US.UTF-8"); }
        if let Some(d) = dir.map(|d| d.to_path_buf()).or_else(dirs::home_dir) { cmd.cwd(d); }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| format!("Could not start {sh}: {e}"))?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer: Writer = Arc::new(Mutex::new(pair.master.take_writer().map_err(|e| e.to_string())?));
        let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(size.0, size.1, SCROLLBACK, Replies { writer: writer.clone(), colors: [t.text, t.side], title: String::new() })));
        let exited = Arc::new(AtomicBool::new(false));
        let code = Arc::new(AtomicI32::new(0));
        {
            let (parser, exited, code) = (parser.clone(), exited.clone(), code.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 { break; }
                    let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
                    // Broken escape codes must not take the editor down with them.
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.process(&buf[..n]))).is_err() { break; }
                    drop(p);
                    ctx.request_repaint();
                }
                if let Ok(s) = child.wait() { code.store(s.exit_code() as i32, Ordering::Relaxed); }
                exited.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            });
        }
        let name = Path::new(&sh).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(sh);
        Ok(Self { id, name, parser, master: pair.master, writer, killer, exited, code, program: program.is_some(), size, type_first: None, selection: None, wheel: 0.0 })
    }

    pub fn widget_id(&self) -> Id {
        Id::unique(("terminal", self.id))
    }

    /// The exit code, once the program has stopped.
    pub fn ended(&self) -> Option<i32> {
        self.exited.load(Ordering::Relaxed).then(|| self.code.load(Ordering::Relaxed))
    }

    /// The last lines on the screen.
    pub fn last_lines(&self, n: usize) -> String {
        let text = self.parser.lock().unwrap_or_else(|e| e.into_inner()).screen().contents();
        let lines: Vec<&str> = text.trim().lines().map(str::trim_end).collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    }

    /// Inserts text as if pasted. Returns false while the program is not ready for it.
    pub fn insert(&self, text: &str) -> bool {
        let ready = self.parser.lock().unwrap_or_else(|e| e.into_inner()).screen().bracketed_paste();
        if ready { self.send(format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).as_bytes()); }
        ready
    }

    fn send(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes).and_then(|_| w.flush());
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Theme, font_size: f32) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.interact(rect, self.widget_id(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let inner = rect.shrink2(vec2(12.0, 6.0));
        let font = FontId::monospace(font_size);
        let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let rh = (font_size * 1.32).round();
        let cols = ((inner.width() / cw) as u16).clamp(10, 500);
        let rows = ((inner.height() / rh) as u16).clamp(2, 300);
        let parser = self.parser.clone();
        let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
        if (rows, cols) != self.size {
            self.size = (rows, cols);
            p.screen_mut().set_size(rows, cols);
            let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }
        if self.type_first.is_some() && p.screen().cursor_position().1 > 0 {
            if let Some(s) = self.type_first.take() { self.send(s.as_bytes()); }
        }
        if resp.clicked() || resp.drag_started() { resp.request_focus(); }
        if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::Text); }
        let focused = resp.has_focus();

        // Wheel: history, or arrow keys for full-screen programs such as less.
        if resp.contains_pointer() {
            self.wheel += ui.input(|i| i.smooth_scroll_delta().y) / rh;
            let n = self.wheel.trunc() as i64;
            self.wheel -= n as f32;
            if n != 0 {
                if p.screen().alternate_screen() {
                    let k: &[u8] = match (n > 0, p.screen().application_cursor()) { (true, true) => b"\x1bOA", (true, false) => b"\x1b[A", (false, true) => b"\x1bOB", _ => b"\x1b[B" };
                    for _ in 0..n.abs().min(10) { self.send(k); }
                } else {
                    let now = p.screen().scrollback() as i64;
                    p.screen_mut().set_scrollback((now + n).max(0) as usize);
                }
            }
        }

        // Selection. Lines are counted upwards from the bottom of the screen so
        // that they stay on their text while the view scrolls.
        let back = p.screen().scrollback() as i64;
        let cell = |q: egui::Pos2| {
            let c = ((q.x - inner.left()) / cw).round().clamp(0.0, cols as f32) as u16;
            let r = ((q.y - inner.top()) / rh).floor().clamp(0.0, rows as f32 - 1.0) as i64;
            (r - back, c)
        };
        if resp.drag_started() {
            self.selection = ui.input(|i| i.pointer.press_origin()).map(|o| (cell(o), cell(o)));
        } else if resp.dragged() {
            if let (Some(s), Some(q)) = (&mut self.selection, resp.interact_pointer_pos()) { s.1 = cell(q); }
        } else if resp.clicked() {
            self.selection = None;
        }
        let sel = self.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) }).filter(|(a, b)| a != b);

        if focused {
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
            let app = p.screen().application_cursor();
            let bracket = p.screen().bracketed_paste();
            let mut out: Vec<u8> = vec![];
            for ev in ui.input(|i| i.events.clone()) {
                match ev {
                    Event::Text(s) => out.extend(s.as_bytes()),
                    Event::Ime(egui::ImeEvent::Commit(s)) => out.extend(s.as_bytes()),
                    Event::Paste(s) => {
                        // Without its own markers inside, pasted text cannot end the paste early.
                        let s = s.replace("\r\n", "\r").replace('\n', "\r").replace("\x1b[201~", "");
                        if bracket { out.extend(b"\x1b[200~"); }
                        out.extend(s.as_bytes());
                        if bracket { out.extend(b"\x1b[201~"); }
                    }
                    Event::Copy => {
                        if let Some(((r1, c1), (r2, c2))) = sel {
                            ui.ctx().copy_text(text_between(p.screen_mut(), back, (r1, c1), (r2, c2)));
                            self.selection = None;
                        } else if !MAC {
                            out.push(3); // Ctrl+C
                        }
                    }
                    Event::Cut if !MAC => out.push(24),
                    Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if self.program && modifiers.shift => out.extend(b"\x1b\r"),
                    Event::Key { key, pressed: true, modifiers, .. } => out.extend(key_bytes(key, modifiers, app)),
                    _ => {}
                }
            }
            if !out.is_empty() {
                p.screen_mut().set_scrollback(0);
                self.selection = None;
                self.send(&out);
            }
            if ui.memory(|m| m.owns_ime_events(resp.id)) {
                ui.ctx().output_mut(|o| {
                    let (r, c) = p.screen().cursor_position();
                    let at = Rect::from_min_size(pos2(inner.left() + c as f32 * cw, inner.top() + r as f32 * rh), vec2(1.0, rh));
                    o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Terminal, rect: inner, cursor_rect: at, should_interrupt_composition: false });
                });
            }
        }

        // Painting.
        let s = p.screen();
        let back = s.scrollback() as i64;
        for r in 0..rows {
            let y = inner.top() + r as f32 * rh;
            for c in 0..cols {
                let Some(cell) = s.cell(r, c) else { continue };
                let (mut fg, mut bg) = (color(cell.fgcolor(), t, cell.bold()), color_bg(cell.bgcolor(), t));
                if cell.inverse() { (fg, bg) = (Some(bg.unwrap_or(t.side)), Some(fg.unwrap_or(t.text))); }
                let x = inner.left() + c as f32 * cw;
                let w = if cell.is_wide() { cw * 2.0 } else { cw };
                let area = Rect::from_min_size(pos2(x, y), vec2(w, rh));
                if let Some(b) = bg { painter.rect_filled(area.expand2(vec2(0.3, 0.0)), 0.0, b); }
                let here = (r as i64 - back, c);
                if sel.is_some_and(|(a, b)| here >= a && here < b) { painter.rect_filled(area, 0.0, t.selection); }
                if cell.has_contents() && cell.contents() != " " {
                    let mut f = fg.unwrap_or(t.text);
                    if cell.dim() { f = f.gamma_multiply(0.6); }
                    if !box_char(&painter, area, cell.contents(), f) {
                        painter.text(pos2(x, y + rh / 2.0), Align2::LEFT_CENTER, cell.contents(), font.clone(), f);
                    }
                    if cell.underline() { painter.hline(area.x_range(), y + rh - 2.0, Stroke::new(1.0, f)); }
                }
            }
        }
        if !s.hide_cursor() && back == 0 && !self.exited.load(Ordering::Relaxed) {
            let (r, c) = s.cursor_position();
            let area = Rect::from_min_size(pos2(inner.left() + c as f32 * cw, inner.top() + r as f32 * rh), vec2(cw, rh));
            if focused {
                painter.rect_filled(area, 0.0, t.text);
                if let Some(cell) = s.cell(r, c).filter(|c| c.has_contents()) {
                    painter.text(pos2(area.left(), area.center().y), Align2::LEFT_CENTER, cell.contents(), font.clone(), t.side);
                }
            } else {
                painter.rect_stroke(area, 0.0, Stroke::new(1.0, t.dim), StrokeKind::Inside);
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

fn text_between(s: &mut vt100::Screen, back: i64, a: (i64, u16), b: (i64, u16)) -> String {
    // Scroll through the history so that every selected line is on screen once.
    let (_, cols) = s.size();
    let mut out = String::new();
    for r in a.0..=b.0 {
        let up = (-r).max(0);
        s.set_scrollback(up as usize);
        let row = (r + s.scrollback() as i64).max(0) as u16;
        let from = if r == a.0 { a.1 } else { 0 };
        let to = if r == b.0 { b.1 } else { cols };
        let line = s.rows(from, to.saturating_sub(from)).nth(row as usize).unwrap_or_default();
        let wraps = s.row_wrapped(row);
        out += if wraps { &line } else { line.trim_end() };
        if r != b.0 && !wraps { out.push('\n'); }
    }
    s.set_scrollback(back as usize);
    out
}

fn color(c: vt100::Color, t: &Theme, bold: bool) -> Option<Color32> {
    match c {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(indexed(if bold && i < 8 { i + 8 } else { i }, t)),
        vt100::Color::Rgb(r, g, b) => Some(Color32::from_rgb(r, g, b)),
    }
}
fn color_bg(c: vt100::Color, t: &Theme) -> Option<Color32> {
    color(c, t, false)
}
fn indexed(i: u8, t: &Theme) -> Color32 {
    match i {
        0..=15 => t.ansi[i as usize],
        16..=231 => {
            let i = i - 16;
            let v = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            Color32::from_rgb(v(i / 36), v(i / 6 % 6), v(i % 6))
        }
        _ => Color32::from_gray(8 + (i - 232) * 10),
    }
}

/// Draws the common box lines and blocks edge to edge, so that frames have no gaps.
fn box_char(p: &egui::Painter, a: Rect, s: &str, c: Color32) -> bool {
    let (cx, cy) = (a.center().x.round() + 0.5, a.center().y.round() + 0.5);
    let st = Stroke::new(1.0, c);
    // up, down, left, right
    let (u, d, l, r) = match s {
        "─" | "━" => (false, false, true, true),
        "│" | "┃" => (true, true, false, false),
        "┌" | "╭" | "┏" => (false, true, false, true),
        "┐" | "╮" | "┓" => (false, true, true, false),
        "└" | "╰" | "┗" => (true, false, false, true),
        "┘" | "╯" | "┛" => (true, false, true, false),
        "├" => (true, true, false, true),
        "┤" => (true, true, true, false),
        "┬" => (false, true, true, true),
        "┴" => (true, false, true, true),
        "┼" => (true, true, true, true),
        "█" => { p.rect_filled(a.expand2(vec2(0.3, 0.0)), 0.0, c); return true; }
        _ => return false,
    };
    if u { p.vline(cx, a.top()..=cy, st); }
    if d { p.vline(cx, cy..=a.bottom(), st); }
    if l { p.hline(a.left()..=cx, cy, st); }
    if r { p.hline(cx..=a.right(), cy, st); }
    true
}

fn key_bytes(key: Key, m: egui::Modifiers, app: bool) -> Vec<u8> {
    if m.mac_cmd {
        // The usual macOS line shortcuts.
        return match key { Key::ArrowLeft => vec![1], Key::ArrowRight => vec![5], Key::Backspace => vec![21], Key::K => vec![12], _ => vec![] };
    }
    let code = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let arrow = |c: char| if code > 1 { format!("\x1b[1;{code}{c}") } else if app { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let tilde = |n: u8| if code > 1 { format!("\x1b[{n};{code}~") } else { format!("\x1b[{n}~") };
    let s = match key {
        Key::Enter => if m.alt { "\x1b\r".into() } else { "\r".into() },
        Key::Tab => if m.shift { "\x1b[Z".into() } else { "\t".into() },
        Key::Backspace => if m.alt { "\x1b\x7f".into() } else if m.ctrl { "\x08".into() } else { "\x7f".into() },
        Key::Escape => "\x1b".into(),
        Key::ArrowLeft if m.alt && MAC => "\x1bb".into(),
        Key::ArrowRight if m.alt && MAC => "\x1bf".into(),
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => "\x1bOP".into(),
        Key::F2 => "\x1bOQ".into(),
        Key::F3 => "\x1bOR".into(),
        Key::F4 => "\x1bOS".into(),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        k if m.ctrl => {
            let n = k.name();
            return match (n.len(), n.as_bytes()[0], k) {
                (1, c @ b'A'..=b'Z', _) => vec![c - b'A' + 1],
                (_, _, Key::Space) => vec![0],
                (_, _, Key::OpenBracket) => vec![27],
                (_, _, Key::Backslash) => vec![28],
                (_, _, Key::CloseBracket) => vec![29],
                _ => vec![],
            };
        }
        k if m.alt && !MAC && k.name().len() == 1 => format!("\x1b{}", k.name().to_lowercase()),
        _ => String::new(),
    };
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let n = egui::Modifiers::NONE;
        assert_eq!(key_bytes(Key::ArrowUp, n, false), b"\x1b[A");
        assert_eq!(key_bytes(Key::ArrowUp, n, true), b"\x1bOA");
        assert_eq!(key_bytes(Key::C, egui::Modifiers { ctrl: true, ..n }, false), vec![3]);
        assert_eq!(key_bytes(Key::ArrowLeft, egui::Modifiers { shift: true, ..n }, false), b"\x1b[1;2D");
        assert!(key_bytes(Key::A, n, false).is_empty(), "plain letters arrive as text");
    }

    #[test]
    fn copies_from_history() {
        let mut p = vt100::Parser::new(3, 10, 100);
        for i in 0..8 { p.process(format!("line{i}\r\n").as_bytes()); }
        // The screen shows line6, line7 and the empty prompt line.
        assert_eq!(text_between(p.screen_mut(), 0, (-2, 0), (0, 5)), "line4\nline5\nline6");
        assert_eq!(p.screen().scrollback(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn runs_a_shell() {
        std::env::set_var("SHELL", "/bin/sh");
        let t = Terminal::new(1, None, None, &Theme::named("dark"), egui::Context::default()).unwrap();
        t.send(b"echo $((40+2))x\r");
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if t.parser.lock().unwrap().screen().contents().contains("42x") { return; }
        }
        panic!("no output: {}", t.parser.lock().unwrap().screen().contents());
    }

    #[cfg(unix)]
    #[test]
    fn runs_a_program_and_reports_its_exit_code() {
        std::env::set_var("SHELL", "/bin/sh");
        let run = |p: &str| {
            let t = Terminal::new(2, None, Some(p), &Theme::named("dark"), egui::Context::default()).unwrap();
            for _ in 0..200 {
                if let Some(c) = t.ended() { return c; }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            panic!("{p} did not stop");
        };
        assert_eq!(run("exit 3"), 3);
        assert!(crate::assistant::missing(run("no-such-program-here")));
    }
}
