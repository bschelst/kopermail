// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Windows and macOS: a second start gives its mail link or .eml to the copy that
//! runs, through files in a folder of the user (the profile on windows, Library on the
//! mac, nobody else can write there). The running copy holds a lock on a file in that
//! folder, so a start without a running copy knows it at once and goes on itself.
//! On linux this is a unix socket (mailto.rs).

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::mailto::{MAX_LINK, link_ok};

const LOCK: &str = "listening.lock";
const EXT: &str = "link";
/// how long a second start waits till the running copy took the link
const WAIT: Duration = Duration::from_secs(3);
/// a wake up per second is cheap on a laptop, the sender waits longer than this
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// a .tmp of a sender that died while writing
const OLD_TMP: Duration = Duration::from_secs(60);
/// links that wait for the window, more from other starts are dropped
const MAX_WAITING_LINKS: usize = 16;

fn inbox() -> Option<PathBuf> {
    let dir = settings::project_dirs().ok()?.data_local_dir().join("handover");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok()?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn lock_file(dir: &Path) -> Option<File> {
    OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK)).ok()
}

/// Give the link to the copy that runs already. False: there is none (or it did not
/// take it in time), then this start opens it itself.
pub(crate) fn hand_over(link: &str) -> bool {
    inbox().is_some_and(|dir| hand_over_in(&dir, link))
}

fn hand_over_in(dir: &Path, link: &str) -> bool {
    // the listener drops what is no link, then this start must open it itself
    if link.len() > MAX_LINK || !link_ok(link) {
        return false;
    }
    // the lock is free: nobody listens, no need to wait
    match lock_file(dir).map(|f| f.try_lock()) {
        Some(Err(TryLockError::WouldBlock)) => {}
        _ => return false,
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!("{}-{now}", std::process::id());
    let tmp = dir.join(format!("{name}.tmp"));
    let path = dir.join(format!("{name}.{EXT}"));
    // whole or not at all: written aside, then renamed to a name the listener reads
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(link.as_bytes()).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    let start = Instant::now();
    while start.elapsed() < WAIT {
        if !path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // not taken: take it back. Gone meanwhile means it was taken after all
    match std::fs::remove_file(&path) {
        Ok(()) => false,
        // gone: taken after all. In use (windows): the listener reads it right now
        Err(e) => matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied),
    }
}

/// Links from other starts of the program, None when that can not be (a other copy
/// listens already, or no folder).
pub(crate) fn listen() -> Option<tokio::sync::mpsc::Receiver<String>> {
    listen_in(inbox()?)
}

fn listen_in(dir: PathBuf) -> Option<tokio::sync::mpsc::Receiver<String>> {
    let lock = lock_file(&dir)?;
    if lock.try_lock().is_err() {
        tracing::info!("email links go to the kopermail that runs already");
        return None;
    }
    // left overs of starts when nobody listened
    for path in links_in(&dir) {
        let _ = std::fs::remove_file(path);
    }
    let (tx, rx) = tokio::sync::mpsc::channel(MAX_WAITING_LINKS);
    std::thread::Builder::new()
        .name("mail-links".into())
        .spawn(move || {
            // the lock lives as long as this thread, so as the program
            let _lock = lock;
            loop {
                sweep_tmp(&dir);
                for path in links_in(&dir) {
                    // full: leave the file, the sender waits and it goes next round
                    if tx.capacity() == 0 {
                        break;
                    }
                    let Some(link) = take(&path) else { continue };
                    match tx.try_send(link) {
                        Ok(()) => {}
                        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                            tracing::warn!("too many email links at once, one dropped");
                        }
                        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return,
                    }
                }
                std::thread::sleep(LOOK_EVERY);
            }
        })
        .inspect_err(|e| tracing::warn!("no thread for email links: {e}"))
        .ok()?;
    Some(rx)
}

/// the finished link files, only plain files (no link to somewhere else)
fn links_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    list.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == EXT))
        .collect()
}

fn sweep_tmp(dir: &Path) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for e in list.flatten() {
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > OLD_TMP);
        if old && e.path().extension().is_some_and(|x| x == "tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// read and remove: removed is the sign for the sender that it arrived
fn take(path: &Path) -> Option<String> {
    let mut text = String::new();
    let read = File::open(path).and_then(|f| f.take(MAX_LINK as u64 + 1).read_to_string(&mut text));
    let _ = std::fs::remove_file(path);
    (read.is_ok() && text.len() <= MAX_LINK && link_ok(&text)).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_goes_to_the_one_that_listens() {
        let dir = tempfile::tempdir().unwrap();
        let link = "mailto:ann@example.com";
        // nobody listens: at once false, and nothing stays behind
        assert!(!hand_over_in(dir.path(), link));
        assert!(links_in(dir.path()).is_empty());
        let mut rx = listen_in(dir.path().to_path_buf()).unwrap();
        // a second listener is refused, the first holds the lock
        assert!(listen_in(dir.path().to_path_buf()).is_none());
        assert!(hand_over_in(dir.path(), link));
        assert_eq!(rx.blocking_recv().as_deref(), Some(link));
        // junk is read, removed and not passed on
        std::fs::write(dir.path().join("x.link"), "rm -rf /").unwrap();
        std::thread::sleep(LOOK_EVERY * 3);
        assert!(links_in(dir.path()).is_empty());
        assert!(rx.try_recv().is_err());
    }
}
