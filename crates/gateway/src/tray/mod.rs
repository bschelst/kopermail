// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The tray icon: shows if the gateway runs and its connections, and holds the settings
//! (browser, minimized sign-in window, start at login). One menu model, drawn by ksni on
//! linux and by tray-icon on windows and mac.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use session::BrowserKind;
use tokio::sync::watch;

use crate::config::{BrowserChoice, Config};
use crate::icon::Look;
use crate::server::Shared;
use crate::status::{ConnInfo, Health, Snapshot};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "macos"))]
mod native;
#[cfg(windows)]
mod win;

/// The statistics and setup windows are there on windows only, the gateway machine;
/// elsewhere `kopermail-gateway setup` does the setup in a terminal.
const WINDOWS: bool = cfg!(windows);

/// a menu line is cut here, long errors make a menu as wide as the screen
const MAX_LINE: usize = 90;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Disconnect(u64),
    DisconnectAll,
    Browser(String),
    ToggleMinimized,
    ToggleExtensions,
    ToggleAutostart,
    ShowDetails,
    Statistics,
    Setup,
    OpenLogs,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// a line of text, not clickable
    Info(String),
    Action {
        label: String,
        cmd: Cmd,
        enabled: bool,
    },
    Check {
        label: String,
        checked: bool,
        enabled: bool,
        cmd: Cmd,
    },
    Sub {
        label: String,
        entries: Vec<Entry>,
    },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub tooltip: String,
    pub look: Look,
    pub entries: Vec<Entry>,
}

fn action(label: &str, cmd: Cmd) -> Entry {
    Entry::Action {
        label: label.into(),
        cmd,
        enabled: true,
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(MAX_LINE) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
}

fn ago(since: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(since)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
    }
}

fn health_line(h: &Health) -> String {
    match h {
        Health::Starting => "Starting…".into(),
        Health::Listening(a) => format!("Listening on {a}"),
        Health::Error(e) => cut(&format!("Error: {e}")),
    }
}

/// True when the next sign-in would find no browser to start.
fn browser_missing(cfg: &Config, installed: &[BrowserKind]) -> bool {
    match cfg.browser_choice() {
        BrowserChoice::Auto => installed.is_empty(),
        BrowserChoice::Kind(k) => !installed.contains(&k),
        BrowserChoice::Path(p) => !p.is_file(),
    }
}

/// The name kopermail sent ("RackSpace on Bart-laptop"), else the account id.
fn shown_name(c: &ConnInfo) -> &str {
    if c.name.is_empty() { &c.label } else { &c.name }
}

/// One submenu per connection: who, from where, how long, and its Disconnect.
fn connection(c: &ConnInfo) -> Entry {
    let since = match ago(c.since).as_str() {
        "just now" => "Connected just now".to_owned(),
        a => format!("Connected for {a}"),
    };
    Entry::Sub {
        label: format!("{} · {}", c.user, shown_name(c)),
        entries: vec![
            Entry::Info(format!("From {}", c.peer.ip())),
            Entry::Info(since),
            action("Disconnect", Cmd::Disconnect(c.id)),
        ],
    }
}

fn connections(snap: &Snapshot) -> Vec<Entry> {
    if snap.conns.is_empty() {
        return vec![Entry::Info("None".into())];
    }
    let mut out: Vec<Entry> = snap.conns.iter().map(connection).collect();
    out.push(Entry::Separator);
    out.push(action("Disconnect all", Cmd::DisconnectAll));
    out
}

fn browsers(cfg: &Config, installed: &[BrowserKind]) -> Vec<Entry> {
    let current = cfg.browser_choice();
    let mut out = vec![Entry::Check {
        label: "Automatic".into(),
        checked: current == BrowserChoice::Auto,
        enabled: true,
        cmd: Cmd::Browser("auto".into()),
    }];
    for kind in BrowserKind::ALL {
        let there = installed.contains(&kind);
        out.push(Entry::Check {
            label: if there {
                kind.display().into()
            } else {
                format!("{} (not installed)", kind.display())
            },
            checked: current == BrowserChoice::Kind(kind),
            enabled: there,
            cmd: Cmd::Browser(kind.name().into()),
        });
    }
    if let BrowserChoice::Path(p) = &current {
        out.push(Entry::Check {
            label: format!("{} (gateway.toml)", p.display()),
            checked: true,
            enabled: false,
            cmd: Cmd::Browser(p.display().to_string()),
        });
    }
    out
}

