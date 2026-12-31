// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! General: work hours, names, mute and colour of the accounts.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// language of the texts on the screen ("nl"), None = the one of the computer
    pub language: Option<String>,
    /// browser for the session, None = pick one automaticly
    pub browser: Option<PathBuf>,
    /// keep the browser hidden when no sign-in is needed
    pub headless: bool,
    pub start_minimized: bool,
    /// the teams status (coloured dot) of colleagues and of yourself, work accounts only
    pub show_presence: bool,
    /// photos of people (sender, hover card, contacts), from the server and kept
    /// encrypted in the cache
    pub show_photos: bool,
    /// address of the last signed in account. Only used to click that account when
    /// microsoft asks "pick an account" in the hidden browser.
    pub account: Option<String>,
    /// the close button keeps the app in the system tray
    pub close_to_tray: bool,
    /// with more accounts: "All inboxes" in the folder pane
    pub combined_inbox: bool,
    /// with more accounts: the meetings of all of them in one calendar
    pub combined_calendar: bool,
    /// where a teams meeting link goes when you join
    pub teams_meetings: TeamsOpen,
    /// where Rusty Teams is, None = look for it. On windows it is one file that can
    /// be in any folder
    pub teams_program: Option<PathBuf>,
    /// the view the calendar opens in: "day", "workweek", "week" or "month"
    pub calendar_view: String,
    /// a second time zone next to the hours in the calendar (IANA name, like
    /// America/New_York); an unknown name just shows no second column
    pub second_time_zone: Option<String>,
    /// a colour per account, its folder icons take it (index in the app's list)
    pub account_colors: Vec<AccountColor>,
    /// public holidays of this country in the calendar ("be", "nl"...), None: none
    pub holiday_country: Option<String>,
    /// contact ids with a star in People (kept here, the api has no favorites)
    pub people_favorites: Vec<String>,
    /// accounts without notifications, cards or sounds, for a while or for good
    pub muted: Vec<AccountMute>,
    /// the order of the accounts (their ids), as set with up and down; an account that
    /// is not in it comes after, in the order it was added
    pub account_order: Vec<String>,
    /// a name of your own for an account, over its address
    pub account_labels: Vec<AccountLabel>,
    /// the Rusty Teams account (--account) per mail account, for its meetings
    pub teams_accounts: Vec<crate::TeamsAccount>,
    /// a name of your own for a folder, only shown here (never sent to the server)
    pub folder_labels: Vec<crate::FolderLabel>,
    /// folders not shown in the pane and the Move to lists, per account by id
    pub hidden_folders: Vec<crate::HiddenFolder>,
    /// colour and count of a folder in the pane, only here
    pub folder_looks: Vec<crate::FolderLook>,
    /// the order of folders between their brothers (Move up / Move down)
    pub folder_order: Vec<crate::FolderOrder>,
    /// working hours, minutes from midnight; the calendar shades the rest
    pub work_start: u16,
    pub work_end: u16,
    /// the days you work, 0 is monday and 6 sunday
    pub work_days: Vec<u8>,
    /// the Statistics page in the rail; off: no item, no counting
    pub statistics: bool,
    /// once a day: is there a newer Kopermail on GitHub (only asks, never installs)
    pub check_updates: bool,
    /// the proxy of the http clients (and socks5 for imap/pop3)
    pub proxy_mode: crate::ProxyMode,
    /// the own proxy, `scheme://host:port`, only used with ProxyMode::Manual
    pub proxy_url: String,
    /// the one gateway of a older file, only read: sanitized() moves it in `gateways`
    #[serde(rename = "gateway", skip_serializing)]
    pub legacy_gateway: Gateway,
    /// machines that run the session browser of some accounts (kopermail-gateway),
    /// at most MAX_GATEWAYS
    pub gateways: Vec<Gateway>,
    /// id of the gateway new accounts go through when that is picked
    pub default_gateway: Option<String>,
    /// name of this computer, the gateway shows it with the account. Empty: the host name
    #[serde(default)]
    pub client_name: String,
}

