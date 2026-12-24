// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! User settings, stored as json in the config dir.

mod account_groups;
mod auto_copies;
mod colour_rules;
mod contact_groups;
mod dav;
mod data_move;
mod emoji;
mod folder_look;
mod forget_account;
mod folder_prefs;
mod gateways;
mod list_columns;
mod local_rules;
mod model;
mod net_folders;
mod panes;
mod pgp;
mod privacy;
mod search_folders;
pub mod on_disk;
pub mod secret_names;
mod senders;
mod shortcuts;
mod smime;
mod sync_plan;
mod teams_account;
mod templates;
mod translate;
mod user_theme;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub use account_groups::*;
pub use auto_copies::*;
pub use colour_rules::*;
pub use contact_groups::*;
pub use dav::*;
pub use emoji::*;
pub use folder_look::*;
pub use folder_prefs::*;
pub use gateways::*;
pub use list_columns::*;
pub use local_rules::*;
pub use model::*;
pub use net_folders::*;
pub use panes::*;
pub use pgp::*;
pub use privacy::*;
pub use search_folders::*;
pub use senders::*;
pub use shortcuts::*;
pub use smime::*;
pub use sync_plan::*;
pub use teams_account::*;
pub use templates::*;
pub use translate::*;
pub use user_theme::*;

const FILE_NAME: &str = "settings.json";

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("no config directory found for this user")]
    NoConfigDir,
    #[error("settings io: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings json: {0}")]
    Json(#[from] serde_json::Error),
}

/// used for folders, the window app id and the keyring
pub const APP_NAME: &str = "kopermail";
/// the name people see
pub const DISPLAY_NAME: &str = "Kopermail";
/// earlier names, newest first. The folders of the first one that has them move once
const OLD_APP_NAMES: [&str; 2] = ["rust-outlook", "rusty-outlook"];

pub fn project_dirs() -> Result<directories::ProjectDirs, SettingsError> {
    directories::ProjectDirs::from("", "", APP_NAME).ok_or(SettingsError::NoConfigDir)
}

/// Move config and data folders from the old app name, only when the new ones do not
/// exist yet. Never merges and never overwrites. Err: the data folder is half moved,
/// the app may not start then (it would make a new empty cache).
pub fn migrate_old_dirs() -> Result<(), String> {
    let Ok(new) = project_dirs() else {
        return Ok(());
    };
    for name in OLD_APP_NAMES {
        if let Some(old) = directories::ProjectDirs::from("", "", name) {
            move_dirs(&old, &new);
        }
    }
    // windows: the cache goes out of Roaming, after the name move above
    data_move::migrate(new.data_dir(), new.data_local_dir(), new.config_dir())
}

/// The folder of the mail cache, the browser profiles and the logs: on windows in Local
/// AppData (see `data_move`), elsewhere the normal data folder. The same all run long.
pub fn data_dir() -> Result<PathBuf, SettingsError> {
    let d = project_dirs()?;
    Ok(data_move::data_dir(d.data_dir(), d.data_local_dir()))
}

fn move_dirs(old: &directories::ProjectDirs, new: &directories::ProjectDirs) {
    for (from, to) in [
        (old.config_dir(), new.config_dir()),
        (old.data_dir(), new.data_dir()),
    ] {
        // on windows and mac config and data can be the same folder, moved once is enough
        if from.exists() && !to.exists() {
            if let Some(parent) = to.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::rename(from, to) {
                Ok(()) => tracing::info!("moved {} to {}", from.display(), to.display()),
                Err(e) => tracing::warn!("cannot move {}: {e}", from.display()),
            }
        }
    }
}

pub fn default_path() -> Result<PathBuf, SettingsError> {
    Ok(project_dirs()?.config_dir().join(FILE_NAME))
}

/// Missing file gives defaults. A broken file also gives defaults but is logged, the app must still start.
/// The broken file is copied first: the next save writes the defaults over it, the
/// accounts and rules in it would be gone then.
pub fn load(path: &Path) -> Settings {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(s) => s.sanitized(),
            Err(e) => {
                tracing::warn!(
                    "settings file {} is invalid, using defaults: {e}",
                    path.display()
                );
                keep_broken(path);
                Settings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => {
            tracing::warn!("cannot read {}: {e}", path.display());
            keep_broken(path);
            Settings::default()
        }
    }
}

fn keep_broken(path: &Path) {
    match keep_copy(path, "broken") {
        Ok(copy) => tracing::warn!("the broken settings are kept in {}", copy.display()),
        Err(e) => tracing::warn!("the broken settings could not be copied: {e}"),
    }
}

/// A copy next to the settings file with `tag` and the time in the name (before a
/// restore, or of a broken file). An older copy is never overwritten.
pub fn keep_copy(path: &Path, tag: &str) -> std::io::Result<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let copy = path.with_extension(format!("json.{tag}-{secs}"));
    fs::copy(path, &copy)?;
    Ok(copy)
}

/// Write to a temp file first and rename, so a crash never leaves half a file.
pub fn save(path: &Path, settings: &Settings) -> Result<(), SettingsError> {
    let json = serde_json::to_vec_pretty(settings)?;
    write_atomic(path, &json)
}

