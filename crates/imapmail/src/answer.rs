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
}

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
    let quoted = format!(
        "<div><br></div><hr><div><b>From:</b> {}<br><b>Sent:</b> {}<br><b>To:</b> {}<br><b>Subject:</b> {}</div><div><br></div>{}",
        esc(&names(m.from())),
        esc(&sent),
        esc(&names(m.to())),
        esc(subject),
        original
    );
    let files = if how == Answer::Forward {
        m.attachments()
            .filter(|p| p.content_id().is_none() || p.attachment_name().is_some())
            .take(50)
            .map(|p| {
                let ct = p
                    .content_type()
                    .map(|c| match c.subtype() {
                        Some(s) => format!("{}/{s}", c.ctype()),
                        None => c.ctype().to_owned(),
                    })
                    .unwrap_or_else(|| "application/octet-stream".into());
                (
                    p.attachment_name().unwrap_or("attachment").to_owned(),
                    ct,
                    p.decoded().into_owned(),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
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
    })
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
}
