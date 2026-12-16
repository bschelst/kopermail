// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The settings tree, one struct per settings page.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::gateways::Gateway;
use crate::pgp::Pgp;
use crate::smime::Smime;
use crate::templates::{Template, TemplateDefault};

pub const MIN_FONT_SIZE: f32 = 10.0;
pub const MAX_FONT_SIZE: f32 = 24.0;
pub const MAX_MARK_READ_SECS: u32 = 60;
/// the mail text in percent
pub const MIN_TEXT_ZOOM: u16 = 50;
pub const MAX_TEXT_ZOOM: u16 = 200;
pub const MIN_SYNC_DAYS: u32 = 1;
pub const MAX_SYNC_DAYS: u32 = 365;
pub const MIN_MCP_PORT: u16 = 1024;
pub const DEFAULT_MCP_PORT: u16 = 40616;
pub const MAX_AGENT_COMMANDS: usize = 16;
pub const MIN_CACHED_BODIES: u32 = 100;
pub const MAX_CACHED_BODIES: u32 = 50_000;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub notifications: Notifications,
    pub appearance: Appearance,
    pub mail: Mail,
    pub regional: Regional,
    pub agents: Agents,
    pub mcp: Mcp,
    pub storage: Storage,
    pub developer: Developer,
    /// Microsoft 365 accounts next to the first one. Each has its own folder (browser
    /// profile and encrypted cache) under accounts/<id> in the data folder.
    pub accounts: Vec<ExtraAccount>,
    #[serde(default)]
    pub pgp: Pgp,
    #[serde(default)]
    pub smime: Smime,
    #[serde(default)]
    pub todo: Todo,
    #[serde(default)]
    pub lock: Lock,
    /// saved search folders of all accounts
    #[serde(default)]
    pub search_folders: Vec<super::SearchFolder>,
    /// the column (table) view of the message list
    #[serde(default)]
    pub list_columns: super::ListColumns,
    /// own keys per command id, a missing id keeps its default keys
    #[serde(default)]
    pub shortcuts: super::Shortcuts,
    /// the own google oauth client for "Sign in with Google" (gmail)
    #[serde(default)]
    pub google: GoogleSignIn,
    /// calendars and contacts of caldav / carddav servers
    #[serde(default)]
    pub dav: Vec<super::DavAccount>,
    /// the sizes of the panes the user dragged
    #[serde(default)]
    pub panes: super::PaneSizes,
    /// rules and Focused/Other of imap and pop accounts, they run in this app
    #[serde(default)]
    pub local_mail: super::LocalMail,
    /// groups of accounts ("Work", "Home") for the folder pane
    #[serde(default)]
    pub account_groups: super::AccountGroups,
    /// tracker protection, off by default
    #[serde(default)]
    pub privacy: super::Privacy,
    /// translate a mail with DeepL or LibreTranslate, off by default
    #[serde(default)]
    pub translate: super::Translate,
    /// new mail pushed over IMAP IDLE
    #[serde(default)]
    pub push: super::Push,
}

/// The google cloud "Desktop app" oauth client of the user. Only the id is here, the
/// secret is in the keyring. Empty: the env var, else no google sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleSignIn {
    pub client_id: String,
}

/// The screen lock: a pin, and when the app locks by itself. It guards the open
/// screen, not the files (those have the cache key in the keyring).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Lock {
    /// argon2 hash of the pin (salt inside), None: no lock
    pub pin_hash: Option<String>,
    /// argon2 hash of an unlock pattern on a 3 by 3 grid, next to the pin (never alone)
    pub pattern_hash: Option<String>,
    /// lock after so many minutes without mouse or keyboard, 0: never
    pub auto_lock_mins: u32,
    /// locked when the app starts
    pub lock_on_start: bool,
}

/// the longest auto lock time in minutes
pub const MAX_AUTO_LOCK_MINS: u32 = 240;

/// an argon2 phc string is printable ascii and short
fn sane_hash(h: &str) -> bool {
    !h.is_empty() && h.len() <= 512 && h.chars().all(|c| c.is_ascii_graphic())
}

impl Lock {
    pub fn has_pattern(&self) -> bool {
        self.has_pin() && self.pattern_hash.as_deref().is_some_and(|h| !h.is_empty())
    }

    pub fn has_pin(&self) -> bool {
        self.pin_hash.as_deref().is_some_and(|h| !h.is_empty())
    }

    fn sanitized(self) -> Self {
        let pin_hash = self.pin_hash.filter(|h| sane_hash(h));
        // a pattern only with a pin: the pin is the way back in
        let pattern_hash = self
            .pattern_hash
            .filter(|h| sane_hash(h))
            .filter(|_| pin_hash.is_some());
        Self {
            pin_hash,
            pattern_hash,
            auto_lock_mins: self.auto_lock_mins.min(MAX_AUTO_LOCK_MINS),
            ..self
        }
    }
}

/// To Do, like the settings of to do on the web. Missing in an old file: all on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Todo {
    /// ask before a task is deleted
    pub confirm_delete: bool,
    /// a new task above the older ones (else below)
    pub new_on_top: bool,
    /// tasks with a star above the rest
    pub starred_on_top: bool,
    /// the smart list "Important"
    pub show_important: bool,
    /// the smart list "Planned"
    pub show_planned: bool,
}

impl Default for Todo {
    fn default() -> Self {
        Self {
            confirm_delete: true,
            new_on_top: true,
            starred_on_top: true,
            show_important: true,
            show_planned: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraAccount {
    /// folder name, made by the app: letters and digits only
    pub id: String,
    /// filled in after the first sign-in
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub name: String,
    /// microsoft 365 (the default, older files have no kind) or an imap server
    #[serde(default)]
    pub kind: AccountKind,
}

/// How an added account gets its mail.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AccountKind {
    /// a browser session on outlook, like the first account
    #[default]
    Microsoft,
    /// a personal microsoft account (outlook.com, hotmail, live): the same browser
    /// session, on outlook.live.com
    Personal,
    /// imap for reading, smtp for sending. The password (or the google refresh
    /// token) is in the system keyring.
    Imap {
        imap_host: String,
        imap_port: u16,
        smtp_host: String,
        smtp_port: u16,
        username: String,
        #[serde(default)]
        auth: MailAuth,
    },
    /// pop3 for taking the mail in, smtp for sending. The mails live only here, in
    /// the local mailbox of the account. The password is in the system keyring.
    Pop {
        pop_host: String,
        pop_port: u16,
        smtp_host: String,
        smtp_port: u16,
        username: String,
        #[serde(default)]
        leave: PopLeave,
    },
    /// a shared mailbox, opened with the session of a microsoft 365 account that has
    /// full access to it (no sign-in or browser of its own)
    Shared {
        /// the id of the account whose session it uses ("primary" for the first)
        owner: String,
        address: String,
    },
}

/// How an imap account logs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailAuth {
    /// a password (or app password) in the keyring
    #[default]
    Password,
    /// "Sign in with Google": a refresh token in the keyring, XOAUTH2 to the server
    Google,
}

/// What a pop3 account leaves on the server, like the options of outlook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PopLeave {
    /// leave a copy on the server; false: removed once it is here
    pub keep: bool,
    /// remove from the server after so many days, 0 never
    pub remove_after_days: u32,
    /// remove from the server when deleted here (out of Deleted Items)
    pub remove_when_deleted: bool,
}

impl Default for PopLeave {
    fn default() -> Self {
        Self {
            keep: true,
            remove_after_days: 0,
            remove_when_deleted: false,
        }
    }
}

/// A google client id as typed: plain ascii of ids, else nothing (no sign-in).
fn clean_client_id(id: &str) -> String {
    let id = id.trim();
    let ok = id.len() <= 200
        && id.ends_with(".apps.googleusercontent.com")
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    if ok { id.to_owned() } else { String::new() }
}

/// the most days a pop mail can be left on the server by the day rule
pub const MAX_POP_KEEP_DAYS: u32 = 3650;

/// A server name: letters, digits, dots and dashes, nothing that could be a url.
pub fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.contains('.')
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !h.starts_with(['.', '-'])
}

impl AccountKind {
    /// imap or pop3: an own mail server, no microsoft session (no calendar, no
    /// contacts, search on the server in its own way)
    pub fn is_mail_server(&self) -> bool {
        matches!(self, AccountKind::Imap { .. } | AccountKind::Pop { .. })
    }

