// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Teams meeting link goes: Rusty Teams, the Microsoft Teams app or the
//! browser, the setting decides. A program that is not there gives the browser.
//! Rusty Teams takes `--join <link>` and gives it to the one that runs already.

use lang::tr;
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

/// Ok with the path when it is a program we can start, else what is wrong with it. A
/// mac app stays the .app itself, it is started as a app.
pub(crate) fn check_program(path: &Path) -> Result<PathBuf, String> {
    let program = crate::settings::check_browser(path)?;
    Ok(if is_bundle(path) { path.to_path_buf() } else { program })
}

fn is_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) && path.is_dir()
}

/// Rusty Teams: the one that was picked in the settings, else the one we find.
fn rusty_teams(picked: Option<&Path>) -> Option<PathBuf> {
    picked
        .and_then(|p| check_program(p).ok())
        .or_else(find_rusty_teams)
}

/// Found by its desktop file: the one of the user first.
#[cfg(target_os = "linux")]
fn find_rusty_teams() -> Option<PathBuf> {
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

/// macOS: the app in /Applications or ~/Applications.
#[cfg(target_os = "macos")]
fn find_rusty_teams() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
    std::iter::once(PathBuf::from("/Applications"))
        .chain(home)
        .filter_map(|d| check_program(&d.join("Rusty Teams.app")).ok())
        .next()
}

/// Windows: it is one exe without a installer, in a folder of your choice. When it
/// starts with windows its place is in the Run key, else it must be picked. We do not
/// look for the name in folders like Downloads, anything can be there.
#[cfg(windows)]
fn find_rusty_teams() -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |t: &str| t.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = wide("Rusty Teams");
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: key and name are nul ended and live over the call, bytes is the size of
    // buf. A longer value gives an error and is not used
    let got = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if got != ERROR_SUCCESS {
        return None;
    }
    let text: Vec<u16> = buf.iter().copied().take_while(|c| *c != 0).collect();
    let program = quoted_program(&String::from_utf16_lossy(&text))?;
    check_program(Path::new(&program)).ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn find_rusty_teams() -> Option<PathBuf> {
    None
}

