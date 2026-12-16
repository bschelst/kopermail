// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which browsers are on this machine and which one is used.

use super::*;

/// A browser family to pick by name (the gateway settings), in stead of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Edge,
    Chrome,
    Chromium,
}

impl BrowserKind {
    pub const ALL: [BrowserKind; 3] = [Self::Edge, Self::Chrome, Self::Chromium];

    pub fn name(self) -> &'static str {
        match self {
            Self::Edge => "edge",
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
        }
    }

    pub fn display(self) -> &'static str {
        match self {
            Self::Edge => "Microsoft Edge",
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(text.trim()))
    }

    /// Which family a known install path is. Chromium on windows is also chrome.exe,
    /// its folder tells it.
    pub fn of_path(path: &Path) -> Option<Self> {
        let p = path.to_string_lossy().to_ascii_lowercase();
        if p.contains("edge") {
            Some(Self::Edge)
        } else if p.contains("chromium") {
            Some(Self::Chromium)
        } else if p.contains("chrome") {
            Some(Self::Chrome)
        } else {
            None
        }
    }
}

/// The flatpak exports: system wide and per user.
fn flatpak_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/var/lib/flatpak/exports/bin")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/bin"));
    }
    dirs
}

/// The app id when `exe` is the export of a known flatpak browser.
pub(crate) fn flatpak_app(exe: &Path) -> Option<&'static str> {
    let dir = exe.parent()?;
    if !dir.ends_with("flatpak/exports/bin") {
        return None;
    }
    let name = exe.file_name()?.to_str()?;
    FLATPAK_APPS.iter().copied().find(|a| *a == name)
}

/// The first installed browser of this family.
pub fn find_browser_kind(kind: BrowserKind) -> Option<PathBuf> {
    find_browsers()
        .into_iter()
        .find(|p| BrowserKind::of_path(p) == Some(kind))
}

fn candidates() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = CANDIDATES.iter().map(PathBuf::from).collect();
    if cfg!(windows) {
        list.extend(WINDOWS_BROWSERS.iter().filter_map(|(var, rel)| {
            std::env::var_os(var).map(|base| PathBuf::from(base).join(rel))
        }));
    }
    if cfg!(target_os = "macos")
        && let Some(home) = std::env::var_os("HOME")
    {
        list.extend(MAC_USER_APPS.iter().map(|rel| PathBuf::from(&home).join(rel)));
    }
    if cfg!(target_os = "linux") {
        for dir in flatpak_dirs() {
            list.extend(FLATPAK_APPS.iter().map(|a| dir.join(a)));
        }
    }
    list
}

pub fn find_browser(preferred: Option<&Path>) -> Option<PathBuf> {
    // inside a flatpak: the files of the host (crate::host)
    if let Some(p) = preferred.filter(|p| crate::host::is_file(p)) {
        return Some(p.to_path_buf());
    }
    candidates()
        .into_iter()
        .find(|p| crate::host::is_file(p) && !is_snap(p))
}

/// Every usable browser of the known places, for the pick list in Settings.
pub fn find_browsers() -> Vec<PathBuf> {
    candidates()
        .into_iter()
        .filter(|p| crate::host::is_file(p) && !is_snap(p))
        .collect()
}

/// Ubuntu ships `chromium-browser` as a small script that starts the snap, so look inside too.
pub(crate) fn is_snap(path: &Path) -> bool {
    const MAX_SCRIPT: u64 = 64 * 1024;
    // /snap/bin/x is a symlink to /usr/bin/snap, after canonicalize the /snap part is gone
    if path.starts_with("/snap") {
        return true;
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if resolved.starts_with("/snap")
        || resolved.starts_with("/usr/lib/snapd")
        || resolved == Path::new("/usr/bin/snap")
    {
        return true;
    }
    let small = std::fs::metadata(&resolved).is_ok_and(|m| m.len() <= MAX_SCRIPT);
    small
        && std::fs::read(&resolved)
            .is_ok_and(|b| b.starts_with(b"#!") && String::from_utf8_lossy(&b).contains("/snap/"))
}
