// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A new .pst made from the mime of mails: folders, people, bodies, attachments, read and
//! flag state, dates. Written in batches to `<file>.part`, renamed when all is in: a stop
//! or a crash halfway never leaves a half file under the real name.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use mail_parser::{AddressList, MessageParser};
use pst::PropertyValue;
use pst::write::{AttachmentContent, NewAttachment, NewMessage, NewRecipient, RecipientKind as RecipientType, Writer, WriterOptions};

use crate::MAX_VALUE;
use crate::props::*;

/// the internet headers kept with a mail at most
const MAX_HEADERS: usize = 256 * 1024;
/// one mime mail at most
pub const MAX_MAIL: usize = 512 * 1024 * 1024;

/// One mail to write and what the account says of it.
pub struct ExportMail {
    pub mime: Vec<u8>,
    pub read: bool,
    pub flagged: bool,
    pub draft: bool,
    /// unix seconds, used when the mail has no Date
    pub received: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportProgress {
    pub written: usize,
    /// mails that could not be read or written, the rest went on
    pub skipped: usize,
}

#[derive(Default)]
struct OwnedAtt {
    name: String,
    mime: String,
    cid: Option<String>,
    data: Vec<u8>,
}

#[derive(Default)]
struct Owned {
    subject: String,
    from_name: String,
    from_addr: String,
    recipients: Vec<(String, String, RecipientType)>,
    text: String,
    html: Option<String>,
    message_id: String,
    in_reply_to: String,
    references: String,
    time: i64,
    headers: String,
    flags: i32,
    flagged: bool,
    high: bool,
    attachments: Vec<OwnedAtt>,
}

fn people(l: Option<AddressList<'_>>, kind: RecipientType, out: &mut Vec<(String, String, RecipientType)>) {
    if let Some(l) = l {
        for m in l.mailboxes().take(1000) {
            out.push((m.name().unwrap_or_default().to_owned(), m.address().unwrap_or_default().to_owned(), kind));
        }
    }
}

/// the header block of a mime mail, as text
fn header_block(raw: &[u8]) -> String {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").or_else(|| raw.windows(2).position(|w| w == b"\n\n")).unwrap_or(raw.len());
    let block = raw.get(..end.min(MAX_HEADERS)).unwrap_or_default();
    let mut s = String::from_utf8_lossy(block).into_owned();
    s.push_str("\r\n");
    s
}

fn parse(mail: &ExportMail) -> Result<Owned> {
    if mail.mime.len() > MAX_MAIL {
        bail!("mail too big ({} bytes)", mail.mime.len());
    }
    let m = MessageParser::default().parse(&mail.mime).context("not a readable mail")?;
    let from = m.from().and_then(|f| f.first().map(|a| (a.name().unwrap_or_default().to_owned(), a.address().unwrap_or_default().to_owned())));
    let (from_name, from_addr) = from.unwrap_or_default();
    let mut recipients = Vec::new();
    people(m.to(), RecipientType::To, &mut recipients);
    people(m.cc(), RecipientType::Cc, &mut recipients);
    people(m.bcc(), RecipientType::Bcc, &mut recipients);
    let html = m.body_html(0).map(|h| h.into_owned()).filter(|h| !h.trim().is_empty());
    let mut text = m.body_text(0).map(|t| t.into_owned()).unwrap_or_default();
    if text.trim().is_empty()
        && let Some(h) = &html
    {
        text = mail::format::html_to_text(h);
    }
    let date = m.date().map(|d| d.to_timestamp()).filter(|t| *t > 0).unwrap_or(mail.received);
    let thread = |l: Option<mail_parser::TextList<'_>>| l.map(|l| l.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let mut flags = if mail.read { MSGFLAG_READ } else { 0 };
    if mail.draft {
        flags |= MSGFLAG_UNSENT;
    }
    let owned = Owned {
        subject: m.subject().unwrap_or_default().to_owned(),
        from_name,
        from_addr,
        recipients,
        text,
        html,
        message_id: m.message_id().map(|i| format!("<{i}>")).unwrap_or_default(),
        in_reply_to: thread(m.in_reply_to()),
        references: thread(m.references()),
        time: unix_to_filetime(date),
        headers: header_block(&mail.mime),
        flags,
        flagged: mail.flagged,
        high: is_high(&m),
        attachments: attachments_of(&m),
    };
    readable_back(&owned)?;
    Ok(owned)
}

fn attachments_of(m: &mail_parser::Message<'_>) -> Vec<OwnedAtt> {
    m.attachments()
        .take(500)
        .map(|p| {
            let mime = p
                .content_type()
                .map(|c| match c.subtype() {
                    Some(sub) => format!("{}/{}", c.ctype(), sub),
                    None => c.ctype().to_owned(),
                })
                .unwrap_or_else(|| "application/octet-stream".into());
            let name = p.attachment_name().map(str::to_owned).unwrap_or_else(|| if mime == "message/rfc822" { "mail.eml".into() } else { "attachment".into() });
            let cid = p.content_id().map(|c| c.trim_matches(['<', '>']).to_owned()).filter(|c| !c.is_empty());
            OwnedAtt { name, mime, cid, data: p.decoded().into_owned() }
        })
        .collect()
}

fn is_high(m: &mail_parser::Message<'_>) -> bool {
    m.headers().iter().any(|h| {
        let n = h.name().as_str().to_ascii_lowercase();
        let v = String::from_utf8_lossy(h.raw_value()).trim().to_ascii_lowercase();
        (n == "importance" && v == "high") || (n == "x-priority" && v.starts_with(['1', '2']))
    })
}

/// A mail we write must open again with our own reader: no value over the biggest one
/// it reads (MAX_VALUE), and all values of the mail together under what one read of
/// its properties may take (twice that). Text is stored as UTF-16: at most 2 bytes for
/// each UTF-8 byte, so 2 x the length is counted; the html is stored as its bytes.
fn readable_back(o: &Owned) -> Result<()> {
    fits(o, MAX_VALUE as usize)
}

fn fits(o: &Owned, max: usize) -> Result<()> {
    let text = 2 * o.text.len();
    let headers = 2 * o.headers.len();
    let html = o.html.as_ref().map_or(0, String::len);
    if [text, headers, html].iter().any(|n| *n > max) {
        bail!("mail text too big to read back ({text} / {html} / {headers} bytes)");
    }
    let small = 2 * (o.subject.len() + o.from_name.len() + o.from_addr.len() + o.message_id.len() + o.in_reply_to.len() + o.references.len());
    if text + headers + html + small > 2 * max {
        bail!("mail text together too big to read back");
    }
    if let Some(a) = o.attachments.iter().find(|a| a.data.len() > max) {
        bail!("attachment {} too big to read back ({} bytes)", a.name, a.data.len());
    }
    Ok(())
}

/// A .pst being written.
pub struct PstWriter {
    target: PathBuf,
    part: PathBuf,
    /// None once finished or dropped
    writer: Option<Writer>,
    /// node of the folder mails go in, 0 when none was given yet
    folder: u32,
    done: ExportProgress,
    finished: bool,
}

/// No empty names, no names over 255 characters: the writer refuses those.
fn folder_path(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .map(|n| {
            let n: String = n.chars().filter(|c| !c.is_control()).take(255).collect();
            if n.trim().is_empty() { "(no name)".to_owned() } else { n }
        })
        .collect();
    if out.is_empty() {
        out.push("Inbox".into());
    }
    out
}

impl PstWriter {
    /// A new file for `target`, its store named `name`. An old `.part` of a run before is
    /// thrown away, the target itself only gets replaced at `finish`. The new file is made
    /// with create_new (only the owner may read it on unix), so nothing can be put in
    /// its place between the remove and the create.
    pub fn create(target: &Path, name: &str) -> Result<Self> {
        let mut part = target.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        match std::fs::remove_file(&part) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("cannot remove {}", part.display()));
            }
            _ => {}
        }
        let name: String = name.chars().filter(|c| !c.is_control()).take(255).collect();
        let options = WriterOptions { display_name: name, ..Default::default() };
        let writer = Writer::create(&part, &options).context("cannot make the new data file")?;
        Ok(Self { target: target.to_owned(), part, writer: Some(writer), folder: 0, done: ExportProgress::default(), finished: false })
    }

    pub fn progress(&self) -> ExportProgress {
        self.done
    }

    fn writer(&mut self) -> Result<&mut Writer> {
        self.writer.as_mut().context("the data file is closed")
    }

    /// The folder (names from the top) made, also when it gets no mails.
    pub fn folder(&mut self, names: &[String]) -> Result<()> {
        let names = folder_path(names);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        self.folder = self.writer()?.folder_path(&refs, "IPF.Note").context("cannot make a folder in the data file")?;
        Ok(())
    }

    /// One mail into the folder last given. A mail that can not be read or put in the
    /// file is counted as skipped, it does not stop the export. A write that fails (disk
    /// full, file gone) does stop it: Err.
    pub fn add(&mut self, mail: &ExportMail) -> Result<()> {
        if self.folder == 0 {
            self.folder(&[])?;
        }
        let folder = self.folder;
        let owned = match parse(mail) {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("pst export: a mail left out: {e:#}");
                self.done.skipped += 1;
                return Ok(());
            }
        };
        match self.writer()?.add_message(folder, new_message(owned)) {
            Ok(_) => self.done.written += 1,
            Err(pst::Error::Io(e)) => return Err(e).context("cannot write the data file"),
            Err(e) => {
                tracing::warn!("pst export: a mail left out: {e:#}");
                self.done.skipped += 1;
            }
        }
        Ok(())
    }

    /// Everything written: the file goes to its real name.
    pub fn finish(mut self) -> Result<ExportProgress> {
        let writer = self.writer.take().context("the data file is closed")?;
        writer.finish().context("cannot finish the data file")?;
        std::fs::rename(&self.part, &self.target).with_context(|| format!("cannot write {}", self.target.display()))?;
        self.finished = true;
        sync_dir(&self.target);
        Ok(self.done)
    }
}