/// The program of a line like `"C:\\x\\teams.exe" --autostart`. Without quotes a path with
/// a space has no clear end, so that gives None.
#[cfg_attr(not(windows), allow(dead_code))]
fn quoted_program(line: &str) -> Option<String> {
    let (prog, _) = line.trim().strip_prefix('"')?.split_once('"')?;
    (!prog.is_empty()).then(|| prog.to_owned())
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

fn cached(slot: &Mutex<Option<(Instant, bool)>>, ask: impl FnOnce() -> bool) -> bool {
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

/// The place of Rusty Teams was changed in the settings: look again.
pub(crate) fn forget_found() {
    if let Ok(mut s) = RUSTY_FOUND.lock() {
        *s = None;
    }
}

/// Is the chosen program there, for the settings page.
pub(crate) fn found(how: TeamsOpen, picked: Option<&Path>) -> bool {
    match how {
        TeamsOpen::RustyTeams => cached(&RUSTY_FOUND, || rusty_teams(picked).is_some()),
        TeamsOpen::TeamsApp => app_found_now(),
        TeamsOpen::Browser => true,
    }
}

/// The line under the choice on the settings page.
pub(crate) fn status(how: TeamsOpen, picked: Option<&Path>) -> &'static str {
    match (how, found(how, picked)) {
        (TeamsOpen::RustyTeams, true) => {
            tr!("Joins in Rusty Teams. When it runs already, that window gets the meeting. \
             Which Rusty Teams account (--account) a mail account uses: Account > Edit.")
        }
        (TeamsOpen::RustyTeams, false) => {
            tr!("Rusty Teams was not found here, meetings open in the browser")
        }
        (TeamsOpen::TeamsApp, true) => tr!("Joins in the Microsoft Teams app"),
        (TeamsOpen::TeamsApp, false) => {
            tr!("No Teams app is set up for meeting links here, meetings open in the browser")
        }
        (TeamsOpen::Browser, _) => tr!("Opens the meeting page in your browser"),
    }
}

/// Open a link that passed safe_link: a meeting where the setting says, the rest
/// and every failure in the browser. `program` is the Rusty Teams picked in the
/// settings. `teams_account` is the --account of Rusty Teams
/// for the mail account the meeting belongs to, None: Rusty Teams without one.
/// Gives a line for the status bar when the meeting went to Rusty Teams, there is no
/// window that opens to show it.
pub(crate) fn open(
    link: &str,
    how: TeamsOpen,
    program: Option<&Path>,
    teams_account: Option<&str>,
    cx: &mut App,
) -> Option<String> {
    if is_meeting(link) {
        match how {
            TeamsOpen::RustyTeams if join_in_rusty_teams(link, program, teams_account) => {
                return Some(match teams_account {
                    Some(a) => tr!("Meeting sent to Rusty Teams ({a})", a = a),
                    None => tr!("Meeting sent to Rusty Teams").to_owned(),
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

/// What to run for it. A mac app goes through `open`: then macos asks for the camera
/// and the microphone for Rusty Teams and not for us. -n: a running one gets no
/// arguments from `open`, the new one hands them over itself and stops.
fn launch(app: &Path, args: Vec<String>) -> (PathBuf, Vec<std::ffi::OsString>) {
    let args = args.into_iter().map(Into::into);
    if !is_bundle(app) {
        return (app.to_path_buf(), args.collect());
    }
    let open = ["-n".into(), "-a".into(), app.into(), "--args".into()];
    ("/usr/bin/open".into(), open.into_iter().chain(args).collect())
}

/// Give the meeting to Rusty Teams. False when it is not there or did not start.
fn join_in_rusty_teams(link: &str, program: Option<&Path>, account: Option<&str>) -> bool {
    let Some(app) = rusty_teams(program) else {
        return false;
    };
    tracing::info!("meeting to rusty teams, account {}", account.unwrap_or("(none)"));
    let (run, args) = launch(&app, join_args(link, account));
    match std::process::Command::new(&run)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // reap it in the back, else it stays a zombie when it forwards and stops
            std::thread::spawn(move || {
                // `open` on a mac says it here when the app could not start
                if let Ok(code) = child.wait()
                    && !code.success()
                {
                    tracing::warn!("rusty teams stopped with {code}");
                }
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
        assert!(found(TeamsOpen::Browser, None));
        assert_eq!(status(TeamsOpen::Browser, None), "Opens the meeting page in your browser");
    }

    #[test]
    fn the_run_key_gives_the_program() {
        assert_eq!(
            quoted_program(r#""C:\My Apps\teams.exe" --autostart"#).as_deref(),
            Some(r"C:\My Apps\teams.exe")
        );
        assert_eq!(quoted_program(r"C:\My Apps\teams.exe --autostart"), None);
        assert_eq!(quoted_program(r#""""#), None);
        assert_eq!(quoted_program(r#""C:\x"#), None);
    }

    #[test]
    fn a_mac_app_starts_through_open() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Rusty Teams.app");
        std::fs::create_dir(&app).unwrap();
        let (run, args) = launch(&app, vec!["--join".into(), "x".into()]);
        assert_eq!(run, Path::new("/usr/bin/open"));
        let want: Vec<std::ffi::OsString> =
            vec!["-n".into(), "-a".into(), app.clone().into(), "--args".into(), "--join".into(), "x".into()];
        assert_eq!(args, want);
        // no program in it: not something to pick
        assert!(check_program(&app).is_err());
        // a plain program gets the arguments itself
        let (run, args) = launch(Path::new("/opt/teams"), vec!["--join".into()]);
        assert_eq!((run, args), (PathBuf::from("/opt/teams"), vec!["--join".into()]));
    }

    #[test]
    fn a_picked_program_that_is_gone_is_not_used() {
        assert_ne!(rusty_teams(Some(Path::new("/no/such/teams"))), Some("/no/such/teams".into()));
    }

    #[test]
    fn a_relative_path_is_not_run() {
        assert_eq!(resolve("bin/teams"), None);
        assert_eq!(resolve("/no/such/teams"), None);
    }
}
