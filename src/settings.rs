//! Settings the user can edit, and the session restored at start.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// "dark" or "light"
    pub theme: String,
    pub font_size: f32,
    pub terminal_font_size: f32,
    /// Used when a file does not show which size it uses.
    pub tab_size: usize,
    pub minimap: bool,
    /// Save a file when another one or another app gets the focus.
    pub auto_save: bool,
    pub trim_trailing_whitespace: bool,
    pub final_newline: bool,
    /// Programs started in the assistant panel.
    pub claude_command: String,
    pub codex_command: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            font_size: 13.0,
            terminal_font_size: 12.5,
            tab_size: 4,
            minimap: true,
            auto_save: false,
            trim_trailing_whitespace: false,
            final_newline: false,
            claude_command: "claude".into(),
            codex_command: "codex".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Session {
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub active: usize,
    pub expanded: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub sidebar_hidden: bool,
}

pub fn dir() -> PathBuf {
    // CORTEN_CONFIG_DIR keeps tests and portable copies away from the real settings.
    if let Some(d) = std::env::var_os("CORTEN_CONFIG_DIR") {
        return d.into();
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("corten")
}
pub fn settings_path() -> PathBuf {
    dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Result<Self, String> {
        match std::fs::read_to_string(settings_path()) {
            Ok(s) => serde_json::from_str::<Self>(&s).map(Self::checked).map_err(|e| format!("settings.json: {e}")),
            Err(_) => Ok(Self::default()),
        }
    }
    fn checked(mut self) -> Self {
        self.font_size = self.font_size.clamp(6.0, 60.0);
        self.terminal_font_size = self.terminal_font_size.clamp(6.0, 60.0);
        self.tab_size = self.tab_size.clamp(1, 16);
        self
    }
    pub fn save(&self) -> std::io::Result<()> {
        write("settings.json", &serde_json::to_string_pretty(self).unwrap_or_default())
    }
}

impl Session {
    pub fn load() -> Self {
        std::fs::read_to_string(dir().join("session.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let _ = write("session.json", &serde_json::to_string_pretty(self).unwrap_or_default());
    }
}

fn write(name: &str, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir())?;
    std::fs::write(dir().join(name), format!("{text}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_and_odd_values() {
        let s: Settings = serde_json::from_str(r#"{"font_size": 900, "tab_size": 0}"#).unwrap();
        let s = s.checked();
        assert_eq!((s.font_size, s.tab_size, s.theme.as_str()), (60.0, 1, "dark"));
    }
}
