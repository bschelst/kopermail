// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mails to an .mbox file (mboxrd): a "From " line before every mail, line ends as LF,
//! and every line that starts with ">*From " gets one more '>' so a reader can undo it.
//! Only bytes in and bytes out, the export job feeds it one mail at a time.

use std::io::{self, Write};

/// a mail bigger then this is left out of an export
pub const MAX_MAIL_BYTES: u64 = 64 * 1024 * 1024;
/// only so much of the top is read for the From and Date headers
const HEAD_SCAN: usize = 64 * 1024;
/// the sender on the From line is cut at this
const MAX_SENDER: usize = 200;

/// The "From sender date" line (with its LF) for a mail. `fallback` is the time
/// (unix seconds) when the mail has no Date header we can read.
pub fn from_line(raw: &[u8], fallback: i64) -> String {
    let head = header_block(raw);
    let sender = header(&head, "return-path")
        .and_then(|v| address_of(&v))
        .or_else(|| header(&head, "from").and_then(|v| address_of(&v)))
        .unwrap_or_else(|| "MAILER-DAEMON".to_owned());
    let when = header(&head, "date")
        .and_then(|d| parse_date(&d))
        .or_else(|| chrono::DateTime::from_timestamp(fallback, 0))
        .unwrap_or_default();
    format!("From {sender} {}\n", when.format("%a %b %e %H:%M:%S %Y"))
}

/// One mail into the mbox: From line, the lines with CRLF made LF and the From
/// lines quoted, then an empty line.
pub fn write_message<W: Write>(w: &mut W, raw: &[u8], fallback: i64) -> io::Result<()> {
    w.write_all(from_line(raw, fallback).as_bytes())?;
    for line in lines(raw) {
        if is_from_quoted(line) {
            w.write_all(b">")?;
        }
        w.write_all(line)?;
        w.write_all(b"\n")?;
    }
    w.write_all(b"\n")
}

/// The lines of a mail without their line end, a last line without LF too.
fn lines(raw: &[u8]) -> impl Iterator<Item = &[u8]> {
    let body = raw.strip_suffix(b"\n").unwrap_or(raw);
    let empty = raw.is_empty();
    body.split(|b| *b == b'\n')
        .filter(move |_| !empty)
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
}

/// ">*From " at the start: such a line gets one more '>' in mboxrd.
fn is_from_quoted(line: &[u8]) -> bool {
    let rest = line.iter().position(|b| *b != b'>').map_or(&[][..], |i| &line[i..]);
    rest.starts_with(b"From ")
}

/// The header lines of a mail (up to the first empty line), folded lines joined.
fn header_block(raw: &[u8]) -> Vec<(String, String)> {
    let top = &raw[..raw.len().min(HEAD_SCAN)];
    let text = String::from_utf8_lossy(top);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    out
}

