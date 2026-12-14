// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find a browser and start it with devtools over a pipe (no network port).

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

fn browser_args(profile: &Path, headless: bool, start: &str) -> Vec<OsString> {
    let mut profile_arg = OsString::from("--user-data-dir=");
    profile_arg.push(profile);
    let mut args: Vec<OsString> = vec![
        // devtools over a pipe, not a port: no other program on the machine can attach
        "--remote-debugging-pipe".into(),
        profile_arg,
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        // the browser is often killed, no "Restore pages?" bubble after that. Do NOT
        // write exit_type "Normal" in the profile in stead: after a clean exit the
        // browser drops the session cookies and the work account had to sign in on
        // every start
        "--hide-crash-restore-bubble".into(),
    ];
    // the proxy choice of the settings, nothing for the system one
    args.extend(
        netproxy::browser_args(&netproxy::current())
            .into_iter()
            .map(OsString::from),
    );
    if headless {
        args.push("--window-size=1100,800".into());
        args.push("--headless=new".into());
        args.push("about:blank".into());
    } else {
        // the window is only there for the sign-in: an app window without tabs,
        // address bar or side bar, about the size of the login page
        args.push("--window-size=640,820".into());
        let mut app = OsString::from("--app=");
        app.push(app_page(start));
        args.push(app);
    }
    args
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

/// Start the browser. A visible one is a app window that opens `start` (a web page).
pub async fn launch(exe: &Path, profile: &Path, headless: bool, start: &str) -> Result<Launched> {
    launch_at(exe, profile, headless, start, session_switches(headless)).await
}

/// Lighter switches for the session browser. None of them writes to the profile.
/// The sign-in window keeps the defaults: its popups (mfa) get their own processes
/// and it lives only for the sign-in.
/// No --disable-extensions: a company can force an sso extension in every profile
/// for device sign-in (chrome on windows), the hidden one may need it on renewals.
pub(crate) fn session_switches(headless: bool) -> &'static [&'static str] {
    const BOTH: &[&str] = &[
        // no variations, safe browsing lists and the like over the network
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        // after a sign-in the window is only minimized and keeps serving outlook: without
        // these chrome froze that tab after a while, every mail open hung 90 s in a row
        "--disable-renderer-backgrounding",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
    ];
    const HIDDEN: &[&str] = &[
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        // a soft limit: site isolation still gives other sites their own process
        "--renderer-process-limit=1",
        // nobody sees this browser, so chrome counts every tab as in the background:
        // its renderer gets a low priority and the timers are throttled. Requests in
        // the page (the defender proxy pages most) eventually hang till the 30 s timeout
        "--disable-renderer-backgrounding",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        // gpu as a thread of the browser, one process less
        "--in-process-gpu",
        // no NetworkServiceInProcess2: edge 158 crashed on start with it on a profile
        // that was used before (a check trap), every session of that account was gone
    ];
    if headless { HIDDEN } else { BOTH }
}

/// The session browser for the gateway: the same light switches as `launch`, plus
/// `extra` (a minimized sign-in window).
pub async fn launch_session(
    exe: &Path,
    profile: &Path,
    headless: bool,
    start: &str,
    extra: &[&str],
) -> Result<Launched> {
    let switches: Vec<&str> = session_switches(headless)
        .iter()
        .chain(extra)
        .copied()
        .collect();
    launch_at(exe, profile, headless, start, &switches).await
}

/// Same, with extra switches (the mail renderer cuts the network with them).
pub async fn launch_with(
    exe: &Path,
    profile: &Path,
    headless: bool,
    extra: &[&str],
) -> Result<Launched> {
    launch_at(exe, profile, headless, "about:blank", extra).await
}

/// set by the terminal version: a profile in use by a other browser is never taken over
static YIELD_PROFILES: AtomicBool = AtomicBool::new(false);

/// For the terminal version: when a other browser runs on a profile (the window app),
/// the start fails in stead of ending that browser.
pub fn yield_profiles() {
    YIELD_PROFILES.store(true, Ordering::Relaxed);
}

pub(crate) fn yields_profiles() -> bool {
    YIELD_PROFILES.load(Ordering::Relaxed)
}

/// how long our own browser of a moment ago may take to quit before the profile counts
/// as used by a other one (a sign-in window that just closed)
const PROFILE_FREE_WAIT: Duration = Duration::from_secs(5);