/// The lines at the top: health, a browser problem, the count, the last error.
fn status_lines(snap: &Snapshot, no_browser: bool, count: &str) -> Vec<Entry> {
    let mut out = vec![Entry::Info(health_line(&snap.health))];
    if no_browser {
        out.push(Entry::Info(
            "No browser found, pick one under Browser".into(),
        ));
    }
    out.push(Entry::Info(count.to_owned()));
    if let Some(e) = &snap.last_error {
        out.push(Entry::Info(cut(&format!("Last problem: {e}"))));
    }
    out
}

fn count_text(n: usize) -> String {
    match n {
        0 => "No active connections".to_owned(),
        1 => "1 active connection".to_owned(),
        _ => format!("{n} active connections"),
    }
}

/// The menu for this moment. `installed` is which browser families are there.
pub fn build(snap: &Snapshot, cfg: &Config, autostart: bool, installed: &[BrowserKind]) -> Model {
    let count = count_text(snap.conns.len());
    let no_browser = browser_missing(cfg, installed);
    let tooltip = match &snap.health {
        _ if no_browser => "kopermail-gateway · no browser found".to_owned(),
        Health::Listening(a) => format!("kopermail-gateway · {count} · {a}"),
        other => format!("kopermail-gateway · {}", health_line(other)),
    };
    let mut entries = status_lines(snap, no_browser, &count);
    entries.extend([
        Entry::Sub {
            label: "Connections".into(),
            entries: connections(snap),
        },
        Entry::Separator,
        Entry::Sub {
            label: "Browser (next sign-in)".into(),
            entries: browsers(cfg, installed),
        },
        Entry::Check {
            label: "Sign-in window starts minimized".into(),
            checked: cfg.start_minimized,
            enabled: true,
            cmd: Cmd::ToggleMinimized,
        },
        Entry::Check {
            label: "Browser extensions off".into(),
            checked: cfg.disable_extensions,
            enabled: true,
            cmd: Cmd::ToggleExtensions,
        },
        Entry::Check {
            label: "Start at login".into(),
            checked: autostart,
            enabled: true,
            cmd: Cmd::ToggleAutostart,
        },
    ]);
    entries.extend(window_entries(WINDOWS));
    entries.extend([
        action("Show connection details", Cmd::ShowDetails),
        action("Open log folder", Cmd::OpenLogs),
        Entry::Separator,
        action("Quit", Cmd::Quit),
    ]);
    Model {
        tooltip,
        look: if no_browser {
            Look::Error
        } else {
            Look::of(snap)
        },
        entries,
    }
}

/// "Statistics…" and "Set up…", where there are windows for them.
fn window_entries(windows: bool) -> Vec<Entry> {
    if !windows {
        return Vec::new();
    }
    vec![
        action("Statistics…", Cmd::Statistics),
        action("Set up…", Cmd::Setup),
    ]
}

/// The setup window of the first start, it returns when it is closed.
#[cfg(windows)]
pub fn setup_window_blocking(paths: &crate::config::Paths) {
    win::setup::run_blocking(paths);
}

