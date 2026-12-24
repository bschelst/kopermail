// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Start the browser with the right switches and wait for its pipe.

use super::*;

pub(super) fn browser_args(profile: &Path, headless: bool, start: &str) -> Vec<OsString> {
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

/// Start the browser. A visible one is a app window that opens `start` (a web page).
pub async fn launch(exe: &Path, profile: &Path, headless: bool, start: &str) -> Result<Launched> {
    launch_at(exe, profile, headless, start, session_switches(headless)).await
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

/// For the terminal version: when a other browser runs on a profile (the window app),
/// the start fails in stead of ending that browser.
pub fn yield_profiles() {
    YIELD_PROFILES.store(true, Ordering::Relaxed);
}

pub(crate) fn yields_profiles() -> bool {
    YIELD_PROFILES.load(Ordering::Relaxed)
}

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

/// Why the browser quits every time, with what the user can do about it. The first part
/// (before the colon) is what a row in the account list shows.
pub(crate) fn gone_at_once(elevated: bool, left: usize, profile: &Path) -> String {
    if elevated {
        return AS_ADMINISTRATOR.to_owned();
    }
    if left > 0 {
        return format!(
            "a browser that can not be closed is maybe in the way: close every browser window, or \
             end the browser in the task manager (Activity Monitor on a mac), then sign in again. \
             The profile is {}",
            profile.display()
        );
    }
    format!(
        "still a other browser on {}: close every browser window, or sign out and in on windows",
        profile.display()
    )
}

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
    let mut left = 0;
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
        let swept = crate::stale::sweep(profile, Some(exe)).await.unwrap_or_else(|err| {
            tracing::warn!("could not end the old browser on the profile: {err:#}");
            Default::default()
        });
        left = swept.left;
        tracing::warn!(
            "a other browser held the profile, ended {} process(es), starting again",
            swept.ended
        );
        tokio::time::sleep(wait).await;
        last = launch_once(exe, profile, headless, start, extra).await;
    }
    last.map_err(|e| {
        if e.is::<HandedOff>() {
            e.context(gone_at_once(crate::is_elevated(), left, profile))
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
