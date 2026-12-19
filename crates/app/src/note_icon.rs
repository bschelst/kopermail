// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only
//! The kopermail logo in the desktop notifications (new mail, reminders, ...).
//!
//! A icon name from the theme ("kopermail") only works when the icon is installed,
//! a AppImage or a binary in ~/.local/bin has none. So the logo is written once as
//! png in the cache folder and the notification gets that full path. The name of the
//! theme stays the fallback when that file can not be made.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// the name in the icon theme and of the .desktop file
pub(crate) const THEME_NAME: &str = "kopermail";

/// 128px: sharp on a hidpi notification, small enough to write at every start
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/icons/kopermail-128.png");

/// The icon for the notification: the full path of the logo png, else the theme name.
pub(crate) fn icon() -> &'static str {
    static ICON: OnceLock<String> = OnceLock::new();
    ICON.get_or_init(|| {
        let made = settings::project_dirs()
            .map_err(|e| e.to_string())
            .and_then(|d| write_logo(d.cache_dir()));
        match made {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(e) => {
                tracing::debug!("notification logo not written, the theme icon is used: {e}");
                THEME_NAME.to_owned()
            }
        }
    })
}

/// writes the logo in `dir` when it is not there yet or not the same, gives its path
fn write_logo(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("kopermail-note.png");
    if std::fs::read(&path).is_ok_and(|b| b == LOGO_PNG) {
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // via a temp file: a notification half way the write shows no broken picture
    let tmp = dir.join(format!("kopermail-note.{}.tmp", std::process::id()));
    std::fs::write(&tmp, LOGO_PNG).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(path)
}

/// the logo on a notify-rust notification, and the app it belongs to
#[cfg(target_os = "linux")]
pub(crate) fn apply(note: &mut notify_rust::Notification) {
    note.icon(icon())
        .hint(notify_rust::Hint::DesktopEntry(THEME_NAME.to_owned()));
}

/// windows: without a app id of our own the toast says "Windows PowerShell". The id
/// is registered once for the user with our name and logo (no shortcut needed)
#[cfg(windows)]
pub(crate) fn apply(note: &mut notify_rust::Notification) {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let ok = *REGISTERED.get_or_init(|| crate::file_assoc::register_note_app(icon()));
    if ok {
        note.app_id(crate::file_assoc::NOTE_APP_ID);
    }
}

/// macOS: the bundle id is set at the start (main.rs), the icon is the one of the app
#[cfg(target_os = "macos")]
pub(crate) fn apply(_note: &mut notify_rust::Notification) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_written_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("kopermail-note-test-{}", std::process::id()));
        let p = write_logo(&dir).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), LOGO_PNG);
        // a second time: same path, no temp file left
        assert_eq!(write_logo(&dir).unwrap(), p);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
