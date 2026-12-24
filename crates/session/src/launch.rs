// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find a browser and start it with devtools over a pipe (no network port).

mod find;
mod start;

pub use find::{BrowserKind, find_browser, find_browser_kind, find_browsers};
pub(crate) use find::{flatpak_app, is_snap};
pub(crate) use start::yields_profiles;
pub use start::{launch, launch_session, launch_with, yield_profiles};

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;

use crate::cdp::{Cdp, CdpEvent};

const STDERR_TAIL: usize = 6;

/// Edge and chrome dont stay in administrator mode, see `elevated`.
pub(crate) const AS_ADMINISTRATOR: &str = "runs as administrator: the browser does not stay open that \
    way. Close Kopermail (or the gateway, when the account signs in there) and start it as a \
    normal user";

/// The browser quit at once with success: a other browser holds the same profile
/// (left over, or started again by windows after a reboot) and took over our start.
/// Without its devtools pipe that one is no use to us.
#[derive(Debug)]
pub struct HandedOff {
    pub exe: PathBuf,
}

impl std::fmt::Display for HandedOff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "browser {} exited at once (exit code 0): a other browser uses the same profile",
            self.exe.display()
        )
    }
}

impl std::error::Error for HandedOff {}

// no snap builds: their confinement refuses a profile in a hidden dir and dies on the snapd lock
const CANDIDATES: &[&str] = &[
    "/usr/bin/microsoft-edge",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/brave-browser",
    // freebsd: the ports put it under /usr/local, www/chromium is called chrome there
    "/usr/local/bin/chrome",
    "/usr/local/bin/chromium",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
];

/// macOS apps that a user put in ~/Applications in stead of /Applications.
const MAC_USER_APPS: &[&str] = &[
    "Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "Applications/Chromium.app/Contents/MacOS/Chromium",
    "Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
];

/// Chromium browsers installed as a flatpak. They come after the native ones and
/// start through `flatpak run` (see `host::browser_command`), the devtools pipe goes
/// along fine (tested with edge-like ones: ungoogled chromium, vivaldi, opera).
const FLATPAK_APPS: &[&str] = &[
    "com.microsoft.Edge",
    "com.google.Chrome",
    "org.chromium.Chromium",
    "io.github.ungoogled_software.ungoogled_chromium",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "com.opera.Opera",
];

/// Windows installs live under Program Files or, for a per-user install, LOCALAPPDATA.
/// Taken from the environment so another drive letter or language works too.
const WINDOWS_BROWSERS: &[(&str, &str)] = &[
    (
        "ProgramFiles(x86)",
        "Microsoft\\Edge\\Application\\msedge.exe",
    ),
    ("ProgramFiles", "Microsoft\\Edge\\Application\\msedge.exe"),
    ("LOCALAPPDATA", "Microsoft\\Edge\\Application\\msedge.exe"),
    ("ProgramFiles", "Google\\Chrome\\Application\\chrome.exe"),
    (
        "ProgramFiles(x86)",
        "Google\\Chrome\\Application\\chrome.exe",
    ),
    ("LOCALAPPDATA", "Google\\Chrome\\Application\\chrome.exe"),
    (
        "ProgramFiles",
        "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
    ),
    (
        "LOCALAPPDATA",
        "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
    ),
    ("LOCALAPPDATA", "Chromium\\Application\\chrome.exe"),
];

/// The page a app window opens with. Edge shows tabs and the address bar again for
/// `--app=about:blank`, it needs a real web page. Only http(s), else about:blank.
fn app_page(start: &str) -> &str {
    let s = start.trim();
    let web = s.starts_with("https://") || s.starts_with("http://");
    if web && !s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        s
    } else {
        "about:blank"
    }
}

/// Our ends of the devtools pipes: what the browser writes, what it reads.
pub type PipeEnds = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// The browser and the two pipe ends of its devtools. The child is killed when dropped.
pub struct Launched {
    // a mutex so a renderer holding this can be shared between threads
    pipes: std::sync::Mutex<Option<PipeEnds>>,
    child: Child,
    /// a flatpak browser leaves its zygotes behind, they are cleaned after it with this
    leftovers: Option<Leftovers>,
}

struct Leftovers {
    profile: std::path::PathBuf,
    /// processes of the profile from before our start, not ours
    before: std::collections::HashSet<u32>,
}

/// Profiles where the clean up after a gone browser still has to run. A new start on
/// such a profile waits for it, else the clean up stops the new browser to (it is not
/// in `before`): that killed the sign-in window right after the hidden one closed.
fn reaping() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, usize>> {
    static R: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>> =
        std::sync::OnceLock::new();
    R.get_or_init(Default::default)
}

fn reap_pending(profile: &Path) -> bool {
    reaping()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(profile)
        .is_some_and(|n| *n > 0)
}

fn reap_mark(profile: &Path, add: bool) {
    let mut m = reaping().lock().unwrap_or_else(|e| e.into_inner());
    if add {
        *m.entry(profile.to_path_buf()).or_insert(0) += 1;
    } else if let Some(n) = m.get_mut(profile) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            m.remove(profile);
        }
    }
}

