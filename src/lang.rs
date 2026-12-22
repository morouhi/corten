//! What the editor knows about each file type.

use eframe::egui::Color32;
use std::path::Path;

pub struct Lang {
    pub name: &'static str,
    /// Start of a comment, and its end where the language has only block comments.
    pub comment: Option<(&'static str, Option<&'static str>)>,
    /// A line ending with a colon opens a block.
    pub colon: bool,
    /// Short text drawn as the file icon.
    pub badge: &'static str,
    pub color: u32,
}

const SLASH: Option<(&str, Option<&str>)> = Some(("//", None));
const HASH: Option<(&str, Option<&str>)> = Some(("#", None));
const HTML: Option<(&str, Option<&str>)> = Some(("<!--", Some("-->")));
const CSS: Option<(&str, Option<&str>)> = Some(("/*", Some("*/")));

const fn l(name: &'static str, comment: Option<(&'static str, Option<&'static str>)>, badge: &'static str, color: u32) -> Lang {
    Lang { name, comment, colon: false, badge, color }
}

static TEXT: Lang = l("Plain Text", None, "", 0x9d9d9d);

#[rustfmt::skip]
static LANGS: &[(&[&str], Lang)] = &[
    (&["rs"], l("Rust", SLASH, "rs", 0xd9845b)),
    (&["js", "mjs", "cjs"], l("JavaScript", SLASH, "JS", 0xd4b63c)),
    (&["jsx"], l("JavaScript JSX", SLASH, "JS", 0x4fb6d3)),
    (&["ts", "mts", "cts"], l("TypeScript", SLASH, "TS", 0x4a90d9)),
    (&["tsx"], l("TypeScript JSX", SLASH, "TS", 0x4fb6d3)),
    (&["py", "pyw", "pyi"], Lang { name: "Python", comment: HASH, colon: true, badge: "py", color: 0x5a9fd4 }),
    (&["php"], l("PHP", SLASH, "php", 0x9a86d8)),
    (&["dart"], l("Dart", SLASH, "D", 0x3fb0c9)),
    (&["kt", "kts"], l("Kotlin", SLASH, "K", 0xb07ce8)),
    (&["java"], l("Java", SLASH, "J", 0xd4675a)),
    (&["swift"], l("Swift", SLASH, "sw", 0xe8764b)),
    (&["go"], l("Go", SLASH, "go", 0x4fb6d3)),
    (&["c", "h"], l("C", SLASH, "C", 0x6f9fd8)),
    (&["cpp", "cc", "cxx", "hpp", "hh"], l("C++", SLASH, "C+", 0x6f9fd8)),
    (&["cs"], l("C#", SLASH, "C#", 0x7fb45f)),
    (&["rb"], l("Ruby", HASH, "rb", 0xd4675a)),
    (&["lua"], l("Lua", Some(("--", None)), "lua", 0x6f8fe0)),
    (&["sh", "bash", "zsh", "bashrc", "zshrc", "profile"], l("Shell Script", HASH, "$", 0x89b86a)),
    (&["html", "htm"], l("HTML", HTML, "<>", 0xe07a4b)),
    (&["xml", "svg", "plist"], l("XML", HTML, "<>", 0xd9945b)),
    (&["vue"], l("Vue", HTML, "V", 0x5fbf8a)),
    (&["svelte"], l("Svelte", HTML, "S", 0xe8653f)),
    (&["css"], l("CSS", CSS, "#", 0x5a9fd4)),
    (&["scss", "sass", "less"], l("SCSS", SLASH, "#", 0xd673a5)),
    (&["json", "jsonc", "webmanifest"], l("JSON", SLASH, "{}", 0xc9b14a)),
    (&["toml"], l("TOML", HASH, "T", 0xb0785a)),
    (&["yml", "yaml"], l("YAML", HASH, "Y", 0xb07ce8)),
    (&["md", "markdown", "mdx"], l("Markdown", HTML, "M", 0x5a9fd4)),
    (&["sql"], l("SQL", Some(("--", None)), "sql", 0xd68fb0)),
    (&["dockerfile"], l("Dockerfile", HASH, "D", 0x4a90d9)),
    (&["makefile", "mk"], l("Makefile", HASH, "M", 0xb0785a)),
    (&["env", "ini", "conf", "cfg", "properties", "gitignore", "editorconfig", "gitattributes", "dockerignore"], l("Properties", HASH, "=", 0x9d9d9d)),
    (&["lock"], l("Lock File", HASH, "", 0x9d9d9d)),
    (&["txt", "log"], l("Plain Text", None, "", 0x9d9d9d)),
    (&["png", "jpg", "jpeg", "gif", "webp", "ico", "icns", "bmp"], l("Image", None, "img", 0xa98bd4)),
];

/// The part of a file name used to recognise its type.
pub fn key(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    match path.extension() {
        Some(e) => {
            // .env.local and Dockerfile.dev take their type from the first part.
            if name.starts_with(".env") { return "env".into(); }
            if name.starts_with("dockerfile") { return "dockerfile".into(); }
            e.to_string_lossy().to_lowercase()
        }
        None => name.trim_start_matches('.').to_string(),
    }
}

pub fn of(path: Option<&Path>) -> &'static Lang {
    let Some(path) = path else { return &TEXT };
    let k = key(path);
    LANGS.iter().find(|(keys, _)| keys.contains(&k.as_str())).map_or(&TEXT, |(_, l)| l)
}

impl Lang {
    /// Badge colour that stays readable on both themes.
    pub fn color(&self, dark: bool) -> Color32 {
        let c = Color32::from_rgb((self.color >> 16) as u8, (self.color >> 8) as u8, self.color as u8);
        if dark { c } else { c.lerp_to_gamma(Color32::BLACK, 0.28) }
    }
}
