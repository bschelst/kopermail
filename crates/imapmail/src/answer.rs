// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A reply or forward made from the original mail, like outlook does it: RE:/FW: in
//! front of the subject, the right people in To and Cc, and the original quoted under
//! a short From/Sent/To/Subject block.

use mail_parser::MessageParser;
use serde_json::{Value, json};

use crate::route::Answer;

/// what a draft for an answer starts with
pub struct Start {
    pub fields: Value,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    /// files of the original, for a forward: (name, content type, bytes)
    pub files: Vec<(String, String, Vec<u8>)>,
    /// files of the original over MAX_FILES, they do not go along: named in the text
    pub left: Vec<String>,
}

/// at most this many files of the original go along with a forward
const MAX_FILES: usize = 50;

fn esc(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn person(name: Option<&str>, addr: Option<&str>) -> Option<Value> {
    let addr = addr?.trim();
    if !addr.contains('@') {
        return None;
    }
    Some(json!({"EmailAddress": {"Name": name.unwrap_or_default(), "Address": addr}}))
}

fn with_prefix(subject: &str, prefix: &str) -> String {
    let lower = subject.trim_start().to_ascii_lowercase();
    let has = match prefix {
        "FW: " => lower.starts_with("fw:") || lower.starts_with("fwd:"),
        _ => lower.starts_with("re:"),
    };
    if has {
        subject.to_owned()
    } else {
        format!("{prefix}{subject}")
    }
}

/// The name of a part of the original, a part without one gets "part-2.png" and so on.
/// A attached mail gets .eml, so it opens in a mail program
fn part_name(name: Option<&str>, content_type: &str, n: usize) -> String {
    let mime = content_type.to_ascii_lowercase();
    let rfc822 = mime == "message/rfc822";
    match name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if rfc822 && !s.to_ascii_lowercase().ends_with(".eml") => format!("{s}.eml"),
        Some(s) => s.to_owned(),
        None if rfc822 => format!("attached mail {n}.eml"),
        None => {
            let ext = match mime.as_str() {
                "image/png" => "png",
                "image/jpeg" | "image/jpg" => "jpg",
                "image/gif" => "gif",
                "image/webp" => "webp",
                "image/bmp" => "bmp",
                "application/pdf" => "pdf",
                "text/plain" => "txt",
                "text/calendar" => "ics",
                _ => "bin",
            };
            format!("part-{n}.{ext}")
        }
    }
}

pub fn start(raw: &[u8], how: Answer, me: &str) -> Option<Start> {
    let m = MessageParser::default().parse(raw)?;
    let me = me.to_ascii_lowercase();
    let list = |a: Option<mail_parser::AddressList<'_>>| -> Vec<Value> {
        a.map(|l| {
            l.mailboxes()
                .filter(|x| x.address().is_some_and(|ad| ad.to_ascii_lowercase() != me))
                .filter_map(|x| person(x.name(), x.address()))
                .collect()
        })
        .unwrap_or_default()
    };
    let reply_to = list(m.reply_to());
    let from = list(m.from());
    let (to, cc) = match how {
        Answer::Forward => (Vec::new(), Vec::new()),
        Answer::Reply => (
            if reply_to.is_empty() { from } else { reply_to },
            Vec::new(),
        ),
        Answer::ReplyAll => {
            let mut to = if reply_to.is_empty() { from } else { reply_to };
            to.extend(list(m.to()));
            (to, list(m.cc()))
        }
    };
    let subject = m.subject().unwrap_or_default();
    let prefix = if how == Answer::Forward {
        "FW: "
    } else {
        "RE: "
    };
    let names = |a: Option<mail_parser::AddressList<'_>>| {
        a.map(|l| {
            l.mailboxes()
                .map(|x| x.name().or(x.address()).unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default()
    };
    let sent = m.date().map(|d| d.to_rfc822()).unwrap_or_default();
    let original = match m.body_html(0) {
        Some(h) => h.into_owned(),
        None => format!(
            "<div style=\"white-space: pre-wrap\">{}</div>",
            esc(&m.body_text(0).unwrap_or_default())
        ),
    };
    let (files, left) = if how == Answer::Forward { forward_files(&m) } else { (Vec::new(), Vec::new()) };
    let quoted = format!(
        "{}<div><br></div><hr><div><b>From:</b> {}<br><b>Sent:</b> {}<br><b>To:</b> {}<br><b>Subject:</b> {}</div><div><br></div>{}",
        left_note(&left),
        esc(&names(m.from())),
        esc(&sent),
        esc(&names(m.to())),
        esc(subject),
        original
    );
    let refs = m
        .references()
        .map(|l| l.iter().collect::<Vec<_>>().join(" "));
    Some(Start {
        fields: json!({
            "Subject": with_prefix(subject, prefix),
            "ToRecipients": to,
            "CcRecipients": cc,
            "Body": {"ContentType": "HTML", "Content": quoted},
        }),
        in_reply_to: m.message_id().map(|id| format!("<{id}>")),
        references: refs,
        files,
        left,
    })
}

type Files = Vec<(String, String, Vec<u8>)>;

/// Every part of the original goes along, also a picture of the text without a name:
/// before those were left off and the forward missed them without a word. Pictures of
/// the text sit in the body lists of the parser, not in its attachments. Over
/// MAX_FILES they are named as left out, never dropped without a word
fn forward_files(m: &mail_parser::Message<'_>) -> (Files, Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    let parts: Vec<_> = m
        .attachments()
        .chain(m.html_body().filter(|p| !p.is_text() && !p.is_multipart()))
        .chain(m.text_body().filter(|p| !p.is_text() && !p.is_multipart()))
        .filter(|p| seen.insert(p.id()))
        .collect();
    let mut files = Vec::new();
    let mut left = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let ct = p
            .content_type()
            .map(|c| match c.subtype() {
                Some(s) => format!("{}/{s}", c.ctype()),
                None => c.ctype().to_owned(),
            })
            .unwrap_or_else(|| "application/octet-stream".into());
        let name = part_name(p.attachment_name(), &ct, i + 1);
        if i < MAX_FILES {
            files.push((name, ct, p.decoded().into_owned()));
        } else {
            left.push(name);
        }
    }
    if !left.is_empty() {
        tracing::warn!("imap forward: {} file(s) over {MAX_FILES} not taken: {}", left.len(), left.join(", "));
    }
    (files, left)
}

