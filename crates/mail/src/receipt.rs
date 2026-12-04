// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Read receipts (RFC 8098): does a mail ask one, may it go, and the receipt itself as a
//! multipart/report with a message/disposition-notification part.

use crate::mime_out::{
    base64_lines, clean_line, encode_word, mailbox, message_id, token, valid_address,
};

const MAX_SUBJECT: usize = 300;
const MAX_ID: usize = 1000;

/// A mail that asks for a read receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptAsk {
    /// where the receipt goes
    pub to: String,
    /// the address is the one the mail came from (Return-Path, else From). Otherwise
    /// the receipt could go to someone else then the sender: then only ask.
    pub matches_sender: bool,
}

/// The first address of a header value: inside <> when there, else the bare text.
pub fn first_address(value: &str) -> Option<String> {
    let v = value.trim();
    let raw = match v.split_once('<') {
        Some((_, rest)) => rest.split_once('>')?.0,
        None => v.split(',').next()?,
    };
    let a = raw.trim().to_ascii_lowercase();
    valid_address(&a).then_some(a)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Does the mail ask a receipt. `flag` is IsReadReceiptRequested of the server, for
/// mail that came without its headers (inside one organisation).
pub fn receipt_request(headers: &[(String, String)], from: &str, flag: bool) -> Option<ReceiptAsk> {
    let from = from.trim().to_ascii_lowercase();
    let (to, several) = match header(headers, "Disposition-Notification-To") {
        Some(v) => (first_address(v)?, v.matches('@').count() > 1),
        None if flag && valid_address(&from) => (from.clone(), false),
        None => return None,
    };
    let sender = match header(headers, "Return-Path") {
        Some(rp) => first_address(rp),
        None => Some(from),
    };
    Some(ReceiptAsk {
        matches_sender: !several && sender.as_deref() == Some(to.as_str()),
        to,
    })
}

/// What the setting says to do with a receipt request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Ask,
    Never,
    Always,
}

/// Where the mail is and what is known of it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Situation {
    pub in_junk: bool,
    /// the sender check of the server failed
    pub sender_failed: bool,
    /// the sender check passed: only then a receipt goes by itself (most imap servers
    /// write no check, then the user is asked)
    pub sender_passed: bool,
    /// a mail of the user self (in Sent for example)
    pub from_me: bool,
    /// the user answered this one before (sent or not)
    pub answered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Ask,
    Send,
}

/// May a receipt go, and does the user have to say so.
pub fn decide(policy: Policy, ask: &ReceiptAsk, s: Situation) -> Step {
    // a receipt from junk or a faked sender tells the spammer the address is read
    if s.in_junk || s.sender_failed || s.from_me || s.answered {
        return Step::Nothing;
    }
    match policy {
        Policy::Never => Step::Nothing,
        _ if !ask.matches_sender => Step::Ask,
        Policy::Always if s.sender_passed => Step::Send,
        Policy::Always => Step::Ask,
        Policy::Ask => Step::Ask,
    }
}

/// What goes in a receipt.
pub struct Mdn<'a> {
    pub my_name: &'a str,
    pub my_address: &'a str,
    pub to: &'a str,
    /// subject of the mail that was read
    pub subject: &'a str,
    /// its Message-ID, with the <>
    pub original_id: Option<&'a str>,
    /// sent by the setting, not by a click
    pub automatic: bool,
    pub app: &'a str,
}

