// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Every few minutes the freed heap goes back to the system, and the log says how
//! much the app holds before and after. glibc keeps freed memory of its many thread
//! arenas, a long run looked much bigger then what it really uses. Linux with glibc
//! only (malloc_trim is a glibc thing), the other systems give memory back by themselfs.

#![cfg_attr(not(all(target_os = "linux", target_env = "gnu")), allow(dead_code))]

use std::sync::{OnceLock, mpsc};
use std::time::Duration;

/// how often: often enough to see a trend in the log, seldom enough to cost nothing
const EVERY: Duration = Duration::from_secs(5 * 60);
/// the first one a while after the start, when the first sync is done
const FIRST: Duration = Duration::from_secs(2 * 60);

/// after a big mail: a moment later, so the work and its cleaning up are done
const SOON: Duration = Duration::from_secs(4);
/// html from this size leaves some 100 MB of freed heap behind
pub const BIG_HTML: usize = 1_000_000;
/// styled lines from this count are such a mail too
pub const BIG_LINES: usize = 5_000;

/// wakes the thread before its time
static WAKE: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

/// Something big was just let go: give it back in a few seconds in stead of at the next
/// round. A few big mails after each other kept more then a GB that long.
pub fn soon() {
    if let Some(tx) = WAKE.get() {
        // full means a trim is already asked, that one is enough
        let _ = tx.try_send(());
    }
}

/// Sleep till the next round, or a moment after `soon`. False when nobody can ask anymore.
fn wait(rx: &mpsc::Receiver<()>, round: Duration, soon: Duration) -> bool {
    match rx.recv_timeout(round) {
        Ok(()) => {
            std::thread::sleep(soon);
            // asked again meanwhile, this same trim does those too
            while rx.try_recv().is_ok() {}
            true
        }
        Err(mpsc::RecvTimeoutError::Timeout) => true,
        Err(mpsc::RecvTimeoutError::Disconnected) => false,
    }
}

/// Start the trim in a thread of its own, it sleeps most of the time.
pub fn start() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let (tx, rx) = mpsc::sync_channel(1);
        if WAKE.set(tx).is_err() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("mem-trim".into())
            .spawn(move || {
                let mut round = FIRST;
                while wait(&rx, round, SOON) {
                    trim_once();
                    round = EVERY;
                }
            });
        if let Err(e) = spawned {
            tracing::debug!("memory trim not started: {e}");
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim_once() {
    let before = resident_mb();
    // SAFETY: malloc_trim only walks the allocator's own free lists, it takes its own
    // locks and touches no memory the program still uses
    unsafe {
        libc::malloc_trim(0);
    }
    let after = resident_mb();
    match (before, after) {
        (Some(b), Some(a)) => tracing::info!(
            "memory: {b} MB in use, {a} MB after giving free heap back ({} MB freed)",
            b.saturating_sub(a)
        ),
        _ => tracing::debug!("memory: /proc/self/statm not readable"),
    }
}

/// The resident memory of this process in MB, from /proc/self/statm.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn resident_mb() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages = parse_resident(&text)?;
    // SAFETY: sysconf only reads a constant of the system
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page = u64::try_from(page).ok().filter(|p| *p > 0)?;
    Some(pages.saturating_mul(page) / (1024 * 1024))
}

/// statm: "size resident shared text lib data dt", in pages. The second one.
fn parse_resident(statm: &str) -> Option<u64> {
    statm.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resident_pages_are_the_second_number() {
        assert_eq!(parse_resident("1030000 151000 20000 3000 0 600000 0\n"), Some(151_000));
        assert_eq!(parse_resident(""), None);
        assert_eq!(parse_resident("12 x 3"), None);
    }

    #[test]
    fn asked_twice_is_one_trim() {
        let (tx, rx) = mpsc::sync_channel(1);
        tx.try_send(()).unwrap();
        assert!(tx.try_send(()).is_err(), "one is waiting already");
        let long = Duration::from_secs(60);
        let t = std::time::Instant::now();
        assert!(wait(&rx, long, Duration::ZERO));
        assert!(t.elapsed() < long, "it does not wait for the round");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn without_asking_the_round_comes() {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        assert!(wait(&rx, Duration::from_millis(1), Duration::ZERO));
        drop(tx);
        assert!(!wait(&rx, Duration::from_secs(60), Duration::ZERO));
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn this_process_has_some_memory() {
        assert!(resident_mb().is_some());
    }
}
