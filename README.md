# Corten

A fast, open source code editor written in Rust. It has the layout and shortcuts you know from VS Code, in one native program with no browser engine inside.

![Corten with a Rust project open](docs/screenshot.png)

> **Status:** early version (0.2). It is good enough to edit real files, but it has no code completion or extensions yet. See the [roadmap](#roadmap).

## Features

- **Files:** folder tree with rename, delete to the trash, tabs, preview tabs, and your last session restored at start
- **Nothing lost:** unsaved text comes back after a crash, and Corten asks before it overwrites a file another program has changed
- **Editing:** multiple cursors, automatic indentation and brackets, move and copy lines, comment toggle, undo that knows when you are back at the saved text
- **Find and replace** in a file, and **search across the folder**, with regular expressions. Search skips what `.gitignore` lists
- **Command palette** and fuzzy file picker
- **Terminal:** a real shell with colours, history and several sessions
- **Git:** changed files in the tree, change marks beside the line numbers, stage, unstage and commit
- **Highlighting** for about 200 languages and file formats
- **AI assistants:** Claude Code and Codex in a panel beside your code
- **Minimap**, indent guides, bracket matching, dark and light themes

## Download

**macOS 11 or newer, Intel and Apple silicon:** [Corten-macOS.dmg](https://github.com/morouhi/corten/releases/latest/download/Corten-macOS.dmg)

1. Open the file and drag Corten into Applications.
2. Open Corten. The first time, macOS says it cannot verify the developer, because Corten is not registered with Apple's paid developer program. Close the message.
3. If you trust this download, go to System Settings > Privacy & Security, scroll down and choose **Open Anyway**. macOS asks only once.

If you would rather not do that, build Corten yourself as described below.

A Windows download is planned. Until then, build it from source.

## Build from source

You need [Rust](https://rustup.rs) 1.95 or newer (`rustup update stable`).

```sh
git clone https://github.com/morouhi/corten
cd corten
cargo install --path .
corten path/to/project
```

On Debian or Ubuntu, first run `sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev`.

## AI assistants

The panel on the right (⌥⌘I, or the sparkles button) runs **Claude Code** or **Codex** in your open folder. Corten starts the official command line programs, so you need to install them and sign in with your own account. If one is missing, the panel shows its install command.

Select some code and press ⌥K to mention those lines to the assistant. When it edits a file you have open, Corten shows the new version within a few seconds, unless you have unsaved changes in it.

These assistants can read and change your files and run commands, and they send code to their makers. Read what they ask before you approve it. Corten itself sends nothing.

Corten is not made by or affiliated with Anthropic or OpenAI.

## Shortcuts

On Windows and Linux, use Ctrl where the table says ⌘, except where a second shortcut is given.

| Action | Keys |
| --- | --- |
| Command palette | ⇧⌘P or F1 |
| Go to file | ⌘P |
| Go to line | ⌃G |
| Search in files | ⇧⌘F |
| Find / replace | ⌘F / ⌥⌘F (Ctrl+H) |
| Toggle terminal | ⌃` |
| Toggle side bar | ⌘B |
| Toggle AI assistants | ⌥⌘I |
| Mention selection to the assistant | ⌥K |
| Add next occurrence | ⌘D |
| Select all occurrences | ⇧⌘L |
| Add cursor above / below | ⌥⌘↑ / ⌥⌘↓, or Alt+click |
| Move / copy line | ⌥↑ ⌥↓ / ⇧⌥↑ ⇧⌥↓ |
| Toggle comment | ⌘/ |
| Delete line | ⇧⌘K |

All commands and their keys are in the command palette.

## Settings

Press ⌘, to open `settings.json`. Changes apply when you save it.

| Setting | Default | |
| --- | --- | --- |
| `theme` | `"dark"` | `"dark"` or `"light"` |
| `font_size` | `13.0` | |
| `terminal_font_size` | `12.5` | |
| `tab_size` | `4` | used when a file does not show its own |
| `minimap` | `true` | |
| `auto_save` | `false` | saves when you switch tab or app |
| `trim_trailing_whitespace` | `false` | on save |
| `final_newline` | `false` | on save |
| `claude_command`, `codex_command` | `"claude"`, `"codex"` | programs started in the assistant panel |

## Roadmap

1. Language servers: completion, errors, go to definition
2. Split editors and a diff view
3. Replace across files, word wrap, code folding
4. Custom shortcuts and themes
5. Extensions

## How it is built

| File | Contents |
| --- | --- |
| `buffer.rs` | text, cursors, editing, undo; no UI code |
| `highlight.rs` | syntax colours, updated as you type |
| `editor.rs` | the text editor widget |
| `app.rs` | window, tabs, commands |
| `panels.rs` | explorer, search and git side bars |
| `overlays.rs` | palette, find box, dialogs |
| `assistant.rs` | the AI assistants and how to start them |
| `terminal.rs`, `git.rs`, `search.rs`, `backup.rs` | what the names say |
| `commands.rs`, `theme.rs`, `lang.rs`, `settings.rs` | shortcuts, colours, file types, settings |

It stands on [egui](https://github.com/emilk/egui), [ropey](https://github.com/cessen/ropey), [syntect](https://github.com/trishume/syntect), [two-face](https://github.com/CosmicHorrorDev/two-face), [vt100](https://github.com/doy/vt100-rust) and [portable-pty](https://github.com/wezterm/wezterm).

## Making a macOS release

On a Mac, run `./packaging/macos.sh`. It creates `dist/Corten-macOS.dmg`, which you attach to a new release on GitHub.

## Contributing

Issues and pull requests are welcome. Please run `cargo test` and `cargo clippy` before you open one.

## License

MIT, see [LICENSE](LICENSE). The bundled fonts have their own licenses in `assets/`: Inter and JetBrains Mono (SIL Open Font License) and Lucide (ISC).

Corten is an independent project. It is not affiliated with Microsoft or Visual Studio Code.