    /// An imap kind with a bad server, port or user name is no account.
    pub fn is_valid(&self) -> bool {
        match self {
            AccountKind::Microsoft | AccountKind::Personal => true,
            AccountKind::Shared { owner, address } => {
                !owner.is_empty()
                    && owner.len() <= 64
                    && owner.chars().all(|c| c.is_ascii_alphanumeric())
                    && address.len() <= 254
                    && address
                        .split_once('@')
                        .is_some_and(|(u, d)| !u.is_empty() && d.contains('.') && !d.contains('@'))
                    && !address
                        .chars()
                        .any(|c| c.is_control() || c.is_whitespace() || c == '/')
            }
            AccountKind::Pop {
                pop_host,
                pop_port,
                smtp_host,
                smtp_port,
                username,
                leave,
            } => {
                valid_host(pop_host)
                    && valid_host(smtp_host)
                    && *pop_port > 0
                    && *smtp_port > 0
                    && !username.is_empty()
                    && username.len() <= 320
                    && !username.chars().any(char::is_control)
                    && leave.remove_after_days <= MAX_POP_KEEP_DAYS
            }
            AccountKind::Imap {
                imap_host,
                imap_port,
                smtp_host,
                smtp_port,
                username,
                ..
            } => {
                valid_host(imap_host)
                    && valid_host(smtp_host)
                    && *imap_port > 0
                    && *smtp_port > 0
                    && !username.is_empty()
                    && username.len() <= 320
                    && !username.chars().any(char::is_control)
            }
        }
    }
}

impl ExtraAccount {
    /// An id that can be a folder name, nothing else gets through.
    pub fn valid_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
    }
}

/// more accounts than this is no use in one window
pub const MAX_ACCOUNTS: usize = 10;

/// Logging for finding problems. Mail addresses and tokens are masked in the file, the
/// sent log keeps no text of a mail unless that is switched on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Developer {
    /// error, warn, info, debug or trace
    pub log_level: String,
    pub log_to_file: bool,
    /// a line per sent mail: time, recipient count, domains, result
    pub sent_log: bool,
    /// put the subject in the sent log too
    pub sent_log_subjects: bool,
}

impl Default for Developer {
    fn default() -> Self {
        Self {
            log_level: "info".into(),
            log_to_file: false,
            sent_log: true,
            sent_log_subjects: false,
        }
    }
}

impl Developer {
    pub const LEVELS: [&'static str; 5] = ["error", "warn", "info", "debug", "trace"];

    pub fn level(&self) -> &str {
        Self::LEVELS
            .iter()
            .find(|l| l.eq_ignore_ascii_case(&self.log_level))
            .copied()
            .unwrap_or("info")
    }
}

/// The encrypted local cache. How long mail is kept is Mail.sync_days.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// drop mail older than the keep period and extra full texts after every sync
    pub auto_cleanup: bool,
    /// give the freed space back to the disk after a cleanup
    pub compact_after_cleanup: bool,
    /// full mail texts kept for offline reading, the newest win
    pub max_cached_bodies: u32,
    /// folders kept whole on this computer (all mail, texts, pictures, files)
    pub offline_folders: Vec<crate::OfflineFolder>,
    /// accounts kept whole: every folder, also the ones that come later
    pub offline_accounts: Vec<String>,
    /// attachments of those folders up to this many MB are kept too
    pub offline_attachment_mb: u32,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            auto_cleanup: true,
            compact_after_cleanup: true,
            max_cached_bodies: 2000,
            offline_folders: Vec::new(),
            offline_accounts: Vec::new(),
            offline_attachment_mb: crate::DEFAULT_OFFLINE_ATTACH_MB,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    pub sound: bool,
    /// which sound, a name of the freedesktop sound theme (one of SOUND_CHOICES)
    pub sound_name: String,
    /// show subject and sender in the notification, off for shared screens
    pub show_preview: bool,
    /// a small card in the window itself too, at the top right
    pub in_app: bool,
    /// a popup with Accept / Tentative / Decline when a meeting invite comes in by mail
    pub invite_popups: bool,
    /// a reminder card (and desktop notification) before a meeting starts
    pub meeting_reminders: bool,
    /// minutes before the start, one of REMIND_BEFORE_CHOICES
    pub remind_before_mins: u32,
    /// how many times a reminder nobody answered comes back, one of REMIND_REPEAT_CHOICES
    pub remind_repeat: u32,
    /// minutes between those, one of REMIND_EVERY_CHOICES
    pub remind_every_mins: u32,
    /// seconds a popup of new mail or a new invite stays, 0: until it is closed. One of
    /// POPUP_SECS_CHOICES. Meeting reminders stay until answered, they have their own.
    pub popup_secs: u32,
    /// the unread count on the icon in the task bar or dock
    pub badge: bool,
}

/// the lead times you can pick for a meeting reminder, in minutes
pub const REMIND_BEFORE_CHOICES: [u32; 6] = [0, 1, 5, 10, 15, 30];
/// how often an unanswered reminder may come again
pub const REMIND_REPEAT_CHOICES: [u32; 5] = [0, 1, 2, 3, 5];
/// minutes between two of those
pub const REMIND_EVERY_CHOICES: [u32; 3] = [1, 2, 5];
/// how long a popup stays, in seconds; 0 is until it is closed
pub const POPUP_SECS_CHOICES: [u32; 6] = [5, 10, 15, 30, 60, 0];

/// the sounds to pick from: (sound theme name, label). Short ones, the desktop plays
/// them from its own sound theme
pub const SOUND_CHOICES: [(&str, &str); 5] = [
    ("message-new-email", "Mail"),
    ("message", "Message"),
    ("bell", "Bell"),
    ("dialog-information", "Chime"),
    ("complete", "Done"),
];

/// The sound name for the notification of this OS. The choices are freedesktop names,
/// windows knows only its own few (else the toast is silent) and macOS takes the
/// names of /System/Library/Sounds.
pub fn sound_for_os(name: &str) -> &str {
    if cfg!(windows) {
        match name {
            "message-new-email" => "Mail",
            "message" => "IM",
            "bell" => "Reminder",
            "complete" => "SMS",
            _ => "Default",
        }
    } else if cfg!(target_os = "macos") {
        match name {
            "message-new-email" => "Glass",
            "message" => "Ping",
            "bell" => "Hero",
            "complete" => "Tink",
            _ => "Pop",
        }
    } else {
        name
    }
}

/// The choice closest to v, the lower one on a tie. Hand edited files land on a real option.
pub fn nearest_choice(v: u32, choices: &[u32]) -> u32 {
    choices
        .iter()
        .copied()
        .min_by_key(|c| (c.abs_diff(v), *c))
        .unwrap_or(v)
}