/// A clean up that runs on a profile, for as long as this lives.
struct ReapMark(PathBuf);

impl ReapMark {
    fn new(profile: &Path) -> Self {
        reap_mark(profile, true);
        Self(profile.to_path_buf())
    }
}

impl Drop for ReapMark {
    fn drop(&mut self) {
        reap_mark(&self.0, false);
    }
}

/// Wait till the clean up of a earlier browser on this profile is done, max a few
/// seconds: a stuck one must not block the sign in forever.
async fn wait_for_reap(profile: &Path) {
    let end = tokio::time::Instant::now() + REAP_WAIT_MAX;
    while reap_pending(profile) && tokio::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

const REAP_WAIT_MAX: Duration = Duration::from_secs(3);

impl Drop for Launched {
    fn drop(&mut self) {
        let Some(l) = self.leftovers.take() else {
            return;
        };
        // mark before the kill, a new start can come while that runs. The guard
        // unmarks also on a panic in the reap or when the thread does not start
        let mark = ReapMark::new(&l.profile);
        self.kill_blocking(Duration::from_millis(500));
        // a own thread: a drop may be on the runtime, this sleeps a bit
        let _ = std::thread::Builder::new()
            .name("browser-leftovers".into())
            .spawn(move || {
                let _mark = mark;
                // the zygotes see their browser go only a moment later
                std::thread::sleep(Duration::from_millis(500));
                crate::leftovers::reap(&l.profile, &l.before);
            });
    }
}

impl Launched {
    /// The devtools connection, once.
    pub fn connect(&mut self) -> Result<(Cdp, tokio::sync::mpsc::UnboundedReceiver<CdpEvent>)> {
        let (r, w) = self
            .pipes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .context("devtools pipes already taken")?;
        Ok(Cdp::over_pipe(r, w))
    }

    /// The raw devtools pipe ends, once: the gateway relays the bytes as they are.
    pub fn take_pipes(&mut self) -> Result<PipeEnds> {
        self.pipes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .context("devtools pipes already taken")
    }

    /// Kill the browser and wait (blocking, short) until it is gone. For a drop, where
    /// nothing async can run any more.
    pub fn kill_blocking(&mut self, limit: Duration) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = self.child.start_kill();
        let end = std::time::Instant::now() + limit;
        while std::time::Instant::now() < end {
            match self.child.try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                _ => return,
            }
        }
    }

    /// Wait until the browser quit (after Browser.close), killed when it takes longer
    /// than `limit`. True when it had to be killed: then its helpers can still hold the
    /// profile for a while.
    pub async fn wait_exit(mut self, limit: std::time::Duration) -> bool {
        if tokio::time::timeout(limit, self.child.wait())
            .await
            .is_err()
        {
            tracing::debug!("browser did not quit in time, killed");
            let _ = self.child.start_kill();
            let _ = tokio::time::timeout(limit, self.child.wait()).await;
            return true;
        }
        false
    }
}

/// Pipes are made and the child started under this lock: on windows every inheritable
/// handle goes to every child, two launches at once would get each other's pipe ends.
static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// set by the terminal version: a profile in use by a other browser is never taken over
static YIELD_PROFILES: AtomicBool = AtomicBool::new(false);

/// how long our own browser of a moment ago may take to quit before the profile counts
/// as used by a other one (a sign-in window that just closed)
const PROFILE_FREE_WAIT: Duration = Duration::from_secs(5);

/// how long to wait before the next start after a hand off: first right after ending
/// the old browser, then longer, a edge update that starts itself again needs a moment
const HAND_OFF_WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

/// The two devtools pipes: the browser reads commands from one, writes answers to the
/// other. Unix passes them as fd 3 and 4, windows as inherited handles named in
/// --remote-debugging-io-pipes (read handle first), the same as chromedriver does it.
mod pipe {
    use std::ffi::OsString;
    use std::io::{Read, Write};

    use anyhow::Result;
    use tokio::process::Command;

    type Parent = (Box<dyn Read + Send>, Box<dyn Write + Send>);

    #[cfg(unix)]
    pub struct Ends {
        child_read: std::io::PipeReader,
        child_write: std::io::PipeWriter,
        parent_read: std::io::PipeReader,
        parent_write: std::io::PipeWriter,
    }

    #[cfg(unix)]
    impl Ends {
        pub fn new() -> Result<Self> {
            // std makes both ends close-on-exec, only the dup2 copies reach the browser
            let (child_read, parent_write) = std::io::pipe()?;
            let (parent_read, child_write) = std::io::pipe()?;
            Ok(Self {
                child_read,
                child_write,
                parent_read,
                parent_write,
            })
        }

        pub fn child_args(&self) -> Vec<OsString> {
            Vec::new()
        }

