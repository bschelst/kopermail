// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Teams meeting link goes: Rusty Teams, the Microsoft Teams app or the
//! browser, the setting decides. A program that is not there gives the browser.
//! Rusty Teams takes `--join <link>` and gives it to the one that runs already.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::App;
use settings::TeamsOpen;

/// how long a "is it installed" answer is good, the settings page asks often
const FOUND_FOR: Duration = Duration::from_secs(10);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const DESKTOP_FILE: &str = "rusty-teams.desktop";
const JOIN_FLAG: &str = "--join";
const ACCOUNT_FLAG: &str = "--account";
const MEETING_HOSTS: &[&str] = &["teams.microsoft.com", "teams.cloud.microsoft"];
const MEETING_PATH: &str = "/l/meetup-join/";

/// A join link of a Teams meeting, nothing else goes to the app.
pub(crate) fn is_meeting(link: &str) -> bool {
    let Ok(u) = url::Url::parse(link) else {
        return false;
    };
    u.scheme() == "https"
        && u.host_str().is_some_and(|h| MEETING_HOSTS.contains(&h))
        && u.path().starts_with(MEETING_PATH)
        && u.username().is_empty()
        && u.password().is_none()
}

/// The program of a .desktop file: the first word of Exec, without quotes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn exec_program(desktop: &str) -> Option<String> {
    let exec = desktop.lines().find_map(|l| l.trim().strip_prefix("Exec="))?.trim();
    let prog = match exec.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => exec.split_whitespace().next()?,
    };
    (!prog.is_empty()).then(|| prog.to_owned())
}

/// A bare name is looked up in PATH, like the desktop does it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn resolve(prog: &str) -> Option<PathBuf> {
    let p = Path::new(prog);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    if prog.contains('/') {
        return None;
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(prog))
        .find(|c| c.is_file())
}

/// Rusty Teams, found by its desktop file: the one of the user first.
#[cfg(target_os = "linux")]
fn rusty_teams() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(d));
    } else if let Some(h) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(h).join(".local/share"));
    }
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&system));
    dirs.iter()
        .filter_map(|d| std::fs::read_to_string(d.join("applications").join(DESKTOP_FILE)).ok())
        .filter_map(|text| exec_program(&text))
        .find_map(|prog| resolve(&prog))
}

#[cfg(not(target_os = "linux"))]
fn rusty_teams() -> Option<PathBuf> {
    None
}

/// The same meeting as a msteams: link, the Teams app has that one registered.
fn app_link(link: &str) -> Option<String> {
    if !is_meeting(link) {
        return None;
    }
    let u = url::Url::parse(link).ok()?;
    Some(match u.query() {
        Some(q) => format!("msteams:{}?{q}", u.path()),
        None => format!("msteams:{}", u.path()),
    })
}

/// Is there a program for msteams: links (else the link goes to the browser).
#[cfg(target_os = "linux")]
fn teams_app() -> bool {
    std::process::Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/msteams"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// Windows: Teams registers the msteams: protocol under HKEY_CLASSES_ROOT.
#[cfg(windows)]
fn teams_app() -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW};
    let name: Vec<u16> = "msteams".encode_utf16().chain(std::iter::once(0)).collect();
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: name is a nul ended utf-16 string that lives over the call, key is a
    // out pointer to a local, and an opened key is closed again right after
    unsafe {
        if RegOpenKeyExW(HKEY_CLASSES_ROOT, name.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return false;
        }
        RegCloseKey(key);
    }
    true
}

/// macOS: a "Microsoft Teams*.app" in /Applications or ~/Applications (the new and
/// the classic one have other names).
#[cfg(target_os = "macos")]
fn teams_app() -> bool {
    let mut dirs = vec![std::path::PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(std::path::PathBuf::from(home).join("Applications"));
    }
    dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.starts_with("Microsoft Teams") && name.ends_with(".app")
    })
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn teams_app() -> bool {
    false
}