impl Notifications {
    /// the reminder numbers snapped to what the settings page offers
    pub fn sanitized(self) -> Self {
        Self {
            remind_before_mins: nearest_choice(self.remind_before_mins, &REMIND_BEFORE_CHOICES),
            remind_repeat: nearest_choice(self.remind_repeat, &REMIND_REPEAT_CHOICES),
            remind_every_mins: nearest_choice(self.remind_every_mins, &REMIND_EVERY_CHOICES),
            // 0 (stay) is kept as it is, nearest would turn it in 5 s
            popup_secs: if self.popup_secs == 0 {
                0
            } else {
                nearest_choice(self.popup_secs, &POPUP_SECS_CHOICES[..5])
            },
            // an unknown name (an old or hand edited file) is the mail sound
            sound_name: if SOUND_CHOICES.iter().any(|(n, _)| *n == self.sound_name) {
                self.sound_name
            } else {
                SOUND_CHOICES[0].0.to_owned()
            },
            ..self
        }
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: false,
            sound_name: SOUND_CHOICES[0].0.to_owned(),
            show_preview: true,
            in_app: true,
            invite_popups: true,
            meeting_reminders: true,
            // 15 minutes was the fixed time before there was a setting
            remind_before_mins: 15,
            remind_repeat: 0,
            remind_every_mins: 2,
            popup_secs: 10,
            badge: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shade {
    #[default]
    System,
    Light,
    Dark,
    HighContrast,
}

impl Shade {
    pub const ALL: [Shade; 4] = [Self::System, Self::Light, Self::Dark, Self::HighContrast];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::HighContrast => "High contrast",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub shade: Shade,
    /// id of a color scheme, unknown ids fall back to the default in the ui
    pub scheme: String,
    /// a theme file of the user (id = file name in the themes folder), it goes over
    /// the shade and the scheme. None or a file that is gone: the normal look
    pub theme: Option<String>,
    pub font_size: f32,
    pub compact: bool,
    /// a picture behind the top bar, like the themes of outlook on the web
    pub header_image: Option<std::path::PathBuf>,
    /// the big ribbon (large buttons, group names), false: one line of buttons
    pub ribbon_big: bool,
    /// the folder pane at the left of the mail, the hamburger and View hide it
    pub folder_pane: bool,
    /// a name of your own at the top left instead of Kopermail, None: Kopermail
    pub title: Option<String>,
    /// the title bar of the desktop instead of our own top bar as title bar, the
    /// fallback for a desktop where the own one does not work well
    pub system_title_bar: bool,
    pub emoji: crate::EmojiLook,
}

/// the most characters a title of your own can have
pub const MAX_TITLE: usize = 30;

/// A title as it may show: one line, no control characters, at most MAX_TITLE.
pub fn clean_title(t: &str) -> Option<String> {
    let t: String = t
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
        .collect();
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shade: Shade::System,
            scheme: "rusty".into(),
            theme: None,
            font_size: 14.0,
            compact: false,
            header_image: None,
            ribbon_big: true,
            folder_pane: true,
            title: None,
            system_title_bar: false,
            emoji: crate::EmojiLook::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadingPane {
    #[default]
    Right,
    Bottom,
    Off,
}

impl ReadingPane {
    pub const ALL: [ReadingPane; 3] = [Self::Right, Self::Bottom, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Right => "Right",
            Self::Bottom => "Bottom",
            Self::Off => "Off",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mail {
    pub reading_pane: ReadingPane,
    /// 0 = mark as read when opened
    pub mark_read_after_secs: u32,
    pub conversation_view: bool,
    /// the old mail under a reply is folded away in the reader
    pub fold_quotes: bool,
    /// size of the mail text in the reading pane in percent
    pub text_zoom: u16,
    /// the line of text under the subject in the list
    pub list_preview: bool,
    /// a small picture under a row when the mail has one attached (costs requests)
    pub list_thumbs: bool,
    /// how far back the local cache goes
    pub sync_days: u32,
    /// load remote images in mail, off by default for tracking pixels
    pub load_remote_images: bool,
    /// draw html mail in the app itself (experimental), off: the hidden browser draws it
    pub new_drawing: bool,
    /// Focused and Other tabs in the inbox
    pub focused_inbox: bool,
    /// seconds a sent mail waits so Undo still works, 0 = off
    pub undo_send_secs: u32,
    /// sync by itself every so many minutes, 0 = only by hand
    pub sync_every_mins: u32,
    /// a quick look at only the inbox every so many minutes, 0 = off; always
    /// shorter then the sync above
    pub inbox_check_mins: u32,
    /// new mail is written as html (markdown), otherwise plain text
    pub compose_html: bool,
    pub signatures: Vec<Signature>,
    /// name of the signature for new mail and for replies/forwards
    pub signature_new: Option<String>,
    pub signature_reply: Option<String>,
    /// per account: its own signature for new mail and replies
    #[serde(default)]
    pub signature_defaults: Vec<SignatureDefault>,
    pub templates: Vec<Template>,
    /// the template a new mail, reply or forward starts with, per account (and "" for
    /// all accounts)
    #[serde(default)]
    pub template_defaults: Vec<TemplateDefault>,
    /// where attachments are saved, None = the downloads folder
    pub download_dir: Option<PathBuf>,
    /// folder ids in Favorites. None: the default ones (inbox, sent, drafts)
    pub favorites: Option<Vec<String>>,
    /// senders (lowercase address) whose pictures from the internet always load
    pub trusted_senders: Vec<String>,
    /// new mail and replies in a window of their own, false: a tab in the main window
    pub compose_in_window: bool,
    /// a red wavy line under wrong words while writing
    pub spell_check: bool,
    /// hunspell language codes like nl_NL, empty: the system language, english, dutch
    pub spell_languages: Vec<String>,
    /// words added with "Add to dictionary"
    pub own_words: Vec<String>,
    /// spelling language per person (first To address, lower case), picked in compose
    #[serde(default)]
    pub spell_by_recipient: std::collections::BTreeMap<String, String>,
    /// dark page while writing in dark mode, the sent mail stays as it is
    pub compose_dark_page: bool,
    /// quotes for %KM_Cookie in templates, one per line
    pub cookies: String,
    /// contact groups: one name in To, Cc or Bcc for a few people
    #[serde(default)]
    pub contact_groups: Vec<crate::ContactGroup>,
    /// mails that fit a rule get a own colour in the list, like outlook conditional formatting
    #[serde(default)]
    pub colour_rules: Vec<crate::ColourRule>,
    /// other From addresses per account id (aliases, send as)
    #[serde(default)]
    pub send_from: std::collections::BTreeMap<String, Vec<String>>,
    /// automatic Cc and Bcc per account id, put on every mail written from it
    #[serde(default)]
    pub auto_copies: std::collections::BTreeMap<String, crate::AutoCopies>,
    /// :) and friends turn into an emoji while typing a mail
    #[serde(default = "yes")]
    pub emoticons: bool,
    /// the emoji picked last, newest first, on top of the picker
    #[serde(default)]
    pub emoji_recent: Vec<String>,
    /// where the search box looks, the last choice stays
    #[serde(default)]
    pub search_scope: SearchScope,
    /// every new mail asks a read receipt (the compose button starts on)
    #[serde(default)]
    pub ask_read_receipt: bool,
    /// what to do when a mail asks a read receipt
    #[serde(default)]
    pub send_receipts: ReceiptAnswer,
}

/// The answer on a mail that asks a read receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptAnswer {
    #[default]
    Ask,
    Never,
    Always,
}

impl ReceiptAnswer {
    pub const ALL: [ReceiptAnswer; 3] = [Self::Ask, Self::Never, Self::Always];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask every time",
            Self::Never => "Never send",
            Self::Always => "Always send",
        }
    }
}

/// Where the search box looks, like the scope list in outlook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchScope {
    Folder,
    /// the open account, all its folders (the search as it always was)
    #[default]
    Mailbox,
    /// every account that is signed in
    All,
}

impl SearchScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Current folder",
            Self::Mailbox => "Current mailbox",
            Self::All => "All mailboxes",
        }
    }
}

fn yes() -> bool {
    true
}

/// The recent emoji of a file: short, once each, at most MAX_RECENT_EMOJI.
fn recent_emoji(list: Vec<String>) -> Vec<String> {
    let mut m = Mail {
        emoji_recent: Vec::new(),
        ..Mail::default()
    };
    // oldest first in, so the newest stays in front
    for e in list.iter().take(MAX_RECENT_EMOJI * 2).rev() {
        m.push_recent_emoji(e);
    }
    m.emoji_recent
}

/// most emoji kept in the recent row of the picker
pub const MAX_RECENT_EMOJI: usize = 24;

impl Mail {
    /// `emoji` to the front of the recent ones, once, at most MAX_RECENT_EMOJI kept.
    /// Something that is not a short emoji (a hand edited file) is not kept.
    pub fn push_recent_emoji(&mut self, emoji: &str) {
        let ok = !emoji.is_empty()
            && emoji.chars().count() <= 12
            && !emoji.chars().any(|c| c.is_control() || c.is_whitespace());
        if !ok {
            return;
        }
        self.emoji_recent.retain(|e| e != emoji);
        self.emoji_recent.insert(0, emoji.to_owned());
        self.emoji_recent.truncate(MAX_RECENT_EMOJI);
    }
}

/// most trusted senders kept
pub const MAX_TRUSTED_SENDERS: usize = 500;

/// Only real looking addresses, lowercase, once each.
fn trusted(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let a = a.trim().to_ascii_lowercase();
        let ok = a.len() <= 254
            && a.split_once('@')
                .is_some_and(|(u, d)| !u.is_empty() && d.contains('.'))
            && !a.chars().any(|c| c.is_whitespace() || c.is_control());
        if ok && !out.contains(&a) {
            out.push(a);
        }
        if out.len() >= MAX_TRUSTED_SENDERS {
            break;
        }
    }
    out
}

