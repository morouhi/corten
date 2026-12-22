//! Every action in the app: its name, its shortcut, and how keys find it.

use eframe::egui::{self, Key, Modifiers};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Cmd {
    // Files
    NewFile, OpenFile, OpenFolder, CloseFolder, Save, SaveAs, SaveAll, CloseTab, ReopenTab, Quit,
    // Look and panels
    Palette, QuickOpen, GotoLine, ToggleSidebar, TogglePanel, ToggleTerminal, NewTerminal,
    ToggleAssistant, OpenClaude, OpenCodex, Mention,
    ShowExplorer, ShowSearch, ShowGit, ToggleTheme, ToggleMinimap, Settings, NextTab, PrevTab, About, FontBigger, FontSmaller,
    // Text
    Undo, Redo, Find, Replace, FindNext, FindPrev, SelectAll, SelectLine, NextOccurrence, AllOccurrences,
    CursorAbove, CursorBelow, Comment, DeleteLine, MoveUp, MoveDown, CopyUp, CopyDown, LineBelow, LineAbove,
    Indent, Outdent, JumpBracket,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    /// Works everywhere.
    App,
    /// Only while the text editor has the keyboard.
    Editor,
}

pub struct Entry {
    pub cmd: Cmd,
    pub title: &'static str,
    pub keys: &'static [(Modifiers, Key)],
    pub scope: Scope,
}

const C: Modifiers = Modifiers::COMMAND;
const CS: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CA: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
const CTRL: Modifiers = Modifiers::CTRL;
const CTRL_S: Modifiers = Modifiers { shift: true, ..Modifiers::CTRL };
const A: Modifiers = Modifiers::ALT;
const AS: Modifiers = Modifiers { shift: true, ..Modifiers::ALT };
const N: Modifiers = Modifiers::NONE;
const S: Modifiers = Modifiers::SHIFT;
const MAC: bool = cfg!(target_os = "macos");

const fn e(cmd: Cmd, title: &'static str, keys: &'static [(Modifiers, Key)], scope: Scope) -> Entry {
    Entry { cmd, title, keys, scope }
}

