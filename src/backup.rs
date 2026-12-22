//! Copies of unsaved text, so that a crash or a forced quit loses nothing.
//!
//! Each running window keeps one file. A new window takes over the files of
//! windows that are gone.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub path: Option<PathBuf>,
    pub text: String,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    /// The window closed; there is no need to wait.
    closed: bool,
    items: Vec<Item>,
}

/// A window that has not touched its file for this long is gone.
const GONE: Duration = Duration::from_secs(20);

fn folder() -> PathBuf {
    crate::settings::dir().join("backups")
}
fn own(dir: &Path) -> PathBuf {
    dir.join(format!("{}.json", std::process::id()))
}

pub fn write(items: Vec<Item>, closed: bool) {
    write_in(&folder(), items, closed);
}
fn write_in(dir: &Path, items: Vec<Item>, closed: bool) {
    let file = own(dir);
    if items.is_empty() {
        let _ = std::fs::remove_file(file);
        return;
    }
    let Ok(text) = serde_json::to_string(&File { closed, items }) else { return };
    // Unsaved text can be private, so keep other users of the computer out.
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let tmp = file.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}

/// Text left behind by windows that are gone. Their files are removed.
pub fn take() -> Vec<Item> {
    take_in(&folder())
}
fn take_in(dir: &Path) -> Vec<Item> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") { continue; }
        let Some(f) = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<File>(&s).ok()) else { continue };
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > GONE);
        if f.closed || old {
            out.extend(f.items);
            let _ = std::fs::remove_file(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_from_closed_windows() {
        let d = std::env::temp_dir().join(format!("corten-backup-{}", std::process::id()));
        let item = Item { path: None, text: "draft".into() };
        write_in(&d, vec![item.clone()], false);
        assert!(take_in(&d).is_empty(), "the window is still open");
        write_in(&d, vec![item.clone()], true);
        assert_eq!(take_in(&d), vec![item]);
        assert!(take_in(&d).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
