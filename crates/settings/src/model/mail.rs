// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading and writing mail, with the signatures.

use lang::{tr, trc};
use super::*;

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
            Self::Right => trc!("pane|Right"),
            Self::Bottom => tr!("Bottom"),
            Self::Off => tr!("Off"),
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
    /// work accounts: lists of many folders and texts of mails before they are opened.
    /// Off: only what you look at. Some companies lock a account that reads a lot of mail
    #[serde(default)]
    pub fetch_ahead: bool,
    /// draw html mail in the app itself (experimental), off: the hidden browser draws it
    pub new_drawing: bool,
    /// mails get a dark background too in a dark theme. It was off before and every file
    /// has that written down, with the new name they all start with it on
    #[serde(default = "yes", rename = "dark_mails")]
    pub dark_mail: bool,
    /// Focused and Other tabs in the inbox
    pub focused_inbox: bool,
    /// mail of somebody who never mailed before waits behind a line on top of the inbox
    pub hold_new_senders: bool,
    /// when that was put on (unix seconds), who mailed before it is known
    pub hold_since: i64,
    /// new senders that may come in the inbox, the last one first
    pub let_in: Vec<String>,
    /// imap and pop: learn from Junk what junk is and move new mail that looks like it
    pub junk_filter: bool,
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
    /// folder ids the user opened in the tree, of all accounts. The rest is closed
    #[serde(default)]
    pub open_folders: std::collections::BTreeSet<String>,
    /// senders (lowercase address) whose pictures from the internet always load
    pub trusted_senders: Vec<String>,
    /// senders (lowercase address) the user said are real: the "Unverified sender"
    /// warning is not shown for them, like internal alert mails without spf or dkim
    pub verified_senders: Vec<String>,
    /// new mail and replies in a window of their own, false: a tab in the main window
    pub compose_in_window: bool,
    /// a red wavy line under wrong words while writing
    pub spell_check: bool,
    /// hunspell language codes like nl_NL, empty: the system language, english, dutch
    pub spell_languages: Vec<String>,
    /// the speech model of Dictate, empty: the standard one
    #[serde(default)]
    pub speech_model: String,
    /// the language Dictate listens for, empty: the one of the system
    #[serde(default)]
    pub speech_language: String,
    /// the chosen assistant corrects what was dictated, off: the text goes nowhere
    #[serde(default)]
    pub speech_fix: bool,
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
            Self::Ask => tr!("Ask every time"),
            Self::Never => tr!("Never send"),
            Self::Always => tr!("Always send"),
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
            Self::Folder => tr!("Current folder"),
            Self::Mailbox => tr!("Current mailbox"),
            Self::All => tr!("All mailboxes"),
        }
    }
}

fn yes() -> bool {
    true
}

/// The recent emoji of a file: short, once each, at most MAX_RECENT_EMOJI.
pub(super) fn recent_emoji(list: Vec<String>) -> Vec<String> {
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

/// Looks like a real address: the lists of senders keep no other ones.
pub fn is_sender_address(a: &str) -> bool {
    a.len() <= 254
        && a.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.'))
        && !a.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Only real looking addresses, lowercase, once each.
pub(super) fn trusted(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let a = a.trim().to_ascii_lowercase();
        if is_sender_address(&a) && !out.contains(&a) {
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
            fetch_ahead: false,
            new_drawing: false,
            dark_mail: true,
            focused_inbox: true,
            hold_new_senders: false,
            junk_filter: false,
            hold_since: 0,
            let_in: Vec::new(),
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
            open_folders: Default::default(),
            trusted_senders: Vec::new(),
            verified_senders: Vec::new(),
            compose_in_window: false,
            spell_check: true,
            spell_languages: Vec::new(),
            speech_model: String::new(),
            speech_language: String::new(),
            speech_fix: false,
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
pub(super) const MAX_UNDO_SECS: u32 = 30;
pub(super) const MAX_SYNC_MINS: u32 = 240;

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
    // pictures (a logo, an icon) are in the text as data:, those may make it bigger
    if is_exact_signature(text) || text.contains("src=\"data:image/") {
        text.len() <= MAX_EXACT_SIGNATURE_BYTES
    } else {
        fits(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_with_pictures_may_be_bigger() {
        let big = "x".repeat(MAX_SNIPPET_BYTES + 10);
        assert!(!signature_fits(&big));
        let with_pic = format!("<img src=\"data:image/png;base64,{big}\">");
        assert!(signature_fits(&with_pic));
        let too_big = format!("<img src=\"data:image/png;base64,{}\">", "x".repeat(MAX_EXACT_SIGNATURE_BYTES));
        assert!(!signature_fits(&too_big));
    }
}