/// the number in the next temp name of write_atomic
static TMP_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SettingsError> {
    use std::sync::atomic::Ordering;
    let dir = path.parent().ok_or(SettingsError::NoConfigDir)?;
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    // own tmp name per write: two saves at the same moment do not write in one file.
    // create_new: a file or symlink that is already there with that name is never
    // opened (so never followed), then we take the next name
    let mut tries = 0;
    let (tmp, mut f) = loop {
        let n = TMP_NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        // only the user may read the settings (accounts and addresses are in it)
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        match opts.open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 16 => tries += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let written = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    // the rename itself on disk too, else a power cut can bring back the old file
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load(&path), Settings::default());
        let copies: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".broken-"))
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(copies[0].path()).unwrap(), b"{ not json");
    }

    #[test]
    fn no_tmp_files_stay_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        save(&path, &Settings::default()).unwrap();
        save(&path, &Settings::default()).unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![FILE_NAME.to_owned()]);
    }

    #[cfg(unix)]
    #[test]
    fn settings_are_only_for_the_user_and_a_symlink_is_not_followed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let victim = dir.path().join("victim");
        fs::write(&victim, b"keep").unwrap();
        // the names the next saves would use, all pointing to a other file
        // from the number the next save takes, other tests move it on a bit at most
        let next = TMP_NEXT.load(std::sync::atomic::Ordering::Relaxed);
        for n in next..next + 8 {
            let tmp = dir
                .path()
                .join(format!(".{FILE_NAME}.{}.{n}.tmp", std::process::id()));
            std::os::unix::fs::symlink(&victim, tmp).unwrap();
        }
        save(&path, &Settings::default()).unwrap();
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(&dir.path().join("nope.json")), Settings::default());
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE_NAME);
        let mut s = Settings::default();
        s.appearance.shade = Shade::HighContrast;
        s.mail.reading_pane = ReadingPane::Bottom;
        s.agents.commands.push(AgentCommand {
            name: "claude".into(),
            program: "claude".into(),
            args: vec![],
        });
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
    }

    #[test]
    fn the_focus_edge_is_off_until_you_ask_for_it() {
        // a settings file of before has no such key
        let old: Settings = serde_json::from_str(r#"{"appearance": {"compact": true}}"#).unwrap();
        assert!(old.appearance.compact && !old.appearance.focus_edge);
    }

    #[test]
    fn broken_json_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(&path, r#"{"appearance":{"shade":"light"}}"#).unwrap();
        let s = load(&path);
        assert_eq!(s.appearance.shade, Shade::Light);
        assert_eq!(s.appearance.font_size, 14.0);
        assert!(!s.mcp.enabled);
    }

    #[test]
    fn sanitize_clamps_bad_values() {
        let mut s = Settings::default();
        s.appearance.font_size = f32::NAN;
        s.appearance.scheme = " ".into();
        s.general.browser = Some("relative/chrome".into());
        s.mail.sync_days = 0;
        s.mail.mark_read_after_secs = 9999;
        s.mail.text_zoom = 9999;
        s.mcp.port = 80;
        s.storage.max_cached_bodies = 1;
        s.agents.commands = vec![
            AgentCommand {
                name: "".into(),
                program: "x".into(),
                args: vec![],
            },
            AgentCommand {
                name: "ok".into(),
                program: "codex".into(),
                args: vec!["--x".into()],
            },
        ];
        let s = s.sanitized();
        assert_eq!(s.appearance.font_size, 14.0);
        assert_eq!(s.appearance.scheme, "rusty");
        assert_eq!(s.general.browser, None);
        assert_eq!(s.mail.sync_days, MIN_SYNC_DAYS);
        assert_eq!(s.mail.mark_read_after_secs, MAX_MARK_READ_SECS);
        assert_eq!(s.mail.text_zoom, MAX_TEXT_ZOOM);
        assert_eq!(s.mcp.port, DEFAULT_MCP_PORT);
        assert_eq!(s.storage.max_cached_bodies, MIN_CACHED_BODIES);
        assert_eq!(s.agents.commands.len(), 1);
    }

    #[test]
    fn old_mcp_folders_go_to_the_first_account() {
        let mut s = Settings::default();
        s.mcp.allowed_folders = vec!["inbox".into()];
        let s = s.sanitized();
        assert!(s.mcp.allowed_folders.is_empty());
        assert_eq!(s.mcp.folders_of("primary"), ["inbox".to_string()]);
        let mut m = s.mcp.clone();
        m.toggle_folder("a2", "x");
        assert_eq!(m.folders_of("a2"), ["x".to_string()]);
        m.toggle_folder("a2", "x");
        assert!(m.folders_of("a2").is_empty());
        assert_eq!(
            m.allowed.len(),
            1,
            "an account without folders goes from the list"
        );
    }

    #[test]
    fn own_title_is_short_and_clean() {
        assert_eq!(
            clean_title("  Mail\n of Bart "),
            Some("Mail of Bart".into())
        );
        assert_eq!(clean_title("   "), None);
        assert_eq!(
            clean_title(&"x".repeat(80)).map(|t| t.len()),
            Some(MAX_TITLE)
        );
    }

    #[test]
    fn muted_accounts() {
        let g = General {
            muted: vec![
                AccountMute {
                    account: "a".into(),
                    until: 0,
                },
                AccountMute {
                    account: "b".into(),
                    until: 100,
                },
            ],
            ..General::default()
        };
        assert!(g.is_muted("a", 5_000), "for good");
        assert!(
            g.is_muted("b", 50) && !g.is_muted("b", 150),
            "until its time"
        );
        assert!(!g.is_muted("c", 0));
    }
}
