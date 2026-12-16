// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The throw-away profile dirs of the render browsers. They live in the temp dir with
//! the pid of the app in the name (`kopermail-render-p<pid>-<random>`), are removed when
//! the renderer stops, and dirs left by a dead app (crash, kill) are swept at start.
//! More copies of the app run at the same time (the real one, a demo), so only dirs of
//! a pid that is gone are touched, never the ones of a running copy.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// every render profile dir starts with this, nothing else is ever removed
const PREFIX: &str = "kopermail-render";
/// old dirs without a pid in the name (tempfile, 6 random chars) go only after this age
const OLD_STYLE_AGE: Duration = Duration::from_secs(24 * 3600);
/// the browser may still close files a moment after it was killed
const REMOVE_TRIES: u32 = 4;
const REMOVE_PAUSE: Duration = Duration::from_millis(50);

/// One profile dir, removed again on drop.
#[derive(Debug)]
pub struct RenderProfile {
    path: PathBuf,
}

impl RenderProfile {
    /// A new empty dir in the system temp dir.
    pub fn create() -> io::Result<Self> {
        Self::create_in(&std::env::temp_dir())
    }

    pub fn create_in(base: &Path) -> io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(&format!("{PREFIX}-p{}-", std::process::id()))
            .tempdir_in(base)?;
        Ok(Self { path: dir.keep() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RenderProfile {
    fn drop(&mut self) {
        remove_dir(&self.path);
    }
}

fn remove_dir(path: &Path) {
    for n in 0..REMOVE_TRIES {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) if n + 1 == REMOVE_TRIES => {
                tracing::debug!("render profile {} not removed: {e}", path.display());
            }
            Err(_) => std::thread::sleep(REMOVE_PAUSE),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    /// made by the app with this pid
    Pid(u32),
    /// older versions, no owner known
    Old,
}

/// The pid of the app that made this render profile dir, from its name.
pub(crate) fn owner_pid(name: &str) -> Option<u32> {
    match classify(name)? {
        Kind::Pid(p) => Some(p),
        Kind::Old => None,
    }
}

fn classify(name: &str) -> Option<Kind> {
    let rest = name.strip_prefix(PREFIX)?;
    if let Some(r) = rest.strip_prefix("-p") {
        let (pid, random) = r.split_once('-')?;
        if random.is_empty() || pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return pid.parse().ok().map(Kind::Pid);
    }
    // tempfile gave 6 random letters and digits, nothing more
    (rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(Kind::Old)
}

/// What the sweep asks about other processes. Each answer leans to "in use" when not sure.
pub(crate) trait Liveness {
    fn own_pid(&self) -> u32;
    /// is a copy of this app running with that pid
    fn pid_alive(&self, pid: u32) -> bool;
    /// does any running process use that dir (argument or working dir)
    fn path_in_use(&self, path: &Path) -> bool;
}

/// Remove the render profiles of copies of the app that are not running any more.
/// Returns how many dirs went. Slow-ish (reads /proc), call it off the ui thread.
pub fn sweep_stale() -> usize {
    // the browsers of a app that crashed keep their dir in use, they go first
    crate::leftovers::reap_dead_renders(&pid_alive);
    sweep_in(&std::env::temp_dir(), &System, SystemTime::now())
}

pub(crate) fn sweep_in(base: &Path, probe: &dyn Liveness, now: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(base) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(kind) = name.to_str().and_then(classify) else {
            continue;
        };
        // symlink_metadata: a link with that name is never followed
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_dir() || !owned_by_us(&meta) {
            continue;
        }
        let path = entry.path();
        // the guard again, only a direct child of the temp dir
        if path.parent() != Some(base) {
            continue;
        }
        let stale = match kind {
            Kind::Pid(pid) => pid != probe.own_pid() && !probe.pid_alive(pid),
            Kind::Old => {
                let age = meta
                    .modified()
                    .ok()
                    .and_then(|m| now.duration_since(m).ok())
                    .unwrap_or_default();
                age >= OLD_STYLE_AGE && !probe.path_in_use(&path)
            }
        };
        if stale {
            remove_dir(&path);
            if !path.exists() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        tracing::info!("{removed} old render browser profiles removed");
    }
    removed
}

#[cfg(unix)]
fn owned_by_us(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid has no preconditions and can not fail
    meta.uid() == unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn owned_by_us(_meta: &std::fs::Metadata) -> bool {
    // the temp dir is per user on windows
    true
}

/// The answers from the real system.
struct System;

impl Liveness for System {
    fn own_pid(&self) -> u32 {
        std::process::id()
    }

    fn pid_alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }

    fn path_in_use(&self, path: &Path) -> bool {
        path_in_use(path)
    }
}

/// Both process names are a kopermail. A copy with an other file name (kopermail-tui, a
/// renamed download) is one too, else its browser gets killed under a running app.
#[cfg(any(target_os = "linux", test))]
fn same_app(own: &str, other: &str) -> bool {
    own == other || other.starts_with("kopermail")
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // 0 and negative pids mean groups for kill(), never ask those
    let Ok(raw) = libc::pid_t::try_from(pid) else {
        return true;
    };
    if raw <= 0 {
        return true;
    }
    // SAFETY: signal 0 only checks if the process exists, nothing is sent
    let exists = unsafe { libc::kill(raw, 0) } == 0
        || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if !exists {
        return false;
    }
    // a reused pid of some other program is not a copy of us
    #[cfg(target_os = "linux")]
    {
        let own = std::fs::read_to_string("/proc/self/comm");
        let other = std::fs::read_to_string(format!("/proc/{pid}/comm"));
        if let (Ok(own), Ok(other)) = (own, other) {
            return same_app(own.trim(), other.trim());
        }
    }
    true
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    /// STILL_ACTIVE, the exit code of a running process
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: plain win32 calls, the handle is closed again before return
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // no such pid gives invalid parameter, access denied means it is there
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        !ok || code == STILL_ACTIVE
    }
}

#[cfg(not(any(unix, windows)))]
fn pid_alive(_pid: u32) -> bool {
    true
}

/// Linux: any process with the dir in its command line (the browser and its helpers
/// get --user-data-dir) or as working dir. Elsewhere it is not known, so in use.
#[cfg(target_os = "linux")]
fn path_in_use(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    let needle = path.as_os_str().as_bytes();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return true;
    };
    for p in procs.flatten() {
        let name = p.file_name();
        if !name.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let dir = p.path();
        if let Ok(cmd) = std::fs::read(dir.join("cmdline"))
            && cmd.windows(needle.len()).any(|w| w == needle)
        {
            return true;
        }
        if let Ok(cwd) = std::fs::read_link(dir.join("cwd"))
            && cwd.starts_with(path)
        {
            return true;
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn path_in_use(_path: &Path) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    struct Fake {
        own: u32,
        alive: HashSet<u32>,
        used: HashSet<PathBuf>,
    }

    impl Liveness for Fake {
        fn own_pid(&self) -> u32 {
            self.own
        }
        fn pid_alive(&self, pid: u32) -> bool {
            self.alive.contains(&pid)
        }
        fn path_in_use(&self, path: &Path) -> bool {
            self.used.contains(path)
        }
    }

    #[test]
    fn names_are_read_strictly() {
        assert_eq!(classify("kopermail-render-p123-abc"), Some(Kind::Pid(123)));
        assert_eq!(classify("kopermail-renderTO1Az1"), Some(Kind::Old));
        for n in [
            "kopermail-render-p-abc",
            "kopermail-render-p12",
            "kopermail-render-p12-",
            "kopermail-render-px1-ab",
            "kopermail-render-test.png",
            "kopermail-renderer",
            "kopermail-renderTO1Az1x",
            "kopermail-browser-1",
            "something-else",
        ] {
            assert_eq!(classify(n), None, "{n}");
        }
    }

    #[test]
    fn only_dead_and_unused_dirs_go() {
        let base = tempfile::tempdir().unwrap();
        let b = base.path();
        let mk = |n: &str| {
            let p = b.join(n);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("x"), b"x").unwrap();
            p
        };
        let dead = mk("kopermail-render-p11-aaa");
        let alive = mk("kopermail-render-p22-bbb");
        let own = mk("kopermail-render-p33-ccc");
        let old_free = mk("kopermail-renderAAAAAA");
        let old_used = mk("kopermail-renderBBBBBB");
        let other = mk("other-dir");
        let file = b.join("kopermail-render-p44-file");
        std::fs::write(&file, b"f").unwrap();
        // a link that looks like a dead dir points outside: not followed, not removed
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep"), b"k").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), b.join("kopermail-render-p55-lnk")).unwrap();

        let probe = Fake {
            own: 33,
            alive: [22].into(),
            used: [old_used.clone()].into(),
        };
        // today: the old style ones are still young and stay
        assert_eq!(sweep_in(b, &probe, SystemTime::now()), 1);
        assert!(!dead.exists());
        assert!(alive.exists() && own.exists() && old_free.exists() && old_used.exists());
        // two days later the unused old one goes, the used one stays
        let later = SystemTime::now() + Duration::from_secs(2 * 24 * 3600);
        assert_eq!(sweep_in(b, &probe, later), 1);
        assert!(!old_free.exists());
        assert!(old_used.exists() && alive.exists() && own.exists() && other.exists());
        assert!(file.exists());
        assert!(outside.path().join("keep").exists());
    }

    #[test]
    fn profile_has_our_pid_and_goes_on_drop() {
        let base = tempfile::tempdir().unwrap();
        let p = RenderProfile::create_in(base.path()).unwrap();
        let path = p.path().to_owned();
        std::fs::write(path.join("Cookies"), b"c").unwrap();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(classify(&name), Some(Kind::Pid(std::process::id())));
        drop(p);
        assert!(!path.exists());
    }

    #[test]
    fn an_other_file_name_of_us_is_still_us() {
        assert!(same_app("kopermail", "kopermail"));
        assert!(same_app("k145", "kopermail"));
        assert!(same_app("kopermail", "kopermail-0.4.1"));
        assert!(!same_app("kopermail", "bash"));
    }

    #[cfg(unix)]
    #[test]
    fn real_pid_check() {
        assert!(pid_alive(std::process::id()));
        // never ask about groups
        assert!(pid_alive(0));
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // reaped, the pid is free (a reuse in these microseconds is not likely)
        assert!(!pid_alive(pid));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_in_use_check_sees_a_working_dir() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .current_dir(dir.path())
            .spawn()
            .unwrap();
        let used = path_in_use(dir.path());
        child.kill().ok();
        child.wait().ok();
        assert!(used);
        let free = tempfile::tempdir().unwrap();
        assert!(!path_in_use(free.path()));
    }
}
