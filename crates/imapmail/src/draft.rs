// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail being written on an imap account. The compose code makes a draft, changes it,
//! adds files and sends it, all with outlook requests; here the draft lives in memory
//! and Send makes a real mime mail that goes out over smtp, with a copy in Sent.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::{Attachment, Body, Mailbox, MultiPart, SinglePart};
use lettre::Message;
use serde_json::{Value, json};

use crate::conn::Account;

/// most drafts kept at once, more means something is wrong
const MAX_DRAFTS: usize = 50;
/// all files of one mail together
const MAX_FILES_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone)]
struct File {
    id: String,
    name: String,
    content_type: String,
    bytes: Vec<u8>,
    /// a picture in the text: the body has cid:<this>
    inline_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// the outlook shaped fields the compose code patched in
    fields: serde_json::Map<String, Value>,
    files: Vec<File>,
    /// for a reply: the message-id it answers, and the mail to mark answered
    in_reply_to: Option<String>,
    references: Option<String>,
    pub answers: Option<String>,
    /// opened from Drafts on the server: that copy goes when this one is saved or sent
    pub replaces: Option<String>,
}

#[derive(Default)]
pub struct Drafts {
    list: HashMap<String, Draft>,
    /// server mail id -> the draft made from it, so opening it twice gives the same
    adopted: HashMap<String, String>,
    next: u64,
    /// big files coming in pieces: upload address -> where it goes and what came
    uploads: HashMap<String, Upload>,
}

struct Upload {
    draft: String,
    name: String,
    size: usize,
    inline_id: Option<String>,
    bytes: Vec<u8>,
}

/// where the pieces of a big file are sent; only this engine reads it
const UPLOAD_PREFIX: &str = "https://imap.kopermail.invalid/upload/";

