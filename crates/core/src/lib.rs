// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Domain types shared by the store, the session and the ui.

mod address;
pub use address::address_line;

use serde::{Deserialize, Serialize};

pub mod clock;
pub mod focus;
pub mod junk;
pub mod search_query;
pub mod sender_auth;
pub mod start_command;
pub mod subject;
pub mod text;
pub mod update_sig;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub unread: u32,
    /// None for a top level folder
    #[serde(default)]
    pub parent_id: Option<String>,
    /// all mails in it on the server (Drafts shows this as [n], like outlook)
    #[serde(default)]
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSummary {
    pub id: String,
    pub folder_id: String,
    pub subject: String,
    pub from: String,
    pub preview: String,
    /// unix seconds, utc
    pub received: i64,
    pub is_read: bool,
    pub flagged: bool,
    pub has_attachments: bool,
    /// bare address of the sender, for replies and the address suggestions
    #[serde(default)]
    pub from_address: String,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub categories: Vec<String>,
    /// Focused inbox: false means the message is in "Other"
    #[serde(default = "yes")]
    pub focused: bool,
    #[serde(default)]
    pub is_draft: bool,
    #[serde(default)]
    pub high_importance: bool,
    /// local only, outlook has no api for pins
    #[serde(default)]
    pub pinned: bool,
    /// I am @mentioned in it
    #[serde(default)]
    pub mentioned: bool,
    /// "Name <address>; ..." of To, shown instead of the sender in Sent and Drafts
    #[serde(default)]
    pub to: String,
    /// a meeting invite (or answer to one)
    #[serde(default)]
    pub invite: bool,
    /// bytes of the whole mail, 0 when the server did not say
    #[serde(default)]
    pub size: u64,
    /// what I did with it last: 0 nothing, 1 replied, 2 forwarded
    #[serde(default)]
    pub verb: u8,
    /// sender check of the receiving server, see `sender_auth`: 0 not known, 1 passed, 2 failed
    #[serde(default)]
    pub sender_auth: u8,
    /// when the own server (or this pc, for pop) got the mail, unix seconds. 0 not known.
    /// `received` can be the Date the sender wrote himself, this one is not from him
    #[serde(default)]
    pub arrived: i64,
}

fn yes() -> bool {
    true
}

impl Default for MessageSummary {
    fn default() -> Self {
        Self {
            id: String::new(),
            folder_id: String::new(),
            subject: String::new(),
            from: String::new(),
            preview: String::new(),
            received: 0,
            is_read: false,
            flagged: false,
            has_attachments: false,
            from_address: String::new(),
            conversation_id: String::new(),
            categories: Vec::new(),
            // without focused inbox everything counts as focused
            focused: true,
            is_draft: false,
            high_importance: false,
            pinned: false,
            mentioned: false,
            to: String::new(),
            invite: false,
            size: 0,
            verb: 0,
            sender_auth: 0,
            arrived: 0,
        }
    }
}

/// One endpoint the web client was seen calling. No query, no headers, so no secrets.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ObservedEndpoint {
    pub method: String,
    pub host: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Starting,
    /// a sign-in is needed and its browser window is on the way, not on screen yet
    OpeningSignIn,
    /// the browser window is open and waits for the user to sign in
    NeedsSignIn,
    Ready {
        hosts: Vec<String>,
    },
    Failed(String),
}

/// A message opened in the reader: the summary plus what only the full fetch gives.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MessageBody {
    pub id: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    /// "Name <address>" of the sender
    #[serde(default)]
    pub from: String,
    /// plain text, also made from the html one, for quoting and for agents
    pub text: String,
    /// the original html when the mail has one. Only shown as rich text, never run.
    #[serde(default)]
    pub html: Option<String>,
}
