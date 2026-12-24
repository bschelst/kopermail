// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An imap mail as the json the mail code reads (the outlook rest shape): the summary
//! for the list, the whole mail when it is opened.

use mail_parser::{AddressList, Message, MessageParser};
use serde_json::{Value, json};

/// what goes into the list from one mail, a header is enough for most of it
#[derive(Default)]
pub struct Flags {
    pub seen: bool,
    pub flagged: bool,
    pub draft: bool,
    /// \\Answered: I replied
    pub answered: bool,
    /// $Forwarded: I forwarded it
    pub forwarded: bool,
    /// the categories, from the keywords (see keywords.rs)
    pub categories: Vec<String>,
}

const MAX_PREVIEW: usize = 255;

fn people(list: Option<AddressList<'_>>) -> Vec<Value> {
    list.map(|a| {
        a.mailboxes()
            .take(500)
            .map(|m| {
                json!({"EmailAddress": {
                    "Name": m.name().unwrap_or_default(),
                    "Address": m.address().unwrap_or_default(),
                }})
            })
            .collect()
    })
    .unwrap_or_default()
}

fn iso(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// The thread a mail belongs to: the first id in References, else In-Reply-To, else
/// its own Message-ID. Mails of one conversation share that root.
fn conversation(m: &Message<'_>) -> String {
    m.references()
        .and_then(|l| l.first().map(str::to_owned))
        .or_else(|| m.in_reply_to().and_then(|l| l.first().map(str::to_owned)))
        .or_else(|| m.message_id().map(str::to_owned))
        .unwrap_or_default()
}

fn high_importance(m: &Message<'_>) -> bool {
    let raw = |name: &str| {
        m.headers()
            .get(name)
            .map(|h| {
                String::from_utf8_lossy(h.raw_value())
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default()
    };
    raw("Importance") == "high" || matches!(raw("X-Priority").chars().next(), Some('1' | '2'))
}

/// Has the mail a sign of bulk mail (list headers, Precedence, Auto-Submitted, a
/// no-reply sender)? Only the header is looked at, it is there with the list fetch.
fn bulk(m: &Message<'_>, from: &str) -> bool {
    let header = |name: &str| {
        m.headers()
            .get(name)
            .map(|h| String::from_utf8_lossy(h.raw_value()).chars().take(500).collect())
    };
    outlook_core::focus::bulk_signal(header, from).is_some()
}

/// The Date of a mime mail, unix seconds; None when it has none or it is not readable.
pub(crate) fn mail_date(raw: &[u8]) -> Option<i64> {
    MessageParser::default().parse_headers(raw)?.date().map(|d| d.to_timestamp()).filter(|t| *t > 0)
}

/// One row of the list. `raw` is the header (and maybe the start of the text),
/// `fallback_ts` when the server got it (0 not known).
pub fn summary(
    id: &str,
    folder_id: &str,
    raw: &[u8],
    flags: &Flags,
    fallback_ts: i64,
    size: Option<u32>,
) -> Value {
    let parsed = MessageParser::default().parse(raw);
    let Some(m) = parsed.as_ref() else {
        return json!({"Id": id, "ParentFolderId": folder_id, "ReceivedDateTime": iso(fallback_ts), "ArrivedAt": fallback_ts,
                      "IsRead": flags.seen, "Subject": "(could not be read)"});
    };
    let from = m.from().and_then(|f| f.first());
    let ts = m.date().map(|d| d.to_timestamp()).unwrap_or(fallback_ts);
    let preview: String = m
        .body_text(0)
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .chars()
        .take(MAX_PREVIEW)
        .collect();
    let has_files = m.content_type().is_some_and(|c| {
        c.ctype().eq_ignore_ascii_case("multipart")
            && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed"))
    });
    json!({
        "Id": id,
        "ParentFolderId": folder_id,
        "Subject": m.subject().unwrap_or_default(),
        "BodyPreview": preview,
        "ReceivedDateTime": iso(ts),
        "IsRead": flags.seen,
        "IsDraft": flags.draft,
        "Flag": {"FlagStatus": if flags.flagged { "flagged" } else { "notFlagged" }},
        "From": {"EmailAddress": {
            "Name": from.and_then(|f| f.name()).unwrap_or_default(),
            "Address": from.and_then(|f| f.address()).unwrap_or_default(),
        }},
        "HasAttachments": has_files,
        "ToRecipients": people(m.to()),
        // the outbox of the app looks for its own mark in here (Sent Items)
        "InternetMessageId": m.message_id().map(|i| format!("<{i}>")),
        // the size like the web api gives it (an extended property, as text)
        // the size and the last action like the web api gives them (extended
        // properties, as text): 102 replied, 104 forwarded
        "SingleValueExtendedProperties": [
            {"PropertyId": "Integer 0xe08", "Value": size.unwrap_or(0).to_string()},
            {"PropertyId": "Integer 0x1081", "Value": if flags.forwarded { "104" } else if flags.answered { "102" } else { "0" }},
        ],
        "ConversationId": conversation(m),
        "Importance": if high_importance(m) { "high" } else { "normal" },
        // Other for mails with bulk signs, the app makes known people Focused again
        "InferenceClassification": if bulk(m, from.and_then(|f| f.address()).unwrap_or_default()) { "other" } else { "focused" },
        "Categories": flags.categories,
        "SenderAuth": sender_auth(m),
        // the Date is from the sender, the rules need a time he can not choose
        "ArrivedAt": fallback_ts,
    })
}

/// The check of the own server (topmost Authentication-Results), for the local rules.
fn sender_auth(m: &Message<'_>) -> u8 {
    // the first one is from the own server, `get` gives the last
    m.headers()
        .all("Authentication-Results")
        .next()
        .map(|h| {
            let raw: String = String::from_utf8_lossy(h.raw_value()).chars().take(4000).collect();
            outlook_core::sender_auth::verdict(&raw).code()
        })
        .unwrap_or(outlook_core::sender_auth::UNKNOWN)
}

/// The whole mail for the reader: html when it has it, else the text.
pub fn full(id: &str, raw: &[u8]) -> Option<Value> {
    let m = MessageParser::default().parse(raw)?;
    // an encrypted PGP mail: its text says so, the app opens it with the key
    let encrypted = m.content_type().is_some_and(|c| {
        c.ctype().eq_ignore_ascii_case("multipart")
            && c.subtype()
                .is_some_and(|s| s.eq_ignore_ascii_case("encrypted"))
    });
    if encrypted {
        return Some(json!({
            "Id": id,
            "Body": {"ContentType": "text", "Content": "This is an OpenPGP/MIME encrypted message"},
            "From": people(m.from()).into_iter().next().unwrap_or(Value::Null),
            "ToRecipients": people(m.to()),
            "CcRecipients": people(m.cc()),
            "Subject": m.subject().unwrap_or_default(),
            "InternetMessageId": m.message_id().map(|i| format!("<{i}>")),
            "InternetMessageHeaders": thread_refs(&m),
        }));
    }
    let (kind, content) = match m.body_html(0) {
        Some(h) => ("html", h.into_owned()),
        None => (
            "text",
            m.body_text(0).map(|t| t.into_owned()).unwrap_or_default(),
        ),
    };
    Some(json!({
        "Id": id,
        "Body": {"ContentType": kind, "Content": content},
        "From": people(m.from()).into_iter().next().unwrap_or(Value::Null),
        "ToRecipients": people(m.to()),
        "CcRecipients": people(m.cc()),
        "BccRecipients": people(m.bcc()),
        "ReplyTo": people(m.reply_to()),
        "Subject": m.subject().unwrap_or_default(),
        "InternetMessageId": m.message_id().map(|i| format!("<{i}>")),
        "InternetMessageHeaders": thread_refs(&m),
    }))
}

/// "a3" for the third attachment: the id the app asks it back with.
fn attachment_id(i: usize) -> String {
    format!("a{i}")
}

fn part_json(i: usize, p: &mail_parser::MessagePart<'_>) -> Value {
    let ct = p
        .content_type()
        .map(|c| match c.subtype() {
            Some(sub) => format!("{}/{}", c.ctype(), sub),
            None => c.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".into());
    let name = p
        .attachment_name()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("attachment-{i}"));
    // a forwarded mail as a file (.eml) is fine here, it has bytes
    json!({
        "@odata.type": "#Microsoft.OutlookServices.FileAttachment",
        "Id": attachment_id(i),
        "Name": name,
        "ContentType": ct,
        "Size": p.decoded_len(),
        "IsInline": p.is_inline() && p.content_id().is_some(),
        "ContentId": p.content_id(),
    })
}

/// The attachments of a mail, like the web api lists them (no bytes).
pub fn attachment_list(raw: &[u8]) -> Value {
    let list: Vec<Value> = MessageParser::default()
        .parse(raw)
        .map(|m| {
            m.attachments()
                .enumerate()
                .take(500)
                .map(|(i, p)| part_json(i + 1, &p))
                .collect()
        })
        .unwrap_or_default();
    json!({ "value": list })
}

/// One attachment with its bytes (base64), None when the id is not in the mail.
pub fn attachment_one(raw: &[u8], aid: &str) -> Option<Value> {
    use base64::Engine as _;
    let n: usize = aid.strip_prefix('a')?.parse().ok()?;
    let m = MessageParser::default().parse(raw)?;
    let p = m.attachments().nth(n.checked_sub(1)?)?;
    let mut v = part_json(n, &p);
    v["ContentBytes"] = json!(base64::engine::general_purpose::STANDARD.encode(p.decoded()));
    Some(v)
}

/// What a draft from the server needs besides its fields: the thread headers, and its
/// files with their bytes (name, type, bytes, content id of a picture in the text).
pub type DraftFiles = Vec<(String, String, Vec<u8>, Option<String>)>;

/// In-Reply-To and References of a mail.
pub type Thread = (Option<String>, Option<String>);

pub fn draft_parts(raw: &[u8]) -> Option<(Thread, DraftFiles)> {
    let m = MessageParser::default().parse(raw)?;
    let irt = m
        .in_reply_to()
        .and_then(|l| l.first().map(|i| format!("<{i}>")));
    let refs = m
        .references()
        .map(|l| {
            l.iter()
                .map(|r| format!("<{r}>"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|r| !r.is_empty());
    let files = m
        .attachments()
        .take(100)
        .enumerate()
        .map(|(i, p)| {
            let v = part_json(i + 1, &p);
            let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
            let cid = p
                .content_id()
                .map(|c| c.trim_matches(['<', '>']).to_owned())
                .filter(|_| p.is_inline());
            (s("Name"), s("ContentType"), p.decoded().into_owned(), cid)
        })
        .collect();
    Some(((irt, refs), files))
}

/// headers the reader wants (unsubscribe, read receipt), the first one of each
const READER_HEADERS: [&str; 4] = [
    "List-Unsubscribe",
    "List-Unsubscribe-Post",
    "Disposition-Notification-To",
    "Return-Path",
];

/// References and the reader headers of a mail, the way the web api gives headers.
fn thread_refs(m: &mail_parser::Message) -> Value {
    let refs: Vec<String> = m
        .references()
        .map(|l| l.iter().map(|r| format!("<{r}>")).collect())
        .unwrap_or_default();
    let mut list = Vec::new();
    if !refs.is_empty() {
        list.push(json!({"Name": "References", "Value": refs.join(" ")}));
    }
    // a failed check blocks the pictures of a faked sender. Only that one: a server that
    // does not check adds no header, and then a "pass" on top is written by the sender
    let failed = (sender_auth(m) == outlook_core::sender_auth::FAILED)
        .then_some("Authentication-Results");
    for name in READER_HEADERS.into_iter().chain(failed) {
        if let Some(h) = m.headers().all(name).next() {
            // raw, folded lines and all: the mail code reads them itself
            let raw = String::from_utf8_lossy(h.raw_value());
            let value: String = raw.chars().take(4000).collect();
            list.push(json!({"Name": name, "Value": value.trim()}));
        }
    }
    Value::Array(list)
}

/// the most of a header block that is read, the rest is cut
pub(crate) const MAX_HEADER: usize = 256 * 1024;

/// The header part of a whole mail: everything before the first empty line, capped.
pub(crate) fn header_bytes(raw: &[u8]) -> &[u8] {
    let raw = &raw[..raw.len().min(MAX_HEADER)];
    let end = raw
        .windows(2)
        .position(|w| w == b"\n\n")
        .map(|i| i + 1)
        .into_iter()
        .chain(raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 2))
        .min()
        .unwrap_or(raw.len());
    &raw[..end]
}

/// The headers as the web api gives them: a list of Name and Value, folded lines
/// put back on one line. Lines without a colon are left out.
pub(crate) fn header_list(id: &str, head: &[u8]) -> Value {
    let text = String::from_utf8_lossy(header_bytes(head));
    let mut list: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = list.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && !name.is_empty()
            && !name.contains(char::is_whitespace)
        {
            list.push((name.to_owned(), value.trim().to_owned()));
        }
    }
    let list: Vec<Value> = list
        .into_iter()
        .take(500)
        .map(|(n, v)| json!({"Name": n, "Value": v}))
        .collect();
    json!({"Id": id, "InternetMessageHeaders": list})
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &[u8] = b"From: =?UTF-8?Q?Ann_Sm=C3=AEth?= <ann@example.com>\r\n\
To: Bob <bob@example.com>, carl@example.com\r\n\
Subject: Lunch?\r\n\
Date: Sat, 28 Nov 2026 12:00:00 +0000\r\n\
Message-ID: <a1@example.com>\r\n\
Importance: High\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Shall we go   to the\r\nnew place?\r\n";

    #[test]
    fn a_summary_reads_like_the_mail_code_wants() {
        let flags = Flags {
            seen: true,
            flagged: true,
            draft: false,
            answered: true,
            ..Flags::default()
        };
        let flags = Flags { categories: vec!["Red".into(), "To Do".into()], ..flags };
        let v = summary("m.1", "f.1", MAIL, &flags, 1_800_000_000, Some(1234));
        // the Date of the mail is shown, the time of the server goes along
        assert_eq!(v["ArrivedAt"], 1_800_000_000);
        assert_eq!(v["Categories"], json!(["Red", "To Do"]));
        let list = mail::parse_messages(&json!({"value": [v]}), "f.1").unwrap();
        let s = &list[0];
        assert_eq!(s.arrived, 1_800_000_000);
        assert_ne!(s.received, s.arrived);
        assert_eq!(s.subject, "Lunch?");
        assert_eq!(s.from, "Ann Smîth");
        assert_eq!(s.from_address, "ann@example.com");
        assert!(s.is_read && s.flagged && s.high_importance);
        assert_eq!(s.preview, "Shall we go to the new place?");
        assert_eq!(s.received, 1_795_867_200);
        assert_eq!(
            s.size, 1234,
            "the size comes through like the web api gives it"
        );
        assert_eq!(s.verb, 1, "answered shows as replied");
        assert!(s.focused, "a person writes: Focused");
    }

    #[test]
    fn bulk_mail_lands_in_other() {
        let flags = Flags::default();
        let list_mail = b"From: Shop <deals@shop.example>\r\nSubject: Sale\r\n\
List-Id: <deals.shop.example>\r\nContent-Type: text/plain\r\n\r\nBuy\r\n";
        let robot = b"From: Bank <donotreply@bank.example>\r\nSubject: Statement\r\n\
Content-Type: text/plain\r\n\r\nHi\r\n";
        let auto = b"From: Ann <ann@example.com>\r\nSubject: Away\r\n\
Auto-Submitted: auto-replied\r\nContent-Type: text/plain\r\n\r\nAway\r\n";
        for raw in [&list_mail[..], &robot[..], &auto[..]] {
            let v = summary("m.1", "f.1", raw, &flags, 0, None);
            assert_eq!(v["InferenceClassification"], "other");
            let list = mail::parse_messages(&json!({"value": [v]}), "f.1").unwrap();
            assert!(!list[0].focused);
        }
    }

    #[test]
    fn the_sender_check_goes_into_the_row() {
        let flags = Flags::default();
        let faked = b"Authentication-Results: mx.example; spf=fail dmarc=fail\r\n\
Authentication-Results: evil.example; dmarc=pass\r\n\
From: Bank <bank@bank.example>\r\nSubject: Pay\r\nContent-Type: text/plain\r\n\r\nHi\r\n";
        let v = summary("m.1", "f.1", faked, &flags, 0, None);
        let list = mail::parse_messages(&json!({"value": [v]}), "f.1").unwrap();
        assert_eq!(list[0].sender_auth, outlook_core::sender_auth::FAILED);
        let none = summary("m.2", "f.1", MAIL, &flags, 0, None);
        let list = mail::parse_messages(&json!({"value": [none]}), "f.1").unwrap();
        assert_eq!(list[0].sender_auth, outlook_core::sender_auth::UNKNOWN);
    }

    #[test]
    fn the_full_mail_has_text_and_people() {
        let v = full("m.1", MAIL).unwrap();
        let b = mail::parse_body(&v, "m.1");
        assert!(b.text.contains("new place"));
        assert_eq!(b.to.len(), 2);
        assert!(b.from.contains("ann@example.com"));
    }

    #[test]
    fn list_and_receipt_headers_go_along() {
        let raw = b"From: News <news@news.example>\r\nTo: bob@example.com\r\nSubject: Week 49\r\n\
Return-Path: <news@news.example>\r\n\
List-Unsubscribe: <mailto:leave@news.example>,\r\n <https://news.example/u?id=7>\r\n\
List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\
Disposition-Notification-To: news@news.example\r\n\
Content-Type: text/plain\r\n\r\nHi\r\n";
        let v = full("m.2", raw).unwrap();
        let h = v["InternetMessageHeaders"].as_array().unwrap();
        let get = |n: &str| h.iter().find(|x| x["Name"] == n).and_then(|x| x["Value"].as_str());
        assert!(get("List-Unsubscribe").unwrap().contains("https://news.example/u?id=7"));
        assert_eq!(get("List-Unsubscribe-Post"), Some("List-Unsubscribe=One-Click"));
        assert_eq!(get("Disposition-Notification-To"), Some("news@news.example"));
        assert_eq!(get("Return-Path"), Some("<news@news.example>"));
        // a plain mail has none of them
        let v = full("m.1", MAIL).unwrap();
        assert_eq!(v["InternetMessageHeaders"], json!([]));
    }

    #[test]
    fn garbage_still_gives_a_row() {
        let flags = Flags {
            seen: false,
            flagged: false,
            draft: false,
            ..Flags::default()
        };
        let v = summary("m.2", "f.1", b"", &flags, 5, None);
        assert_eq!(v["Id"], "m.2");
    }

    #[test]
    fn attachments_list_and_bytes() {
        let raw = b"From: a@x\r\nSubject: f\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"B\"\r\n\r\n--B\r\n\
Content-Type: text/plain\r\n\r\nhi\r\n--B\r\n\
Content-Type: application/pgp-signature; name=\"signature.asc\"\r\n\
Content-Disposition: attachment; filename=\"signature.asc\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--B--\r\n";
        let list = attachment_list(raw);
        let first = &list["value"][0];
        assert_eq!(first["Name"], "signature.asc");
        assert_eq!(first["ContentType"], "application/pgp-signature");
        assert_eq!(first["Size"], 5);
        let one = attachment_one(raw, "a1").unwrap();
        assert_eq!(one["ContentBytes"], "aGVsbG8=");
        assert!(attachment_one(raw, "a9").is_none());
        assert!(attachment_one(raw, "x").is_none());
        assert!(attachment_one(raw, "a0").is_none());
    }

    #[test]
    fn headers_come_as_a_list_with_folded_lines_joined() {
        let raw = b"Received: from a\r\n\tby b\r\nSubject: hi\r\nbad line\r\n\r\nBody: no";
        let v = header_list("m1", raw);
        let h = v["InternetMessageHeaders"].as_array().unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], json!({"Name": "Received", "Value": "from a by b"}));
        assert_eq!(h[1]["Name"], "Subject");
        assert_eq!(header_bytes(b"A: 1\n\nbody"), b"A: 1\n");
        assert_eq!(header_bytes(b"A: 1"), b"A: 1");
    }

    #[test]
    fn the_reader_hears_only_of_a_failed_sender_check() {
        let names = |auth: &str| {
            let raw = format!("{auth}From: a@example.com\r\nSubject: x\r\n\r\nhi\r\n");
            let m = MessageParser::default().parse(raw.as_bytes()).unwrap().into_owned();
            thread_refs(&m).to_string()
        };
        let bad = "Authentication-Results: mx.example; spf=fail dmarc=fail\r\n";
        let good = "Authentication-Results: mx.example; spf=pass dkim=pass dmarc=pass\r\n";
        assert!(names(bad).contains("dmarc=fail"));
        assert!(!names(good).contains("Authentication"));
        assert!(!names("").contains("Authentication"));
    }
}
