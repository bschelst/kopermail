// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A new .pst made from the mime of mails: folders, people, bodies, attachments, read and
//! flag state, dates. Written in batches to `<file>.part`, renamed when all is in: a stop
//! or a crash halfway never leaves a half file under the real name.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use mail_parser::{AddressList, MessageParser};
use pst::write::{self, BatchMessage, NewAttachment, NewMessage, NewProperty, NewRecipient, NewValue, RecipientType};

use crate::props::*;

/// mails written in one go, and their bytes
const BATCH_MAILS: usize = 64;
const BATCH_BYTES: usize = 32 * 1024 * 1024;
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

struct OwnedAtt {
    name: String,
    mime: String,
    cid: Option<String>,
    data: Vec<u8>,
}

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

impl Owned {
    fn bytes(&self) -> usize {
        self.text.len() + self.html.as_ref().map_or(0, String::len) + self.attachments.iter().map(|a| a.data.len()).sum::<usize>()
    }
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
    let attachments = m
        .attachments()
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
        .collect();
    let date = m.date().map(|d| d.to_timestamp()).filter(|t| *t > 0).unwrap_or(mail.received);
    let high = m.headers().iter().any(|h| {
        let n = h.name().as_str().to_ascii_lowercase();
        let v = String::from_utf8_lossy(h.raw_value()).trim().to_ascii_lowercase();
        (n == "importance" && v == "high") || (n == "x-priority" && v.starts_with(['1', '2']))
    });
    let thread = |l: Option<mail_parser::TextList<'_>>| l.map(|l| l.iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let mut flags = if mail.read { MSGFLAG_READ } else { 0 };
    if mail.draft {
        flags |= MSGFLAG_UNSENT;
    }
    Ok(Owned {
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
        high,
        attachments,
    })
}

/// A .pst being written.
pub struct PstWriter {
    target: PathBuf,
    part: PathBuf,
    folder: Vec<String>,
    pending: Vec<Owned>,
    pending_bytes: usize,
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
    /// thrown away, the target itself only gets replaced at `finish`.
    pub fn create(target: &Path, name: &str) -> Result<Self> {
        let mut part = target.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        if part.exists() {
            std::fs::remove_file(&part).with_context(|| format!("cannot remove {}", part.display()))?;
        }
        write::create_empty(&part, pst::Format::Unicode).context("cannot make the new data file")?;
        let name: String = name.chars().filter(|c| !c.is_control()).take(255).collect();
        if !name.trim().is_empty() {
            write::set_store_display_name(&part, &name)?;
        }
        Ok(Self { target: target.to_owned(), part, folder: Vec::new(), pending: Vec::new(), pending_bytes: 0, done: ExportProgress::default(), finished: false })
    }

    pub fn progress(&self) -> ExportProgress {
        ExportProgress { written: self.done.written + self.pending.len(), skipped: self.done.skipped }
    }

    /// The folder (names from the top) made, also when it gets no mails.
    pub fn folder(&mut self, names: &[String]) -> Result<()> {
        self.flush()?;
        let names = folder_path(names);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        write::create_folder(&self.part, &refs, "IPF.Note").context("cannot make a folder in the data file")?;
        self.folder = names;
        Ok(())
    }

    /// One mail into the folder last given. A mail that can not be read is counted as
    /// skipped, it does not stop the export.
    pub fn add(&mut self, mail: &ExportMail) -> Result<()> {
        match parse(mail) {
            Ok(o) => {
                self.pending_bytes += o.bytes();
                self.pending.push(o);
            }
            Err(e) => {
                tracing::warn!("pst export: a mail left out: {e:#}");
                self.done.skipped += 1;
            }
        }
        if self.pending.len() >= BATCH_MAILS || self.pending_bytes >= BATCH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let batch = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        let refs: Vec<&str> = self.folder.iter().map(String::as_str).collect();
        let refs = if refs.is_empty() { vec!["Inbox"] } else { refs };
        if write_batch(&self.part, &refs, &batch).is_ok() {
            self.done.written += batch.len();
            return Ok(());
        }
        // one bad mail should not cost the others: one by one then
        for o in &batch {
            match write_batch(&self.part, &refs, std::slice::from_ref(o)) {
                Ok(()) => self.done.written += 1,
                Err(e) => {
                    tracing::warn!("pst export: a mail could not be written: {e:#}");
                    self.done.skipped += 1;
                }
            }
        }
        Ok(())
    }

    /// Everything written: the file goes to its real name.
    pub fn finish(mut self) -> Result<ExportProgress> {
        self.flush()?;
        std::fs::rename(&self.part, &self.target).with_context(|| format!("cannot write {}", self.target.display()))?;
        self.finished = true;
        Ok(self.done)
    }
}

impl Drop for PstWriter {
    fn drop(&mut self) {
        // stopped or failed: no half file left behind
        if !self.finished {
            let _ = std::fs::remove_file(&self.part);
        }
    }
}

fn write_batch(path: &Path, folder: &[&str], batch: &[Owned]) -> Result<()> {
    let recipients: Vec<Vec<NewRecipient<'_>>> = batch
        .iter()
        .map(|o| o.recipients.iter().map(|(name, email, kind)| NewRecipient { name, email, recipient_type: *kind, ..Default::default() }).collect())
        .collect();
    let props: Vec<Vec<NewProperty<'_>>> = batch
        .iter()
        .map(|o| {
            let mut p = vec![NewProperty::tagged(MESSAGE_FLAGS, NewValue::Integer32(o.flags))];
            if o.flagged {
                p.push(NewProperty::tagged(FLAG_STATUS, NewValue::Integer32(FLAGGED)));
            }
            if o.high {
                p.push(NewProperty::tagged(IMPORTANCE, NewValue::Integer32(2)));
            }
            for (id, v) in [(TRANSPORT_HEADERS, &o.headers), (IN_REPLY_TO, &o.in_reply_to), (REFERENCES, &o.references)] {
                if !v.trim().is_empty() {
                    p.push(NewProperty::tagged(id, NewValue::Unicode(v)));
                }
            }
            p
        })
        .collect();
    let atts: Vec<Vec<NewAttachment<'_>>> = batch
        .iter()
        .map(|o| {
            o.attachments
                .iter()
                .map(|a| NewAttachment { filename: &a.name, mime_type: &a.mime, content_id: a.cid.as_deref(), data: &a.data, ..Default::default() })
                .collect()
        })
        .collect();
    let messages: Vec<BatchMessage<'_>> = batch
        .iter()
        .zip(&recipients)
        .zip(&props)
        .zip(&atts)
        .map(|(((o, r), p), a)| BatchMessage {
            message: NewMessage {
                subject: &o.subject,
                sender_name: &o.from_name,
                sender_email: &o.from_addr,
                recipients: r,
                body: &o.text,
                html_body: o.html.as_deref(),
                message_id: &o.message_id,
                delivery_time: o.time,
                message_class: "IPM.Note",
                properties: p,
            },
            attachments: a,
        })
        .collect();
    write::append(path, folder, &messages)?;
    Ok(())
}