impl Default for Mail {
    fn default() -> Self {
        Self {
            reading_pane: ReadingPane::Right,
            mark_read_after_secs: 0,
            conversation_view: true,
            list_preview: true,
            list_thumbs: true,
            sync_days: 30,
            load_remote_images: false,
            fold_quotes: true,
            text_zoom: 100,
            new_drawing: false,
            focused_inbox: true,
            undo_send_secs: 5,
            sync_every_mins: 5,
            inbox_check_mins: 0,
            compose_html: true,
            signatures: Vec::new(),
            signature_new: None,
            signature_reply: None,
            signature_defaults: Vec::new(),
            templates: Vec::new(),
            template_defaults: Vec::new(),
            download_dir: None,
            favorites: None,
            trusted_senders: Vec::new(),
            compose_in_window: false,
            spell_check: true,
            spell_languages: Vec::new(),
            own_words: Vec::new(),
            spell_by_recipient: Default::default(),
            compose_dark_page: true,
            cookies: String::new(),
            contact_groups: Vec::new(),
            colour_rules: Vec::new(),
            send_from: Default::default(),
            auto_copies: Default::default(),
            emoticons: true,
            emoji_recent: Vec::new(),
            search_scope: SearchScope::Mailbox,
            ask_read_receipt: false,
            send_receipts: ReceiptAnswer::Ask,
        }
    }
}

/// A signature, markdown like the mail body. Kept local, outlook has no api for them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub name: String,
    pub text: String,
    /// the accounts it is for (their ids), empty: all of them
    #[serde(default)]
    pub accounts: Vec<String>,
}

/// The signatures one account starts a mail with, over the ones for all accounts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SignatureDefault {
    pub account: String,
    #[serde(default)]
    pub new: Option<String>,
    #[serde(default)]
    pub reply: Option<String>,
}

/// Is a snippet for this account: its list is empty (all) or has the account.
pub fn snippet_for(accounts: &[String], account: &str) -> bool {
    accounts.is_empty() || accounts.iter().any(|a| a == account)
}

/// Account ids as the app makes them: letters and digits, a few, no doubles.
pub(crate) fn clean_accounts(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let ok = !a.is_empty() && a.len() <= 64 && a.chars().all(|c| c.is_ascii_alphanumeric());
        if ok && !out.contains(&a) && out.len() < 32 {
            out.push(a);
        }
    }
    out
}

pub const MAX_SNIPPETS: usize = 50;
pub const MAX_SNIPPET_BYTES: usize = 64 * 1024;
const MAX_SNIPPET_NAME: usize = 80;
const MAX_UNDO_SECS: u32 = 30;
const MAX_SYNC_MINS: u32 = 240;

pub(crate) fn snippet_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SNIPPET_NAME)
        .collect()
}

pub(crate) fn fits(text: &str) -> bool {
    text.len() <= MAX_SNIPPET_BYTES
}

/// The first thing in the text of a signature that was imported from outlook: its html
/// is kept as it is, with the pictures in it, and goes out like that.
pub const EXACT_SIGNATURE_MARK: &str = "<!--kopermail:exact-->";
/// an imported signature holds its pictures, so it may be bigger than a typed one
pub const MAX_EXACT_SIGNATURE_BYTES: usize = 1024 * 1024;

/// A signature imported from outlook, see EXACT_SIGNATURE_MARK.
pub fn is_exact_signature(text: &str) -> bool {
    text.starts_with(EXACT_SIGNATURE_MARK)
}

/// The text of a signature is not too big to keep.
pub fn signature_fits(text: &str) -> bool {
    if is_exact_signature(text) {
        text.len() <= MAX_EXACT_SIGNATURE_BYTES
    } else {
        fits(text)
    }
}

impl Mail {
    fn sanitized(self) -> Self {
        let mut signatures: Vec<Signature> = self
            .signatures
            .into_iter()
            .map(|s| Signature {
                name: snippet_name(&s.name),
                accounts: clean_accounts(s.accounts),
                ..s
            })
            .filter(|s| !s.name.is_empty() && signature_fits(&s.text))
            .collect();
        signatures.dedup_by(|a, b| a.name == b.name);
        signatures.truncate(MAX_SNIPPETS);
        let templates = crate::templates::clean_templates(self.templates, &signatures);
        let template_defaults =
            crate::templates::clean_template_defaults(self.template_defaults, &templates);
        let known = |n: Option<String>| n.filter(|n| signatures.iter().any(|s| &s.name == n));
        let signature_new = known(self.signature_new);
        let signature_reply = known(self.signature_reply);
        let mut signature_defaults: Vec<SignatureDefault> = Vec::new();
        for d in self.signature_defaults {
            let d = SignatureDefault {
                new: known(d.new),
                reply: known(d.reply),
                ..d
            };
            let keep = clean_accounts(vec![d.account.clone()]).len() == 1
                && !signature_defaults.iter().any(|x| x.account == d.account);
            if keep && signature_defaults.len() < 32 {
                signature_defaults.push(d);
            }
        }
        Mail {
            signature_defaults,
            mark_read_after_secs: self.mark_read_after_secs.min(MAX_MARK_READ_SECS),
            text_zoom: self.text_zoom.clamp(MIN_TEXT_ZOOM, MAX_TEXT_ZOOM),
            sync_days: self.sync_days.clamp(MIN_SYNC_DAYS, MAX_SYNC_DAYS),
            undo_send_secs: self.undo_send_secs.min(MAX_UNDO_SECS),
            sync_every_mins: self.sync_every_mins.min(MAX_SYNC_MINS),
            download_dir: self.download_dir.filter(|p| p.is_absolute()),
            favorites: self.favorites.map(|mut f| {
                f.retain(|id| !id.is_empty() && id.len() < 1024);
                f.truncate(50);
                f
            }),
            trusted_senders: trusted(self.trusted_senders),
            emoji_recent: recent_emoji(self.emoji_recent),
            spell_languages: self
                .spell_languages
                .into_iter()
                .filter(|l| {
                    l.len() <= 16
                        && l.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
                .take(8)
                .collect(),
            own_words: self
                .own_words
                .into_iter()
                .filter(|w| {
                    !w.is_empty()
                        && w.chars().count() <= 60
                        && !w.chars().any(|c| c.is_whitespace() || c.is_control())
                })
                .take(5000)
                .collect(),
            spell_by_recipient: spell_by_recipient(self.spell_by_recipient),
            signatures,
            signature_new,
            signature_reply,
            templates,
            template_defaults,
            cookies: crate::folder_prefs::clean_cookies(self.cookies),
            contact_groups: crate::clean_groups(self.contact_groups),
            colour_rules: crate::clean_colour_rules(self.colour_rules),
            send_from: crate::clean_senders(self.send_from),
            auto_copies: crate::clean_auto_copies(self.auto_copies),
            ..self
        }
    }

    pub fn signature(&self, name: Option<&str>) -> Option<&Signature> {
        let name = name?;
        self.signatures.iter().find(|s| s.name == name)
    }

    /// The signatures one account may use.
    pub fn signatures_for(&self, account: &str) -> Vec<Signature> {
        self.signatures
            .iter()
            .filter(|s| snippet_for(&s.accounts, account))
            .cloned()
            .collect()
    }

    /// The signature a new mail (or a reply) of an account starts with: the one set for
    /// that account, else the general one, as long as it is for this account.
    pub fn default_signature(&self, account: &str, reply: bool) -> Option<&Signature> {
        let own = self
            .signature_defaults
            .iter()
            .find(|d| d.account == account);
        let pick = |d: &SignatureDefault| {
            if reply {
                d.reply.clone()
            } else {
                d.new.clone()
            }
        };
        let general = if reply {
            self.signature_reply.clone()
        } else {
            self.signature_new.clone()
        };
        let name = own.and_then(pick).or(general);
        self.signature(name.as_deref())
            .filter(|s| snippet_for(&s.accounts, account))
    }
}

/// Where a Teams meeting opens. A program that is not there gives the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TeamsOpen {
    /// rusty teams, with --join
    RustyTeams,
    /// the microsoft teams app, over its msteams: link
    TeamsApp,
    Browser,
}

/// browser by default, not everyone has rusty teams or the teams app installed
impl Default for TeamsOpen {
    fn default() -> Self {
        Self::Browser
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeFormat {
    #[default]
    H24,
    H12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    #[default]
    Monday,
    Sunday,
}

/// How a date is written where it is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateStyle {
    /// 29 Nov 2026
    #[default]
    Names,
    /// 29/11/2026
    Numbers,
    /// 11/29/2026, like in the US
    Us,
    /// 2026-11-29
    Iso,
}

impl DateStyle {
    pub const ALL: [Self; 4] = [Self::Names, Self::Numbers, Self::Us, Self::Iso];

