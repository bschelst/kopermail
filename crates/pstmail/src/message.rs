// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One mail of a .pst: its parts (people, bodies, attachments) as plain values, for the
//! reader and for the mime of a copy.

use std::path::Path;
use std::rc::Rc;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use outlook_core::MessageBody;
use pst::{Attachment, AttachmentData, Message, PstStore, Row};

use crate::props::*;
use crate::read::open_store;

/// attached mails in attached mails, at most this deep
const MAX_NESTED: usize = 8;
/// attachments of one mail read at most
const MAX_ATTACHMENTS: usize = 500;
/// all attachment bytes of one mail together, for a mime copy
const MAX_MAIL_BYTES: usize = 256 * 1024 * 1024;
/// inline pictures put in the html as data urls: one, and all of one mail
const MAX_PICTURE: usize = 5 * 1024 * 1024;
const MAX_PICTURES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub(crate) struct Person {
    pub(crate) name: String,
    pub(crate) addr: String,
}

impl Person {
    /// "Name <addr>", or the one of them there is
    pub(crate) fn shown(&self) -> String {
        match (self.name.is_empty(), self.addr.is_empty()) {
            (false, false) if self.name != self.addr => format!("{} <{}>", self.name, self.addr),
            (true, _) => self.addr.clone(),
            _ => self.name.clone(),
        }
    }
}

pub(crate) enum AttData {
    Bytes(Vec<u8>),
    Mail(Box<MailParts>),
    /// a link or an ole object, nothing we can show
    Nothing,
}

pub(crate) struct AttPart {
    pub(crate) nid: u32,
    pub(crate) name: String,
    pub(crate) mime: String,
    pub(crate) content_id: Option<String>,
    pub(crate) inline: bool,
    pub(crate) size: u64,
    pub(crate) data: AttData,
}

#[derive(Default)]
pub(crate) struct MailParts {
    pub(crate) subject: String,
    pub(crate) from: Person,
    pub(crate) to: Vec<Person>,
    pub(crate) cc: Vec<Person>,
    pub(crate) bcc: Vec<Person>,
    pub(crate) date: i64,
    pub(crate) message_id: String,
    pub(crate) in_reply_to: String,
    pub(crate) references: String,
    /// the internet headers the mail came with, when the file kept them
    pub(crate) headers: String,
    pub(crate) text: String,
    pub(crate) html: Option<String>,
    pub(crate) flags: i32,
    pub(crate) flagged: bool,
    pub(crate) high: bool,
    pub(crate) attachments: Vec<AttPart>,
}

fn decode_html(bytes: &[u8], codepage: Option<i32>) -> String {
    match codepage {
        Some(65001) | None => String::from_utf8_lossy(bytes).into_owned(),
        Some(_) => ansi(bytes),
    }
}

fn person_of(cols: &Cols<'_>, row: &Row) -> Person {
    let smtp = cols.text(row, SMTP_ADDRESS);
    let addr = if smtp.contains('@') { smtp } else { cols.text(row, EMAIL_ADDRESS) };
    Person { name: cols.text(row, DISPLAY_NAME), addr: if addr.contains('@') { addr } else { String::new() } }
}

fn bodies(p: &pst::Properties) -> (String, Option<String>) {
    let codepage = int_of(p.get(INTERNET_CODEPAGE));
    let mut html = match p.get(HTML) {
        Some(pst::PropertyValue::Binary(b)) => Some(decode_html(b.buffer(), codepage)),
        v @ Some(_) => Some(text_of(v)),
        None => None,
    }
    .filter(|h| !h.trim().is_empty());
    let mut text = text(p, BODY);
    if html.is_none()
        && text.trim().is_empty()
        && let Some(rtf) = binary_of(p.get(RTF_COMPRESSED))
    {
        match crate::rtf::decompress(rtf).map(|raw| crate::rtf::convert(&raw)) {
            Ok(crate::rtf::Converted::Html(h)) => html = Some(h),
            Ok(crate::rtf::Converted::Text(t)) => text = t,
            Err(e) => tracing::debug!("pst: rtf body not readable: {e}"),
        }
    }
    if text.trim().is_empty()
        && let Some(h) = &html
    {
        text = mail::format::html_to_text(h);
    }
    (text, html)
}