/// Run a menu command. True when the gateway must quit.
pub fn apply(cmd: &Cmd, shared: &Shared) -> bool {
    let result = match cmd {
        Cmd::Disconnect(id) => {
            shared.status.disconnect(*id);
            Ok(())
        }
        Cmd::DisconnectAll => {
            shared.status.disconnect_all();
            Ok(())
        }
        Cmd::Browser(choice) => shared.update_config(|c| c.browser = choice.clone()),
        Cmd::ToggleMinimized => shared.update_config(|c| c.start_minimized = !c.start_minimized),
        Cmd::ToggleExtensions => {
            shared.update_config(|c| c.disable_extensions = !c.disable_extensions)
        }
        Cmd::ToggleAutostart => {
            if crate::autostart::is_installed() {
                crate::autostart::remove()
            } else {
                crate::autostart::install(&shared.paths)
            }
        }
        Cmd::ShowDetails => crate::tls::write_details(&shared.paths, &shared.config().listen)
            .and_then(|p| crate::autostart::open_path(&p)),
        Cmd::OpenLogs => crate::autostart::open_folder(&shared.paths.logs()),
        // the windows need the Arc, Ctx::click opens them
        Cmd::Statistics | Cmd::Setup => Ok(()),
        Cmd::Quit => return true,
    };
    if let Err(e) = result {
        tracing::warn!("tray: {e:#}");
    }
    false
}

/// Everything a tray backend needs.
pub struct Ctx {
    pub shared: Arc<Shared>,
    pub shutdown: watch::Sender<bool>,
    pub installed: Vec<BrowserKind>,
    /// for the tasks that wake the tray thread on a change
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub rt: tokio::runtime::Handle,
}

impl Ctx {
    pub fn new(
        shared: Arc<Shared>,
        shutdown: watch::Sender<bool>,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let installed = BrowserKind::ALL
            .into_iter()
            .filter(|k| session::find_browser_kind(*k).is_some())
            .collect();
        Self {
            shared,
            shutdown,
            installed,
            rt,
        }
    }

