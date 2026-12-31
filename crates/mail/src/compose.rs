// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing mail. Every mail goes through a draft on the server, like outlook web does:
//! create (or createReply/createReplyAll/createForward), patch, add attachments, send.
//! That gives html with the quoted thread, scheduled send and attachments of any count.

mod matching;
mod recipients;
mod server;
mod taken;
mod uploads;

pub use matching::{CopyKind, ItemCopies, LocalFile, img_cid, pairs, text_has_cid};
pub use recipients::{bare_address, display_name, reply_recipients, split_addresses};
use recipients::{final_recipients, recipient_list};
pub use uploads::only_on_server;
use uploads::{check_attachments, clean_file_name, upload, upload_link, with_link_list};
pub(crate) use uploads::not_uploaded;
pub use server::{create, discard, discard_all, discard_for_good, load_draft, save, send, send_draft, update};
use server::{id_of, post};
pub(crate) use server::patch_json;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::{Value, json};
use session::{FetchRequest, Method};

use crate::actions::message_path;
use crate::api::MailApi;
use crate::format::{insert_before_quote, text_to_html};
use crate::parse::{field, recipients};
use crate::sync::API;

/// One file. A request through the page is ~4 MB at most after base64.
pub const MAX_ATTACHMENT_BYTES: usize = 3 * 1024 * 1024;
/// All files of one mail together, exchange usually refuses more than this anyway.
pub const MAX_TOTAL_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;
const MAX_RECIPIENTS: usize = 500;
pub const MAX_SUBJECT_CHARS: usize = 255;
const MAX_ADDRESS: usize = 254;
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_CATEGORIES: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Importance {
    Low,
    #[default]
    Normal,
    High,
}

impl Importance {
    fn as_str(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
        }
    }

    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "high" => Self::High,
            _ => Self::Normal,
        }
    }
}

/// MAPI PidTagSensitivity, set as an extended property (the REST message has no field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Sensitivity {
    #[default]
    Normal,
    Personal,
    Private,
    Confidential,
}

impl Sensitivity {
    fn mapi(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Personal => 1,
            Self::Private => 2,
            Self::Confidential => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub name: String,
    pub content_type: String,
    /// base64 in the outbox row, a json list of numbers would be 3-4 times bigger
    #[serde(with = "b64")]
    pub bytes: Vec<u8>,
    /// a picture in the text: the body has `cid:<this>` where it shows
    pub inline_id: Option<String>,
}

impl Attachment {
    /// Who this file is by its content: name and bytes. Two different files with the
    /// same name and size were seen as one before and the second went never along.
    /// FNV-1a, the same on every run and platform (the key is kept in the outbox)
    pub fn content_key(&self) -> u64 {
        const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const PRIME: u64 = 0x0100_0000_01b3;
        let name = self.name.as_bytes().iter();
        let all = name.chain(std::iter::once(&0u8)).chain(self.bytes.iter());
        all.fold(OFFSET, |h, b| (h ^ u64::from(*b)).wrapping_mul(PRIME))
    }
}

/// A cloud file (OneDrive, SharePoint, any https link) attached as a link, like
/// "Share link" in outlook. The file itself stays where it is.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkAttachment {
    pub name: String,
    pub url: String,
}

impl LinkAttachment {
    /// Only https, the name falls back to the last part of the address.
    pub fn new(url: &str, name: &str) -> Result<Self> {
        let url = url.trim();
        if !url.to_ascii_lowercase().starts_with("https://")
            || crate::format::safe_link(url).is_none()
        {
            bail!("a link attachment needs an https address");
        }
        let name = if name.trim().is_empty() {
            url.trim_end_matches('/')
                .rsplit('/')
                .next()
                .and_then(|n| n.split(['?', '#']).next())
                .filter(|n| !n.is_empty())
                .unwrap_or("Link")
                .to_owned()
        } else {
            name.trim().to_owned()
        };
        Ok(Self {
            name: clean_file_name(&name),
            url: url.to_owned(),
        })
    }

    fn provider(&self) -> &'static str {
        let l = self.url.to_ascii_lowercase();
        // personal onedrive (-my.sharepoint.com) and team sites are both business
        if l.contains(".sharepoint.com") {
            "oneDriveBusiness"
        } else if l.contains("1drv.ms") || l.contains("onedrive.live.com") {
            "oneDriveConsumer"
        } else {
            "other"
        }
    }
}