fn cached(slot: &Mutex<Option<(Instant, bool)>>, ask: fn() -> bool) -> bool {
    let Ok(mut s) = slot.lock() else {
        return ask();
    };
    if let Some((at, found)) = *s
        && at.elapsed() < FOUND_FOR
    {
        return found;
    }
    let found = ask();
    *s = Some((Instant::now(), found));
    found
}

static RUSTY_FOUND: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
static APP_FOUND: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
static APP_LOOKING: AtomicBool = AtomicBool::new(false);

/// Ask again for the Teams app on a thread of its own, xdg-mime is a process and
/// the ui thread may not wait for that.
fn refresh_app_in_back() {
    if APP_LOOKING.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new().name("teams-app".into()).spawn(|| {
        let found = teams_app();
        if let Ok(mut s) = APP_FOUND.lock() {
            *s = Some((Instant::now(), found));
        }
        APP_LOOKING.store(false, Ordering::Release);
    });
    if started.is_err() {
        APP_LOOKING.store(false, Ordering::Release);
    }
}

/// The last answer about the Teams app, without waiting. An old one gets asked again
/// in the back, the next paint has the new one.
fn app_found_now() -> bool {
    let last = APP_FOUND.lock().ok().and_then(|s| *s);
    if last.is_none_or(|(at, _)| at.elapsed() >= FOUND_FOR) {
        refresh_app_in_back();
    }
    last.is_some_and(|(_, found)| found)
}

/// At start, so the settings page knows it already when it opens.
pub(crate) fn warm_up() {
    refresh_app_in_back();
}

/// Is the chosen program there, for the settings page.
pub(crate) fn found(how: TeamsOpen) -> bool {
    match how {
        TeamsOpen::RustyTeams => cached(&RUSTY_FOUND, || rusty_teams().is_some()),
        TeamsOpen::TeamsApp => app_found_now(),
        TeamsOpen::Browser => true,
    }
}

/// The line under the choice on the settings page.
pub(crate) fn status(how: TeamsOpen) -> &'static str {
    match (how, found(how)) {
        (TeamsOpen::RustyTeams, true) => {
            "Joins in Rusty Teams. When it runs already, that window gets the meeting. \
             Which Rusty Teams account (--account) a mail account uses: Account > Edit."
        }
        (TeamsOpen::RustyTeams, false) => {
            "Rusty Teams is not installed here, meetings open in the browser."
        }
        (TeamsOpen::TeamsApp, true) => "Joins in the Microsoft Teams app.",
        (TeamsOpen::TeamsApp, false) => {
            "No Teams app is set up for meeting links here, meetings open in the browser."
        }
        (TeamsOpen::Browser, _) => "Opens the meeting page in your browser.",
    }
}

/// Open a link that passed safe_link: a meeting where the setting says, the rest
/// and every failure in the browser. `teams_account` is the --account of Rusty Teams
/// for the mail account the meeting belongs to, None: Rusty Teams without one.
/// Gives a line for the status bar when the meeting went to Rusty Teams, there is no
/// window that opens to show it.
pub(crate) fn open(
    link: &str,
    how: TeamsOpen,
    teams_account: Option<&str>,
    cx: &mut App,
) -> Option<String> {
    if is_meeting(link) {
        match how {
            TeamsOpen::RustyTeams if join_in_rusty_teams(link, teams_account) => {
                return Some(match teams_account {
                    Some(a) => format!("Meeting sent to Rusty Teams ({a})"),
                    None => "Meeting sent to Rusty Teams".to_owned(),
                });
            }
            TeamsOpen::TeamsApp => {
                if let Some(app) = app_link(link) {
                    // the check is a process, not on the ui thread
                    let web = link.to_owned();
                    let check = cx.background_executor().spawn(async { teams_app() });
                    cx.spawn(async move |cx| {
                        let target = if check.await { app } else { web };
                        cx.update(|cx| cx.open_url(&target));
                    })
                    .detach();
                    return None;
                }
            }
            _ => {}
        }
    }
    cx.open_url(link);
    None
}

