// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Windows: the data folder (mail cache, browser profiles, accounts, logs) goes out of
//! Roaming AppData to Local, once. In Roaming a roaming profile copied the whole cache
//! and a browser at every logon. On linux and mac both are the same folder, nothing
//! happens there.
//!
//! A mark file in Local says the move is done, from then Local is the one for good. Not
//! "is there still something in Roaming", that flipped back when an old copy made a
//! folder there again.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// in Local after the move (or at a new install): Local is the data folder
const MOVED_MARK: &str = ".moved-from-roaming";
/// in the config folder, not in a folder that moves: one start at a time does the move
const MOVE_LOCK: &str = "data-move.lock";

/// What a move gave.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MoveError {
    /// nothing moved, all stays in Roaming (a file open, a name in both, a network share)
    Kept(String),
    /// some moved and putting them back failed: half here and half there
    Split(String),
}

/// The data folder, decided once per run so all parts of the app use the same one.
pub(crate) fn data_dir(roaming: &Path, local: &Path) -> PathBuf {
    static PICKED: OnceLock<PathBuf> = OnceLock::new();
    PICKED.get_or_init(|| pick(roaming, local)).clone()
}

pub(crate) fn pick(roaming: &Path, local: &Path) -> PathBuf {
    // a roaming folder we can not read (offline share) counts as full: stay there
    if roaming == local || local.join(MOVED_MARK).exists() || matches!(has_entries(roaming), Ok(false)) {
        local.to_path_buf()
    } else {
        roaming.to_path_buf()
    }
}