use Scope::{App, Editor};
pub static COMMANDS: &[Entry] = &[
    e(Cmd::NewFile, "File: New File", &[(C, Key::N)], App),
    e(Cmd::OpenFile, "File: Open File...", &[(C, Key::O)], App),
    e(Cmd::OpenFolder, "File: Open Folder...", &[(CS, Key::O)], App),
    e(Cmd::CloseFolder, "File: Close Folder", &[], App),
    e(Cmd::Save, "File: Save", &[(C, Key::S)], App),
    e(Cmd::SaveAs, "File: Save As...", &[(CS, Key::S)], App),
    e(Cmd::SaveAll, "File: Save All", &[(CA, Key::S)], App),
    e(Cmd::CloseTab, "File: Close Editor", &[(C, Key::W)], App),
    e(Cmd::ReopenTab, "File: Reopen Closed Editor", &[(CS, Key::T)], App),
    e(Cmd::Quit, "File: Quit", &[(C, Key::Q)], App),
    e(Cmd::Palette, "View: Command Palette", &[(CS, Key::P), (N, Key::F1)], App),
    e(Cmd::QuickOpen, "Go: Go to File...", &[(C, Key::P)], App),
    e(Cmd::GotoLine, "Go: Go to Line...", &[(CTRL, Key::G)], App),
    e(Cmd::NextTab, "View: Next Editor", &[(CTRL, Key::Tab), (CA, Key::ArrowRight)], App),
    e(Cmd::PrevTab, "View: Previous Editor", &[(CTRL_S, Key::Tab), (CA, Key::ArrowLeft)], App),
    e(Cmd::ToggleSidebar, "View: Toggle Side Bar", &[(C, Key::B)], App),
    e(Cmd::TogglePanel, "View: Toggle Panel", &[(C, Key::J)], App),
    e(Cmd::ToggleTerminal, "Terminal: Toggle Terminal", &[(CTRL, Key::Backtick)], App),
    e(Cmd::NewTerminal, "Terminal: New Terminal", &[(CTRL_S, Key::Backtick)], App),
    e(Cmd::ToggleAssistant, "Assistant: Toggle Assistant Panel", &[(CA, Key::I)], App),
    e(Cmd::OpenClaude, "Assistant: Open Claude Code", &[], App),
    e(Cmd::OpenCodex, "Assistant: Open Codex", &[], App),
    e(Cmd::Mention, "Assistant: Mention File or Selection", &[(A, Key::K)], Editor),
    e(Cmd::ShowExplorer, "View: Show Explorer", &[(CS, Key::E)], App),
    e(Cmd::ShowSearch, "View: Search in Files", &[(CS, Key::F)], App),
    e(Cmd::ShowGit, "View: Show Source Control", &[(CTRL_S, Key::G)], App),
    e(Cmd::ToggleTheme, "Preferences: Switch Light or Dark Theme", &[], App),
    e(Cmd::ToggleMinimap, "View: Toggle Minimap", &[], App),
    e(Cmd::FontBigger, "Editor: Larger Text", &[], App),
    e(Cmd::FontSmaller, "Editor: Smaller Text", &[], App),
    e(Cmd::Settings, "Preferences: Open Settings (JSON)", &[(C, Key::Comma)], App),
    e(Cmd::About, "Help: About Corten", &[], App),
    e(Cmd::Find, "Edit: Find", &[(C, Key::F)], App),
    e(Cmd::Replace, "Edit: Replace", if MAC { &[(CA, Key::F)] } else { &[(C, Key::H)] }, App),
    e(Cmd::FindNext, "Edit: Find Next", if MAC { &[(C, Key::G), (N, Key::F3)] } else { &[(N, Key::F3)] }, App),
    e(Cmd::FindPrev, "Edit: Find Previous", if MAC { &[(CS, Key::G), (S, Key::F3)] } else { &[(S, Key::F3)] }, App),
    e(Cmd::Undo, "Edit: Undo", &[(C, Key::Z)], Editor),
    e(Cmd::Redo, "Edit: Redo", &[(CS, Key::Z), (C, Key::Y)], Editor),
    e(Cmd::SelectAll, "Selection: Select All", &[(C, Key::A)], Editor),
    e(Cmd::SelectLine, "Selection: Select Line", &[(C, Key::L)], Editor),
    e(Cmd::NextOccurrence, "Selection: Add Next Occurrence", &[(C, Key::D)], Editor),
    e(Cmd::AllOccurrences, "Selection: Select All Occurrences", &[(CS, Key::L)], Editor),
    e(Cmd::CursorAbove, "Selection: Add Cursor Above", &[(CA, Key::ArrowUp)], Editor),
    e(Cmd::CursorBelow, "Selection: Add Cursor Below", &[(CA, Key::ArrowDown)], Editor),
    e(Cmd::Comment, "Edit: Toggle Line Comment", &[(C, Key::Slash)], Editor),
    e(Cmd::DeleteLine, "Edit: Delete Line", &[(CS, Key::K)], Editor),
    e(Cmd::MoveUp, "Selection: Move Line Up", &[(A, Key::ArrowUp)], Editor),
    e(Cmd::MoveDown, "Selection: Move Line Down", &[(A, Key::ArrowDown)], Editor),
    e(Cmd::CopyUp, "Selection: Copy Line Up", &[(AS, Key::ArrowUp)], Editor),
    e(Cmd::CopyDown, "Selection: Copy Line Down", &[(AS, Key::ArrowDown)], Editor),
    e(Cmd::LineBelow, "Edit: Insert Line Below", &[(C, Key::Enter)], Editor),
    e(Cmd::LineAbove, "Edit: Insert Line Above", &[(CS, Key::Enter)], Editor),
    e(Cmd::Indent, "Edit: Indent Line", &[(C, Key::CloseBracket)], Editor),
    e(Cmd::Outdent, "Edit: Outdent Line", &[(C, Key::OpenBracket)], Editor),
    e(Cmd::JumpBracket, "Go: Go to Bracket", &[(CS, Key::Backslash)], Editor),
];