    /// The same without the year, for the mail list: a day of this year.
    pub fn short_pattern(self) -> &'static str {
        match self {
            Self::Names => "%a %-d %b",
            Self::Numbers => "%a %d/%m",
            Self::Us => "%a %m/%d",
            Self::Iso => "%a %m-%d",
        }
    }

    /// The day as a chrono pattern.
    pub const fn pattern(self) -> &'static str {
        match self {
            Self::Names => "%-d %b %Y",
            Self::Numbers => "%d/%m/%Y",
            Self::Us => "%m/%d/%Y",
            Self::Iso => "%Y-%m-%d",
        }
    }

    /// A day as it looks, for the buttons in the settings.
    pub const fn example(self) -> &'static str {
        match self {
            Self::Names => "29 Nov 2026",
            Self::Numbers => "29/11/2026",
            Self::Us => "11/29/2026",
            Self::Iso => "2026-11-29",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Regional {
    pub time_format: TimeFormat,
    pub week_start: WeekStart,
    pub date_style: DateStyle,
}

impl Regional {
    /// What a short date needs: the clock and how a day is written.
    pub const fn day_and_time(&self) -> (TimeFormat, DateStyle) {
        (self.time_format, self.date_style)
    }
}

/// A coding agent cli a message can be handed to, like `claude` or `codex`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommand {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl AgentCommand {
    /// The program is run directly, never through a shell, so only the name check is needed here.
    pub fn is_valid(&self) -> bool {
        let name_ok = !self.name.trim().is_empty() && self.name.len() <= 64;
        let program_ok = !self.program.trim().is_empty() && !self.program.contains('\0');
        let args_ok = self.args.len() <= 32 && self.args.iter().all(|a| !a.contains('\0'));
        name_ok && program_ok && args_ok
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    pub commands: Vec<AgentCommand>,
    /// the AI assistants: a command line agent or a chat api. Api keys are not here,
    /// they are in the system keyring (see vault::secret)
    pub profiles: Vec<agents::AgentProfile>,
    /// id of the one the AI panel uses
    pub chosen: Option<String>,
    /// where the AI panel of a mail is: "button" (open it with the AI button), "right"
    /// "bottom" (always there) or "floating" (a card over the page, bottom right)
    pub panel: String,
    /// the user's own instructions, added to every question (tone, language, name...)
    pub instructions: String,
    /// the panel made small (only its low bar), kept over a restart
    pub panel_small: bool,
    /// all AI features on or off. Off: no AI button, panel or task anywhere and no
    /// assistant is ever started. On by default, also for an old settings file
    pub enabled: bool,
    /// language codes for Translate, in the order of the user; empty: english and
    /// the language of the system
    pub translate_into: Vec<String>,
}

/// longest own instructions kept
pub const MAX_INSTRUCTIONS: usize = 4000;

fn clean_instructions(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(MAX_INSTRUCTIONS)
        .collect::<String>()
        .trim()
        .to_owned()
}

// panel starts as "button", same as wat sanitized gives back
impl Default for Agents {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            profiles: Vec::new(),
            chosen: None,
            panel: "button".into(),
            instructions: String::new(),
            panel_small: false,
            enabled: true,
            translate_into: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mcp {
    /// off by default, a local server is only started when the user turns it on
    pub enabled: bool,
    pub port: u16,
    /// folder ids agents may read of the first account, from before there were more
    /// accounts; moved into `allowed` when the settings load
    pub allowed_folders: Vec<String>,
    /// per account the folder ids agents may read, none = nothing
    pub allowed: Vec<McpAllow>,
    pub allow_draft_proposals: bool,
}

/// The folders of one account agents may read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpAllow {
    pub account: String,
    pub folders: Vec<String>,
}

impl Mcp {
    pub fn folders_of(&self, account: &str) -> &[String] {
        self.allowed
            .iter()
            .find(|a| a.account == account)
            .map_or(&[][..], |a| a.folders.as_slice())
    }

    /// Allow or take away one folder of one account.
    pub fn toggle_folder(&mut self, account: &str, folder: &str) {
        if !self.allowed.iter().any(|a| a.account == account) {
            self.allowed.push(McpAllow {
                account: account.to_owned(),
                folders: Vec::new(),
            });
        }
        if let Some(a) = self.allowed.iter_mut().find(|a| a.account == account) {
            match a.folders.iter().position(|f| f == folder) {
                Some(i) => {
                    a.folders.remove(i);
                }
                None => a.folders.push(folder.to_owned()),
            }
        }
        self.allowed.retain(|a| !a.folders.is_empty());
    }
}

impl Default for Mcp {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MCP_PORT,
            allowed_folders: Vec::new(),
            allowed: Vec::new(),
            allow_draft_proposals: true,
        }
    }
}

/// The folders of before (one account) go to the first account, once; a hand edited
/// list is kept within reason.
fn mcp_migrated(mut m: Mcp) -> Mcp {
    if !m.allowed_folders.is_empty() {
        let old = std::mem::take(&mut m.allowed_folders);
        if !m.allowed.iter().any(|a| a.account == "primary") {
            m.allowed.push(McpAllow {
                account: "primary".into(),
                folders: old,
            });
        }
    }
    m.allowed.truncate(MAX_ACCOUNTS);
    for a in &mut m.allowed {
        a.folders.truncate(5000);
    }
    m.allowed
        .retain(|a| !a.account.is_empty() && !a.folders.is_empty());
    m
}

impl Settings {
    /// Every setting back to its default, but not what is yours rather than a choice:
    /// the accounts (with their order, names and quiet hours), the lock (a reset may not
    /// take it away), signatures and templates, trusted senders, the assistants, the MCP
    /// tokens and the pgp keys.
    pub fn reset_keeping_accounts(&self) -> Settings {
        Settings {
            accounts: self.accounts.clone(),
            dav: self.dav.clone(),
            lock: self.lock.clone(),
            search_folders: self.search_folders.clone(),
            account_groups: self.account_groups.clone(),
            general: General {
                account_order: self.general.account_order.clone(),
                account_labels: self.general.account_labels.clone(),
                teams_accounts: self.general.teams_accounts.clone(),
                folder_labels: self.general.folder_labels.clone(),
                hidden_folders: self.general.hidden_folders.clone(),
                folder_looks: self.general.folder_looks.clone(),
                folder_order: self.general.folder_order.clone(),
                muted: self.general.muted.clone(),
                ..General::default()
            },
            mail: Mail {
                signatures: self.mail.signatures.clone(),
                templates: self.mail.templates.clone(),
                trusted_senders: self.mail.trusted_senders.clone(),
                ..Mail::default()
            },
            agents: Agents {
                profiles: self.agents.profiles.clone(),
                chosen: self.agents.chosen.clone(),
                ..Agents::default()
            },
            mcp: Mcp {
                allowed: self.mcp.allowed.clone(),
                ..Mcp::default()
            },
            pgp: Pgp {
                my_key: self.pgp.my_key.clone(),
                keys: self.pgp.keys.clone(),
                legacy_secret: self.pgp.legacy_secret.clone(),
                contacts: self.pgp.contacts.clone(),
                ..Pgp::default()
            },
            smime: Smime {
                keys: self.smime.keys.clone(),
                contacts: self.smime.contacts.clone(),
                ..Smime::default()
            },
            ..Settings::default()
        }
    }