/// Only "not there" is empty, any other error is not: else the mark came and the mail
/// stayed behind in a folder that was just offline.
fn has_entries(dir: &Path) -> std::io::Result<bool> {
    match fs::read_dir(dir) {
        Ok(mut r) => Ok(r.next().is_some()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The move at start, before anything opens the cache. Err only when the data is split
/// over both folders: then the app may not start, it would make a new empty cache.
pub(crate) fn migrate(roaming: &Path, local: &Path, config: &Path) -> Result<(), String> {
    if roaming == local || local.join(MOVED_MARK).exists() {
        return Ok(());
    }
    // the app and the terminal version started together: the second one waits here
    let _lock = match lock(config) {
        Ok(l) => l,
        Err(e) => {
            say(&format!("data move skipped, no lock: {e}"));
            return Ok(());
        }
    };
    // the other one did it while we waited
    if local.join(MOVED_MARK).exists() {
        return Ok(());
    }
    let full = match has_entries(roaming) {
        Ok(full) => full,
        Err(e) => {
            say(&format!("data stays in {}, can not read it: {e}", roaming.display()));
            return Ok(());
        }
    };
    if full {
        match move_entries(roaming, local, |a, b| fs::rename(a, b)) {
            Ok(()) => say(&format!("moved {} to {}", roaming.display(), local.display())),
            Err(MoveError::Kept(e)) => {
                say(&format!("data stays in {}: {e}", roaming.display()));
                return Ok(());
            }
            Err(MoveError::Split(e)) => return Err(e),
        }
    }
    mark(local);
    // empty now, a error is fine: the mark decides, not this folder
    let _ = fs::remove_dir(roaming);
    Ok(())
}

fn lock(config: &Path) -> std::io::Result<fs::File> {
    fs::create_dir_all(config)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(config.join(MOVE_LOCK))?;
    f.lock()?;
    Ok(f)
}

fn mark(local: &Path) {
    if let Err(e) = fs::create_dir_all(local).and_then(|()| fs::write(local.join(MOVED_MARK), b"")) {
        say(&format!("cannot write the move mark in {}: {e}", local.display()));
    }
}

/// The log is not up yet at this point of the start, so also on stderr.
fn say(msg: &str) {
    tracing::warn!("{msg}");
    eprintln!("kopermail: {msg}");
}

/// Everything of `from` into `to`, one by one. Local has already own folders (handover,
/// speech), so no rename of the whole folder. A name in both, or a move that fails (a
/// file still open, a other drive), puts back what was moved.
/// `rename` is `fs::rename`, a test gives one that fails on purpose.
pub(crate) fn move_entries(
    from: &Path,
    to: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), MoveError> {
    let kept = |e: String| MoveError::Kept(e);
    let mut names = Vec::new();
    // a entry we can not read stays behind silent otherwise, then roaming never empties
    for e in fs::read_dir(from).map_err(|e| kept(e.to_string()))? {
        names.push(e.map_err(|e| kept(e.to_string()))?.file_name());
    }
    // a fixed order, the database itself as last
    names.sort_by_key(|n| (n.to_string_lossy().starts_with("mail.db"), n.clone()));
    // symlink_metadata: a link counts as there, also when it points nowhere
    if let Some(n) = names.iter().find(|n| fs::symlink_metadata(to.join(n)).is_ok()) {
        return Err(kept(format!("{} is in both folders", n.to_string_lossy())));
    }
    fs::create_dir_all(to).map_err(|e| kept(e.to_string()))?;
    let mut moved: Vec<&std::ffi::OsString> = Vec::new();
    for n in &names {
        if let Err(e) = rename(&from.join(n), &to.join(n)) {
            let why = format!("{}: {e}", n.to_string_lossy());
            let stuck: Vec<String> = moved
                .iter()
                .rev()
                .filter(|b| rename(&to.join(b), &from.join(b)).is_err())
                .map(|b| b.to_string_lossy().into_owned())
                .collect();
            if stuck.is_empty() {
                return Err(kept(why));
            }
            return Err(MoveError::Split(format!(
                "the data folder is half moved ({why}), {} are in {} already. Close every \
                 Kopermail and start again, the rest moves then",
                stuck.join(", "),
                to.display()
            )));
        }
        moved.push(n);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(t: &tempfile::TempDir) -> (PathBuf, PathBuf, PathBuf) {
        (t.path().join("roam"), t.path().join("local"), t.path().join("config"))
    }

    #[test]
    fn the_cache_moves_out_of_roaming_once_and_stays_there() {
        let t = tempfile::tempdir().unwrap();
        let (roam, local, config) = dirs(&t);
        fs::create_dir_all(roam.join("accounts")).unwrap();
        fs::write(roam.join("mail.db"), b"x").unwrap();
        // local has its own folders already
        fs::create_dir_all(local.join("handover")).unwrap();
        assert_eq!(pick(&roam, &local), roam);
        migrate(&roam, &local, &config).unwrap();
        assert!(local.join("mail.db").exists() && local.join("accounts").is_dir());
        assert!(!roam.exists());
        assert_eq!(pick(&roam, &local), local);
        // a old copy makes a folder in roaming again: local stays the one
        fs::create_dir_all(roam.join("logs")).unwrap();
        assert_eq!(pick(&roam, &local), local);
        migrate(&roam, &local, &config).unwrap();
        assert!(roam.join("logs").exists(), "after the mark nothing moves anymore");
    }

    #[test]
    fn a_new_install_gets_local_and_the_mark() {
        let t = tempfile::tempdir().unwrap();
        let (roam, local, config) = dirs(&t);
        assert_eq!(pick(&roam, &local), local);
        migrate(&roam, &local, &config).unwrap();
        assert!(local.join(MOVED_MARK).exists());
        // same folder (linux, mac): no mark, nothing
        let t2 = tempfile::tempdir().unwrap();
        let one = t2.path().join("data");
        migrate(&one, &one, &config).unwrap();
        assert!(!one.exists());
        assert_eq!(pick(&one, &one), one);
    }

    #[test]
    fn a_name_in_both_folders_moves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (roam, local, config) = dirs(&t);
        fs::create_dir_all(&roam).unwrap();
        fs::create_dir_all(&local).unwrap();
        fs::write(roam.join("a.log"), b"1").unwrap();
        fs::write(roam.join("mail.db"), b"old").unwrap();
        fs::write(local.join("mail.db"), b"new").unwrap();
        assert!(matches!(move_entries(&roam, &local, |a, b| fs::rename(a, b)), Err(MoveError::Kept(_))));
        // kept is no error for the start, roaming stays the one
        migrate(&roam, &local, &config).unwrap();
        assert_eq!(fs::read(roam.join("mail.db")).unwrap(), b"old");
        assert!(roam.join("a.log").exists() && !local.join("a.log").exists());
        assert!(!local.join(MOVED_MARK).exists());
        assert_eq!(pick(&roam, &local), roam);
    }

    fn three_in_roaming(t: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let (roam, local, _) = dirs(t);
        fs::create_dir_all(roam.join("accounts")).unwrap();
        fs::write(roam.join("a.log"), b"1").unwrap();
        fs::write(roam.join("mail.db"), b"db").unwrap();
        (roam, local)
    }

    #[test]
    fn a_failed_move_halfway_puts_the_first_ones_back() {
        let t = tempfile::tempdir().unwrap();
        let (roam, local) = three_in_roaming(&t);
        // mail.db goes last and fails, like a database still open
        let r = move_entries(&roam, &local, |a, b| {
            if a.ends_with("mail.db") {
                Err(std::io::Error::other("in use"))
            } else {
                fs::rename(a, b)
            }
        });
        assert!(matches!(r, Err(MoveError::Kept(_))), "{r:?}");
        for n in ["accounts", "a.log", "mail.db"] {
            assert!(roam.join(n).exists() && !local.join(n).exists(), "{n}");
        }
    }

    #[test]
    fn a_failed_put_back_is_a_split_and_names_what_moved() {
        let t = tempfile::tempdir().unwrap();
        let (roam, local) = three_in_roaming(&t);
        // the way back fails too: accounts and a.log stay in local
        let r = move_entries(&roam, &local, |a, b| {
            if a.ends_with("mail.db") || a.starts_with(&local) {
                Err(std::io::Error::other("in use"))
            } else {
                fs::rename(a, b)
            }
        });
        let Err(MoveError::Split(msg)) = r else { panic!("{r:?}") };
        assert!(msg.contains("accounts") && msg.contains("a.log"), "{msg}");
        // the rest moves at the next start: no name is in both
        assert!(move_entries(&roam, &local, |a, b| fs::rename(a, b)).is_ok());
        assert!(local.join("mail.db").exists() && local.join("accounts").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_roaming_folder_we_can_not_read_is_not_empty() {
        use std::os::unix::fs::PermissionsExt as _;
        let t = tempfile::tempdir().unwrap();
        let (roam, local, config) = dirs(&t);
        fs::create_dir_all(&roam).unwrap();
        fs::write(roam.join("mail.db"), b"db").unwrap();
        fs::set_permissions(&roam, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&roam).is_ok();
        let picked = pick(&roam, &local);
        migrate(&roam, &local, &config).unwrap();
        let marked = local.join(MOVED_MARK).exists();
        fs::set_permissions(&roam, fs::Permissions::from_mode(0o700)).unwrap();
        // root reads it anyway, then there is nothing to check
        if readable {
            return;
        }
        assert_eq!(picked, roam);
        assert!(!marked && roam.join("mail.db").exists());
    }
}
