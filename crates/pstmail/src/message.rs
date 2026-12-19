// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One mail of a .pst: its parts (people, bodies, attachments) as plain values, for the
//! reader and for the mime of a copy.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use outlook_core::MessageBody;
use pst::{Attachment, AttachmentData, Message, Pst, Row};

use crate::props::*;
use crate::read::open_store;

/// attached mails in attached mails, at most this deep (files with 64 levels exist)
const MAX_NESTED: usize = 100;
/// attachments of one mail read at most, and of a mail with all its attached mails
const MAX_ATTACHMENTS: usize = 500;
const MAX_ALL_ATTACHMENTS: usize = 5000;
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

/// PidTagHtml is bytes in PidTagInternetCodepage, or else in the code page of the mail.
fn decode_html(bytes: &[u8], codepage: Option<i32>) -> String {
    match codepage.and_then(|c| u32::try_from(c).ok()) {
        Some(c) if pst::codepage_encoding(c).is_some() => pst::decode_string8(bytes, c),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn person_of(cols: &Cols<'_>, row: &Row) -> Person {
    let smtp = cols.text(row, SMTP_ADDRESS);
    let addr = if smtp.contains('@') { smtp } else { cols.text(row, EMAIL_ADDRESS) };
    Person { name: cols.text(row, DISPLAY_NAME), addr: if addr.contains('@') { addr } else { String::new() } }
}

fn bodies(p: &pst::Properties) -> (String, Option<String>) {
    let codepage = int_of(p.get(INTERNET_CODEPAGE)).or_else(|| int_of(p.get(MESSAGE_CODEPAGE)));
    let mut html = match p.get(HTML) {
        Some(pst::PropertyValue::Binary(b)) => Some(decode_html(b, codepage)),
        v @ Some(_) => Some(text_in(v, codepage_of(p))),
        None => None,
    }
    .filter(|h| !h.trim().is_empty());
    let mut text = text_in(p.get(BODY), codepage_of(p));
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

/// What one walk over a mail and its attached mails may still do. Shared by every
/// level, so a mail that attaches itself (or 500 x 500 x ...) stops early.
pub(crate) struct Walk<'a> {
    load: &'a dyn Fn(&AttPart) -> bool,
    attachments: usize,
    bytes: usize,
    /// attachment and body bytes of the whole walk at most
    max_bytes: usize,
    /// the mails we are in now, from the top down
    path: Vec<(u64, u64)>,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(load: &'a dyn Fn(&AttPart) -> bool) -> Walk<'a> {
        Walk { load, attachments: 0, bytes: 0, max_bytes: MAX_MAIL_BYTES, path: Vec::new() }
    }
}

pub(crate) fn parts_of(m: &Message, walk: &mut Walk<'_>) -> Result<MailParts> {
    if walk.path.len() > MAX_NESTED {
        bail!("attached mails nested too deep");
    }
    if walk.path.contains(&m.data_id()) {
        bail!("a mail that is attached in itself");
    }
    walk.path.push(m.data_id());
    let out = parts_inner(m, walk);
    walk.path.pop();
    out
}

fn parts_inner(m: &Message, walk: &mut Walk<'_>) -> Result<MailParts> {
    let mut out = head_of(m.properties());
    // the bodies of attached mails count with the attachments
    walk.bytes = walk.bytes.saturating_add(out.text.len() + out.html.as_ref().map_or(0, String::len));
    if walk.path.len() > 1 && walk.bytes > walk.max_bytes {
        bail!("attached mails together too big");
    }
    if let Some(t) = m.recipient_table().context("the people of this mail can not be read")? {
        let cols = Cols::in_codepage(&t, codepage_of(m.properties()));
        for row in t.rows().iter().take(2000) {
            let who = person_of(&cols, row);
            match cols.int(row, RECIPIENT_TYPE) {
                Some(2) => out.cc.push(who),
                Some(3) => out.bcc.push(who),
                _ => out.to.push(who),
            }
        }
    }
    let ids: Vec<u32> = match m.attachment_table() {
        Ok(Some(t)) => t.rows().iter().map(Row::id).collect(),
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::debug!("pst: attachment table not readable: {e}");
            Vec::new()
        }
    };
    for nid in ids.into_iter().take(MAX_ATTACHMENTS) {
        walk.attachments += 1;
        if walk.attachments > MAX_ALL_ATTACHMENTS {
            tracing::warn!("pst: too many attachments in one mail, the rest is left out");
            break;
        }
        let a = match m.attachment(nid) {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!("pst: attachment {nid:#x} not readable: {e}");
                continue;
            }
        };
        let mut part = att_part(&a, nid, walk);
        if let AttData::Bytes(b) = &part.data {
            walk.bytes = walk.bytes.saturating_add(b.len());
            if walk.bytes > walk.max_bytes {
                tracing::warn!("pst: attachments of one mail over the limit, {} left out", part.name);
                part.data = AttData::Nothing;
            }
        }
        out.attachments.push(part);
    }
    Ok(out)
}

/// Subject, people, dates and bodies out of the properties of a mail.
fn head_of(p: &pst::Properties) -> MailParts {
    let cp = codepage_of(p);
    let text_of = |v| text_in(v, cp);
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
    MailParts {
        subject: pst::display_subject(&text_of(p.get(SUBJECT))).to_owned(),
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
    }
}

/// One attachment; what can not be read of it is logged and left out, the mail
/// around it still reads.
fn att_part(a: &Attachment, nid: u32, walk: &mut Walk<'_>) -> AttPart {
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
    let embedded = a.properties().get(ATTACH_METHOD).and_then(pst::PropertyValue::as_i32) == Some(ATTACH_EMBEDDED);
    part.size = a.data_size().unwrap_or(0);
    if !embedded && !(walk.load)(&part) {
        return named(part, nid);
    }
    match a.data() {
        Ok(AttachmentData::Binary(b)) => {
            part.size = b.len() as u64;
            part.data = AttData::Bytes(b);
        }
        Ok(AttachmentData::Message(m)) => {
            part.mime = "message/rfc822".into();
            match parts_of(&m, walk) {
                Ok(inner) => {
                    if part.name.is_empty() {
                        part.name = inner.subject.clone();
                    }
                    part.data = AttData::Mail(Box::new(inner));
                }
                Err(e) => tracing::warn!("pst: attached mail {nid:#x} left out: {e:#}"),
            }
        }
        Ok(AttachmentData::None) => {}
        Err(e) => tracing::debug!("pst: attachment {nid:#x} data not readable: {e}"),
    }
    named(part, nid)
}

/// A name and a type for an attachment that came without.
fn named(mut part: AttPart, nid: u32) -> AttPart {
    if part.name.is_empty() {
        part.name = format!("attachment-{nid:x}");
    }
    if part.mime.is_empty() {
        part.mime = "application/octet-stream".into();
    }
    part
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

fn read_mail(store: &Pst, nid: u32) -> Result<Message> {
    store.message(nid).context("this mail can not be read from the file")
}

/// A mail for the reader: people, text and html, the inline pictures put in as data urls.
pub fn open_mail(path: &Path, slot: usize, nid: u32) -> Result<OpenedMail> {
    let store = open_store(path)?;
    let m = read_mail(&store, nid)?;
    let small_picture = |a: &AttPart| a.inline && a.size as usize <= MAX_PICTURE;
    let parts = parts_of(&m, &mut Walk::new(&small_picture))?;
    let mut budget = MAX_PICTURES;
    let mut pictures = HashMap::new();
    for a in &parts.attachments {
        if let (Some(cid), AttData::Bytes(b)) = (&a.content_id, &a.data)
            && b.len() <= budget
            && !pictures.contains_key(&cid.to_ascii_lowercase())
        {
            budget -= b.len();
            let data = format!("data:{};base64,{}", a.mime, base64::engine::general_purpose::STANDARD.encode(b));
            pictures.insert(cid.to_ascii_lowercase(), data);
        }
    }
    // one pass over the html for all pictures, not one per picture
    let html = parts.html.as_deref().map(|h| if pictures.is_empty() { h.to_owned() } else { replace_cids(h, &pictures) });
    let list = |l: &[Person]| l.iter().map(Person::shown).filter(|s| !s.is_empty()).collect();
    // a contact has no text of its own: its card, with the notes under it
    let card = crate::contact::is_contact(m.properties())
        .then(|| {
            let ids = store.named_properties().map(|n| crate::contact::email_ids(&n)).unwrap_or_default();
            crate::contact::card(m.properties(), &ids)
        })
        .flatten();
    let text = match card {
        Some(c) if parts.text.trim().is_empty() => c,
        Some(c) => format!("{c}\n\n{}", parts.text),
        None => parts.text.clone(),
    };
    let body = MessageBody {
        id: crate::message_id(slot, nid),
        to: list(&parts.to),
        cc: list(&parts.cc),
        bcc: list(&parts.bcc),
        from: parts.from.shown(),
        text,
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

/// Every `cid:<id>` in the html (any case) whose id is in `data` (lower case keys)
/// becomes its data url. One pass, other cids stay as they are.
fn replace_cids(html: &str, data: &HashMap<String, String>) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(i) = lower.get(at..).and_then(|l| l.find("cid:")) {
        let start = at + i + 4;
        let len = lower[start..].find(|c: char| "\"'()<> \t\r\n".contains(c)).unwrap_or(lower.len() - start);
        match data.get(&lower[start..start + len]) {
            Some(url) => {
                out.push_str(&html[at..at + i]);
                out.push_str(url);
            }
            None => out.push_str(&html[at..start + len]),
        }
        at = start + len;
    }
    out.push_str(&html[at..]);
    out
}

/// The bytes of one attachment (`a<node>`) and its file name. An attached mail comes as
/// its mime, named .eml.
pub fn attachment_bytes(path: &Path, nid: u32, att: &str) -> Result<(String, Vec<u8>)> {
    let want = att.strip_prefix('a').and_then(|h| u32::from_str_radix(h, 16).ok()).context("not an attachment of this file")?;
    let store = open_store(path)?;
    let m = read_mail(&store, nid)?;
    let a = m.attachment(want).context("the attachment can not be read")?;
    let all = |_: &AttPart| true;
    let mut walk = Walk::new(&all);
    walk.path.push(m.data_id());
    let part = att_part(&a, want, &mut walk);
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
        let data = HashMap::from([("pic1@x".to_owned(), "data:x".to_owned()), ("pic2".to_owned(), "data:y".to_owned())]);
        let h = r#"<img src="CID:Pic1@x"><img src='cid:pic2'><img src="cid:other"><img src=cid:pic1@xyz> cid:"#;
        let out = replace_cids(h, &data);
        assert_eq!(out, r#"<img src="data:x"><img src='data:y'><img src="cid:other"><img src=cid:pic1@xyz> cid:"#);
        assert_eq!(replace_cids("Ünïcode cid:PIC2)", &data), "Ünïcode data:y)");
    }

    #[test]
    fn bodies_of_attached_mails_count_in_the_walk() {
        use pst::write::{AttachmentContent, NewAttachment, NewMessage, Writer, WriterOptions};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested.pst");
        let mut w = Writer::create(&path, &WriterOptions::default()).unwrap();
        let top = w.ipm_subtree();
        let inbox = w.create_folder(top, "Inbox", "IPF.Note").unwrap();
        let inner = NewMessage { subject: "inner".into(), body: "x".repeat(1000), ..Default::default() };
        let att = NewAttachment { filename: "inner".into(), content: AttachmentContent::Message(Box::new(inner)), ..Default::default() };
        let id = w.add_message(inbox, NewMessage { subject: "outer".into(), body: "hi".into(), attachments: vec![att], ..Default::default() }).unwrap();
        w.finish().unwrap();
        let m = Pst::open(&path).unwrap().message(id).unwrap();
        let all = |_: &AttPart| true;
        let full = parts_of(&m, &mut Walk::new(&all)).unwrap();
        assert!(matches!(full.attachments[0].data, AttData::Mail(_)));
        let mut small = Walk::new(&all);
        small.max_bytes = 500;
        let cut = parts_of(&m, &mut small).unwrap();
        assert_eq!(cut.subject, "outer");
        assert!(matches!(cut.attachments[0].data, AttData::Nothing));
    }

    #[test]
    fn people_show_like_the_rest_of_the_app() {
        let p = |n: &str, a: &str| Person { name: n.into(), addr: a.into() }.shown();
        assert_eq!(p("Ann", "ann@x.org"), "Ann <ann@x.org>");
        assert_eq!(p("", "ann@x.org"), "ann@x.org");
        assert_eq!(p("Ann", ""), "Ann");
    }
}