pub(crate) fn parts_of(m: &Rc<Message>, depth: usize, load: &dyn Fn(&AttPart) -> bool) -> Result<MailParts> {
    if depth > MAX_NESTED {
        bail!("attached mails nested too deep");
    }
    let p = m.properties();
    let (text, html) = bodies(p);
    let flags = int_of(p.get(MESSAGE_FLAGS)).unwrap_or(MSGFLAG_READ);
    let smtp = text_of(p.get(SENDER_SMTP)).to_owned();
    let mut addr = text_of(p.get(SENT_REPR_SMTP));
    for cand in [smtp, text_of(p.get(SENDER_EMAIL))] {
        if !addr.contains('@') {
            addr = cand;
        }
    }
    let mut name = text_of(p.get(SENT_REPR_NAME));
    if name.is_empty() {
        name = text_of(p.get(SENDER_NAME));
    }
    let mut out = MailParts {
        subject: text_of(p.get(SUBJECT)),
        from: Person { name, addr: if addr.contains('@') { addr } else { String::new() } },
        date: time_of(p.get(CLIENT_SUBMIT_TIME)).or_else(|| time_of(p.get(DELIVERY_TIME))).unwrap_or(0),
        message_id: text_of(p.get(INTERNET_MESSAGE_ID)),
        in_reply_to: text_of(p.get(IN_REPLY_TO)),
        references: text_of(p.get(REFERENCES)),
        headers: text_of(p.get(TRANSPORT_HEADERS)),
        text,
        html,
        flags,
        flagged: int_of(p.get(FLAG_STATUS)) == Some(FLAGGED),
        high: int_of(p.get(IMPORTANCE)) == Some(2),
        ..MailParts::default()
    };
    if let Some(t) = m.recipient_table() {
        let cols = Cols::new(t);
        for row in t.rows_matrix().take(2000) {
            let who = person_of(&cols, row);
            match cols.int(row, RECIPIENT_TYPE) {
                Some(2) => out.cc.push(who),
                Some(3) => out.bcc.push(who),
                _ => out.to.push(who),
            }
        }
    }
    let ids: Vec<u32> = m.attachment_table().map(|t| t.rows_matrix().map(Row::id).collect()).unwrap_or_default();
    let mut held = 0usize;
    for nid in ids.into_iter().take(MAX_ATTACHMENTS) {
        let a = match Attachment::read(m.clone(), nid) {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!("pst: attachment {nid:#x} not readable: {e}");
                continue;
            }
        };
        let mut part = att_part(&a, nid, depth, load)?;
        if let AttData::Bytes(b) = &part.data {
            held = held.saturating_add(b.len());
            if held > MAX_MAIL_BYTES {
                tracing::warn!("pst: attachments of one mail over the limit, {} left out", part.name);
                part.data = AttData::Nothing;
            }
        }
        out.attachments.push(part);
    }
    Ok(out)
}

fn att_part(a: &Attachment, nid: u32, depth: usize, load: &dyn Fn(&AttPart) -> bool) -> Result<AttPart> {
    let p = a.properties();
    let mut name = text_of(p.get(ATTACH_LONG_FILENAME));
    for id in [ATTACH_FILENAME, DISPLAY_NAME] {
        if name.is_empty() {
            name = text_of(p.get(id));
        }
    }
    let content_id = Some(text_of(p.get(ATTACH_CONTENT_ID)).trim_matches(['<', '>']).to_owned()).filter(|c| !c.is_empty());
    let hidden = bool_of(p.get(ATTACHMENT_HIDDEN)).unwrap_or(false);
    let flags = int_of(p.get(ATTACH_FLAGS)).unwrap_or(0);
    let mut part = AttPart {
        nid,
        name,
        mime: text_of(p.get(ATTACH_MIME_TAG)),
        inline: content_id.is_some() && (hidden || flags & 4 != 0),
        content_id,
        size: 0,
        data: AttData::Nothing,
    };
    match a.data() {
        Some(AttachmentData::Binary(b)) => {
            part.size = b.buffer().len() as u64;
            if load(&part) {
                part.data = AttData::Bytes(b.buffer().to_vec());
            }
        }
        Some(AttachmentData::Message(m)) => {
            let inner = parts_of(m, depth + 1, load)?;
            if part.name.is_empty() {
                part.name = inner.subject.clone();
            }
            part.mime = "message/rfc822".into();
            part.data = AttData::Mail(Box::new(inner));
        }
        None => {}
    }
    if part.name.is_empty() {
        part.name = format!("attachment-{nid:x}");
    }
    if part.mime.is_empty() {
        part.mime = "application/octet-stream".into();
    }
    Ok(part)
}