/// The arguments for Rusty Teams. The account goes first, it picks the window that
/// gets the meeting. A name that breaks the rule of Rusty Teams is left out.
fn join_args(link: &str, account: Option<&str>) -> Vec<String> {
    let mut args = Vec::with_capacity(4);
    if let Some(a) = account.filter(|a| settings::valid_teams_account(a)) {
        args.push(ACCOUNT_FLAG.to_owned());
        args.push(a.to_owned());
    }
    args.push(JOIN_FLAG.to_owned());
    args.push(link.to_owned());
    args
}

/// Give the meeting to Rusty Teams. False when it is not there or did not start.
fn join_in_rusty_teams(link: &str, account: Option<&str>) -> bool {
    let Some(app) = rusty_teams() else {
        return false;
    };
    tracing::info!("meeting to rusty teams, account {}", account.unwrap_or("(none)"));
    match std::process::Command::new(&app)
        .args(join_args(link, account))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // reap it in the back, else it stays a zombie when it forwards and stops
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(e) => {
            tracing::warn!("rusty teams did not start: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_meeting_links_count() {
        assert!(is_meeting("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0?context=%7b%7d"));
        assert!(is_meeting("https://teams.cloud.microsoft/l/meetup-join/19:x@thread.v2/0"));
        assert!(!is_meeting("http://teams.microsoft.com/l/meetup-join/x"));
        assert!(!is_meeting("https://teams.microsoft.com.evil.com/l/meetup-join/x"));
        assert!(!is_meeting("https://evil.com/teams.microsoft.com/l/meetup-join/x"));
        assert!(!is_meeting("https://teams.microsoft.com/l/chat/x"));
        assert!(!is_meeting("https://user@teams.microsoft.com/l/meetup-join/x"));
        assert!(!is_meeting("--join"));
    }

    #[test]
    fn exec_with_and_without_quotes() {
        assert_eq!(exec_program("[Desktop Entry]\nName=Rusty Teams\nExec=teams %u\n").as_deref(), Some("teams"));
        assert_eq!(
            exec_program("Exec=\"/home/x/.local/share/rusty-teams/teams\"\n").as_deref(),
            Some("/home/x/.local/share/rusty-teams/teams")
        );
        assert_eq!(exec_program("Name=x\n"), None);
        assert_eq!(exec_program("Exec=\n"), None);
    }

    #[test]
    fn the_account_goes_before_the_join() {
        let l = "https://teams.microsoft.com/l/meetup-join/x/0";
        assert_eq!(join_args(l, Some("rxt")), ["--account", "rxt", "--join", l]);
        assert_eq!(join_args(l, None), ["--join", l]);
        // a bad name from a hand edited file is left out, not given to the program
        assert_eq!(join_args(l, Some("Rxt --x")), ["--join", l]);
    }

    #[test]
    fn the_app_link_keeps_path_and_query() {
        assert_eq!(
            app_link("https://teams.microsoft.com/l/meetup-join/19%3ax/0?context=%7b%7d").as_deref(),
            Some("msteams:/l/meetup-join/19%3ax/0?context=%7b%7d")
        );
        assert_eq!(
            app_link("https://teams.microsoft.com/l/meetup-join/x/0").as_deref(),
            Some("msteams:/l/meetup-join/x/0")
        );
        assert_eq!(app_link("https://example.com/l/meetup-join/x"), None);
    }

    #[test]
    fn the_browser_is_always_there() {
        assert!(found(TeamsOpen::Browser));
        assert_eq!(status(TeamsOpen::Browser), "Opens the meeting page in your browser.");
    }

    #[test]
    fn a_relative_path_is_not_run() {
        assert_eq!(resolve("bin/teams"), None);
        assert_eq!(resolve("/no/such/teams"), None);
    }
}