/// A line above the quote with the files that did not go along, so the writer sees it
fn left_note(left: &[String]) -> String {
    if left.is_empty() {
        return String::new();
    }
    format!(
        "<div><b>Not forwarded ({} files at most):</b> {}</div>",
        MAX_FILES,
        esc(&left.join(", "))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &[u8] = b"From: Ann <ann@example.com>\r\n\
To: me@example.com, Bob <bob@example.com>\r\n\
Cc: carl@example.com\r\n\
Subject: Lunch\r\n\
Message-ID: <a1@example.com>\r\n\
Date: Sat, 28 Nov 2026 12:00:00 +0000\r\n\
\r\n\
Shall we <go>?\r\n";

    #[test]
    fn reply_all_without_me() {
        let s = start(MAIL, Answer::ReplyAll, "Me@Example.com").unwrap();
        let to: Vec<&str> = s.fields["ToRecipients"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["EmailAddress"]["Address"].as_str().unwrap())
            .collect();
        assert_eq!(to, ["ann@example.com", "bob@example.com"]);
        assert_eq!(
            s.fields["CcRecipients"][0]["EmailAddress"]["Address"],
            "carl@example.com"
        );
        assert_eq!(s.fields["Subject"], "RE: Lunch");
        assert_eq!(s.in_reply_to.as_deref(), Some("<a1@example.com>"));
        // the original text is escaped, no html of its own sneaks in
        assert!(
            s.fields["Body"]["Content"]
                .as_str()
                .unwrap()
                .contains("Shall we &lt;go&gt;?")
        );
    }

    #[test]
    fn forward_has_no_people_and_fw() {
        let s = start(MAIL, Answer::Forward, "me@example.com").unwrap();
        assert_eq!(s.fields["Subject"], "FW: Lunch");
        assert!(s.fields["ToRecipients"].as_array().unwrap().is_empty());
        assert_eq!(with_prefix("Re: x", "RE: "), "Re: x");
    }

    #[test]
    fn a_forward_takes_a_picture_without_a_name_too() {
        let raw = b"From: Ann <ann@example.com>\r\n\
To: me@example.com\r\n\
Subject: Pics\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b1\"\r\n\
\r\n\
--b1\r\n\
Content-Type: text/html\r\n\
\r\n\
<p>look <img src=\"cid:p1\"></p>\r\n\
--b1\r\n\
Content-Type: image/png\r\n\
Content-ID: <p1>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
iVBORw==\r\n\
--b1\r\n\
Content-Type: application/pdf; name=\"plan.pdf\"\r\n\
Content-Disposition: attachment; filename=\"plan.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERg==\r\n\
--b1--\r\n";
        let s = start(raw, Answer::Forward, "me@example.com").unwrap();
        let names: Vec<&str> = s.files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"plan.pdf"));
        assert!(names.iter().any(|n| n.starts_with("part-") && n.ends_with(".png")), "{names:?}");
    }

    #[test]
    fn files_over_the_limit_are_named_not_dropped() {
        let mut raw = String::from(
            "From: a@example.com\r\nSubject: many\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n",
        );
        for i in 0..52 {
            raw.push_str(&format!(
                "--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"f{i}.pdf\"\r\n\r\nx\r\n"
            ));
        }
        raw.push_str("--b--\r\n");
        let s = start(raw.as_bytes(), Answer::Forward, "me@example.com").unwrap();
        assert_eq!(s.files.len(), MAX_FILES);
        assert_eq!(s.left, ["f50.pdf", "f51.pdf"]);
        let body = s.fields["Body"]["Content"].as_str().unwrap();
        assert!(body.contains("Not forwarded") && body.contains("f51.pdf"), "{body}");
    }

    #[test]
    fn a_part_without_name_gets_one() {
        assert_eq!(part_name(None, "image/png", 2), "part-2.png");
        assert_eq!(part_name(Some("  "), "application/x-what", 3), "part-3.bin");
        assert_eq!(part_name(None, "message/rfc822", 1), "attached mail 1.eml");
        assert_eq!(part_name(Some("attachment-2"), "message/rfc822", 1), "attachment-2.eml");
        assert_eq!(part_name(Some("a.pdf"), "application/pdf", 1), "a.pdf");
    }
}
