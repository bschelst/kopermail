// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Browser processes that stay behind. Chromium as a flatpak starts its zygotes trough
//! the flatpak portal, so they are no children of ours and do not go when the browser
//! is killed: after a day of reconnects there were hundreds. They all carry the
//! `--user-data-dir=` of their browser, that is how they are found here (linux, /proc).

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

/// how long a process gets after the TERM before the KILL
const GRACE: Duration = Duration::from_millis(300);

/// (pid, value of --user-data-dir) of every process of this user that has one.
#[cfg(target_os = "linux")]
fn with_profile() -> Vec<(u32, String)> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let me = std::process::id();
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != me)
        .filter_map(|pid| {
            let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
            let arg = raw
                .split(|b| *b == 0)
                .filter_map(|a| std::str::from_utf8(a).ok())
                .find_map(|a| a.strip_prefix("--user-data-dir="))?
                .to_owned();
            Some((pid, arg))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn with_profile() -> Vec<(u32, String)> {
    Vec::new()
}

fn same_profile(arg: &str, profile: &Path) -> bool {
    Path::new(arg) == profile
}

/// The processes of this profile that run already, before our browser starts: those
/// are not ours (an other copy of the app) and are never touched.
pub(crate) fn snapshot(profile: &Path) -> HashSet<u32> {
    with_profile()
        .into_iter()
        .filter(|(_, a)| same_profile(a, profile))
        .map(|(pid, _)| pid)
        .collect()
}

/// Pids of a running browser on this profile: the processes without a `--type=` (the
/// browser itself, its bwrap and the `flatpak run` before it). Zygotes and helpers have
/// a type. A flatpak chromium does not see a other one on the same profile (each has
/// its own sandbox) and both run, that broke the cookies of the session.
#[cfg(target_os = "linux")]
pub(crate) fn holders(profile: &Path) -> Vec<u32> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let me = std::process::id();
    let want = format!("--user-data-dir={}", profile.display());
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != me)
        .filter(|pid| {
            let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
                return false;
            };
            let args: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
            args.contains(&want.as_bytes()) && !args.iter().any(|a| a.starts_with(b"--type="))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn holders(_profile: &Path) -> Vec<u32> {
    Vec::new()
}

/// Zygotes of a browser that is gone (started trough the portal, so not killed with
/// it). Only when no browser runs on the profile: then nothing there is in use.
pub(crate) fn reap_orphans(profile: &Path) -> usize {
    if !holders(profile).is_empty() {
        return 0;
    }
    let found: Vec<(u32, String)> = with_profile()
        .into_iter()
        .filter(|(_, a)| same_profile(a, profile))
        .collect();
    stop(&found)
}

/// After our browser is gone: what is left of it on this profile goes too.
pub(crate) fn reap(profile: &Path, before: &HashSet<u32>) -> usize {
    let found: Vec<(u32, String)> = with_profile()
        .into_iter()
        .filter(|(pid, a)| same_profile(a, profile) && !before.contains(pid))
        .collect();
    stop(&found)
}

/// Processes of render profiles (`kopermail-render-p<pid>-..`) whose app is not
/// running any more. Their dirs can only go after this, a process keeps it in use.
pub(crate) fn reap_dead_renders(alive: &dyn Fn(u32) -> bool) -> usize {
    let me = std::process::id();
    let found: Vec<(u32, String)> = with_profile()
        .into_iter()
        .filter(|(_, a)| {
            let name = Path::new(a).file_name().and_then(|n| n.to_str()).unwrap_or("");
            match crate::render_profile::owner_pid(name) {
                Some(owner) => owner != me && !alive(owner),
                None => false,
            }
        })
        .collect();
    stop(&found)
}

/// The pid still runs with that profile: a pid can be given to a other program after
/// the first one ended, that one is never hit.
#[cfg(target_os = "linux")]
fn still(pid: u32, profile: &str) -> bool {
    let want = format!("--user-data-dir={profile}");
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|raw| raw.split(|b| *b == 0).any(|a| a == want.as_bytes()))
        .unwrap_or(false)
}

/// no /proc: nothing is found, so nothing is ever stopped
#[cfg(not(target_os = "linux"))]
fn still(_pid: u32, _profile: &str) -> bool {
    false
}

#[cfg(unix)]
fn stop(found: &[(u32, String)]) -> usize {
    let signal = |pid: u32, profile: &str, sig| {
        // a pid that does not fit is no process of ours, never a group (0 or -1)
        match i32::try_from(pid) {
            // SAFETY: kill only sends a signal, no memory is involved
            Ok(p) if p > 1 && still(pid, profile) => unsafe { libc::kill(p, sig) == 0 },
            _ => false,
        }
    };
    let sent: Vec<&(u32, String)> = found
        .iter()
        .filter(|(p, a)| signal(*p, a, libc::SIGTERM))
        .collect();
    if sent.is_empty() {
        return 0;
    }
    std::thread::sleep(GRACE);
    for (p, a) in &sent {
        // still there after the grace: the hard way
        signal(*p, a, libc::SIGKILL);
    }
    tracing::info!("{} browser processes that stayed behind are stopped", sent.len());
    sent.len()
}

#[cfg(not(unix))]
fn stop(_found: &[(u32, String)]) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_profile_counts() {
        let p = Path::new("/home/a/.local/share/kopermail/browser-profile");
        assert!(same_profile("/home/a/.local/share/kopermail/browser-profile", p));
        assert!(!same_profile("/home/a/.local/share/kopermail/browser-profile2", p));
        assert!(!same_profile("/home/a/.local/share/kopermail/accounts/x/browser-profile", p));
    }

    #[test]
    fn a_profile_nobody_uses_has_nothing_to_reap() {
        let p = Path::new("/nonexistent/kopermail-test-profile-for-reap");
        assert!(snapshot(p).is_empty());
        assert_eq!(reap(p, &HashSet::new()), 0);
    }

    #[test]
    fn a_profile_nobody_uses_is_free_and_has_no_orphans() {
        let p = Path::new("/nonexistent/kopermail-test-profile-for-holders");
        assert!(holders(p).is_empty());
        assert_eq!(reap_orphans(p), 0);
    }
}