/// a new file id, higher than every one so far (also after a file was taken out)
fn next_file_id(files: &[File]) -> String {
    let top = files
        .iter()
        .filter_map(|f| f.id.strip_prefix("att")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("att{}", top + 1)
}

pub fn is_draft_id(id: &str) -> bool {
    id.starts_with("d.")
}

impl Drafts {
    /// A new draft with these first fields, its id back.
    pub fn create(
        &mut self,
        fields: Value,
        reply: Option<(Option<String>, Option<String>, String)>,
    ) -> Result<String> {
        if self.list.len() >= MAX_DRAFTS {
            bail!("too many mails open at once");
        }
        self.next += 1;
        let id = format!("d.{}.{}", chrono::Utc::now().timestamp_millis(), self.next);
        let mut d = Draft::default();
        if let Value::Object(m) = fields {
            d.fields = m;
        }
        if let Some((irt, refs, original)) = reply {
            d.in_reply_to = irt;
            d.references = refs;
            d.answers = Some(original);
        }
        self.list.insert(id.clone(), d);
        Ok(id)
    }

    pub fn patch(&mut self, id: &str, body: &Value) -> Result<()> {
        let d = self.list.get_mut(id).context("this draft is gone")?;
        if let Value::Object(m) = body {
            for (k, v) in m {
                d.fields.insert(k.clone(), v.clone());
            }
        }
        Ok(())
    }

    pub fn add_file(&mut self, id: &str, body: &Value) -> Result<Value> {
        let d = self.list.get_mut(id).context("this draft is gone")?;
        let kind = body
            .get("@odata.type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !kind.ends_with("FileAttachment") {
            // a cloud link: the compose code puts it in the text instead
            bail!("only files on this account");
        }
        let text = |k: &str| {
            body.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text("ContentBytes"))
            .context("the file is broken")?;
        let total: usize = d.files.iter().map(|f| f.bytes.len()).sum::<usize>() + bytes.len();
        if total > MAX_FILES_BYTES {
            bail!("the files are too big together");
        }
        let fid = next_file_id(&d.files);
        let inline = body
            .get("IsInline")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        d.files.push(File {
            id: fid.clone(),
            name: text("Name"),
            content_type: text("ContentType"),
            bytes,
            inline_id: inline.then(|| text("ContentId")).filter(|c| !c.is_empty()),
        });
        Ok(json!({ "Id": fid }))
    }

    /// An upload address for a big file of a draft.
    pub fn upload_session(&mut self, id: &str, body: &Value) -> Result<Value> {
        let d = self.list.get(id).context("this draft is gone")?;
        let item = body.get("AttachmentItem").context("no file described")?;
        let size = item.get("Size").and_then(Value::as_u64).unwrap_or(0) as usize;
        let have: usize = d.files.iter().map(|f| f.bytes.len()).sum();
        if size == 0 || have + size > MAX_FILES_BYTES {
            bail!("the files are too big together");
        }
        let text = |k: &str| {
            item.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        self.next += 1;
        let url = format!("{UPLOAD_PREFIX}{}", self.next);
        let inline = item
            .get("IsInline")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.uploads.insert(
            url.clone(),
            Upload {
                draft: id.to_owned(),
                name: text("Name"),
                size,
                inline_id: inline.then(|| text("ContentId")).filter(|c| !c.is_empty()),
                bytes: Vec::with_capacity(size),
            },
        );
        Ok(json!({ "UploadUrl": url }))
    }

    /// One piece; with the last one the file is added to its draft.
    pub fn upload_piece(&mut self, url: &str, data_b64: &str, range: &str) -> Result<()> {
        let up = self.uploads.get_mut(url).context("unknown upload")?;
        let start: usize = range
            .strip_prefix("bytes ")
            .and_then(|r| r.split('-').next())
            .and_then(|s| s.parse().ok())
            .context("bad range")?;
        if start != up.bytes.len() {
            bail!("a piece came out of order");
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data_b64)
            .context("a broken piece")?;
        if up.bytes.len() + bytes.len() > up.size {
            bail!("more bytes than announced");
        }
        up.bytes.extend_from_slice(&bytes);
        if up.bytes.len() == up.size
            && let Some(done) = self.uploads.remove(url)
        {
            let d = self
                .list
                .get_mut(&done.draft)
                .context("this draft is gone")?;
            let fid = next_file_id(&d.files);
            let content_type = mime_of(&done.name);
            d.files.push(File {
                id: fid,
                name: done.name,
                content_type,
                bytes: done.bytes,
                inline_id: done.inline_id,
            });
        }
        Ok(())
    }

    /// A file of the original mail on a forward.
    pub fn add_raw_file(
        &mut self,
        id: &str,
        name: String,
        content_type: String,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let d = self.list.get_mut(id).context("this draft is gone")?;
        let total: usize = d.files.iter().map(|f| f.bytes.len()).sum::<usize>() + bytes.len();
        if total > MAX_FILES_BYTES {
            bail!("the files of the original are too big to forward");
        }
        let fid = next_file_id(&d.files);
        d.files.push(File {
            id: fid,
            name,
            content_type,
            bytes,
            inline_id: None,
        });
        Ok(())
    }

    pub fn remove_file(&mut self, id: &str, file: &str) -> Result<()> {
        let d = self.list.get_mut(id).context("this draft is gone")?;
        d.files.retain(|f| f.id != file);
        Ok(())
    }

    pub fn discard(&mut self, id: &str) {
        self.list.remove(id);
    }

    /// A draft that was opened before from this server mail, if it is still here.
    pub fn adopted(&self, server_id: &str) -> Option<String> {
        self.adopted
            .get(server_id)
            .filter(|d| self.list.contains_key(*d))
            .cloned()
    }

    /// A draft made from a mail in Drafts on the server: its fields, its files.
    pub fn adopt(
        &mut self,
        server_id: &str,
        fields: Value,
        thread: (Option<String>, Option<String>),
        files: Vec<(String, String, Vec<u8>, Option<String>)>,
    ) -> Result<String> {
        let did = self.create(fields, None)?;
        let total: usize = files.iter().map(|f| f.2.len()).sum();
        if total > MAX_FILES_BYTES {
            self.discard(&did);
            bail!("the files of this draft are too big");
        }
        let d = self.list.get_mut(&did).context("this draft is gone")?;
        (d.in_reply_to, d.references) = thread;
        d.replaces = Some(server_id.to_owned());
        for (i, (name, content_type, bytes, inline_id)) in files.into_iter().enumerate() {
            d.files.push(File {
                id: format!("att{}", i + 1),
                name,
                content_type,
                bytes,
                inline_id,
            });
        }
        self.adopted.insert(server_id.to_owned(), did.clone());
        Ok(did)
    }

    /// The files of a draft like the web api lists attachments.
    pub fn files_json(&self, id: &str) -> Value {
        let list: Vec<Value> = self
            .list
            .get(id)
            .map(|d| {
                d.files
                    .iter()
                    .map(|f| {
                        json!({
                            "@odata.type": "#Microsoft.OutlookServices.FileAttachment",
                            "Id": f.id, "Name": f.name, "ContentType": f.content_type,
                            "Size": f.bytes.len(), "IsInline": f.inline_id.is_some(),
                            "ContentId": f.inline_id,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        json!({ "value": list })
    }

    /// The server copy it came from is gone now: forget it.
    pub fn replaced(&mut self, id: &str) {
        if let Some(d) = self.list.get_mut(id)
            && let Some(old) = d.replaces.take()
        {
            self.adopted.remove(&old);
        }
    }

    pub fn draft(&self, id: &str) -> Option<&Draft> {
        self.list.get(id)
    }

    pub fn take(&mut self, id: &str) -> Option<Draft> {
        self.list.remove(id)
    }

    /// The draft as the compose code reads it back (load_draft).
    pub fn get(&self, id: &str) -> Option<Value> {
        let d = self.list.get(id)?;
        let mut v = Value::Object(d.fields.clone());
        v["Id"] = json!(id);
        Some(v)
    }
}

fn mailbox(v: &Value) -> Option<Mailbox> {
    let addr = v.pointer("/EmailAddress/Address").and_then(Value::as_str)?;
    let name = v
        .pointer("/EmailAddress/Name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty() && *n != addr)
        .map(str::to_owned);
    Some(Mailbox::new(name, addr.parse().ok()?))
}

fn mailboxes(d: &Draft, key: &str) -> Vec<Mailbox> {
    d.fields
        .get(key)
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(mailbox).take(500).collect())
        .unwrap_or_default()
}

/// The mime mail of a draft, ready for smtp and for Sent.
pub fn build(account: &Account, d: &Draft) -> Result<Message> {
    build_from(&account.name, &account.address, d, false, false)
}

/// The same for Drafts on the server: no recipient yet is fine there.
pub fn build_draft(account: &Account, d: &Draft) -> Result<Message> {
    // a draft keeps its Bcc, else it is gone when the draft is opened again
    build_from(&account.name, &account.address, d, true, true)
}

/// A whole mime mail from outlook shaped fields and files, built here (for a PGP mail
/// of any account): files are (name, content type, bytes, content id of a picture).
pub fn mime_from_fields(
    name: &str,
    address: &str,
    fields: &Value,
    files: Vec<(String, String, Vec<u8>, Option<String>)>,
) -> Result<Vec<u8>> {
    let mut d = Draft::default();
    if let Value::Object(m) = fields {
        d.fields = m.clone();
    }
    for (i, (name, content_type, bytes, inline_id)) in files.into_iter().enumerate() {
        d.files.push(File {
            id: format!("att{}", i + 1),
            name,
            content_type,
            bytes,
            inline_id,
        });
    }
    // the Bcc stays in: a PGP or S/MIME mail is made from it and sent with send_raw,
    // which reads the Bcc people for the envelope and takes the header out before it goes.
    // Lettre drops it by default, then the Bcc people got nothing
    Ok(build_from(name, address, &d, false, true)?.formatted())
}

/// Name of the property with the outbox mark, the same as mail::OUTBOX_MARK_PROP
/// (a test keeps them the same, this crate has no mail dependency)
const OUTBOX_MARK_NAME: &str = "Name KopermailOutboxId";

/// The outbox mark in the fields of the draft, only a uuid like one.
fn outbox_mark(fields: &serde_json::Map<String, Value>) -> Option<String> {
    fields
        .get("SingleValueExtendedProperties")?
        .as_array()?
        .iter()
        .find(|p| {
            p.get("PropertyId")
                .and_then(Value::as_str)
                .is_some_and(|id| id.ends_with(OUTBOX_MARK_NAME))
        })?
        .get("Value")?
        .as_str()
        .filter(|m| {
            (16..=64).contains(&m.len()) && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        .map(str::to_owned)
}

/// Disposition-Notification-To (RFC 8098): the receiver is asked for a read receipt.
#[derive(Clone)]
struct ReceiptTo(String);

impl lettre::message::header::Header for ReceiptTo {
    fn name() -> lettre::message::header::HeaderName {
        lettre::message::header::HeaderName::new_from_ascii_str("Disposition-Notification-To")
    }

    fn parse(s: &str) -> std::result::Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.trim().to_owned()))
    }

    fn display(&self) -> lettre::message::header::HeaderValue {
        lettre::message::header::HeaderValue::new(Self::name(), self.0.clone())
    }
}

fn build_from(name: &str, address: &str, d: &Draft, as_draft: bool, keep_bcc: bool) -> Result<Message> {
    let account_me: lettre::Address = address
        .parse()
        .context("the account address is not valid")?;
    // an other From of the account (alias), picked in the compose window. A From that
    // is there but can not be read stops it, else it went out from the wrong address
    let from = match d.fields.get("From").filter(|v| !v.is_null()) {
        Some(v) => mailbox(v).context("the From address is not valid")?,
        None => Mailbox::new(Some(name.to_owned()).filter(|n| !n.is_empty()), account_me),
    };
    let me = from.email.clone();
    // a read receipt comes back to the address it was sent from
    let receipt_to = me.to_string();
    let domain = me.domain().to_owned();
    let mut b = Message::builder().from(from).subject(
        d.fields
            .get("Subject")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let (to, cc, bcc) = (
        mailboxes(d, "ToRecipients"),
        mailboxes(d, "CcRecipients"),
        mailboxes(d, "BccRecipients"),
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        if !as_draft {
            bail!("add at least one recipient");
        }
        // only kept in Drafts, never sent like this: the envelope is just for lettre
        b = b.envelope(lettre::address::Envelope::new(Some(me.clone()), vec![me])?);
    }
    for m in to {
        b = b.to(m);
    }
    for m in cc {
        b = b.cc(m);
    }
    for m in bcc {
        b = b.bcc(m);
    }
    if keep_bcc {
        b = b.keep_bcc();
    }
    for m in mailboxes(d, "ReplyTo") {
        b = b.reply_to(m);
    }
    if d.fields.get("IsReadReceiptRequested").and_then(Value::as_bool) == Some(true) {
        b = b.header(ReceiptTo(format!("<{receipt_to}>")));
    }
    // the outbox mark of the app goes in the Message-ID, a retry looks for it in Sent
    if let Some(mark) = outbox_mark(&d.fields) {
        b = b.message_id(Some(format!("<{mark}@{domain}>")));
    }
    if let Some(irt) = &d.in_reply_to {
        b = b.in_reply_to(irt.clone());
        let refs = match &d.references {
            Some(r) => format!("{r} {irt}"),
            None => irt.clone(),
        };
        b = b.references(refs);
    }
    let body = d.fields.get("Body");
    let content = body
        .and_then(|b| b.get("Content"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let html = body
        .and_then(|b| b.get("ContentType"))
        .and_then(Value::as_str)
        .is_some_and(|c| c.eq_ignore_ascii_case("html"));
    let text_part = if html {
        SinglePart::html(content)
    } else {
        SinglePart::plain(content)
    };
    // an unknown or broken type goes as plain bytes
    let ct = |f: &File| {
        ContentType::parse(&f.content_type)
            .or_else(|_| ContentType::parse("application/octet-stream"))
            .unwrap_or(ContentType::TEXT_PLAIN)
    };
    let (inline, files): (Vec<&File>, Vec<&File>) =
        d.files.iter().partition(|f| f.inline_id.is_some() && html);
    let mut related = MultiPart::related().singlepart(text_part);
    for f in inline {
        let cid = f.inline_id.clone().unwrap_or_default();
        related = related.singlepart(Attachment::new_inline(cid).body(f.bytes.clone(), ct(f)));
    }
    let message = if files.is_empty() {
        b.multipart(related)
    } else {
        let mut mixed = MultiPart::mixed().multipart(related);
        for f in files {
            mixed = mixed.singlepart(file_part(f, ct(f)));
        }
        b.multipart(mixed)
    };
    message.context("the mail could not be made")
}

/// One file of the mail. A attached mail (message/rfc822) may not be base64, RFC 2046
/// says so, and some mail programs hide it then. It goes 7bit or 8bit when its lines
/// allow that, else as a plain .eml file (octet-stream) what every program shows
fn file_part(f: &File, ct: ContentType) -> SinglePart {
    if !is_rfc822(&f.content_type) {
        return Attachment::new(f.name.clone()).body(f.bytes.clone(), ct);
    }
    match rfc822_body(f.bytes.clone()) {
        Ok(body) => Attachment::new(f.name.clone()).body(body, ct),
        Err(bytes) => {
            tracing::info!("imap: a attached mail has lines to long for 8bit, it goes as .eml file");
            let octet = ContentType::parse("application/octet-stream").unwrap_or(ContentType::TEXT_PLAIN);
            Attachment::new(eml_file_name(&f.name)).body(bytes, octet)
        }
    }
}

fn is_rfc822(content_type: &str) -> bool {
    let mime = content_type.split(';').next().unwrap_or_default().trim();
    mime.eq_ignore_ascii_case("message/rfc822")
}

/// 7bit when it is plain ascii, else 8bit. Err gives the bytes back when neither fits
/// (a line over 998 bytes, a nul byte)
fn rfc822_body(bytes: Vec<u8>) -> std::result::Result<Body, Vec<u8>> {
    // as text the line ends become CRLF, raw bytes stay as they are
    let seven = match String::from_utf8(bytes) {
        Ok(s) => Body::new_with_encoding(s, ContentTransferEncoding::SevenBit),
        Err(e) => Body::new_with_encoding(e.into_bytes(), ContentTransferEncoding::SevenBit),
    };
    let back = match seven {
        Ok(b) => return Ok(b),
        Err(back) => back,
    };
    match String::from_utf8(back) {
        Ok(s) => Body::new_with_encoding(s, ContentTransferEncoding::EightBit),
        Err(e) => Body::new_with_encoding(e.into_bytes(), ContentTransferEncoding::EightBit),
    }
}

/// "attachment-2" becomes "attachment-2.eml", so it opens in a mail program
fn eml_file_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "attached mail.eml".into()
    } else if name.to_ascii_lowercase().ends_with(".eml") {
        name.to_owned()
    } else {
        format!("{name}.eml")
    }
}

/// The type of a file from its name, for the big files (they come without one).
fn mime_of(name: &str) -> String {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account {
        Account {
            address: "me@example.com".into(),
            name: "Me".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "me@example.com".into(),
        }
    }

    #[test]
    fn a_draft_becomes_a_mime_mail() {
        let mut ds = Drafts::default();
        let id = ds
            .create(
                json!({"Subject": ""}),
                Some((Some("<a1@x>".into()), None, "m.1".into())),
            )
            .unwrap();
        ds.patch(
            &id,
            &json!({
                "Subject": "Re: Lunch",
                "Body": {"ContentType": "HTML", "Content": "<p>Yes <img src=\"cid:p1\"></p>"},
                "ToRecipients": [{"EmailAddress": {"Name": "Ann", "Address": "ann@example.com"}}],
            }),
        )
        .unwrap();
        let png = base64::engine::general_purpose::STANDARD.encode([137u8, 80, 78, 71]);
        ds.add_file(&id, &json!({"@odata.type": "#Microsoft.OutlookServices.FileAttachment",
            "Name": "p.png", "ContentType": "image/png", "ContentBytes": png, "IsInline": true, "ContentId": "p1"}))
            .unwrap();
        ds.add_file(
            &id,
            &json!({"@odata.type": "#Microsoft.OutlookServices.FileAttachment",
            "Name": "a.txt", "ContentType": "text/plain", "ContentBytes": "aGk="}),
        )
        .unwrap();
        assert!(
            ds.add_file(
                &id,
                &json!({"@odata.type": "#Microsoft.OutlookServices.ReferenceAttachment"})
            )
            .is_err()
        );
        let d = ds.take(&id).unwrap();
        let raw = String::from_utf8(build(&account(), &d).unwrap().formatted()).unwrap();
        assert!(raw.contains("Subject: Re: Lunch"));
        assert!(raw.contains("In-Reply-To: <a1@x>"));
        assert!(raw.contains("multipart/mixed"));
        assert!(raw.contains("multipart/related"));
        assert!(raw.contains("a.txt"));
        assert!(raw.to_ascii_lowercase().contains("content-id: <p1>"));
        assert!(!raw.contains("Disposition-Notification-To"));
    }

    fn with_attached_mail(inner: &[u8]) -> String {
        let mut ds = Drafts::default();
        let id = ds
            .create(json!({"Subject": "FW: x", "Body": {"ContentType": "HTML", "Content": "<p>see</p>"},
                "ToRecipients": [{"EmailAddress": {"Address": "b@example.com"}}]}), None)
            .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(inner);
        ds.add_file(&id, &json!({"@odata.type": "#Microsoft.OutlookServices.FileAttachment",
            "Name": "attachment-2", "ContentType": "message/rfc822", "ContentBytes": b64}))
            .unwrap();
        String::from_utf8_lossy(&build(&account(), ds.draft(&id).unwrap()).unwrap().formatted()).into_owned()
    }

    #[test]
    fn a_attached_mail_is_not_base64() {
        let raw = with_attached_mail(b"From: a@example.com\r\nSubject: inner\r\n\r\nhello\r\n");
        let part = &raw[raw.find("message/rfc822").unwrap()..];
        assert!(part.contains("Content-Transfer-Encoding: 7bit"), "{raw}");
        assert!(part.contains("Subject: inner"), "{raw}");
        // non ascii text goes 8bit, still readable
        let raw = with_attached_mail("Subject: caf\u{e9}\r\n\r\nh\u{e9}\r\n".as_bytes());
        let part = &raw[raw.find("message/rfc822").unwrap()..];
        assert!(part.contains("Content-Transfer-Encoding: 8bit"), "{raw}");
    }

    #[test]
    fn a_attached_mail_with_a_giant_line_goes_as_eml_file() {
        let long = format!("Subject: x\r\n\r\n{}\r\n", "a".repeat(2000));
        let raw = with_attached_mail(long.as_bytes());
        assert!(!raw.contains("message/rfc822"), "{raw}");
        assert!(raw.contains("attachment-2.eml"), "{raw}");
        assert!(raw.contains("application/octet-stream"), "{raw}");
    }

    #[test]
    fn a_read_receipt_is_asked_in_a_header() {
        let mut ds = Drafts::default();
        let id = ds
            .create(json!({"Subject": "x", "IsReadReceiptRequested": true,
                "ToRecipients": [{"EmailAddress": {"Address": "b@example.com"}}]}), None)
            .unwrap();
        let raw = String::from_utf8(build(&account(), ds.draft(&id).unwrap()).unwrap().formatted()).unwrap();
        let me = account().address;
        assert!(raw.contains(&format!("Disposition-Notification-To: <{me}>\r\n")), "{raw}");
    }

    #[test]
    fn an_alias_goes_in_from_and_gets_the_receipt() {
        let mut ds = Drafts::default();
        let id = ds
            .create(json!({"Subject": "x", "IsReadReceiptRequested": true,
                "From": {"EmailAddress": {"Name": "Info", "Address": "info@example.com"}},
                "ToRecipients": [{"EmailAddress": {"Address": "b@example.com"}}]}), None)
            .unwrap();
        let m = build(&account(), ds.draft(&id).unwrap()).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("From: Info <info@example.com>\r\n"), "{raw}");
        assert!(raw.contains("Disposition-Notification-To: <info@example.com>\r\n"), "{raw}");
        assert_eq!(m.envelope().from().map(ToString::to_string).as_deref(), Some("info@example.com"));
        // a From that can not be read stops it
        let bad = ds
            .create(json!({"From": {"EmailAddress": {"Address": "nope"}},
                "ToRecipients": [{"EmailAddress": {"Address": "b@example.com"}}]}), None)
            .unwrap();
        assert!(build(&account(), ds.draft(&bad).unwrap()).is_err());
    }

    #[test]
    fn a_big_file_comes_in_pieces() {
        let mut ds = Drafts::default();
        let id = ds.create(json!({"Subject": "x"}), None).unwrap();
        let up = ds
            .upload_session(
                &id,
                &json!({"AttachmentItem": {"Name": "big.pdf", "Size": 6}}),
            )
            .unwrap();
        let url = up["UploadUrl"].as_str().unwrap().to_owned();
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        // out of order is refused
        assert!(ds.upload_piece(&url, &b64(b"def"), "bytes 3-5/6").is_err());
        ds.upload_piece(&url, &b64(b"abc"), "bytes 0-2/6").unwrap();
        ds.upload_piece(&url, &b64(b"def"), "bytes 3-5/6").unwrap();
        ds.patch(
            &id,
            &json!({"ToRecipients": [{"EmailAddress": {"Address": "a@example.com"}}]}),
        )
        .unwrap();
        let d = ds.take(&id).unwrap();
        let raw = String::from_utf8(build(&account(), &d).unwrap().formatted()).unwrap();
        assert!(raw.contains("big.pdf") && raw.contains("application/pdf"));
    }

    #[test]
    fn no_recipient_no_mail() {
        let mut ds = Drafts::default();
        let id = ds.create(json!({"Subject": "x"}), None).unwrap();
        let d = ds.take(&id).unwrap();
        assert!(build(&account(), &d).is_err());
    }

    #[test]
    fn a_draft_without_recipient_goes_to_drafts_only() {
        let mut ds = Drafts::default();
        let id = ds
            .create(
                json!({"Subject": "half", "Body": {"ContentType": "Text", "Content": "wip"}}),
                None,
            )
            .unwrap();
        let d = ds.draft(&id).unwrap();
        assert!(
            build(&account(), d).is_err(),
            "never sent without recipient"
        );
        let text = String::from_utf8(build_draft(&account(), d).unwrap().formatted()).unwrap();
        assert!(text.contains("Subject: half") && !text.contains("To:"));
    }

    #[test]
    fn a_draft_from_the_server_comes_back_with_its_files() {
        let raw = b"From: me@example.com\r\nTo: ann@example.com\r\nSubject: wip\r\n\
In-Reply-To: <o@x>\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"B\"\r\n\r\n--B\r\n\
Content-Type: text/plain\r\n\r\nhalf done\r\n--B\r\n\
Content-Type: application/pdf; name=\"a.pdf\"\r\n\
Content-Disposition: attachment; filename=\"a.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--B--\r\n";
        let fields = crate::convert::full("m.x", raw).unwrap();
        let (thread, files) = crate::convert::draft_parts(raw).unwrap();
        assert_eq!(thread.0.as_deref(), Some("<o@x>"));
        let mut ds = Drafts::default();
        let did = ds.adopt("m.x", fields, thread, files).unwrap();
        assert_eq!(ds.adopted("m.x").as_deref(), Some(did.as_str()));
        assert_eq!(ds.draft(&did).unwrap().replaces.as_deref(), Some("m.x"));
        let list = ds.files_json(&did);
        assert_eq!(list["value"][0]["Name"], "a.pdf");
        assert_eq!(list["value"][0]["Size"], 5);
        let text = String::from_utf8(
            build(&account(), ds.draft(&did).unwrap())
                .unwrap()
                .formatted(),
        )
        .unwrap();
        assert!(text.contains("In-Reply-To: <o@x>") && text.contains("a.pdf"));
        // a file out, a new one in: no double id
        ds.remove_file(&did, "att1").unwrap();
        ds.add_raw_file(&did, "b".into(), "text/plain".into(), b"x".to_vec())
            .unwrap();
        ds.add_raw_file(&did, "c".into(), "text/plain".into(), b"y".to_vec())
            .unwrap();
        let l = ds.files_json(&did);
        assert_ne!(l["value"][0]["Id"], l["value"][1]["Id"]);
        ds.replaced(&did);
        assert!(ds.adopted("m.x").is_none());
    }

    #[test]
    fn the_outbox_mark_becomes_the_message_id() {
        assert!(mail::OUTBOX_MARK_PROP.ends_with(OUTBOX_MARK_NAME));
        let mark = "6b1f8f3e-2c4a-4d8e-9a57-3f1c0e7d5b21";
        let d = mail::Draft {
            to: vec!["ann@example.com".into()],
            outbox_id: Some(mark.into()),
            ..mail::Draft::default()
        };
        let fields = mail::draft_fields(&d, &mail::DraftRef::default()).unwrap();
        let raw = mime_from_fields("Me", "me@example.com", &fields, Vec::new()).unwrap();
        let raw = String::from_utf8(raw).unwrap();
        assert!(
            raw.contains(&format!("Message-ID: <{mark}@example.com>")),
            "{raw}"
        );
        // without a mark lettre makes one itself
        let plain = mail::draft_fields(
            &mail::Draft {
                to: vec!["ann@example.com".into()],
                ..mail::Draft::default()
            },
            &mail::DraftRef::default(),
        )
        .unwrap();
        let raw = mime_from_fields("Me", "me@example.com", &plain, Vec::new()).unwrap();
        assert!(!String::from_utf8(raw).unwrap().contains(mark));
    }
}