fn header(head: &[(String, String)], name: &str) -> Option<String> {
    head.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

/// The bare address of "Name <a@b>" or "a@b", only characters that are safe on the
/// From line (no spaces, no control characters).
fn address_of(value: &str) -> Option<String> {
    let inner = match (value.rfind('<'), value.rfind('>')) {
        (Some(a), Some(b)) if a < b => &value[a + 1..b],
        _ => value.split_whitespace().find(|w| w.contains('@')).unwrap_or(value),
    };
    let clean: String = inner
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '"')
        .take(MAX_SENDER)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

/// A Date header, a comment like "(CET)" at the end is left out.
fn parse_date(value: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let v = match value.find('(') {
        Some(i) => value[..i].trim(),
        None => value.trim(),
    };
    chrono::DateTime::parse_from_rfc2822(v)
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
}

/// The mails of an mboxrd file again, each with LF line ends and the From quoting
/// undone. For the tests and to check an export, not to import big files.
pub fn read_messages(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    let mut prev_empty = true;
    let body = data.strip_suffix(b"\n").unwrap_or(data);
    for line in body.split(|b| *b == b'\n') {
        if prev_empty && line.starts_with(b"From ") {
            if let Some(m) = cur.take() {
                out.push(drop_separator(m));
            }
            cur = Some(Vec::new());
            prev_empty = false;
            continue;
        }
        prev_empty = line.is_empty();
        let Some(m) = cur.as_mut() else { continue };
        let line = if line.starts_with(b">") && is_from_quoted(line) { &line[1..] } else { line };
        m.extend_from_slice(line);
        m.push(b'\n');
    }
    if let Some(m) = cur {
        out.push(drop_separator(m));
    }
    out
}

/// the empty line after a mail belongs to the mbox, not to the mail
fn drop_separator(mut m: Vec<u8>) -> Vec<u8> {
    if m.ends_with(b"\n") {
        m.pop();
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mbox_of(mails: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for m in mails {
            write_message(&mut out, m, 0).unwrap();
        }
        out
    }

    #[test]
    fn from_line_takes_sender_and_date() {
        let raw = b"From: Sam Example <sam@example.com>\r\nDate: Fri, 04 Dec 2026 10:11:12 +0100\r\n\r\nhi\r\n";
        assert_eq!(from_line(raw, 0), "From sam@example.com Fri Dec  4 09:11:12 2026\n");
    }

    #[test]
    fn from_line_prefers_return_path_and_skips_a_comment() {
        let raw = b"Return-Path: <bounce@list.example>\nFrom: a@b.example\nDate: Mon, 1 Jun 2026 08:00:00 +0000 (UTC)\n\nx\n";
        assert_eq!(from_line(raw, 0), "From bounce@list.example Mon Jun  1 08:00:00 2026\n");
    }

    #[test]
    fn from_line_without_headers_falls_back() {
        // 2026-12-04 00:00:00 utc
        assert_eq!(from_line(b"", 1_796_342_400), "From MAILER-DAEMON Fri Dec  4 00:00:00 2026\n");
        let odd = b"From: \"Evil\r\n Sender\" <a b@c>\nDate: garbage\n\n";
        let line = from_line(odd, 0);
        assert!(line.starts_with("From ab@c Thu Jan  1 00:00:00 1970"), "{line}");
        assert_eq!(line.matches('\n').count(), 1);
    }

    #[test]
    fn from_lines_in_the_body_are_quoted() {
        let raw = b"Subject: x\n\nFrom here on\n>From there\n>>From far\nFromage\n From not\n";
        let out = mbox_of(&[raw]);
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.contains("\n>From here on\n>>From there\n>>>From far\nFromage\n From not\n\n"));
        assert_eq!(read_messages(&out), vec![raw.to_vec()]);
    }

    #[test]
    fn crlf_becomes_lf_and_a_last_line_gets_its_end() {
        let out = mbox_of(&[b"Subject: a\r\n\r\nline one\r\nline two"]);
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(!text.contains('\r'));
        assert!(text.ends_with("\nline one\nline two\n\n"));
        assert_eq!(read_messages(&out), vec![b"Subject: a\n\nline one\nline two\n".to_vec()]);
    }

    #[test]
    fn an_empty_mail_still_is_one_mail() {
        let out = mbox_of(&[b"", b"Subject: b\n\nbody\n"]);
        let back = read_messages(&out);
        assert_eq!(back.len(), 2);
        assert!(back[0].is_empty());
        assert_eq!(back[1], b"Subject: b\n\nbody\n".to_vec());
    }

    #[test]
    fn binary_and_8bit_bytes_go_through_untouched() {
        let mut raw = b"Subject: bin\nContent-Transfer-Encoding: 8bit\n\n".to_vec();
        raw.extend_from_slice(&[0xC3, 0xA9, 0x00, 0xFF, 0xFE, b'\r', b'x', b'\n']);
        raw.extend_from_slice("caf\u{e9} na\u{ef}ve\n".as_bytes());
        let out = mbox_of(&[&raw, b"Subject: next\n\nok\n"]);
        let back = read_messages(&out);
        assert_eq!(back[0], raw);
        assert_eq!(back.len(), 2);
    }

    #[test]
    fn many_mails_read_back_in_order() {
        let a = b"From: a@x\nSubject: 1\n\nFrom the start\n\n\nend\n".to_vec();
        let b = b"From: b@x\nSubject: 2\n\n\n".to_vec();
        let c = b"From: c@x\nSubject: 3\n\n>From quoted already\n".to_vec();
        let out = mbox_of(&[&a, &b, &c]);
        assert_eq!(read_messages(&out), vec![a, b, c]);
    }
}