/// minutes in a day, the end of the working hours can be this at most
pub const DAY_MINUTES: u16 = 24 * 60;
pub const DEFAULT_WORK_START: u16 = 9 * 60;
pub const DEFAULT_WORK_END: u16 = 17 * 60;

/// Start before end and both inside the day, else the default 9 to 5.
pub fn clean_work_hours(start: u16, end: u16) -> (u16, u16) {
    let end = end.min(DAY_MINUTES);
    if start < end {
        (start, end)
    } else {
        (DEFAULT_WORK_START, DEFAULT_WORK_END)
    }
}

/// Only 0..7, sorted, every day one time.
pub fn clean_work_days(days: &[u8]) -> Vec<u8> {
    let mut d: Vec<u8> = days.iter().copied().filter(|d| *d < 7).collect();
    d.sort_unstable();
    d.dedup();
    d
}

/// The name an account has in the folder pane, as the user set it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountLabel {
    pub account: String,
    pub label: String,
}

/// the longest name of your own for an account
pub const MAX_ACCOUNT_LABEL: usize = 40;

/// A name for an account: one line, no control signs, not too long. Empty: none.
pub fn clean_account_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_ACCOUNT_LABEL)
        .collect()
}

/// the longest name for this computer, the gateway takes no more
pub const MAX_CLIENT_NAME: usize = 64;

/// The computer name of the settings: one line, no control signs, at most MAX_CLIENT_NAME.
pub fn clean_client_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    kept.trim()
        .chars()
        .take(MAX_CLIENT_NAME)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The host name without a extra crate: the env first (windows has COMPUTERNAME),
/// then the files of linux. Empty when nothing is found.
pub fn host_name() -> String {
    let from_env = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty());
    if let Some(name) = from_env {
        return name;
    }
    ["/proc/sys/kernel/hostname", "/etc/hostname"]
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// An account that is quiet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountMute {
    pub account: String,
    /// unix seconds it is quiet until, 0: for good
    pub until: i64,
}

impl General {
    /// Is it a work day? 0 is monday.
    pub fn is_work_day(&self, day_from_monday: u8) -> bool {
        self.work_days.contains(&day_from_monday)
    }

    /// The name of this computer for the gateway: the own one, else the host name.
    pub fn computer_name(&self) -> String {
        let own = clean_client_name(&self.client_name);
        if own.is_empty() {
            clean_client_name(&host_name())
        } else {
            own
        }
    }

    /// Is this account quiet now?
    pub fn is_muted(&self, account: &str, now: i64) -> bool {
        self.muted
            .iter()
            .any(|m| m.account == account && (m.until == 0 || m.until > now))
    }
}

/// The colour an account has in the folder pane.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountColor {
    pub account: String,
    /// 0..ACCOUNT_COLORS, see the app
    pub color: u8,
}

/// how many colours an account can have
pub const ACCOUNT_COLORS: u8 = 8;

impl Default for General {
    fn default() -> Self {
        Self {
            language: None,
            browser: None,
            headless: true,
            start_minimized: false,
            show_presence: true,
            show_photos: true,
            account: None,
            close_to_tray: true,
            combined_inbox: true,
            combined_calendar: true,
            teams_meetings: TeamsOpen::default(),
            teams_program: None,
            calendar_view: "week".into(),
            second_time_zone: None,
            account_colors: Vec::new(),
            holiday_country: None,
            people_favorites: Vec::new(),
            muted: Vec::new(),
            account_order: Vec::new(),
            account_labels: Vec::new(),
            teams_accounts: Vec::new(),
            folder_labels: Vec::new(),
            hidden_folders: Vec::new(),
            folder_looks: Vec::new(),
            folder_order: Vec::new(),
            work_start: DEFAULT_WORK_START,
            work_end: DEFAULT_WORK_END,
            work_days: vec![0, 1, 2, 3, 4],
            statistics: true,
            check_updates: true,
            proxy_mode: crate::ProxyMode::System,
            proxy_url: String::new(),
            legacy_gateway: Gateway::default(),
            gateways: Vec::new(),
            default_gateway: None,
            client_name: String::new(),
        }
    }
}
