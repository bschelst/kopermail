// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing mail. Every mail goes through a draft on the server, like outlook web does:
//! create (or createReply/createReplyAll/createForward), patch, add attachments, send.
//! That gives html with the quoted thread, scheduled send and attachments of any count.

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
const MAX_SUBJECT: usize = 255;
const MAX_ADDRESS: usize = 254;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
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
    /// signed or encrypted with PGP: then the app builds the mime itself
    pub pgp: Option<PgpMode>,
    /// signed and/or encrypted with S/MIME, also built here. Never together with pgp
    pub smime: Option<SmimeMode>,
    /// the mark of a mail in the outbox, set once when it first goes out. It goes on
    /// the server draft (and in the Message-ID) so a retry can see it was sent already
    pub outbox_id: Option<String>,
    /// an other From address of the account (alias, send as), None is the account itself
    pub from: Option<String>,
    /// "Remind me if no reply": unix seconds, kept on this computer only, never sent
    pub remind_at: Option<i64>,
    /// Send was pressed before the files of the original were in: the outbox gets them
    /// right before it sends, the compose closed at once. Never sent, never saved
    pub originals: Option<OriginalFiles>,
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

/// The fields of a draft in the outlook shape (subject, people, body as html...), for a
/// mail that is built here (PGP) instead of by the server.
pub fn draft_fields(d: &Draft, r: &DraftRef) -> Result<Value> {
    patch_json(d, r)
}

