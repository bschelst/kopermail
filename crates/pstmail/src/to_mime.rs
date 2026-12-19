// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail of a .pst as a mime mail (.eml), for a copy into an account and for an attached
//! mail saved as a file. The headers it came with are kept when the file has them, the
//! body and attachments are always made new (all base64, so no line can break the mime).

use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine as _;

use crate::message::{AttData, MailParts, Person, Walk, parts_of};
use crate::read::open_store;

/// A mail of the file as mime, with the state the list showed for it.
pub struct MimeMail {
    pub bytes: Vec<u8>,
    pub read: bool,
    pub flagged: bool,
    /// unix seconds
    pub date: i64,
}

/// The mail at node `nid` as mime.
pub fn mail_as_mime(path: &Path, nid: u32) -> Result<MimeMail> {
    let store = open_store(path)?;
    let m = store.message(nid).context("this mail can not be read from the file")?;
    let all = |_: &crate::message::AttPart| true;
    let parts = parts_of(&m, &mut Walk::new(&all))?;
    Ok(MimeMail {
        bytes: build(&parts, 0),
        read: parts.flags & crate::props::MSGFLAG_READ != 0,
        flagged: parts.flagged,
        date: parts.date,
    })
}

/// The node of every mail in a folder, in the order of its table.
pub fn folder_mail_nids(path: &Path, folder: u32) -> Result<Vec<u32>> {
    let store = open_store(path)?;
    let table = store.contents_table(folder).context("this folder can not be read from the file")?;
    Ok(table.map(|t| t.rows().iter().map(pst::Row::id).collect()).unwrap_or_default())
}

/// No CR, LF or other control characters in a header value: a value from the file can
/// never start a header of its own.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_owned()
}

/// A header value, as an encoded word when it is not plain ascii.
fn word(s: &str) -> String {
    let s = clean(s);
    if s.is_ascii() { s } else { format!("=?UTF-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(s.as_bytes())) }
}

fn address(p: &Person) -> String {
    let addr = clean(&p.addr);
    let name = clean(&p.name);
    match (name.is_empty(), addr.is_empty()) {
        (_, true) if !name.is_empty() => format!("{} <>", quoted(&name)),
        (true, _) => format!("<{addr}>"),
        _ => format!("{} <{addr}>", quoted(&name)),
    }
}

fn quoted(name: &str) -> String {
    if name.is_ascii() { format!("\"{}\"", name.replace(['"', '\\'], "")) } else { word(name) }
}

fn list(l: &[Person]) -> String {
    l.iter().filter(|p| !p.addr.is_empty() || !p.name.is_empty()).map(address).collect::<Vec<_>>().join(",\r\n ")
}

/// The headers the mail came with, without its own mime ones (we make the body new).
fn kept_headers(raw: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in raw.lines() {
        if line.trim().is_empty() {
            break;
        }
        let continued = line.starts_with([' ', '\t']);
        if !continued {
            let name = line.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
            skipping = name.starts_with("content-") || name == "mime-version" || !line.contains(':');
        }
        if !skipping {
            out.push_str(line.trim_end_matches('\r'));
            out.push_str("\r\n");
        }
    }
    out
}

fn b64_lines(bytes: &[u8]) -> String {
    let enc = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut out = String::with_capacity(enc.len() + enc.len() / 76 * 2 + 2);
    for chunk in enc.as_bytes().chunks(76) {
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push_str("\r\n");
    }
    out
}

fn text_part(kind: &str, s: &str) -> String {
    format!("Content-Type: {kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}", b64_lines(s.as_bytes()))
}

fn file_name(name: &str) -> String {
    let n = clean(name).replace(['"', '\\', '/'], "_");
    if n.is_ascii() { format!("\"{n}\"") } else { format!("\"{}\"", word(&n)) }
}

fn mime_type(m: &str) -> String {
    let m = clean(m);
    let ok = m.split_once('/').is_some_and(|(a, b)| {
        let tok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c));
        tok(a) && tok(b)
    });
    if ok { m } else { "application/octet-stream".into() }
}