pub fn entry(cmd: Cmd) -> &'static Entry {
    COMMANDS.iter().find(|e| e.cmd == cmd).expect("every command is listed")
}

/// Shortcut as shown in menus.
pub fn keys_text(cmd: Cmd) -> String {
    let Some((m, k)) = entry(cmd).keys.first() else { return String::new() };
    let key = match k {
        Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => k.symbol_or_name(),
        Key::Slash => "/", Key::Comma => ",", Key::Backtick => "`", Key::Backslash => "\\",
        Key::OpenBracket => "[", Key::CloseBracket => "]",
        _ => k.name(),
    };
    let names = if MAC { egui::ModifierNames::SYMBOLS } else { egui::ModifierNames::NAMES };
    let mods = names.format(m, MAC);
    if mods.is_empty() || MAC { format!("{mods}{key}") } else { format!("{mods}+{key}") }
}

/// The command for a key press. Punctuation is matched loosely because on
/// layouts such as AZERTY it needs Shift or sits on another key.
fn lookup(key: Key, physical: Option<Key>, m: Modifiers, editor: bool) -> Option<Cmd> {
    let punct = |k: Key| {
        matches!(k, Key::Slash | Key::Backtick | Key::Comma | Key::OpenBracket | Key::CloseBracket | Key::Backslash)
    };
    let find = |test: &dyn Fn(Modifiers, Key) -> bool| {
        COMMANDS
            .iter()
            .filter(|e| e.scope == Scope::App || editor)
            .find(|e| e.keys.iter().any(|(pm, pk)| test(*pm, *pk)))
            .map(|e| e.cmd)
    };
    find(&|pm, pk| pk == key && m.matches_exact(pm))
        .or_else(|| find(&|pm, pk| punct(pk) && pk == key && !pm.shift && Modifiers { shift: false, ..m }.matches_exact(pm)))
        .or_else(|| find(&|pm, pk| pk == Key::Backtick && physical == Some(pk) && m.matches_exact(pm)))
}

/// Takes the key presses that belong to commands out of this frame's input.
pub fn take_pressed(ctx: &egui::Context, editor: bool, terminal: bool) -> Vec<Cmd> {
    let mut out = vec![];
    let mut typed = false;
    ctx.input_mut(|i| {
        i.events.retain(|ev| {
            let egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } = ev else { return true };
            let Some(cmd) = lookup(*key, *physical_key, *modifiers, editor) else { return true };
            // Outside macOS a terminal needs plain Ctrl shortcuts for itself.
            if terminal && !MAC && !modifiers.shift && !matches!(cmd, Cmd::ToggleTerminal | Cmd::ToggleAssistant | Cmd::NextTab | Cmd::Palette) {
                return true;
            }
            typed |= modifiers.alt && !modifiers.command;
            out.push(cmd);
            false
        });
        // On a Mac, Option and a letter also type a symbol. The command replaces it.
        if typed { i.events.retain(|e| !matches!(e, egui::Event::Text(_))); }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_unique() {
        let mut seen: Vec<(Modifiers, Key)> = vec![];
        for e in COMMANDS {
            for k in e.keys {
                assert!(!seen.contains(k), "{} reuses a shortcut", e.title);
                seen.push(*k);
            }
        }
    }

    #[test]
    fn shift_tells_commands_apart() {
        let held = |shift| Modifiers { shift, ctrl: !MAC, mac_cmd: MAC, command: true, alt: false };
        assert_eq!(lookup(Key::P, None, held(false), true), Some(Cmd::QuickOpen));
        assert_eq!(lookup(Key::P, None, held(true), true), Some(Cmd::Palette));
        assert_eq!(lookup(Key::Slash, None, held(true), true), Some(Cmd::Comment), "AZERTY types / with Shift");
        assert_eq!(lookup(Key::Slash, None, held(false), false), None);
    }
}