/// Send a whole mime mail as it is (a PGP mail is signed or encrypted over its mime).
pub async fn send_mime(api: &impl MailApi, mime: &[u8]) -> Result<()> {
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

/// "Ann <ann@x.com>" or "ann@x.com" to the bare address, None when it is no address.
/// The name of "Name <address>", without quotes, empty for a bare address.
pub fn display_name(raw: &str) -> String {
    let raw = raw.trim();
    match raw.rfind('<') {
        Some(i) if raw.ends_with('>') => raw[..i].trim().trim_matches('"').trim().to_owned(),
        _ => String::new(),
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

pub fn bare_address(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let addr = match (raw.rfind('<'), raw.ends_with('>')) {
        (Some(start), true) => &raw[start + 1..raw.len() - 1],
        _ => raw,
    }
    .trim();
    let (local, domain) = addr.split_once('@')?;
    let ok = !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && addr.len() <= MAX_ADDRESS
        && !addr
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'));
    ok.then_some(addr)
}

/// What the user typed in a To/Cc/Bcc field. A ; always splits. A , only splits after
/// an address: exchange names are often "Last, First <a@b.com>", and that comma is
/// part of the name. Nothing splits inside "quotes" or <brackets>.
pub fn split_addresses(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut angle) = (false, false);
    let mut push = |cur: &mut String| {
        // loose commas around an entry ("a@x.com, ,") are typing leftovers
        let t = cur.trim_matches(|c: char| c == ',' || c.is_whitespace());
        if !t.is_empty() {
            out.push(t.to_owned());
        }
        cur.clear();
    };
    for c in input.chars() {
        match c {
            '"' if !angle => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            ';' if !quoted && !angle => {
                push(&mut cur);
                continue;
            }
            ',' if !quoted && !angle && cur.contains('@') => {
                push(&mut cur);
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    push(&mut cur);
    out
}

/// To and Cc as they go out.
fn final_recipients(d: &Draft, r: &DraftRef) -> (Vec<String>, Vec<String>) {
    if d.exact_recipients {
        (merged(&[], &d.to), merged(&[], &d.cc))
    } else {
        (merged(&r.server_to, &d.to), merged(&r.server_cc, &d.cc))
    }
}

/// Who a reply goes to, like outlook does it: the reply-to of the mail or else the
/// sender. Reply all adds the other To and Cc, never the user self.
pub async fn reply_recipients(
    api: &impl MailApi,
    id: &str,
    all: bool,
    me: &str,
) -> Result<(Vec<String>, Vec<String>)> {
    let path = format!(
        "{}?$select=From,Sender,ToRecipients,CcRecipients,ReplyTo",
        message_path(id)
    );
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("the mail came back empty")?;
    Ok(pick_reply_recipients(&v, all, me))
}

fn pick_reply_recipients(v: &Value, all: bool, me: &str) -> (Vec<String>, Vec<String>) {
    let single = |key: &str| {
        field(v, key)
            .map(|one| recipients(&json!({ "L": [one] }), "L"))
            .unwrap_or_default()
    };
    let mut first = recipients(v, "ReplyTo");
    if first.is_empty() {
        first = single("From");
    }
    if first.is_empty() {
        first = single("Sender");
    }
    let me = me.trim().to_ascii_lowercase();
    let not_me =
        |r: &String| me.is_empty() || bare_address(r).is_none_or(|a| a.to_ascii_lowercase() != me);
    if !all {
        return (first, Vec::new());
    }
    let to: Vec<String> = merged(&first, &recipients(v, "ToRecipients"))
        .into_iter()
        .filter(not_me)
        .collect();
    let key = |r: &String| bare_address(r).unwrap_or(r).to_ascii_lowercase();
    let in_to: std::collections::HashSet<String> = to.iter().map(key).collect();
    let cc = merged(&[], &recipients(v, "CcRecipients"))
        .into_iter()
        .filter(not_me)
        .filter(|r| !in_to.contains(&key(r)))
        .collect();
    // a mail to yourself: reply all keeps you rather than nobody
    let to = if to.is_empty() { first } else { to };
    (to, cc)
}

/// Server recipients first, then ours, every address once.
fn merged(server: &[String], ours: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    server
        .iter()
        .chain(ours)
        .filter(|r| {
            let key = bare_address(r).unwrap_or(r).to_ascii_lowercase();
            seen.insert(key)
        })
        .cloned()
        .collect()
}

fn recipient_list(list: &[String], field: &str) -> Result<Vec<Value>> {
    if list.len() > MAX_RECIPIENTS {
        bail!("too many {field} recipients");
    }
    list.iter()
        .map(|raw| {
            let addr = bare_address(raw)
                .with_context(|| format!("not a mail address in {field}: {raw}"))?;
            Ok(json!({ "EmailAddress": { "Address": addr } }))
        })
        .collect()
}

/// Only the file name, no path, no control characters.
fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(255).collect();
    if cleaned.trim().is_empty() {
        "attachment".into()
    } else {
        cleaned
    }
}

fn check_attachments(new: &[Attachment], uploaded: &[UploadedAttachment]) -> Result<()> {
    // a file over MAX_ATTACHMENT_BYTES goes in pieces (upload session), only the total
    // of the mail has a limit
    let total = new.iter().map(|a| a.bytes.len() as u64).sum::<u64>()
        + uploaded.iter().map(|a| a.size).sum::<u64>();
    if total > MAX_TOTAL_ATTACHMENT_BYTES as u64 {
        bail!(
            "attachments are {} KB together, the limit is {} KB",
            total / 1024,
            MAX_TOTAL_ATTACHMENT_BYTES / 1024
        );
    }
    Ok(())
}

fn utc_iso(ts: i64) -> Result<String> {
    let t = chrono::DateTime::from_timestamp(ts, 0).context("send time is out of range")?;
    Ok(t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

fn body_json(d: &Draft, quoted: &str) -> Result<Value> {
    let quoted = if d.own_quote { "" } else { quoted };
    if d.body.len() > MAX_BODY_BYTES {
        bail!("the text is too long");
    }
    let html = if d.html {
        // the body is html from the editor already
        crate::format::mail_font(&d.body)
    } else {
        text_to_html(&d.body)
    };
    Ok(if !quoted.is_empty() {
        json!({ "ContentType": "HTML", "Content": insert_before_quote(&html, quoted) })
    } else if d.html {
        json!({ "ContentType": "HTML", "Content": format!("<html><body>{html}</body></html>") })
    } else {
        json!({ "ContentType": "Text", "Content": d.body })
    })
}

/// The patch for the draft: everything the user can set in the compose window.
pub(crate) fn patch_json(d: &Draft, r: &DraftRef) -> Result<Value> {
    let (to, cc) = final_recipients(d, r);
    let subject = if d.subject.trim().is_empty() && !r.server_subject.is_empty() {
        r.server_subject.clone()
    } else {
        d.subject.chars().take(MAX_SUBJECT).collect()
    };
    let mut props = vec![json!({
        "PropertyId": "Integer 0x0036",
        "Value": d.sensitivity.mapi().to_string(),
    })];
    if let Some(at) = d.send_at {
        props.push(json!({ "PropertyId": "SystemTime 0x3FEF", "Value": utc_iso(at)? }));
    }
    if let Some(mark) = d.outbox_id.as_deref().filter(|m| crate::valid_mark(m)) {
        props.push(json!({ "PropertyId": crate::OUTBOX_MARK_PROP, "Value": mark }));
    }
    let categories: Vec<&str> = d
        .categories
        .iter()
        .map(String::as_str)
        .take(MAX_CATEGORIES)
        .collect();
    let mut v = json!({
        "Subject": subject,
        "Body": body_json(d, &r.quoted_html)?,
        "ToRecipients": recipient_list(&to, "To")?,
        "CcRecipients": recipient_list(&cc, "Cc")?,
        "BccRecipients": recipient_list(&d.bcc, "Bcc")?,
        "ReplyTo": recipient_list(&d.reply_to, "Reply to")?,
        "Importance": d.importance.as_str(),
        "IsReadReceiptRequested": d.read_receipt,
        "IsDeliveryReceiptRequested": d.delivery_receipt,
        "Categories": categories,
        "SingleValueExtendedProperties": props,
    });
    // an alias or send as: the server says no when the account may not use it
    if let Some(f) = d.from.as_deref().filter(|f| !f.trim().is_empty()) {
        v["From"] = from_json(f)?;
    }
    Ok(v)
}

fn post(path: String, body: Value) -> FetchRequest {
    FetchRequest {
        method: Method::Post,
        path,
        body: Some(body),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
    }
}

fn id_of(v: &Value) -> Option<String> {
    field(v, "Id").and_then(Value::as_str).map(str::to_owned)
}

fn html_of(v: &Value) -> String {
    let body = field(v, "Body");
    let is_html = body
        .and_then(|b| field(b, "ContentType"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("html"));
    let content = body
        .and_then(|b| field(b, "Content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if is_html {
        content.to_owned()
    } else {
        text_to_html(content)
    }
}

/// Make the server draft. For a reply outlook fills recipients, subject and the quote.
pub async fn create(api: &impl MailApi, kind: &ComposeKind) -> Result<DraftRef> {
    let (path, body) = match kind {
        ComposeKind::New => (format!("{API}/messages"), json!({ "Subject": "" })),
        ComposeKind::Reply(id) => (format!("{}/createreply", message_path(id)), json!({})),
        ComposeKind::ReplyAll(id) => (format!("{}/createreplyall", message_path(id)), json!({})),
        ComposeKind::Forward(id) => (format!("{}/createforward", message_path(id)), json!({})),
    };
    let answer = api
        .request(post(path, body))
        .await?
        .context("outlook made no draft")?;
    let id = id_of(&answer).context("the new draft has no id")?;
    let is_new = matches!(kind, ComposeKind::New);
    Ok(DraftRef {
        id,
        quoted_html: if is_new {
            String::new()
        } else {
            html_of(&answer)
        },
        server_to: recipients(&answer, "ToRecipients"),
        server_cc: recipients(&answer, "CcRecipients"),
        server_subject: if is_new {
            String::new()
        } else {
            field(&answer, "Subject")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        },
        uploaded: Vec::new(),
        remove: Vec::new(),
    })
}

pub(crate) fn file_json(a: &Attachment, html: bool) -> Value {
    let mut body = json!({
        "@odata.type": "#Microsoft.OutlookServices.FileAttachment",
        "Name": clean_file_name(&a.name),
        "ContentType": a.content_type,
        "ContentBytes": base64::engine::general_purpose::STANDARD.encode(&a.bytes),
    });
    // a plain text mail can not show a picture, then it is a normal attachment
    if let Some(cid) = a.inline_id.as_ref().filter(|_| html) {
        body["IsInline"] = json!(true);
        body["ContentId"] = json!(cid);
    }
    body
}

async fn upload_link(
    api: &impl MailApi,
    draft_id: &str,
    l: &LinkAttachment,
) -> Result<UploadedAttachment> {
    let body = json!({
        "@odata.type": "#Microsoft.OutlookServices.ReferenceAttachment",
        "Name": l.name,
        "SourceUrl": l.url,
        "ProviderType": l.provider(),
        "Permission": "view",
        "IsFolder": false,
    });
    let path = format!("{}/attachments", message_path(draft_id));
    let answer = api.request(post(path, body)).await?;
    Ok(UploadedAttachment {
        id: answer.as_ref().and_then(id_of).unwrap_or_default(),
        name: l.name.clone(),
        size: 0,
    })
}

/// When the server takes no link attachments the links go in the text instead.
fn with_link_list(d: &Draft, links: &[&LinkAttachment]) -> Draft {
    let body = if d.html {
        // the urls passed LinkAttachment::new, https only and no quotes
        let items: String = links
            .iter()
            .map(|l| {
                format!(
                    "<li><a href=\"{}\">{}</a></li>",
                    l.url.replace('&', "&amp;"),
                    text_to_html(&l.name)
                )
            })
            .collect();
        format!(
            "{}<div><br></div><div><b>Shared files</b></div><ul>{items}</ul>",
            d.body
        )
    } else {
        let items: Vec<String> = links
            .iter()
            .map(|l| format!("- {}: {}", l.name, l.url))
            .collect();
        format!(
            "{}\n\nShared files\n{}",
            d.body.trim_end(),
            items.join("\n")
        )
    };
    Draft { body, ..d.clone() }
}

/// size of one piece of a big file: a multiple of 320 KiB, like the upload session asks
const UPLOAD_PIECE: usize = 6 * 320 * 1024;

/// A file too big for one request: an upload session, then the file in pieces.
async fn upload_large(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    let name = clean_file_name(&a.name);
    let total = a.bytes.len();
    let mut item = json!({"AttachmentType": "File", "Name": name, "Size": total});
    if let Some(cid) = a.inline_id.as_ref().filter(|_| html) {
        item["IsInline"] = json!(true);
        item["ContentId"] = json!(cid);
    }
    let path = format!("{}/attachments/createUploadSession", message_path(draft_id));
    let answer = api
        .request(post(path, json!({ "AttachmentItem": item })))
        .await
        .with_context(|| format!("{name} is too big for one go and no upload session was given"))?
        .context("the upload session came back empty")?;
    let url = field(&answer, "UploadUrl")
        .and_then(Value::as_str)
        .context("the upload session has no address")?
        .to_owned();
    for (i, part) in a.bytes.chunks(UPLOAD_PIECE).enumerate() {
        let start = i * UPLOAD_PIECE;
        let end = start + part.len() - 1;
        let req = FetchRequest {
            method: Method::Put,
            path: url.clone(),
            body: None,
            prefer: None,
            binary: false,
            chunk: Some(session::Chunk {
                data: base64::engine::general_purpose::STANDARD.encode(part),
                range: format!("bytes {start}-{end}/{total}"),
            }),
            text_body: false,
            image: None,
        };
        api.request(req)
            .await
            .with_context(|| format!("a piece of {name} did not arrive"))?;
        crate::upload_progress::report(&a.name, total as u64, (end + 1) as u64);
    }
    Ok(UploadedAttachment {
        id: String::new(),
        name,
        size: total as u64,
    })
}

async fn upload(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    let size = a.bytes.len() as u64;
    crate::upload_progress::report(&a.name, size, 0);
    let out = upload_one(api, draft_id, a, html).await;
    crate::upload_progress::finish(&a.name, size);
    out
}

async fn upload_one(
    api: &impl MailApi,
    draft_id: &str,
    a: &Attachment,
    html: bool,
) -> Result<UploadedAttachment> {
    if a.bytes.len() > MAX_ATTACHMENT_BYTES {
        return upload_large(api, draft_id, a, html).await;
    }
    let name = clean_file_name(&a.name);
    let body = file_json(a, html);
    let path = format!("{}/attachments", message_path(draft_id));
    let answer = api.request(post(path, body)).await?;
    Ok(UploadedAttachment {
        id: answer.as_ref().and_then(id_of).unwrap_or_default(),
        name,
        size: a.bytes.len() as u64,
    })
}

/// Write the draft to the server: fields, removed and new attachments.
/// The new files of `draft` are on the server afterwards and listed in `r.uploaded`.
pub async fn update(api: &impl MailApi, r: &mut DraftRef, draft: &Draft) -> Result<()> {
    check_attachments(&draft.attachments, &r.uploaded)?;
    let patch = FetchRequest {
        method: Method::Patch,
        path: message_path(&r.id),
        body: Some(patch_json(draft, r)?),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
    };
    api.request(patch).await?;
    for id in std::mem::take(&mut r.remove) {
        let path = format!(
            "{}/attachments/{}",
            message_path(&r.id),
            crate::sync::encode_segment(&id)
        );
        let del = FetchRequest {
            method: Method::Delete,
            path,
            body: None,
            prefer: None,
            binary: false,
            chunk: None,
            text_body: false,
            image: None,
        };
        api.request(del).await?;
        r.uploaded.retain(|u| u.id != id);
    }
    for a in &draft.attachments {
        let done = r
            .uploaded
            .iter()
            .any(|u| u.name == clean_file_name(&a.name) && u.size == a.bytes.len() as u64);
        if !done {
            let up = upload(api, &r.id, a, draft.html).await?;
            r.uploaded.push(up);
        }
    }
    let mut not_taken = Vec::new();
    for l in &draft.links {
        let done = r.uploaded.iter().any(|u| u.name == l.name && u.size == 0);
        if done {
            continue;
        }
        match upload_link(api, &r.id, l).await {
            Ok(up) => r.uploaded.push(up),
            Err(e) => {
                tracing::debug!("link attachment refused: {e:#}");
                not_taken.push(l);
            }
        }
    }
    if !not_taken.is_empty() {
        let d = with_link_list(draft, &not_taken);
        let body = json!({ "Body": body_json(&d, &r.quoted_html)? });
        let patch = FetchRequest {
            method: Method::Patch,
            path: message_path(&r.id),
            body: Some(body),
            prefer: None,
            binary: false,
            chunk: None,
            text_body: false,
            image: None,
        };
        api.request(patch).await?;
    }
    Ok(())
}

/// Create when needed, then write. Returns the draft so the next save updates it.
pub async fn save(
    api: &impl MailApi,
    kind: &ComposeKind,
    draft: &Draft,
    existing: Option<DraftRef>,
) -> Result<DraftRef> {
    // check before the server has a half draft
    check_attachments(
        &draft.attachments,
        existing.as_ref().map_or(&[], |r| &r.uploaded),
    )?;
    if api.personal() {
        let base = existing.clone().unwrap_or_default();
        let f = owa_parts(draft, &base)?;
        return crate::owa_calls::save(api, kind, draft, &f.parts(), existing).await;
    }
    // a forward with its own quote is a new mail: createforward would put the files of
    // the original on it a second time, compose has them as files of its own already
    let make = if matches!(kind, ComposeKind::Forward(_)) && draft.own_quote {
        &ComposeKind::New
    } else {
        kind
    };
    let mut r = match existing {
        Some(r) => r,
        None => create(api, make).await?,
    };
    update(api, &mut r, draft).await?;
    Ok(r)
}

/// Subject, body (html or text), To and Cc as the owa route sends them, the same rules
/// as the patch of the rest route.
fn owa_parts(d: &Draft, r: &DraftRef) -> Result<OwaFields> {
    let fields = patch_json(d, r)?;
    let (to, cc) = final_recipients(d, r);
    Ok(OwaFields {
        subject: fields["Subject"].as_str().unwrap_or_default().to_owned(),
        body: fields["Body"]["Content"].as_str().unwrap_or_default().to_owned(),
        html: fields["Body"]["ContentType"].as_str() == Some("HTML"),
        to,
        cc,
    })
}

/// What `owa_parts` gives, owned, `parts()` lends it to the owa json.
struct OwaFields {
    subject: String,
    body: String,
    html: bool,
    to: Vec<String>,
    cc: Vec<String>,
}

impl OwaFields {
    fn parts(&self) -> crate::owa::Parts<'_> {
        crate::owa::Parts {
            subject: &self.subject,
            body: &self.body,
            body_html: self.html,
            to: &self.to,
            cc: &self.cc,
        }
    }
}

fn can_send(kind: &ComposeKind, draft: &Draft, r: &DraftRef) -> Result<()> {
    let (to, cc) = final_recipients(draft, r);
    let any = !(to.is_empty() && cc.is_empty() && draft.bcc.is_empty());
    match kind {
        ComposeKind::Forward(_) if to.is_empty() => {
            bail!("a forward needs at least one To recipient")
        }
        _ if !any => bail!("add at least one recipient"),
        _ => Ok(()),
    }
}

/// Send a saved draft. With a send time exchange holds it until then.
pub async fn send_draft(api: &impl MailApi, draft_id: &str) -> Result<()> {
    api.request(post(format!("{}/send", message_path(draft_id)), json!({})))
        .await?;
    Ok(())
}

/// Save and send in one go. When the send fails the draft stays in Drafts.
pub async fn send(
    api: &impl MailApi,
    kind: &ComposeKind,
    draft: &Draft,
    existing: Option<DraftRef>,
) -> Result<()> {
    if api.personal() {
        let base = existing.clone().unwrap_or_default();
        // a ReplyToItem gets its people from the original on the server, the rest
        // must have them here
        let server_fills = matches!(kind, ComposeKind::Reply(_) | ComposeKind::ReplyAll(_))
            && !draft.own_quote;
        if !server_fills {
            can_send(kind, draft, &base)?;
        }
        let f = owa_parts(draft, &base)?;
        return crate::owa_calls::send(api, kind, draft, &f.parts(), existing).await;
    }
    let r = save(api, kind, draft, existing).await?;
    can_send(kind, draft, &r)?;
    send_draft(api, &r.id).await
}

/// Throw a draft away (it goes to Deleted Items like in outlook).
pub async fn discard(api: &impl MailApi, draft_id: &str) -> Result<()> {
    crate::actions::delete(api, draft_id, false).await
}

/// Open a draft from the Drafts folder again. The html body comes back as plain text
/// to edit, formatting is lost then.
pub async fn load_draft(api: &impl MailApi, id: &str) -> Result<(Draft, DraftRef)> {
    let path = format!(
        "{}?$select=Subject,ToRecipients,CcRecipients,BccRecipients,ReplyTo,From,Body,Importance,IsReadReceiptRequested,IsDeliveryReceiptRequested,Categories",
        message_path(id)
    );
    let v = api
        .request(FetchRequest::get(path))
        .await?
        .context("the draft came back empty")?;
    // the editor takes the html as it is, formatting stays
    let body = html_of(&v);
    let flag = |k: &str| field(&v, k).and_then(Value::as_bool).unwrap_or(false);
    let draft = Draft {
        to: recipients(&v, "ToRecipients"),
        cc: recipients(&v, "CcRecipients"),
        bcc: recipients(&v, "BccRecipients"),
        reply_to: recipients(&v, "ReplyTo"),
        subject: field(&v, "Subject")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        body,
        html: true,
        importance: Importance::parse(
            field(&v, "Importance")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ),
        read_receipt: flag("IsReadReceiptRequested"),
        delivery_receipt: flag("IsDeliveryReceiptRequested"),
        categories: field(&v, "Categories")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        // an alias stays the From when the draft is opened again; the compose window
        // keeps it only when it is still an address of the account
        from: {
            let one = json!({ "From": [field(&v, "From").cloned().unwrap_or(Value::Null)] });
            crate::parse::recipients(&one, "From").into_iter().next().filter(|f| !f.is_empty())
        },
        ..Draft::default()
    };
    // the id it answers with: the same on outlook, on imap a draft made from the
    // copy in Drafts (that one is written on from here)
    let id = field(&v, "Id")
        .and_then(Value::as_str)
        .filter(|i| !i.is_empty() && i.len() <= 1000 && !i.chars().any(char::is_control))
        .unwrap_or(id);
    let list = crate::attachments::list(api, id).await.unwrap_or_default();
    // the pictures in the text (a drawing, a pasted one) come back with their bytes,
    // without them the editor dropped the <img> and the mail went without
    let pictures = crate::attachments::inline_files(api, id, &list).await;
    let (draft, uploaded) = with_pictures(draft, list, pictures);
    let r = DraftRef {
        id: id.to_owned(),
        uploaded,
        ..DraftRef::default()
    };
    Ok((draft, r))
}

/// The pictures go in the draft as inline files. They stay listed as uploaded, with
/// their own byte size: a save matches on name and size, so they are not sent twice.
fn with_pictures(
    mut draft: Draft,
    list: Vec<crate::attachments::AttachmentInfo>,
    pictures: Vec<crate::attachments::InlineFile>,
) -> (Draft, Vec<UploadedAttachment>) {
    let uploaded = list
        .into_iter()
        .map(|a| {
            let pic = pictures
                .iter()
                .find(|p| a.content_id.as_deref() == Some(p.cid.as_str()));
            UploadedAttachment {
                size: pic.map_or(a.size, |p| p.bytes.len() as u64),
                id: a.id,
                name: a.name,
            }
        })
        .collect();
    draft.attachments = pictures
        .into_iter()
        .map(|p| Attachment {
            name: p.name,
            content_type: p.content_type,
            bytes: p.bytes,
            inline_id: Some(p.cid),
        })
        .collect();
    (draft, uploaded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::{Recorder, block_on};

    #[test]
    fn an_alias_goes_along_as_from() {
        let d = Draft { from: Some("\"Info Desk\" <info@example.com>".into()), ..Draft::default() };
        let p = patch_json(&d, &DraftRef::default()).unwrap();
        assert_eq!(p["From"]["EmailAddress"]["Address"], "info@example.com");
        assert_eq!(p["From"]["EmailAddress"]["Name"], "Info Desk");
        assert!(patch_json(&Draft::default(), &DraftRef::default()).unwrap().get("From").is_none());
        let bad = Draft { from: Some("not an address".into()), ..Draft::default() };
        assert!(patch_json(&bad, &DraftRef::default()).is_err());
    }

    #[test]
    fn a_reopened_draft_gets_its_pictures_back() {
        let info = |id: &str, name: &str, size: u64, cid: Option<&str>| {
            crate::attachments::AttachmentInfo {
                id: id.into(),
                name: name.into(),
                content_type: "image/png".into(),
                size,
                inline: cid.is_some(),
                is_item: false,
                content_id: cid.map(str::to_owned),
                link: None,
            }
        };
        let list = vec![
            info("a1", "drawing1.png", 900, Some("drawing1.5@kopermail")),
            info("a2", "plan.pdf", 5000, None),
        ];
        let pics = vec![crate::attachments::InlineFile {
            cid: "drawing1.5@kopermail".into(),
            name: "drawing1.png".into(),
            content_type: "image/png".into(),
            bytes: vec![1; 700],
        }];
        let (d, up) = with_pictures(Draft::default(), list, pics);
        assert_eq!(d.attachments.len(), 1);
        assert_eq!(d.attachments[0].inline_id.as_deref(), Some("drawing1.5@kopermail"));
        // the server size of the picture is its byte size now, so a save does not
        // upload it again, the pdf keeps the size the server gave
        assert_eq!(up.iter().map(|u| u.size).collect::<Vec<_>>(), vec![700, 5000]);
    }

    #[test]
    fn a_save_skips_what_is_no_address_yet() {
        let d = Draft {
            to: vec!["Ann <ann@x.com>".into(), "bart".into()],
            cc: vec!["half@".into()],
            bcc: vec!["bob@y.org".into()],
            ..Draft::default()
        }
        .for_saving();
        assert_eq!(d.to, vec!["Ann <ann@x.com>".to_owned()]);
        assert!(d.cc.is_empty());
        assert_eq!(d.bcc, vec!["bob@y.org".to_owned()]);
    }

    fn draft() -> Draft {
        Draft {
            to: vec!["Ann <ann@example.com>".into()],
            cc: vec!["bob@example.com".into()],
            subject: "Hi".into(),
            body: "<b>Hello</b>".into(),
            html: true,
            importance: Importance::High,
            read_receipt: true,
            ..Draft::default()
        }
    }

    fn file(name: &str, size: usize) -> Attachment {
        Attachment {
            name: name.into(),
            content_type: "application/octet-stream".into(),
            bytes: vec![0; size],
            inline_id: None,
        }
    }

    #[test]
    fn address_parsing() {
        assert_eq!(
            bare_address("Ann <ann@example.com>"),
            Some("ann@example.com")
        );
        assert_eq!(bare_address(" bob@example.com "), Some("bob@example.com"));
        for bad in [
            "bob",
            "@x.com",
            "a@b",
            "a@.com",
            "a b@x.com",
            "a@x.com>",
            "a@x\u{7}.com",
        ] {
            assert_eq!(bare_address(bad), None, "{bad}");
        }
        assert_eq!(
            split_addresses("a@x.com; b@x.com, ,"),
            ["a@x.com", "b@x.com"]
        );
    }

    #[test]
    fn reply_goes_to_sender_and_reply_all_skips_me() {
        let v = json!({
            "From": {"EmailAddress": {"Name": "Ann", "Address": "ann@x.com"}},
            "ToRecipients": [
                {"EmailAddress": {"Name": "Me", "Address": "ME@x.com"}},
                {"EmailAddress": {"Name": "Bob", "Address": "bob@x.com"}}
            ],
            "CcRecipients": [
                {"EmailAddress": {"Name": "Cy", "Address": "cy@x.com"}},
                {"EmailAddress": {"Name": "Bob", "Address": "bob@x.com"}}
            ],
            "ReplyTo": []
        });
        let (to, cc) = pick_reply_recipients(&v, false, "me@x.com");
        assert_eq!(to, vec!["Ann <ann@x.com>"]);
        assert!(cc.is_empty());
        let (to, cc) = pick_reply_recipients(&v, true, "me@x.com");
        assert_eq!(to, vec!["Ann <ann@x.com>", "Bob <bob@x.com>"]);
        assert_eq!(cc, vec!["Cy <cy@x.com>"]);
        let with_reply_to = json!({
            "From": {"EmailAddress": {"Address": "noreply@x.com"}},
            "ReplyTo": [{"EmailAddress": {"Name": "Desk", "Address": "desk@x.com"}}]
        });
        assert_eq!(
            pick_reply_recipients(&with_reply_to, false, "").0,
            vec!["Desk <desk@x.com>"]
        );
    }

    #[test]
    fn patch_has_html_options_and_merged_recipients() {
        let r = DraftRef {
            server_to: vec!["Ann <ANN@example.com>".into(), "zed@example.com".into()],
            server_subject: "RE: x".into(),
            ..DraftRef::default()
        };
        let d = Draft {
            subject: String::new(),
            sensitivity: Sensitivity::Confidential,
            send_at: Some(1_800_000_000),
            categories: vec!["Red".into()],
            ..draft()
        };
        let p = patch_json(&d, &r).unwrap();
        let to: Vec<_> = p["ToRecipients"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["EmailAddress"]["Address"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(to, ["ANN@example.com", "zed@example.com"]);
        assert_eq!(p["Subject"], "RE: x");
        assert_eq!(p["Body"]["ContentType"], "HTML");
        assert!(
            p["Body"]["Content"]
                .as_str()
                .unwrap()
                .contains("<b>Hello</b>")
        );
        assert_eq!(p["Importance"], "High");
        assert_eq!(p["Categories"][0], "Red");
        let props = p["SingleValueExtendedProperties"].as_array().unwrap();
        assert_eq!(props[0]["Value"], "3");
        assert_eq!(props[1]["Value"], "2027-01-15T08:00:00Z");
    }

    #[test]
    fn text_mail_stays_text_and_reply_quotes() {
        let plain = Draft {
            html: false,
            body: "a<b".into(),
            ..draft()
        };
        let p = patch_json(&plain, &DraftRef::default()).unwrap();
        assert_eq!(p["Body"], json!({"ContentType": "Text", "Content": "a<b"}));
        let r = DraftRef {
            quoted_html: "<html><body><p>old</p></body></html>".into(),
            ..DraftRef::default()
        };
        let p = patch_json(&plain, &r).unwrap();
        let html = p["Body"]["Content"].as_str().unwrap();
        assert!(html.contains("a&lt;b") && html.find("a&lt;b") < html.find("old"));
    }

    #[test]
    fn a_big_file_goes_in_pieces() {
        let api = crate::testkit::Routes::new(vec![
            (
                "/api/beta/me/messages/d1/attachments/createUploadSession",
                Ok(json!({"UploadUrl": "https://outlook.office.com/api/up/1"})),
            ),
            ("https://outlook.office.com/api/up/1", Ok(Value::Null)),
        ]);
        let a = file("big.bin", 4_500_000);
        let up = block_on(upload(&api, "d1", &a, true)).unwrap();
        assert_eq!(up.size, 4_500_000);
        let calls = api.calls.lock().unwrap();
        let pieces: Vec<&String> = calls
            .iter()
            .filter(|c| c.method == Method::Put)
            .map(|c| &c.path)
            .collect();
        // 4.5 MB in pieces of 1966080: three pieces
        assert_eq!(pieces.len(), 3);
    }

    #[test]
    fn bad_input_is_refused() {
        let bad = Draft {
            to: vec!["nope".into()],
            ..draft()
        };
        assert!(patch_json(&bad, &DraftRef::default()).is_err());
        // a big file is fine (it goes in pieces), too much together is not
        assert!(check_attachments(&[file("big", MAX_ATTACHMENT_BYTES + 1)], &[]).is_ok());
        let many: Vec<_> = (0..9)
            .map(|i| file(&format!("f{i}"), MAX_ATTACHMENT_BYTES))
            .collect();
        assert!(check_attachments(&many, &[]).is_err());
        assert!(check_attachments(&[file("ok", 10)], &[]).is_ok());
        let empty = Draft {
            to: vec![],
            cc: vec![],
            ..draft()
        };
        assert!(can_send(&ComposeKind::New, &empty, &DraftRef::default()).is_err());
        assert!(
            can_send(
                &ComposeKind::Forward("m".into()),
                &empty,
                &DraftRef::default()
            )
            .is_err()
        );
        let reply = DraftRef {
            server_to: vec!["a@x.com".into()],
            ..DraftRef::default()
        };
        assert!(can_send(&ComposeKind::Reply("m".into()), &empty, &reply).is_ok());
    }

    #[test]
    fn send_flow_creates_patches_uploads_and_sends() {
        let api = Recorder {
            answer: Some(
                json!({"Id": "d/1", "Body": {"ContentType": "HTML", "Content": "<body>q</body>"},
                "ToRecipients": [{"EmailAddress": {"Address": "s@x.com"}}], "Subject": "RE: hi"}),
            ),
            ..Default::default()
        };
        let d = Draft {
            attachments: vec![file("../a.txt", 2)],
            ..draft()
        };
        block_on(send(&api, &ComposeKind::Reply("m1".into()), &d, None)).unwrap();
        let calls = api.calls.lock().unwrap();
        let paths: Vec<_> = calls.iter().map(|c| (c.method, c.path.as_str())).collect();
        assert_eq!(
            paths,
            [
                (Method::Post, "/api/beta/me/messages/m1/createreply"),
                (Method::Patch, "/api/beta/me/messages/d%2F1"),
                (Method::Post, "/api/beta/me/messages/d%2F1/attachments"),
                (Method::Post, "/api/beta/me/messages/d%2F1/send"),
            ]
        );
        assert_eq!(calls[2].body.as_ref().unwrap()["Name"], "a.txt");
        assert_eq!(calls[2].body.as_ref().unwrap()["ContentBytes"], "AAA=");
    }

    #[test]
    fn inline_pictures_and_links() {
        let pic = Attachment {
            name: "logo.png".into(),
            content_type: "image/png".into(),
            bytes: vec![1],
            inline_id: Some("img1@kopermail".into()),
        };
        let j = file_json(&pic, true);
        assert_eq!(
            (j["IsInline"].clone(), j["ContentId"].clone()),
            (json!(true), json!("img1@kopermail"))
        );
        assert!(file_json(&pic, false).get("IsInline").is_none());

        let l = LinkAttachment::new(
            "https://contoso-my.sharepoint.com/personal/a/Doc.docx?web=1",
            "",
        )
        .unwrap();
        assert_eq!(
            (l.name.as_str(), l.provider()),
            ("Doc.docx", "oneDriveBusiness")
        );
        assert!(LinkAttachment::new("http://x/y", "y").is_err());
        assert!(LinkAttachment::new("javascript:alert(1)", "y").is_err());
        let d = with_link_list(&draft(), &[&l]);
        assert!(d.body.contains("<a href=\"https://contoso-my"));

        let api = Recorder {
            answer: Some(json!({"Id": "d1"})),
            ..Default::default()
        };
        let d = Draft {
            links: vec![l],
            ..draft()
        };
        block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
        let calls = api.calls.lock().unwrap();
        let link = calls.iter().find(|c| {
            c.body.as_ref().is_some_and(|b| {
                b["@odata.type"] == "#Microsoft.OutlookServices.ReferenceAttachment"
            })
        });
        assert_eq!(link.unwrap().body.as_ref().unwrap()["Permission"], "view");
    }

    #[test]
    fn second_save_does_not_upload_again_and_removes() {
        let api = Recorder {
            answer: Some(json!({"Id": "att1"})),
            ..Default::default()
        };
        let d = Draft {
            attachments: vec![file("a.txt", 2)],
            ..draft()
        };
        let mut r = block_on(save(&api, &ComposeKind::New, &d, None)).unwrap();
        r.remove.push("old".into());
        let r = block_on(save(&api, &ComposeKind::New, &d, Some(r))).unwrap();
        let calls = api.calls.lock().unwrap();
        let uploads = calls
            .iter()
            .filter(|c| c.path.ends_with("/attachments"))
            .count();
        assert_eq!(uploads, 1);
        assert!(
            calls
                .iter()
                .any(|c| c.method == Method::Delete && c.path.ends_with("/attachments/old"))
        );
        assert_eq!(r.uploaded.len(), 1);
    }

    #[test]
    fn a_comma_in_a_name_does_not_split_the_address() {
        assert_eq!(
            split_addresses(
                "Van Wijhe, Ingrid <ingrid@x.com>; Walter <walter@y.com>, c@z.com"
            ),
            vec![
                "Van Wijhe, Ingrid <ingrid@x.com>",
                "Walter <walter@y.com>",
                "c@z.com"
            ]
        );
        assert_eq!(
            split_addresses("\"Peeters, An\" <an@x.com>, b@x.com"),
            vec!["\"Peeters, An\" <an@x.com>", "b@x.com"]
        );
        assert_eq!(split_addresses("a@x.com,b@x.com"), vec!["a@x.com", "b@x.com"]);
    }

    #[test]
    fn the_outbox_mark_goes_on_the_draft() {
        let mark = "6b1f8f3e-2c4a-4d8e-9a57-3f1c0e7d5b21";
        let d = Draft {
            outbox_id: Some(mark.into()),
            ..Draft::default()
        };
        let p = patch_json(&d, &DraftRef::default()).unwrap();
        let props = p["SingleValueExtendedProperties"].as_array().unwrap();
        assert!(
            props
                .iter()
                .any(|x| x["PropertyId"] == crate::OUTBOX_MARK_PROP && x["Value"] == mark)
        );
        // a odd mark never goes to the server
        let bad = Draft {
            outbox_id: Some("x'".into()),
            ..Draft::default()
        };
        let p = patch_json(&bad, &DraftRef::default()).unwrap();
        assert_eq!(
            p["SingleValueExtendedProperties"].as_array().unwrap().len(),
            1
        );
    }
}