/// Serde is for the offline outbox (kept in the encrypted cache until it is sent).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Draft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub reply_to: Vec<String>,
    pub subject: String,
    pub body: String,
    /// body is markdown and goes out as html, otherwise plain text
    pub html: bool,
    pub importance: Importance,
    pub sensitivity: Sensitivity,
    pub read_receipt: bool,
    pub delivery_receipt: bool,
    pub categories: Vec<String>,
    /// scheduled send, unix seconds. Exchange keeps the mail in the outbox until then.
    pub send_at: Option<i64>,
    /// files not on the server yet
    pub attachments: Vec<Attachment>,
    /// cloud files attached as a link
    pub links: Vec<LinkAttachment>,
    /// the body has the original mail in it already (the editor shows it), the quote
    /// outlook makes for a reply or forward is not added again
    pub own_quote: bool,
    /// the compose window shows the reply recipients itself, then its lists are the
    /// whole truth and the ones outlook filled in are not added again
    pub exact_recipients: bool,
    /// bare addresses the user took off a reply before the server said who it goes to.
    /// The server lists count still, without these
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recipients_off: Vec<String>,
    /// signed or encrypted with PGP: then the app builds the mime itself
    pub pgp: Option<PgpMode>,
    /// signed and/or encrypted with S/MIME, also built here. Never together with pgp
    pub smime: Option<SmimeMode>,
    /// the mark of a mail in the outbox, set once when it first goes out. It goes on
    /// the server draft (and in the Message-ID) so a retry can see it was sent already
    pub outbox_id: Option<String>,
    /// the mark of an earlier try that may have gone out, on a mail taken back from the
    /// outbox to change it. The next send looks for that one first. Never sent
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maybe_sent: Option<String>,
    /// drafts on the server that have to go for good: Encrypt went on after they were
    /// saved. Never written to again, so they can go at any moment. Never sent
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leaving: Vec<String>,
    /// the quote is of a mail that came in encrypted. The draft stays on this computer, and
    /// Send asks when it would go out readable. Never sent
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sealed_quote: bool,
    /// an other From address of the account (alias, send as), None is the account itself
    pub from: Option<String>,
    /// "Remind me if no reply": unix seconds, kept on this computer only, never sent
    pub remind_at: Option<i64>,
    /// Send was pressed before the files of the original were in: the outbox gets them
    /// right before it sends, the compose closed at once. Never sent, never saved
    pub originals: Option<OriginalFiles>,
    /// files of the original that can not go along, with the reason. Kept with the
    /// draft so a mail opened again still asks before Send. Never sent
    pub missing_files: Vec<MissingFile>,
    /// the user said to send without `missing_files`: the outbox may leave those out,
    /// no others
    pub missing_ok: bool,
    /// content keys of the .eml and .ics files compose made of the attached mails and
    /// events of the original. Only these are the copy the server put on a forward, a
    /// own file with the same name is not. Never sent
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub item_copies: Vec<u64>,
    /// a row from before `item_copies` was kept: it still matches every .eml or .ics on
    /// name, else its forwarded mails would go a second time. Only a missing field is a
    /// old row, a draft made in code (`Draft::default()`) is not, so it is written as false
    #[serde(default = "old_row", skip_serializing_if = "is_old_row")]
    pub item_keys_old: bool,
    /// local test builds of this branch wrote `item_keys_kept: true` in stead: such a row has
    /// the keys, it is not old. Written back as long as it is set, else a outbox row
    /// saved again would be old after a restart
    #[serde(rename = "item_keys_kept", skip_serializing_if = "std::ops::Not::not")]
    pub item_keys_kept_test: bool,
    /// content keys of the other files compose took from the original. A own file with the
    /// same name and size is not the copy of the server then, it goes up too. None: a row
    /// from before this was kept (or made in code), name and size decide as before
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_copies: Option<Vec<u64>>,
    /// files of the original the user took off. The server puts them on every new forward
    /// draft again, see `taken`. Never sent
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taken_off: Vec<LocalFile>,
}

impl Draft {
    /// saved before the copy keys were kept, see `item_keys_old`
    pub fn is_old_row(&self) -> bool {
        self.item_keys_old && !self.item_keys_kept_test
    }
}

/// a saved draft without `item_keys_old` is from before the copy keys
fn old_row() -> bool {
    true
}

fn is_old_row(old: &bool) -> bool {
    *old
}

/// A file of the original that can not go along, and why
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MissingFile {
    pub name: String,
    pub why: String,
}