/// The receipt as a whole mime mail (RFC 8098).
pub fn build_mdn(m: &Mdn<'_>) -> anyhow::Result<Vec<u8>> {
    if !valid_address(m.my_address) || !valid_address(m.to) {
        anyhow::bail!("the address can not be used for a receipt");
    }
    let subject = clean_line(m.subject, MAX_SUBJECT);
    let original = m
        .original_id
        .map(|i| clean_line(i, MAX_ID))
        // a header field takes ascii only, anything else is left out
        .filter(|i| i.is_ascii() && i.starts_with('<') && i.ends_with('>') && !i.contains(' '));
    let boundary = format!("=_mdn_{}", token());
    let mode = if m.automatic {
        "automatic-action/MDN-sent-automatically"
    } else {
        "manual-action/MDN-sent-manually"
    };
    let now = crate::mime_out::now().to_rfc2822();
    let human = format!(
        "Your mail\r\n\r\n  Subject: {subject}\r\n\r\nwas shown to {} on {now}.\r\n\r\n\
         This only says the mail was opened, not that it was read or understood.\r\n",
        m.my_address
    );
    let mut report = format!(
        "Reporting-UA: {}\r\nFinal-Recipient: rfc822; {}\r\n",
        clean_line(m.app, 100),
        m.my_address
    );
    if let Some(id) = &original {
        report.push_str(&format!("Original-Message-ID: {id}\r\n"));
    }
    report.push_str(&format!("Disposition: {mode}; displayed\r\n"));
    let mut head = format!(
        "From: {}\r\nTo: <{}>\r\nSubject: {}\r\nDate: {now}\r\nMessage-ID: {}\r\n",
        mailbox(m.my_name, m.my_address),
        m.to,
        encode_word(&format!("Read: {subject}")),
        message_id(m.my_address),
    );
    if let Some(id) = &original {
        head.push_str(&format!("In-Reply-To: {id}\r\nReferences: {id}\r\n"));
    }
    if m.automatic {
        head.push_str("Auto-Submitted: auto-replied\r\n");
    }
    head.push_str(&format!(
        "MIME-Version: 1.0\r\nContent-Type: multipart/report; \
         report-type=disposition-notification;\r\n boundary=\"{boundary}\"\r\n\r\n"
    ));
    let body = format!(
        "This is a read receipt.\r\n\r\n--{boundary}\r\n\
         Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n\
         {}\r\n--{boundary}\r\nContent-Type: message/disposition-notification\r\n\r\n\
         {report}\r\n--{boundary}--\r\n",
        base64_lines(human.as_bytes()),
    );
    Ok([head, body].concat().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).into(), (*b).into()))
            .collect()
    }

    #[test]
    fn who_asks() {
        let a = receipt_request(
            &h(&[
                ("Return-Path", "<ann@x.example>"),
                ("Disposition-Notification-To", "Ann <Ann@x.example>"),
            ]),
            "ann@x.example",
            false,
        )
        .unwrap();
        assert_eq!(
            a,
            ReceiptAsk {
                to: "ann@x.example".into(),
                matches_sender: true
            }
        );
        // an other address then the bounce address: only ask
        let a = receipt_request(
            &h(&[
                ("Return-Path", "<bounce@list.example>"),
                ("Disposition-Notification-To", "spy@other.example"),
            ]),
            "ann@x.example",
            false,
        )
        .unwrap();
        assert!(!a.matches_sender);
        // no Return-Path: the From counts
        let a = receipt_request(
            &h(&[("Disposition-Notification-To", "<ann@x.example>")]),
            "ann@x.example",
            false,
        )
        .unwrap();
        assert!(a.matches_sender);
        // two addresses
        let a = receipt_request(
            &h(&[("Disposition-Notification-To", "ann@x.example, b@y.example")]),
            "ann@x.example",
            false,
        )
        .unwrap();
        assert!(!a.matches_sender);
        // the server flag without headers
        let a = receipt_request(&[], "Bob@y.example", true).unwrap();
        assert_eq!(a.to, "bob@y.example");
        assert!(receipt_request(&[], "bob@y.example", false).is_none());
        assert!(
            receipt_request(
                &h(&[("Disposition-Notification-To", "garbage")]),
                "a@b.c",
                true
            )
            .is_none()
        );
    }

    #[test]
    fn may_it_go() {
        let ok = ReceiptAsk {
            to: "a@x.example".into(),
            matches_sender: true,
        };
        let other = ReceiptAsk {
            matches_sender: false,
            ..ok.clone()
        };
        let unknown = Situation::default();
        let s = Situation {
            sender_passed: true,
            ..unknown
        };
        assert_eq!(decide(Policy::Ask, &ok, s), Step::Ask);
        assert_eq!(decide(Policy::Always, &ok, s), Step::Send);
        // no check written down: ask, also with Always
        assert_eq!(decide(Policy::Always, &ok, unknown), Step::Ask);
        assert_eq!(decide(Policy::Never, &ok, s), Step::Nothing);
        assert_eq!(decide(Policy::Always, &other, s), Step::Ask);
        assert_eq!(decide(Policy::Never, &other, s), Step::Nothing);
        for bad in [
            Situation { in_junk: true, ..s },
            Situation {
                sender_failed: true,
                ..s
            },
            Situation { from_me: true, ..s },
            Situation {
                answered: true,
                ..s
            },
        ] {
            assert_eq!(decide(Policy::Always, &ok, bad), Step::Nothing);
            assert_eq!(decide(Policy::Ask, &ok, bad), Step::Nothing);
        }
    }

    #[test]
    fn the_receipt() {
        let m = Mdn {
            my_name: "Alex",
            my_address: "alex@me.example",
            to: "ann@x.example",
            subject: "Offerte\r\nBcc: x@y.example",
            original_id: Some("<abc@x.example>"),
            automatic: false,
            app: "Kopermail",
        };
        let raw = String::from_utf8(build_mdn(&m).unwrap()).unwrap();
        assert!(
            raw.contains("Content-Type: multipart/report; report-type=disposition-notification;")
        );
        assert!(raw.contains("Subject: Read: Offerte  Bcc: x@y.example\r\n"));
        assert!(!raw.contains("\r\nBcc:"));
        assert!(raw.contains("Content-Type: message/disposition-notification\r\n"));
        assert!(raw.contains("Final-Recipient: rfc822; alex@me.example\r\n"));
        assert!(raw.contains("Original-Message-ID: <abc@x.example>\r\n"));
        assert!(raw.contains("Disposition: manual-action/MDN-sent-manually; displayed\r\n"));
        assert!(!raw.contains("Auto-Submitted"));
        // every part closed
        let b = raw
            .split("boundary=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert_eq!(raw.matches(&format!("--{b}\r\n")).count(), 2);
        assert!(raw.ends_with(&format!("--{b}--\r\n")));
        let auto = String::from_utf8(
            build_mdn(&Mdn {
                automatic: true,
                original_id: Some("bad id"),
                ..m
            })
            .unwrap(),
        )
        .unwrap();
        assert!(auto.contains("automatic-action/MDN-sent-automatically; displayed"));
        assert!(auto.contains("Auto-Submitted: auto-replied"));
        assert!(!auto.contains("Original-Message-ID"));
        let wide = String::from_utf8(
            build_mdn(&Mdn {
                original_id: Some("<caf\u{e9}@x.example>"),
                ..m
            })
            .unwrap(),
        )
        .unwrap();
        assert!(!wide.contains("Original-Message-ID") && !wide.contains("In-Reply-To"));
        assert!(build_mdn(&Mdn { to: "x\r\n@y", ..m }).is_err());
    }
}