/// No browser runs on the profile, after waiting a bit for one that is quitting.
async fn profile_free(profile: &Path) -> bool {
    let end = tokio::time::Instant::now() + PROFILE_FREE_WAIT;
    loop {
        if crate::leftovers::holders(profile).is_empty() {
            return true;
        }
        if tokio::time::Instant::now() >= end {
            tracing::info!("a other browser runs on {}", profile.display());
            return false;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// how long to wait before the next start after a hand off: first right after ending
/// the old browser, then longer, a edge update that starts itself again needs a moment
const HAND_OFF_WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

/// Start, and when a other browser on the same profile took our start (a left over
/// one, or edge that installed a update and started itself again), end those and
/// start again. Without this the session stayed dead on a fresh windows.
async fn launch_at(
    exe: &Path,
    profile: &Path,
    headless: bool,
    start: &str,
    extra: &[&str],
) -> Result<Launched> {
    let mut last = launch_once(exe, profile, headless, start, extra).await;
    for wait in HAND_OFF_WAITS {
        match &last {
            Err(e) if e.is::<HandedOff>() => {}
            _ => return last,
        }
        // the terminal version never takes a profile away: the browser there is the
        // one of the window app, the tui waits and uses that session
        if YIELD_PROFILES.load(Ordering::Relaxed) {
            return last.map_err(|e| e.context("the window app uses this browser profile"));
        }
        let n = crate::stale::end_browsers_on(profile)
            .await
            .unwrap_or_else(|err| {
                tracing::warn!("could not end the old browser on the profile: {err:#}");
                0
            });
        tracing::warn!("a other browser held the profile, ended {n} process(es), starting again");
        tokio::time::sleep(wait).await;
        last = launch_once(exe, profile, headless, start, extra).await;
    }
    last.map_err(|e| {
        if e.is::<HandedOff>() {
            e.context(format!(
                "still a other browser on {}: close every browser window, or sign out and in on windows",
                profile.display()
            ))
        } else {
            e
        }
    })
}

async fn launch_once(
    exe: &Path,
    profile: &Path,
    headless: bool,
    start: &str,
    extra: &[&str],
) -> Result<Launched> {
    let mut args = browser_args(profile, headless, start);
    // the start page stays last
    let page = args.pop();
    args.extend(extra.iter().map(OsString::from));
    // with the log on trace the browser logs too: on windows it says nothing on stderr,
    // there it writes chrome_debug.log in the profile, the only place that says why it
    // stopped (a pipe closed after 30 s with no word)
    if tracing::enabled!(target: "browser", tracing::Level::TRACE) {
        args.extend(["--enable-logging", "--v=1"].map(OsString::from));
    }
    // edge on windows can start itself again (compat layer relaunch), the copy has not our
    // pipe handles and quits after a second. This is the switch edge gives the copy self,
    // with it there is no relaunch. Chrome and the others ignore it
    #[cfg(windows)]
    args.push(OsString::from("--edge-skip-compat-layer-relaunch"));
    tracing::info!(
        "starting {} on {} ({} switches)",
        exe.display(),
        profile.display(),
        args.len()
    );
    tracing::debug!(target: "browser", "switches: {args:?}");
    // the devtools pipe is fds 3 and 4 in the browser; in a flatpak those go along to the host
    if flatpak_app(exe).is_some() {
        wait_for_reap(profile).await;
        // a flatpak chromium does not hand over to a other one on the profile, both
        // run then and fight over its files: never start next to one
        if !profile_free(profile).await {
            return Err(HandedOff {
                exe: exe.to_path_buf(),
            }
            .into());
        }
        let p = profile.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || crate::leftovers::reap_orphans(&p)).await;
    }
    let mut cmd = crate::host::browser_command(exe, &[3, 4], &[profile]);
    // windows: with a compatibility layer set (exe properties, or the PCA put one) edge
    // starts itself again without it, the new process does not get our two pipe handles
    // and quits after a second ("--edge-skip-compat-layer-relaunch" in chrome_debug.log)
    #[cfg(windows)]
    {
        if let Some(layer) = std::env::var_os("__COMPAT_LAYER") {
            tracing::warn!("compatibility layer {layer:?} on kopermail, not given to the browser");
        }
        cmd.env_remove("__COMPAT_LAYER");
    }
    let leftovers = flatpak_app(exe).map(|_| Leftovers {
        profile: profile.to_path_buf(),
        before: crate::leftovers::snapshot(profile),
    });
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let (mut child, pipes) = {
        let _one = SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ends = pipe::Ends::new()?;
        args.extend(ends.child_args());
        args.extend(page);
        cmd.args(&args);
        ends.prepare(&mut cmd);
        let child = cmd
            .spawn()
            .with_context(|| format!("cannot start {}", exe.display()))?;
        pipe::bind_to_app(&child);
        // our copies of the child ends close here, the browser has its own
        (child, ends.into_parent())
    };
    let stderr = child.stderr.take().context("browser has no stderr")?;
    let tail = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let keep = tail.clone();
    // keep reading stderr, a full pipe would block the browser
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            tracing::trace!(target: "browser", "{line}");
            let mut t = keep.lock().unwrap_or_else(|e| e.into_inner());
            if t.len() == STDERR_TAIL {
                t.remove(0);
            }
            t.push(line);
        }
    });
    // a browser that dies at once (snap, wrong binary) says why on stderr
    tokio::time::sleep(Duration::from_millis(300)).await;
    if let Ok(Some(status)) = child.try_wait() {
        if status.success() {
            return Err(HandedOff {
                exe: exe.to_path_buf(),
            }
            .into());
        }
        let hint = if is_snap(exe) {
            " (this is a snap build, set a .deb Chrome, Edge or Chromium in settings.json)"
        } else {
            ""
        };
        let tail = tail.lock().unwrap_or_else(|e| e.into_inner()).join(" | ");
        bail!("browser {} exited ({status}){hint}: {tail}", exe.display());
    }
    Ok(Launched {
        pipes: std::sync::Mutex::new(Some(pipes)),
        child,
        leftovers,
    })
}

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
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_start_waits_for_the_clean_up_of_the_old_browser() {
        let p = PathBuf::from("/nonexistent/kopermail-test-reap-profile");
        assert!(!reap_pending(&p));
        reap_mark(&p, true);
        reap_mark(&p, true);
        assert!(reap_pending(&p));
        reap_mark(&p, false);
        assert!(reap_pending(&p), "one clean up still runs");
        let q = p.clone();
        let done = tokio::spawn(async move { wait_for_reap(&q).await });
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!done.is_finished(), "waits while the clean up runs");
        reap_mark(&p, false);
        tokio::time::timeout(Duration::from_secs(1), done)
            .await
            .unwrap()
            .unwrap();
        assert!(!reap_pending(&p));
        // a extra end never goes below zero
        reap_mark(&p, false);
        assert!(!reap_pending(&p));
        // the guard unmarks also when a panic unwinds trough it
        let q = p.clone();
        let _ = std::thread::spawn(move || {
            let _m = ReapMark::new(&q);
            panic!("reap failed");
        })
        .join();
        assert!(!reap_pending(&p));
    }

    #[test]
    fn detects_snap_wrapper_script() {
        let dir = tempfile::tempdir().unwrap();
        let wrapper = dir.path().join("chromium-browser");
        std::fs::write(&wrapper, "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n").unwrap();
        assert!(is_snap(&wrapper));
        let plain = dir.path().join("chrome");
        std::fs::write(&plain, "#!/bin/sh\nexec /opt/google/chrome/chrome \"$@\"\n").unwrap();
        assert!(!is_snap(&plain));
        assert!(is_snap(Path::new("/snap/bin/chromium")));
    }

    #[test]
    fn headless_flag_only_when_asked() {
        let p = Path::new("/tmp/profile");
        let start = "https://outlook.office.com/mail/";
        assert!(
            browser_args(p, true, start)
                .iter()
                .any(|a| a == "--headless=new")
        );
        assert!(
            !browser_args(p, false, start)
                .iter()
                .any(|a| a == "--headless=new")
        );
        assert!(
            browser_args(p, false, start)
                .iter()
                .any(|a| a == "--user-data-dir=/tmp/profile")
        );
        // no restore bubble, hidden or not
        for headless in [true, false] {
            assert!(
                browser_args(p, headless, start)
                    .iter()
                    .any(|a| a == "--hide-crash-restore-bubble")
            );
        }
        // a pipe, never a port
        let args = browser_args(p, true, start);
        assert!(args.iter().any(|a| a == "--remote-debugging-pipe"));
        assert!(
            !args
                .iter()
                .any(|a| a.to_string_lossy().contains("debugging-port"))
        );
    }

    #[test]
    fn hidden_session_is_lighter_and_the_window_keeps_its_processes() {
        let hidden = session_switches(true);
        let window = session_switches(false);
        assert!(hidden.contains(&"--renderer-process-limit=1"));
        assert!(hidden.contains(&"--in-process-gpu"));
        assert!(
            !window
                .iter()
                .any(|a| a.starts_with("--renderer-process-limit"))
        );
        assert!(!window.contains(&"--in-process-gpu"));
        for args in [hidden, window] {
            assert!(args.contains(&"--disable-sync"));
            assert!(!args.contains(&"--disable-extensions"));
            // one --enable-features at most, a second one would win over the first
            assert!(
                args.iter()
                    .filter(|a| a.starts_with("--enable-features"))
                    .count()
                    <= 1
            );
            // it crashed edge on start with a used profile
            assert!(!args.iter().any(|a| a.contains("NetworkServiceInProcess")));
        }
    }

    #[test]
    fn visible_window_is_an_app_window_on_the_start_page() {
        let p = Path::new("/tmp/profile");
        let args = browser_args(p, false, "https://outlook.office.com/mail/");
        assert_eq!(
            args.last().map(|a| a.to_string_lossy().into_owned()),
            Some("--app=https://outlook.office.com/mail/".to_owned())
        );
        assert!(!args.iter().any(|a| a == "about:blank"));
        // the hidden one starts blank, the page comes over devtools
        let hidden = browser_args(p, true, "https://outlook.office.com/mail/");
        assert_eq!(
            hidden.last().map(|a| a.as_os_str()),
            Some("about:blank".as_ref())
        );
        // nothing odd goes in the switch
        assert_eq!(app_page("javascript:alert(1)"), "about:blank");
        assert_eq!(app_page("https://a b"), "about:blank");
        assert_eq!(
            app_page(" https://login.live.com/ "),
            "https://login.live.com/"
        );
    }
}