/// An attachment of an opened mail, as the reader lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PstAttachment {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    pub inline: bool,
    /// an attached mail, saved as .eml
    pub is_item: bool,
    pub content_id: Option<String>,
}

pub struct OpenedMail {
    pub body: MessageBody,
    pub attachments: Vec<PstAttachment>,
}

fn read_mail(store: &Rc<PstStore>, nid: u32) -> Result<Rc<Message>> {
    Message::read(store.clone(), nid).context("this mail can not be read from the file")
}

/// A mail for the reader: people, text and html, the inline pictures put in as data urls.
pub fn open_mail(path: &Path, slot: usize, nid: u32) -> Result<OpenedMail> {
    let store = open_store(path)?;
    let m = read_mail(&store, nid)?;
    let small_picture = |a: &AttPart| a.inline && a.size as usize <= MAX_PICTURE;
    let parts = parts_of(&m, 0, &small_picture)?;
    let mut html = parts.html.clone();
    let mut budget = MAX_PICTURES;
    if let Some(h) = html.as_mut() {
        for a in &parts.attachments {
            if let (Some(cid), AttData::Bytes(b)) = (&a.content_id, &a.data)
                && b.len() <= budget
            {
                budget -= b.len();
                let data = format!("data:{};base64,{}", a.mime, base64::engine::general_purpose::STANDARD.encode(b));
                *h = replace_cid(h, cid, &data);
            }
        }
    }
    let list = |l: &[Person]| l.iter().map(Person::shown).filter(|s| !s.is_empty()).collect();
    let body = MessageBody {
        id: crate::message_id(slot, nid),
        to: list(&parts.to),
        cc: list(&parts.cc),
        bcc: list(&parts.bcc),
        from: parts.from.shown(),
        text: parts.text.clone(),
        html,
    };
    let attachments = parts
        .attachments
        .iter()
        .map(|a| PstAttachment {
            id: format!("a{:x}", a.nid),
            name: if matches!(a.data, AttData::Mail(_)) { eml_name(&a.name) } else { a.name.clone() },
            content_type: a.mime.clone(),
            size: a.size,
            inline: a.inline,
            is_item: false,
            content_id: a.content_id.clone(),
        })
        .collect();
    Ok(OpenedMail { body, attachments })
}

fn eml_name(name: &str) -> String {
    if name.to_ascii_lowercase().ends_with(".eml") { name.to_owned() } else { format!("{name}.eml") }
}

/// `cid:<id>` in the html (any case of "cid:") becomes `data`.
fn replace_cid(html: &str, cid: &str, data: &str) -> String {
    let needle = format!("cid:{}", cid.to_ascii_lowercase());
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(i) = lower.get(at..).and_then(|l| l.find(&needle)) {
        out.push_str(html.get(at..at + i).unwrap_or_default());
        out.push_str(data);
        at += i + needle.len();
    }
    out.push_str(html.get(at..).unwrap_or_default());
    out
}

/// The bytes of one attachment (`a<node>`) and its file name. An attached mail comes as
/// its mime, named .eml.
pub fn attachment_bytes(path: &Path, nid: u32, att: &str) -> Result<(String, Vec<u8>)> {
    let want = att.strip_prefix('a').and_then(|h| u32::from_str_radix(h, 16).ok()).context("not an attachment of this file")?;
    let store = open_store(path)?;
    let m = read_mail(&store, nid)?;
    let a = Attachment::read(m, want).context("the attachment can not be read")?;
    let part = att_part(&a, want, 0, &|_| true)?;
    match part.data {
        AttData::Bytes(b) => Ok((part.name, b)),
        AttData::Mail(inner) => Ok((eml_name(&part.name), crate::to_mime::build(&inner, 0))),
        AttData::Nothing => bail!("this attachment has no file in it (a link or an object)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cid_is_replaced_case_blind() {
        let h = r#"<img src="CID:Pic1@x"><img src="cid:pic1@x"><img src="cid:other">"#;
        let out = replace_cid(h, "pic1@x", "data:x");
        assert_eq!(out, r#"<img src="data:x"><img src="data:x"><img src="cid:other">"#);
    }

    #[test]
    fn people_show_like_the_rest_of_the_app() {
        let p = |n: &str, a: &str| Person { name: n.into(), addr: a.into() }.shown();
        assert_eq!(p("Ann", "ann@x.org"), "Ann <ann@x.org>");
        assert_eq!(p("", "ann@x.org"), "ann@x.org");
        assert_eq!(p("Ann", ""), "Ann");
    }
}
