// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Every few minutes the freed heap goes back to the system, and the log says how
//! much the app holds before and after. glibc keeps freed memory of its many thread
//! arenas, a long run looked much bigger then what it really uses. Linux with glibc
//! only (malloc_trim is a glibc thing), the other systems give memory back by themselfs.

#![cfg_attr(not(all(target_os = "linux", target_env = "gnu")), allow(dead_code))]

use std::time::Duration;

/// how often: often enough to see a trend in the log, seldom enough to cost nothing
const EVERY: Duration = Duration::from_secs(5 * 60);
/// the first one a while after the start, when the first sync is done
const FIRST: Duration = Duration::from_secs(2 * 60);

/// Start the trim in a thread of its own, it sleeps most of the time.
pub fn start() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let spawned = std::thread::Builder::new()
            .name("mem-trim".into())
            .spawn(|| {
                std::thread::sleep(FIRST);
                loop {
                    trim_once();
                    std::thread::sleep(EVERY);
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

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn this_process_has_some_memory() {
        assert!(resident_mb().is_some());
    }
}