/// After the rename the directory holds the new name; on unix that has to be synced
/// too, else a crash can loose the rename. A failure here is only logged, the file is there.
fn sync_dir(target: &Path) {
    #[cfg(unix)]
    {
        let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if let Err(e) = std::fs::File::open(dir).and_then(|d| d.sync_all()) {
            tracing::warn!("pst export: directory not synced: {e}");
        }
    }
    #[cfg(not(unix))]
    let _ = target;
}

impl Drop for PstWriter {
    fn drop(&mut self) {
        // stopped or failed: no half file left behind. The writer goes first, its file
        // has to be closed before windows lets it be removed
        drop(self.writer.take());
        if !self.finished {
            let _ = std::fs::remove_file(&self.part);
        }
    }
}

fn new_message(o: Owned) -> NewMessage {
    let mut properties = Vec::new();
    if o.flagged {
        properties.push((FLAG_STATUS, PropertyValue::Integer32(FLAGGED)));
    }
    if o.high {
        properties.push((IMPORTANCE, PropertyValue::Integer32(2)));
    }
    for (id, v) in [(TRANSPORT_HEADERS, &o.headers), (IN_REPLY_TO, &o.in_reply_to), (REFERENCES, &o.references)] {
        if !v.trim().is_empty() {
            properties.push((id, PropertyValue::String(v.clone())));
        }
    }
    NewMessage {
        class: "IPM.Note".into(),
        subject: o.subject,
        sender_name: o.from_name,
        sender_email: o.from_addr,
        body: o.text,
        html: o.html,
        message_id: o.message_id,
        delivery_time: o.time,
        flags: o.flags,
        recipients: o.recipients.into_iter().map(|(name, email, kind)| NewRecipient { name, email, kind, ..Default::default() }).collect(),
        attachments: o
            .attachments
            .into_iter()
            .map(|a| NewAttachment { filename: a.name, mime_type: a.mime, content_id: a.cid, content: AttachmentContent::Bytes(a.data), ..Default::default() })
            .collect(),
        properties,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mails_too_big_to_read_back_are_refused() {
        let att = |n: usize| OwnedAtt { name: "a".into(), data: vec![0; n], ..Default::default() };
        let ok = Owned { text: "x".repeat(40), attachments: vec![att(100)], ..Default::default() };
        assert!(fits(&ok, 100).is_ok());
        let big = Owned { attachments: vec![att(10), att(101)], ..Default::default() };
        assert!(fits(&big, 100).is_err());
        // text counts double: it is stored as UTF-16
        let wide = Owned { text: "x".repeat(51), ..Default::default() };
        assert!(fits(&wide, 100).is_err());
        let headers = Owned { headers: "h".repeat(51), ..Default::default() };
        assert!(fits(&headers, 100).is_err());
        // each one fits, together they are over what one read takes
        let together = Owned { text: "x".repeat(50), headers: "h".repeat(50), html: Some("y".repeat(100)), ..Default::default() };
        assert!(fits(&together, 100).is_err());
    }

    #[test]
    fn a_bad_mail_is_skipped_and_an_old_part_goes() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.pst");
        std::fs::write(dir.path().join("out.pst.part"), b"left from a crash").unwrap();
        let mut w = PstWriter::create(&target, "x").unwrap();
        let mail = ExportMail { mime: b"Subject: hi\r\n\r\nbody".to_vec(), read: true, flagged: false, draft: false, received: 0 };
        w.add(&mail).unwrap();
        // a mail that is no mail is skipped and the export goes on
        w.add(&ExportMail { mime: vec![0xFF; 3 * 1024], ..mail_like(&mail) }).unwrap();
        assert_eq!(w.progress().written + w.progress().skipped, 2);
        let done = w.finish().unwrap();
        assert!(done.written >= 1);
        assert!(target.exists());
    }

    fn mail_like(m: &ExportMail) -> ExportMail {
        ExportMail { mime: m.mime.clone(), read: m.read, flagged: m.flagged, draft: m.draft, received: m.received }
    }
}