/// The whole mail as mime. `depth` makes the boundaries of attached mails differ.
pub(crate) fn build(p: &MailParts, depth: usize) -> Vec<u8> {
    let mut h = if p.headers.trim().is_empty() { String::new() } else { kept_headers(&p.headers) };
    if h.is_empty() {
        h.push_str(&format!("From: {}\r\n", address(&p.from)));
        for (name, l) in [("To", &p.to), ("Cc", &p.cc), ("Bcc", &p.bcc)] {
            if !l.is_empty() {
                h.push_str(&format!("{name}: {}\r\n", list(l)));
            }
        }
        h.push_str(&format!("Subject: {}\r\n", word(&p.subject)));
        if let Some(d) = chrono::DateTime::from_timestamp(p.date, 0) {
            h.push_str(&format!("Date: {}\r\n", d.to_rfc2822()));
        }
        for (name, v) in [("Message-ID", &p.message_id), ("In-Reply-To", &p.in_reply_to), ("References", &p.references)] {
            if !v.trim().is_empty() {
                h.push_str(&format!("{name}: {}\r\n", clean(v)));
            }
        }
        if p.high {
            h.push_str("Importance: high\r\nX-Priority: 1\r\n");
        }
    }
    h.push_str("MIME-Version: 1.0\r\n");
    let alt = format!("=_km_alt_{depth}_{:x}", p.date);
    let body = match &p.html {
        Some(html) => format!(
            "Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n--{alt}\r\n{}--{alt}\r\n{}--{alt}--\r\n",
            text_part("text/plain", &p.text),
            text_part("text/html", html)
        ),
        None => text_part("text/plain", &p.text),
    };
    let files: Vec<_> = p.attachments.iter().filter(|a| !matches!(a.data, AttData::Nothing)).collect();
    if files.is_empty() {
        h.push_str(&body);
        return h.into_bytes();
    }
    let mix = format!("=_km_mix_{depth}_{:x}", p.date);
    let mut out = h.into_bytes();
    out.extend_from_slice(format!("Content-Type: multipart/mixed; boundary=\"{mix}\"\r\n\r\n--{mix}\r\n{body}").as_bytes());
    for a in files {
        out.extend_from_slice(format!("--{mix}\r\n").as_bytes());
        attachment_part(&mut out, a, depth);
    }
    out.extend_from_slice(format!("--{mix}--\r\n").as_bytes());
    out
}

/// One attachment as a part of the mixed body.
fn attachment_part(out: &mut Vec<u8>, a: &crate::message::AttPart, depth: usize) {
    let how = if a.inline { "inline" } else { "attachment" };
    let cid = a.content_id.as_deref().map(|c| format!("Content-ID: <{}>\r\n", clean(c))).unwrap_or_default();
    let name = file_name(&a.name);
    match &a.data {
        AttData::Bytes(b) => {
            let kind = mime_type(&a.mime);
            out.extend_from_slice(
                format!(
                    "Content-Type: {kind}; name={name}\r\nContent-Disposition: {how}; filename={name}\r\n{cid}Content-Transfer-Encoding: base64\r\n\r\n"
                )
                .as_bytes(),
            );
            out.extend_from_slice(b64_lines(b).as_bytes());
        }
        AttData::Mail(inner) => {
            // message/rfc822 goes as it is, never base64 (RFC 2046 5.2.1): base64 in
            // base64 grows a third per level, 64 attached levels would be gigabytes
            out.extend_from_slice(
                format!("Content-Type: message/rfc822; name={name}\r\nContent-Disposition: {how}; filename={name}\r\n{cid}Content-Transfer-Encoding: 8bit\r\n\r\n").as_bytes(),
            );
            out.extend_from_slice(&build(inner, depth + 1));
            out.extend_from_slice(b"\r\n");
        }
        AttData::Nothing => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_values_can_not_add_headers() {
        assert_eq!(clean("a\r\nBcc: evil@x"), "a  Bcc: evil@x");
        assert_eq!(word("Héllo"), "=?UTF-8?B?SMOpbGxv?=");
        assert_eq!(mime_type("text/plain\r\nX: y"), "application/octet-stream");
        assert_eq!(mime_type("image/png"), "image/png");
    }

    #[test]
    fn kept_headers_lose_their_mime_lines() {
        let raw = "Received: from a\r\n\tby b\r\nContent-Type: multipart/mixed;\r\n boundary=x\r\nSubject: Hi\r\nMIME-Version: 1.0\r\n\r\nbody";
        assert_eq!(kept_headers(raw), "Received: from a\r\n\tby b\r\nSubject: Hi\r\n");
    }
}