    /// Clamp values a hand edited file could break.
    pub fn sanitized(self) -> Self {
        let d = Settings::default();
        let font_size = if self.appearance.font_size.is_finite() {
            self.appearance
                .font_size
                .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        } else {
            d.appearance.font_size
        };
        let scheme = if self.appearance.scheme.trim().is_empty() {
            d.appearance.scheme
        } else {
            self.appearance.scheme
        };
        let port = if self.mcp.port < MIN_MCP_PORT {
            DEFAULT_MCP_PORT
        } else {
            self.mcp.port
        };
        let mut commands: Vec<_> = self
            .agents
            .commands
            .into_iter()
            .filter(AgentCommand::is_valid)
            .collect();
        commands.truncate(MAX_AGENT_COMMANDS);
        // a older file has one `gateway`, it moves in the list here
        let (gateways, default_gateway) = crate::gateways::clean_gateways(
            self.general.legacy_gateway.clone(),
            self.general.gateways.clone(),
            self.general.default_gateway.clone(),
        );
        let (work_start, work_end) =
            clean_work_hours(self.general.work_start, self.general.work_end);
        // the accounts a group may hold: the first one and the added ones
        let known: Vec<String> = std::iter::once("primary".to_owned())
            .chain(
                self.accounts
                    .iter()
                    .filter(|a| ExtraAccount::valid_id(&a.id))
                    .map(|a| a.id.clone()),
            )
            .collect();
        let account_groups = self.account_groups.clone().sanitized(&known);
        Settings {
            general: General {
                browser: self.general.browser.filter(|p| p.is_absolute()),
                teams_program: self.general.teams_program.filter(|p| p.is_absolute()),
                // a plain address, it goes into the sign-in page as data
                account: self.general.account.filter(|a| {
                    a.len() <= 254
                        && a.contains('@')
                        && a.chars()
                            .all(|c| c.is_ascii_graphic() && !"<>\"'`".contains(c))
                }),
                // a short code, the app knows which ones
                holiday_country: self
                    .general
                    .holiday_country
                    .clone()
                    .filter(|c| c.len() == 2 && c.chars().all(|c| c.is_ascii_lowercase())),
                // a mute that is over is gone
                muted: {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64);
                    self.general
                        .muted
                        .iter()
                        .filter(|m| !m.account.is_empty() && (m.until == 0 || m.until > now))
                        .take(MAX_ACCOUNTS + 1)
                        .cloned()
                        .collect()
                },
                people_favorites: self
                    .general
                    .people_favorites
                    .iter()
                    .filter(|id| !id.is_empty() && id.len() <= 512)
                    .take(1000)
                    .cloned()
                    .collect(),
                account_colors: self
                    .general
                    .account_colors
                    .iter()
                    .filter(|c| c.color < ACCOUNT_COLORS && !c.account.is_empty())
                    .take(MAX_ACCOUNTS + 1)
                    .cloned()
                    .collect(),
                work_start,
                work_end,
                work_days: clean_work_days(&self.general.work_days),
                folder_labels: crate::folder_prefs::clean_labels(
                    self.general.folder_labels.clone(),
                ),
                hidden_folders: crate::net_folders::clean_hidden(
                    self.general.hidden_folders.clone(),
                ),
                folder_looks: crate::folder_look::clean_looks(self.general.folder_looks.clone()),
                folder_order: crate::folder_look::clean_orders(self.general.folder_order.clone()),
                // a manual proxy without a good address: the system one, like before
                proxy_url: crate::net_folders::clean_proxy_url(&self.general.proxy_url),
                proxy_mode: match self.general.proxy_mode {
                    crate::ProxyMode::Manual
                        if crate::net_folders::clean_proxy_url(&self.general.proxy_url)
                            .is_empty() =>
                    {
                        crate::ProxyMode::System
                    }
                    m => m,
                },
                gateways,
                default_gateway,
                legacy_gateway: Gateway::default(),
                client_name: clean_client_name(&self.general.client_name),
                ..self.general
            },
            appearance: Appearance {
                font_size,
                scheme,
                title: self.appearance.title.as_deref().and_then(clean_title),
                // only a clean id, it becomes a file name in the themes folder
                theme: self
                    .appearance
                    .theme
                    .clone()
                    .filter(|t| crate::theme_id(t).as_deref() == Some(t.as_str())),
                ..self.appearance
            },
            mail: self.mail.sanitized(),
            accounts: {
                let mut seen = std::collections::HashSet::new();
                self.accounts
                    .into_iter()
                    .filter(|a| {
                        ExtraAccount::valid_id(&a.id)
                            && a.kind.is_valid()
                            && seen.insert(a.id.clone())
                    })
                    .map(|a| ExtraAccount {
                        address: a.address.chars().take(254).collect(),
                        name: a.name.chars().take(200).collect(),
                        ..a
                    })
                    .take(MAX_ACCOUNTS)
                    .collect()
            },
            agents: Agents {
                commands,
                profiles: sanitize_profiles(self.agents.profiles),
                chosen: self
                    .agents
                    .chosen
                    .filter(|c| !c.is_empty() && c.len() <= 128),
                // an unknown value (or none, an old file) is the AI button
                panel: match self.agents.panel.as_str() {
                    "right" | "bottom" | "floating" => self.agents.panel.clone(),
                    _ => "button".into(),
                },
                instructions: clean_instructions(&self.agents.instructions),
                panel_small: self.agents.panel_small,
                enabled: self.agents.enabled,
                translate_into: crate::folder_prefs::clean_langs(self.agents.translate_into),
            },
            mcp: mcp_migrated(Mcp { port, ..self.mcp }),
            pgp: self.pgp.clone().sanitized(),
            smime: self.smime.clone().sanitized(),
            storage: Storage {
                max_cached_bodies: self
                    .storage
                    .max_cached_bodies
                    .clamp(MIN_CACHED_BODIES, MAX_CACHED_BODIES),
                offline_attachment_mb: self
                    .storage
                    .offline_attachment_mb
                    .min(crate::MAX_OFFLINE_ATTACH_MB),
                offline_folders: crate::folder_prefs::clean_offline(self.storage.offline_folders),
                offline_accounts: crate::folder_prefs::clean_offline_accounts(
                    self.storage.offline_accounts,
                ),
                ..self.storage
            },
            lock: self.lock.clone().sanitized(),
            notifications: self.notifications.clone().sanitized(),
            search_folders: super::clean_search_folders(self.search_folders),
            list_columns: self.list_columns.sanitized(),
            shortcuts: super::clean_shortcuts(self.shortcuts),
            google: GoogleSignIn {
                client_id: clean_client_id(&self.google.client_id),
            },
            dav: super::clean_dav(self.dav),
            panes: self.panes.sanitized(),
            local_mail: self.local_mail.sanitized(),
            translate: self.translate.clone().sanitized(),
            account_groups,
            ..self
        }
        .with_clean_sync()
    }
}

/// AI assistants as they are kept: at most 20, a name, and never an api key in the
/// file (those live in the keyring, a key that slipped in here is dropped).
fn sanitize_profiles(list: Vec<agents::AgentProfile>) -> Vec<agents::AgentProfile> {
    list.into_iter()
        .filter(|p| !p.id.trim().is_empty() && p.id.len() <= 128)
        .filter(|p| !p.name.trim().is_empty() && p.name.len() <= 64)
        .take(20)
        .map(|mut p| {
            match &mut p.backend {
                agents::AgentBackend::OpenAi { api_key, .. }
                | agents::AgentBackend::Anthropic { api_key, .. } => api_key.clear(),
                agents::AgentBackend::Command => {}
            }
            p
        })
        .collect()
}

#[cfg(test)]
mod account_tests {
    #[test]
    fn a_reset_keeps_accounts_and_the_lock() {
        let mut s = Settings::default();
        s.accounts.push(ExtraAccount {
            id: "a1".into(),
            address: String::new(),
            name: String::new(),
            kind: AccountKind::default(),
        });
        s.general.account_order = vec!["a1".into()];
        s.lock.pin_hash = Some("hash".into());
        s.mail.load_remote_images = !Settings::default().mail.load_remote_images;
        s.mail.trusted_senders = vec!["x@example.com".into()];
        let r = s.reset_keeping_accounts();
        assert_eq!(r.accounts.len(), 1);
        assert_eq!(r.general.account_order, vec!["a1".to_owned()]);
        assert_eq!(r.lock.pin_hash.as_deref(), Some("hash"));
        assert_eq!(r.mail.trusted_senders.len(), 1);
        assert_eq!(
            r.mail.load_remote_images,
            Settings::default().mail.load_remote_images,
            "a choice goes back"
        );
    }

    use super::*;

    #[test]
    fn trusted_senders_are_cleaned() {
        let list = vec![
            " Bob@Example.com ".into(),
            "bob@example.com".into(),
            "no-at-sign".into(),
            "x@localhost".into(),
            "a b@c.de".into(),
        ];
        assert_eq!(super::trusted(list), vec!["bob@example.com".to_string()]);
    }

