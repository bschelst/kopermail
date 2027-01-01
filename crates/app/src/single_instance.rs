// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Only one window app per user. Two of them on one mail.db and one browser profile
//! mix up the cache and the outbox (on windows close to tray hides the first one, so a
//! second start was easy). The terminal version shares the cache on purpose, it takes
//! no lock.

use lang::tr;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

const LOCK_FILE: &str = "app.lock";

/// Held for the whole run, the OS lets the lock go when the process ends (also at a
/// crash, so a stale lock can not keep the app away).
pub(crate) struct InstanceLock {
    _file: File,
}

pub(crate) enum Claim {
    Mine(InstanceLock),
    /// a other copy runs already
    Taken,
}

pub(crate) fn claim(dir: &Path) -> std::io::Result<Claim> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(Claim::Mine(InstanceLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(Claim::Taken),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// The second start says it on the desktop, it has no window of its own.
pub(crate) fn tell_it_runs() {
    let text = if cfg!(target_os = "linux") {
        tr!("Kopermail is open already. Look for its window or its icon in the tray.")
    } else {
        tr!("Kopermail is open already. Look for its window, or its icon in the tray or menu bar.")
    };
    let mut note = notify_rust::Notification::new();
    crate::note_icon::apply(&mut note);
    note.appname(::settings::DISPLAY_NAME).summary("Kopermail").body(text);
    if let Err(e) = note.show() {
        eprintln!("{text} ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_claim_finds_it_taken_and_free_after() {
        let dir = tempfile::tempdir().unwrap();
        let first = claim(dir.path()).unwrap();
        assert!(matches!(first, Claim::Mine(_)));
        assert!(matches!(claim(dir.path()).unwrap(), Claim::Taken));
        drop(first);
        assert!(matches!(claim(dir.path()).unwrap(), Claim::Mine(_)));
    }
}