        pub fn prepare(&self, cmd: &mut Command) {
            use std::os::fd::AsRawFd as _;
            let (r, w) = (self.child_read.as_raw_fd(), self.child_write.as_raw_fd());
            // SAFETY: runs in the forked child before the program starts and only calls
            // fcntl, dup2 and close, which are async-signal-safe. The fds are owned by
            // `self`, which lives until after spawn.
            unsafe {
                cmd.pre_exec(move || {
                    // first move both above 9, so dup2 onto 3 can not hit the other one
                    let hr = libc::fcntl(r, libc::F_DUPFD, 10);
                    let hw = libc::fcntl(w, libc::F_DUPFD, 10);
                    if hr < 0 || hw < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::dup2(hr, 3) < 0 || libc::dup2(hw, 4) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    libc::close(hr);
                    libc::close(hw);
                    // the browser dies with the app, also after a crash or a kill -9
                    #[cfg(target_os = "linux")]
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    // the same on freebsd, procctl wants the signal by pointer
                    #[cfg(target_os = "freebsd")]
                    {
                        let mut sig: libc::c_int = libc::SIGKILL;
                        libc::procctl(
                            libc::P_PID,
                            libc::getpid() as libc::id_t,
                            libc::PROC_PDEATHSIG_CTL,
                            (&raw mut sig).cast(),
                        );
                    }
                    Ok(())
                });
            }
        }

        pub fn into_parent(self) -> Parent {
            (Box::new(self.parent_read), Box::new(self.parent_write))
        }
    }

    /// Linux does this in the forked child (pdeathsig). On macOS a crashed app can leave
    /// the browser behind, the normal exit still kills it.
    #[cfg(unix)]
    pub fn bind_to_app(_child: &tokio::process::Child) {}

    /// Windows: the browser goes in a job that kills everything in it when the app's
    /// handle to the job closes, which the system does when the app ends, crash or not.
    #[cfg(windows)]
    pub fn bind_to_app(child: &tokio::process::Child) {
        use std::sync::OnceLock;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        // the handle stays open for the whole run on purpose
        static JOB: OnceLock<usize> = OnceLock::new();
        let job = *JOB.get_or_init(|| {
            // SAFETY: plain win32 calls; the info struct is zeroed, then one flag set.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return 0;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                job as usize
            }
        });
        let Some(process) = child.raw_handle() else {
            return;
        };
        if job != 0 {
            // SAFETY: both handles are valid, the child was just started.
            let ok = unsafe { AssignProcessToJobObject(job as HANDLE, process as HANDLE) };
            if ok == 0 {
                tracing::debug!(
                    "browser not in the job: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    #[cfg(windows)]
    pub struct Ends {
        child_read: std::os::windows::io::OwnedHandle,
        child_write: std::os::windows::io::OwnedHandle,
        parent_read: std::fs::File,
        parent_write: std::fs::File,
    }

    #[cfg(windows)]
    impl Ends {
        pub fn new() -> Result<Self> {
            use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
            use windows_sys::Win32::Foundation::{
                HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
            };
            use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
            use windows_sys::Win32::System::Pipes::CreatePipe;

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: std::ptr::null_mut(),
                bInheritHandle: 1,
            };
            let pair = || -> Result<(OwnedHandle, OwnedHandle)> {
                let mut r: HANDLE = std::ptr::null_mut();
                let mut w: HANDLE = std::ptr::null_mut();
                // SAFETY: plain win32 call with valid out pointers, a synchronous
                // anonymous pipe like chromedriver uses.
                let ok = unsafe { CreatePipe(&mut r, &mut w, &sa, 0) };
                if ok == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                // SAFETY: both handles were just created and nobody else owns them.
                Ok(unsafe {
                    (
                        OwnedHandle::from_raw_handle(r as _),
                        OwnedHandle::from_raw_handle(w as _),
                    )
                })
            };
            let (child_read, parent_write) = pair()?;
            let (parent_read, child_write) = pair()?;
            // our ends must not go to the browser, only its own two
            for h in [&parent_read, &parent_write] {
                // SAFETY: a valid handle owned above, this only clears a flag.
                unsafe { SetHandleInformation(h.as_raw_handle() as _, HANDLE_FLAG_INHERIT, 0) };
            }
            Ok(Self {
                child_read,
                child_write,
                parent_read: std::fs::File::from(parent_read),
                parent_write: std::fs::File::from(parent_write),
            })
        }

        pub fn child_args(&self) -> Vec<OsString> {
            use std::os::windows::io::AsRawHandle as _;
            // windows handle values fit in 32 bits, chromedriver passes them the same way
            let r = self.child_read.as_raw_handle() as usize as u32;
            let w = self.child_write.as_raw_handle() as usize as u32;
            vec![OsString::from(format!(
                "--remote-debugging-io-pipes={r},{w}"
            ))]
        }

        pub fn prepare(&self, _cmd: &mut Command) {
            // std starts the child with handle inheritance on and the two child ends
            // are inheritable, nothing more to do
        }

        pub fn into_parent(self) -> Parent {
            (Box::new(self.parent_read), Box::new(self.parent_write))
        }
    }
}

#[cfg(test)]
mod tests;