    #[test]
    fn imap_accounts_need_real_servers() {
        use super::AccountKind;
        let ok = AccountKind::Imap {
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 465,
            username: "me@gmail.com".into(),
            auth: Default::default(),
        };
        assert!(ok.is_valid());
        // an older file has no auth: a password
        let old: AccountKind = serde_json::from_str(
            r#"{"type":"imap","imap_host":"imap.x.org","imap_port":993,"smtp_host":"smtp.x.org","smtp_port":465,"username":"me"}"#,
        )
        .unwrap();
        assert!(matches!(old, AccountKind::Imap { auth: super::MailAuth::Password, .. }));
        let pop = AccountKind::Pop {
            pop_host: "pop.x.org".into(),
            pop_port: 995,
            smtp_host: "smtp.x.org".into(),
            smtp_port: 465,
            username: "me".into(),
            leave: super::PopLeave { remove_after_days: 99_999, ..Default::default() },
        };
        assert!(!pop.is_valid());
        assert_eq!(super::clean_client_id(" 12-ab.apps.googleusercontent.com "), "12-ab.apps.googleusercontent.com");
        assert_eq!(super::clean_client_id("evil<script>.apps.googleusercontent.com"), "");
        let bad = AccountKind::Imap {
            imap_host: "http://evil".into(),
            imap_port: 993,
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 465,
            username: "me".into(),
            auth: Default::default(),
        };
        assert!(!bad.is_valid());
        // an old settings file has no kind: microsoft
        let old: super::ExtraAccount = serde_json::from_str(r#"{"id":"a1"}"#).unwrap();
        assert_eq!(old.kind, AccountKind::Microsoft);
    }

    #[test]
    fn account_ids_are_safe_folder_names() {
        assert!(ExtraAccount::valid_id("a1764350000000"));
        for bad in ["", "../x", "a/b", "a b", "..", "x".repeat(40).as_str()] {
            assert!(!ExtraAccount::valid_id(bad), "{bad}");
        }
        let s = Settings {
            accounts: vec![
                ExtraAccount {
                    id: "../../etc".into(),
                    address: String::new(),
                    name: String::new(),
                    kind: Default::default(),
                },
                ExtraAccount {
                    id: "abc".into(),
                    address: String::new(),
                    name: String::new(),
                    kind: Default::default(),
                },
                ExtraAccount {
                    id: "abc".into(),
                    address: String::new(),
                    name: String::new(),
                    kind: Default::default(),
                },
            ],
            ..Settings::default()
        }
        .sanitized();
        // the bad one and the double one are gone
        assert_eq!(s.accounts.len(), 1);
        assert_eq!(s.accounts[0].id, "abc");
    }
}

#[cfg(test)]
mod mail_tests {
    use super::*;

    #[test]
    fn statistics_are_on_by_default_also_in_an_old_file() {
        assert!(General::default().statistics);
        let old: General = serde_json::from_str(r#"{"headless": false}"#).unwrap();
        assert!(old.statistics);
        assert!(!old.headless);
    }

    #[test]
    fn snippets_are_cleaned() {
        let mail = Mail {
            signatures: vec![
                Signature {
                    name: " Work\n".into(),
                    text: "Bart".into(),
                    accounts: Vec::new(),
                },
                Signature {
                    name: "  ".into(),
                    text: "x".into(),
                    accounts: Vec::new(),
                },
                Signature {
                    name: "Big".into(),
                    text: "x".repeat(MAX_SNIPPET_BYTES + 1),
                    accounts: Vec::new(),
                },
            ],
            signature_new: Some("Work".into()),
            signature_reply: Some("gone".into()),
            undo_send_secs: 999,
            download_dir: Some("relative/dir".into()),
            ..Mail::default()
        }
        .sanitized();
        assert_eq!(mail.signatures.len(), 1);
        assert_eq!(mail.signatures[0].name, "Work");
        assert_eq!(mail.signature_new.as_deref(), Some("Work"));
        assert_eq!(mail.signature_reply, None);
        assert_eq!(mail.undo_send_secs, MAX_UNDO_SECS);
        assert_eq!(mail.download_dir, None);
    }

    #[test]
    fn todo_settings_are_on_when_missing() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.todo.confirm_delete && s.todo.new_on_top && s.todo.show_planned);
        let s: Settings = serde_json::from_str(r#"{"todo": {"confirm_delete": false}}"#).unwrap();
        assert!(!s.todo.confirm_delete);
        assert!(s.todo.starred_on_top, "the rest keeps its default");
    }

    #[test]
    fn teams_meetings_open_in_the_browser_by_default() {
        assert_eq!(TeamsOpen::default(), TeamsOpen::Browser);
        // a saved choice stays as it was
        let g: TeamsOpen = serde_json::from_str("\"rusty-teams\"").unwrap();
        assert_eq!(g, TeamsOpen::RustyTeams);
    }

    #[test]
    fn a_relative_teams_program_is_dropped() {
        let with = |p: PathBuf| {
            let mut s = Settings::default();
            s.general.teams_program = Some(p);
            s.sanitized().general.teams_program
        };
        assert_eq!(with("teams".into()), None);
        let full = std::env::temp_dir().join("teams");
        assert_eq!(with(full.clone()), Some(full));
    }

    #[test]
    fn shared_mailbox_kind_checks_owner_and_address() {
        let ok = AccountKind::Shared {
            owner: "primary".into(),
            address: "desk@contoso.com".into(),
        };
        assert!(ok.is_valid());
        let bad = AccountKind::Shared {
            owner: "primary".into(),
            address: "desk/x@contoso.com".into(),
        };
        assert!(!bad.is_valid());
        let json = serde_json::to_string(&ok).unwrap();
        assert!(json.contains(r#""type":"shared""#), "{json}");
    }

    #[test]
    fn signatures_per_account() {
        let sig = |name: &str, accounts: &[&str]| Signature {
            name: name.into(),
            text: "x".into(),
            accounts: accounts.iter().map(|a| a.to_string()).collect(),
        };
        let m = Mail {
            signatures: vec![
                sig("Work", &["primary"]),
                sig("Home", &["a1"]),
                sig("All", &[]),
            ],
            signature_new: Some("All".into()),
            signature_defaults: vec![SignatureDefault {
                account: "primary".into(),
                new: Some("Work".into()),
                reply: None,
            }],
            ..Mail::default()
        };
        let names = |l: Vec<Signature>| l.into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(m.signatures_for("primary")), ["Work", "All"]);
        assert_eq!(names(m.signatures_for("a1")), ["Home", "All"]);
        // own default first, else the general one
        assert_eq!(m.default_signature("primary", false).unwrap().name, "Work");
        assert_eq!(m.default_signature("a1", false).unwrap().name, "All");
        assert!(m.default_signature("a1", true).is_none());
        // a default that is not for the account is not used
        let m2 = Mail {
            signature_new: Some("Home".into()),
            ..m.clone()
        };
        assert!(m2.default_signature("a2", false).is_none());
        // old settings without accounts: for all
        let old: Signature = serde_json::from_str(r#"{"name":"S","text":"t"}"#).unwrap();
        assert!(snippet_for(&old.accounts, "anything"));
        // bad ids and defaults of unknown signatures go
        let dirty = Mail {
            signatures: vec![sig("Work", &["primary", "../x", "primary"])],
            signature_defaults: vec![SignatureDefault {
                account: "primary".into(),
                new: Some("Gone".into()),
                reply: Some("Work".into()),
            }],
            ..Mail::default()
        }
        .sanitized();
        assert_eq!(dirty.signatures[0].accounts, ["primary"]);
        assert_eq!(dirty.signature_defaults[0].new, None);
        assert_eq!(dirty.signature_defaults[0].reply.as_deref(), Some("Work"));
    }

    #[test]
    fn account_label_is_one_short_line() {
        assert_eq!(clean_account_label("  Work\n mail  "), "Work mail");
        assert_eq!(
            clean_account_label(&"x".repeat(100)).chars().count(),
            MAX_ACCOUNT_LABEL
        );
        assert_eq!(clean_account_label("   "), "");
    }

    #[test]
    fn client_name_is_one_short_line() {
        assert_eq!(clean_client_name("  Bart\n laptop "), "Bart laptop");
        assert_eq!(clean_client_name(&"x".repeat(100)).chars().count(), MAX_CLIENT_NAME);
        let g = General {
            client_name: " Home pc ".into(),
            ..General::default()
        };
        assert_eq!(g.computer_name(), "Home pc");
    }

    #[test]
    fn lock_settings_are_kept_sane() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(!s.lock.has_pin());
        let raw = r#"{"lock": {"pin_hash": "bad hash\n", "auto_lock_mins": 9999, "lock_on_start": true}}"#;
        let s: Settings = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
        assert!(
            !s.lock.has_pin(),
            "a hash with control signs or spaces is dropped"
        );
        assert_eq!(s.lock.auto_lock_mins, MAX_AUTO_LOCK_MINS);
        // a pattern without a pin does not stay
        let raw = r#"{"lock": {"pattern_hash": "$argon2id$v=19$x"}}"#;
        let s: Settings = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
        assert!(!s.lock.has_pattern());
    }
}

#[cfg(test)]
mod emoji_recent_tests {
    use super::*;