    pub fn model(&self) -> Model {
        build(
            &self.shared.status.snapshot(),
            &self.shared.config(),
            crate::autostart::is_installed(),
            &self.installed,
        )
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn quitting(&self) -> bool {
        *self.shutdown.borrow()
    }

    /// Statistics and Set up open a window (they need the Arc, apply does not have it).
    fn open_window(&self, cmd: &Cmd) {
        #[cfg(windows)]
        match cmd {
            Cmd::Statistics => win::stats::open(self.shared.clone()),
            Cmd::Setup => win::setup::open(self.shared.clone()),
            _ => {}
        }
        #[cfg(not(windows))]
        let _ = cmd;
    }

    /// Handle a click; a Quit starts the shutdown.
    pub fn click(&self, cmd: &Cmd) {
        self.open_window(cmd);
        if apply(cmd, &self.shared) {
            let _ = self.shutdown.send(true);
        }
    }
}

/// Show the tray and block this (main) thread until the gateway quits. False when there
/// is no tray on this desktop; the caller then just waits for the shutdown.
pub fn run(ctx: Ctx) -> bool {
    #[cfg(target_os = "linux")]
    return linux::run(ctx);
    #[cfg(any(windows, target_os = "macos"))]
    return native::run(ctx);
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = ctx;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(n: usize) -> Snapshot {
        Snapshot {
            health: Health::Listening("192.168.122.10:9443".parse().unwrap()),
            conns: (0..n)
                .map(|i| ConnInfo {
                    id: i as u64 + 1,
                    user: "bart".into(),
                    label: format!("acc{i}"),
                    name: String::new(),
                    peer: "192.168.122.1:5000".parse().unwrap(),
                    since: SystemTime::now(),
                })
                .collect(),
            last_error: None,
        }
    }

    fn find<'a>(entries: &'a [Entry], label: &str) -> Option<&'a Entry> {
        entries.iter().find(|e| match e {
            Entry::Sub { label: l, .. } | Entry::Action { label: l, .. } => l == label,
            Entry::Check { label: l, .. } => l == label,
            _ => false,
        })
    }

    const EDGE: &[BrowserKind] = &[BrowserKind::Edge];

    #[test]
    fn counts_and_tooltip() {
        let m = build(&snap(2), &Config::default(), false, EDGE);
        assert!(m.tooltip.contains("2 active connections"));
        assert_eq!(m.look, Look::Active);
        assert!(
            m.entries
                .contains(&Entry::Info("2 active connections".into()))
        );
        let idle = build(&snap(0), &Config::default(), false, EDGE);
        assert_eq!(idle.look, Look::Idle);
    }

    #[test]
    fn a_submenu_with_disconnect_per_connection() {
        let m = build(&snap(2), &Config::default(), false, EDGE);
        let Some(Entry::Sub { entries, .. }) = find(&m.entries, "Connections") else {
            panic!("no connections menu");
        };
        let Some(Entry::Sub { entries: one, .. }) = find(entries, "bart · acc0") else {
            panic!("no submenu for the connection");
        };
        assert!(one.contains(&Entry::Info("From 192.168.122.1".into())));
        assert!(matches!(
            find(one, "Disconnect"),
            Some(Entry::Action {
                cmd: Cmd::Disconnect(1),
                ..
            })
        ));
        assert!(find(entries, "Disconnect all").is_some());
    }

    #[test]
    fn the_sent_name_goes_over_the_account_id() {
        let mut s = snap(1);
        s.conns[0].name = "RackSpace on pc".into();
        let Entry::Sub { label, .. } = connection(&s.conns[0]) else {
            panic!("no submenu");
        };
        assert_eq!(label, "bart · RackSpace on pc");
    }

    #[test]
    fn browser_choice_is_checked_and_missing_ones_disabled() {
        let cfg = Config {
            browser: "chrome".into(),
            ..Config::default()
        };
        let m = build(&snap(0), &cfg, true, &[BrowserKind::Chrome]);
        let Some(Entry::Sub { entries, .. }) = find(&m.entries, "Browser (next sign-in)") else {
            panic!("no browser menu");
        };
        assert!(matches!(
            find(entries, "Google Chrome"),
            Some(Entry::Check {
                checked: true,
                enabled: true,
                ..
            })
        ));
        assert!(matches!(
            find(entries, "Microsoft Edge (not installed)"),
            Some(Entry::Check {
                checked: false,
                enabled: false,
                ..
            })
        ));
        assert!(matches!(
            find(&m.entries, "Start at login"),
            Some(Entry::Check { checked: true, .. })
        ));
    }

    #[test]
    fn no_browser_is_red_with_a_hint() {
        let m = build(&snap(0), &Config::default(), false, &[]);
        assert_eq!(m.look, Look::Error);
        assert!(m.entries.contains(&Entry::Info(
            "No browser found, pick one under Browser".into()
        )));
        let cfg = Config {
            browser: "chrome".into(),
            ..Config::default()
        };
        assert_eq!(build(&snap(0), &cfg, false, EDGE).look, Look::Error);
    }

    #[test]
    fn last_problem_is_shown_and_cut() {
        let mut s = snap(0);
        s.last_error = Some("x".repeat(500));
        let m = build(&s, &Config::default(), false, EDGE);
        let line = m
            .entries
            .iter()
            .find_map(|e| match e {
                Entry::Info(t) if t.starts_with("Last problem") => Some(t.clone()),
                _ => None,
            })
            .expect("a last problem line");
        assert!(line.chars().count() <= MAX_LINE + 1 && line.ends_with('…'));
    }

    #[test]
    fn window_entries_only_where_there_are_windows() {
        assert!(window_entries(false).is_empty());
        let on = window_entries(true);
        assert!(matches!(
            find(&on, "Statistics…"),
            Some(Entry::Action {
                cmd: Cmd::Statistics,
                ..
            })
        ));
        assert!(matches!(
            find(&on, "Set up…"),
            Some(Entry::Action {
                cmd: Cmd::Setup,
                ..
            })
        ));
        let m = build(&snap(0), &Config::default(), false, EDGE);
        assert_eq!(find(&m.entries, "Statistics…").is_some(), WINDOWS);
        assert!(find(&m.entries, "Show connection details").is_some());
    }

    #[test]
    fn ago_reads_well() {
        let now = SystemTime::now();
        assert_eq!(ago(now), "just now");
        assert_eq!(ago(now - Duration::from_secs(300)), "5 min");
        assert_eq!(ago(now - Duration::from_secs(3900)), "1 h 5 min");
    }
}
