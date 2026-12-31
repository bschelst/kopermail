// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The settings tree, one struct per settings page.

mod accounts;
mod general;
mod looks;
mod mail;
mod regional;
mod helpers;

pub use accounts::{AccountKind, ExtraAccount, MAX_POP_KEEP_DAYS, MailAuth, PopLeave};
use accounts::clean_client_id;
pub use general::{ACCOUNT_COLORS, AccountColor, AccountLabel, AccountMute, DAY_MINUTES, DEFAULT_WORK_END, DEFAULT_WORK_START, General, MAX_ACCOUNT_LABEL, MAX_CLIENT_NAME, clean_account_label, clean_client_name, clean_work_days, clean_work_hours, host_name};
pub use looks::{Appearance, MAX_TITLE, Notifications, POPUP_SECS_CHOICES, REMIND_BEFORE_CHOICES, REMIND_EVERY_CHOICES, REMIND_REPEAT_CHOICES, SOUND_CHOICES, Shade, clean_title, nearest_choice, sound_for_os};
pub use mail::{EXACT_SIGNATURE_MARK, MAX_EXACT_SIGNATURE_BYTES, MAX_RECENT_EMOJI, MAX_SNIPPETS, MAX_SNIPPET_BYTES, MAX_TRUSTED_SENDERS, Mail, ReadingPane, ReceiptAnswer, SearchScope, Signature, SignatureDefault, is_exact_signature, is_sender_address, signature_fits, snippet_for};
use mail::{MAX_SYNC_MINS, MAX_UNDO_SECS, recent_emoji, trusted};
pub(crate) use mail::{clean_accounts, fits, snippet_name};
pub use regional::{DateStyle, Regional, TimeFormat, WeekStart};
pub use helpers::{AgentCommand, Agents, MAX_INSTRUCTIONS, Mcp, McpAllow};
use helpers::{clean_instructions, mcp_migrated};

use std::path::PathBuf;

pub use outlook_core::text::valid_host;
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
            open_folders: self
                .open_folders
                .into_iter()
                .filter(|id| !id.is_empty() && id.len() < 1024)
                .take(2000)
                .collect(),
            trusted_senders: trusted(self.trusted_senders),
            let_in: trusted(self.let_in),
            verified_senders: trusted(self.verified_senders),
            emoji_recent: recent_emoji(self.emoji_recent),
            speech_model: short_code(self.speech_model),
            speech_language: short_code(self.speech_language),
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

    /// Is this signature the one new mail (or replies) start with? A signature for a few
    /// accounts counts per account, so two of those can be on at the same time.
    pub fn signature_is_default(&self, name: &str, reply: bool) -> bool {
        let Some(sig) = self.signature(Some(name)) else {
            return false;
        };
        if sig.accounts.is_empty() {
            let general = if reply {
                &self.signature_reply
            } else {
                &self.signature_new
            };
            return general.as_deref() == Some(name);
        }
        sig.accounts.iter().all(|a| {
            self.default_signature(a, reply)
                .is_some_and(|s| s.name == name)
        })
    }

    /// Switch a signature on or off for new mail (or replies). One for all accounts sets
    /// the general choice, one for some accounts sets the choice of those accounts only.
    pub fn set_signature_default(&mut self, name: &str, reply: bool, on: bool) {
        let Some(accounts) = self.signature(Some(name)).map(|s| s.accounts.clone()) else {
            return;
        };
        let general = if reply {
            &mut self.signature_reply
        } else {
            &mut self.signature_new
        };
        if accounts.is_empty() {
            *general = on.then(|| name.to_owned());
            return;
        }
        // off: the general one goes too when it was this one, else it stays on
        if !on && general.as_deref() == Some(name) {
            *general = None;
        }
        for account in accounts {
            let own = self
                .signature_defaults
                .iter()
                .find(|d| d.account == account)
                .and_then(|d| if reply { d.reply.clone() } else { d.new.clone() });
            if on {
                self.set_account_signature(account, reply, Some(name.to_owned()));
            } else if own.as_deref() == Some(name) {
                self.set_account_signature(account, reply, None);
            }
        }
    }

    /// Set (or clear with None) the signature of one account for new mail or replies.
    pub fn set_account_signature(&mut self, account: String, reply: bool, name: Option<String>) {
        let list = &mut self.signature_defaults;
        let i = match list.iter().position(|d| d.account == account) {
            Some(i) => i,
            // sanitized() keeps 32, more would be gone again after a reload
            None if list.len() >= 32 || name.is_none() => return,
            None => {
                list.push(SignatureDefault {
                    account,
                    ..Default::default()
                });
                list.len() - 1
            }
        };
        if reply {
            list[i].reply = name;
        } else {
            list[i].new = name;
        }
        // nothing set anymore, the line goes
        if list[i].new.is_none() && list[i].reply.is_none() {
            list.remove(i);
        }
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
                let_in: self.mail.let_in.clone(),
                verified_senders: self.mail.verified_senders.clone(),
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
                language: self.general.language.filter(|l| lang::known(l)),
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
mod account_tests;

#[cfg(test)]
mod mail_tests;

#[cfg(test)]
mod emoji_recent_tests;

#[cfg(test)]
mod work_hours_tests;

#[cfg(test)]
mod popup_secs_tests;

#[cfg(test)]
mod ai_switch_tests;
#[cfg(test)]
mod open_folders_tests;

/// Most people get mail in one language, a few thousand is plenty.
pub const MAX_SPELL_RECIPIENTS: usize = 2000;

/// A id or language code, anything else counts as not set.
fn short_code(s: String) -> String {
    let good = s.len() <= 16 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if good { s } else { String::new() }
}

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
mod spell_recipient_tests;