    #[test]
    fn newest_first_once_and_capped() {
        let mut m = Mail::default();
        for i in 0..30u32 {
            let e = char::from_u32(0x1F600 + i).map(String::from).unwrap_or_default();
            m.push_recent_emoji(&e);
        }
        m.push_recent_emoji("\u{1F601}");
        assert_eq!(m.emoji_recent.len(), MAX_RECENT_EMOJI);
        assert_eq!(m.emoji_recent[0], "\u{1F601}");
        assert_eq!(m.emoji_recent.iter().filter(|e| *e == "\u{1F601}").count(), 1);
    }

    #[test]
    fn junk_is_not_kept() {
        let mut m = Mail::default();
        m.push_recent_emoji("");
        m.push_recent_emoji("a b");
        m.push_recent_emoji("this is far too long for an emoji");
        assert!(m.emoji_recent.is_empty());
        let kept = recent_emoji(vec!["\u{1F600}".into(), "\u{1F600}".into(), "x\ny".into()]);
        assert_eq!(kept, vec!["\u{1F600}".to_string()]);
    }

    #[test]
    fn old_files_get_the_replace_on() {
        let m: Mail = serde_json::from_str("{}").expect("parse");
        assert!(m.emoticons);
    }
}

#[cfg(test)]
mod work_hours_tests {
    use super::*;

    #[test]
    fn defaults_are_nine_to_five_on_weekdays() {
        let g = General::default();
        assert_eq!((g.work_start, g.work_end), (540, 1020));
        assert!(g.is_work_day(0) && g.is_work_day(4));
        assert!(!g.is_work_day(5) && !g.is_work_day(6));
    }

    #[test]
    fn broken_hours_and_days_are_cleaned() {
        let raw =
            r#"{"general": {"work_start": 1000, "work_end": 600, "work_days": [6, 9, 2, 2]}}"#;
        let s = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
        assert_eq!((s.general.work_start, s.general.work_end), (540, 1020));
        assert_eq!(s.general.work_days, vec![2, 6]);
        assert_eq!(clean_work_hours(480, 5000), (480, DAY_MINUTES));
        assert_eq!(clean_work_hours(2000, 3000), (540, 1020));
    }

    #[test]
    fn invite_popups_are_on_in_an_old_file() {
        let raw = r#"{"notifications": {"enabled": false, "in_app": true}}"#;
        let s = serde_json::from_str::<Settings>(raw).unwrap();
        assert!(s.notifications.invite_popups);
        let off = r#"{"notifications": {"invite_popups": false}}"#;
        let s = serde_json::from_str::<Settings>(off).unwrap();
        assert!(!s.notifications.invite_popups);
    }

    #[test]
    fn reminder_settings_default_and_snap() {
        let s = serde_json::from_str::<Settings>(r#"{"notifications": {}}"#).unwrap();
        assert!(s.notifications.meeting_reminders);
        assert_eq!(s.notifications.remind_before_mins, 15);
        assert_eq!(s.notifications.popup_secs, 10);
        assert_eq!(s.notifications.remind_repeat, 0);
        let raw = r#"{"notifications": {"remind_before_mins": 9999, "remind_repeat": 4,
            "remind_every_mins": 0}}"#;
        let s = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
        assert_eq!(s.notifications.remind_before_mins, 30);
        assert_eq!(
            s.notifications.remind_repeat, 3,
            "a tie goes to the lower one"
        );
        assert_eq!(s.notifications.remind_every_mins, 1);
        assert_eq!(nearest_choice(7, &REMIND_BEFORE_CHOICES), 5);
        assert_eq!(nearest_choice(5, &[]), 5);
    }

    #[test]
    fn an_old_file_gets_the_default_hours() {
        let s = serde_json::from_str::<Settings>(r#"{"general": {}}"#).unwrap();
        assert_eq!(s.general.work_days, vec![0, 1, 2, 3, 4]);
        assert_eq!(s.general.work_end, DEFAULT_WORK_END);
    }
}

#[cfg(test)]
mod popup_secs_tests {
    use super::*;

    #[test]
    fn popup_time_snaps_to_a_choice_and_zero_stays() {
        let n = |secs| Notifications { popup_secs: secs, ..Notifications::default() }.sanitized();
        assert_eq!(n(0).popup_secs, 0);
        assert_eq!(n(12).popup_secs, 10);
        assert_eq!(n(9999).popup_secs, 60);
        assert_eq!(n(1).popup_secs, 5);
    }
}

#[cfg(test)]
mod ai_switch_tests {
    use super::*;

    #[test]
    fn ai_is_on_by_default_also_in_an_old_file() {
        assert!(Agents::default().enabled);
        // a file from before the switch: no "enabled" in it
        let old: Settings =
            serde_json::from_str(r#"{"agents":{"panel":"right","panel_small":true}}"#).unwrap();
        assert!(old.agents.enabled);
        assert!(old.sanitized().agents.enabled);
        let off: Settings = serde_json::from_str(r#"{"agents":{"enabled":false}}"#).unwrap();
        assert!(!off.sanitized().agents.enabled);
    }

    // the old chat actions (answer-this, build-this) and old profile fields are
    // not known anymore: the file still loads and they are gone after a save
    #[test]
    fn old_agent_actions_are_dropped_on_load() {
        let old = r#"{"agents":{
            "actions":[{"id":"answer-this","label":"Answer this"},{"id":"build-this"}],
            "default_action":"answer-this",
            "profiles":[{"id":"claude-host","name":"Claude Code","environment":"Host",
                "command":"claude -p","open_session_command":""}],
            "chosen":"claude-host"}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        let s = s.sanitized();
        assert_eq!(s.agents.chosen.as_deref(), Some("claude-host"));
        assert_eq!(s.agents.profiles.len(), 1);
        let saved = serde_json::to_string(&s).unwrap();
        assert!(!saved.contains("answer-this") && !saved.contains("build-this"));
        assert!(!saved.contains("open_session_command") && !saved.contains("environment"));
    }
}

/// Most people get mail in one language, a few thousand is plenty.
pub const MAX_SPELL_RECIPIENTS: usize = 2000;

/// Only real looking addresses and dictionary codes, a broken file gives nothing odd.
fn spell_by_recipient(
    map: std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    map.into_iter()
        .filter(|(addr, lang)| {
            addr.len() <= 320
                && addr.contains('@')
                && !addr.chars().any(|c| c.is_whitespace() || c.is_control())
                && !lang.is_empty()
                && lang.len() <= 32
                && lang
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .map(|(a, l)| (a.to_lowercase(), l))
        .take(MAX_SPELL_RECIPIENTS)
        .collect()
}

#[cfg(test)]
mod spell_recipient_tests {
    use super::*;

    #[test]
    fn odd_entries_are_dropped() {
        let map: std::collections::BTreeMap<String, String> = [
            ("Ann@Example.com", "nl_NL"),
            ("no-at-sign", "nl_NL"),
            ("bob@x.com", "../../x"),
            ("eve@x.com", ""),
            ("a b@x.com", "de_DE"),
        ]
        .into_iter()
        .map(|(a, l)| (a.to_owned(), l.to_owned()))
        .collect();
        let out = spell_by_recipient(map);
        assert_eq!(out.len(), 1);
        assert_eq!(out.get("ann@example.com").map(String::as_str), Some("nl_NL"));
    }
}