/// The original mail a reply or forward still needs its files of.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct OriginalFiles {
    pub message_id: String,
    /// a forward takes the attachments too, a reply only the pictures in the text
    pub files_too: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PgpMode {
    Sign,
    Encrypt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SmimeMode {
    pub sign: bool,
    pub encrypt: bool,
}

impl SmimeMode {
    /// None when both are off, so a draft without S/MIME stays plain
    pub fn some(self) -> Option<SmimeMode> {
        (self.sign || self.encrypt).then_some(self)
    }
}

impl Draft {
    /// Only the recipients may read it (PGP or S/MIME encrypt), so the server may not have
    /// its text as a draft.
    pub fn encrypts(&self) -> bool {
        self.pgp == Some(PgpMode::Encrypt) || self.smime.is_some_and(|m| m.encrypt)
    }
}

/// Can the draft on the server go without losing something? Not when a file or the
/// quoted mail is only there.
pub fn can_leave_server(draft: &Draft, r: &DraftRef) -> bool {
    only_on_server(draft, r).is_empty() && (draft.own_quote || r.quoted_html.trim().is_empty())
}

/// With Encrypt on: the server draft is let go and its ids are in `leaving`, when nothing
/// is only there. True when it was let go.
pub fn let_go_of_server(draft: &mut Draft, dref: &mut Option<DraftRef>) -> bool {
    if !draft.encrypts() || !dref.as_ref().is_some_and(|r| can_leave_server(draft, r)) {
        return false;
    }
    let Some(r) = dref.take() else { return false };
    for id in std::iter::once(r.id).chain(r.opened_from) {
        if !id.is_empty() && !draft.leaving.contains(&id) {
            draft.leaving.push(id);
        }
    }
    true
}

/// The fields of a draft in the outlook shape (subject, people, body as html...), for a
/// mail that is built here (PGP) instead of by the server.
pub fn draft_fields(d: &Draft, r: &DraftRef) -> Result<Value> {
    patch_json(d, r)
}

/// Send a whole mime mail as it is (a PGP mail is signed or encrypted over its mime).
pub async fn send_mime(api: &impl MailApi, mime: &[u8]) -> Result<()> {
    // a personal account gets a 403 on every change over the rest api, this one too
    if api.personal() {
        return crate::owa_calls::send_mime(api, mime)
            .await
            .context("the server did not take the mail as mime");
    }
    let req = FetchRequest {
        method: Method::Post,
        path: format!("{API}/sendMail"),
        body: Some(Value::String(
            base64::engine::general_purpose::STANDARD.encode(mime),
        )),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: true,
        image: None,
        piece: None,
    };
    api.request(req)
        .await
        .context("the server did not take the mail as mime")?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ComposeKind {
    New,
    Reply(String),
    ReplyAll(String),
    Forward(String),
}

/// A file already attached to the server draft.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UploadedAttachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// `Attachment::content_key` of the file that went up. None for a file the server
    /// put there itself (a forward) or a old row, those match on name and size
    #[serde(default)]
    pub hash: Option<u64>,
    /// a cloud link and no file, None is a old row, see `is_link`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<bool>,
}

/// The server side of a draft that is being written.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DraftRef {
    pub id: String,
    /// for a reply or forward: the html outlook made with the quoted mail
    pub quoted_html: String,
    /// recipients outlook filled in itself for a reply, ours come on top
    pub server_to: Vec<String>,
    pub server_cc: Vec<String>,
    /// a reply keeps the "RE: ..." of the server unless the user typed a subject
    pub server_subject: String,
    pub uploaded: Vec<UploadedAttachment>,
    /// attachments the user removed, deleted on the next save
    pub remove: Vec<String>,
    /// what the files in `remove` were. When the server says one is gone (404) but gave
    /// it a other id, it is found back on name and size and still deleted
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<UploadedAttachment>,
    /// the mail in Drafts this one was opened from, when the server gave it a new id
    /// (imap): it is there till the first save
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opened_from: Option<String>,
}

impl DraftRef {
    /// What has to go from the server with this draft. First the mail it was opened from:
    /// the id of the draft itself is not known anymore after a restart (imap), this one is.
    pub fn ids(self) -> Vec<String> {
        self.opened_from.into_iter().chain([self.id]).filter(|id| !id.is_empty()).collect()
    }

    /// On the remove list, it goes at the next save. A file without id can not be deleted
    /// (the owa route gives none), it stays on the draft and in the list
    pub fn is_going(&self, u: &UploadedAttachment) -> bool {
        !u.id.is_empty() && self.remove.contains(&u.id)
    }

    /// The server can not delete these (by id): they come back in the list, else they
    /// would go out without a chip
    pub(crate) fn put_back(&mut self, can_not: impl Fn(&str) -> bool) {
        self.remove.retain(|id| !can_not(id));
        let (back, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.removed).into_iter().partition(|u| can_not(&u.id));
        self.removed = rest;
        for u in back {
            if !self.uploaded.contains(&u) {
                self.uploaded.push(u);
            }
        }
    }
}

/// File bytes as one base64 string for serde.
mod b64 {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(text.as_bytes())
            .map_err(serde::de::Error::custom)
    }
}

impl Draft {
    /// For a save to Drafts: only the recipients that are an address. Saving is no
    /// check, a half typed "bart" gave "Not saved" while typing. Send still checks all
    pub fn for_saving(mut self) -> Self {
        let keep = |list: &mut Vec<String>| list.retain(|r| bare_address(r).is_some());
        keep(&mut self.to);
        keep(&mut self.cc);
        keep(&mut self.bcc);
        keep(&mut self.reply_to);
        self
    }
}

/// The From of a draft in the outlook shape, from "Name <address>" or an address.
pub fn from_json(raw: &str) -> Result<Value> {
    let addr = bare_address(raw).with_context(|| format!("not a mail address in From: {raw}"))?;
    let name: String = display_name(raw).chars().filter(|c| !c.is_control()).take(200).collect();
    Ok(if name.is_empty() {
        json!({ "EmailAddress": { "Address": addr } })
    } else {
        json!({ "EmailAddress": { "Name": name, "Address": addr } })
    })
}

/// size of one piece of a big file: a multiple of 320 KiB, like the upload session asks
const UPLOAD_PIECE: usize = 6 * 320 * 1024;

#[cfg(test)]
mod tests;
