// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The extra accounts and how each of them signs in.

use super::*;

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
pub(super) fn clean_client_id(id: &str) -> String {
    let id = id.trim();
    let ok = id.len() <= 200
        && id.ends_with(".apps.googleusercontent.com")
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    if ok { id.to_owned() } else { String::new() }
}

/// the most days a pop mail can be left on the server by the day rule
pub const MAX_POP_KEEP_DAYS: u32 = 3650;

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
