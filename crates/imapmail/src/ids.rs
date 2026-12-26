// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Ids the app keeps for imap folders and mails. A folder is its mailbox name, a mail
//! is mailbox + uidvalidity + uid. Base64 so no `/` or `?` ends up in a request path.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

/// Extra field in a mail list: the ids of every mail in the folder, null when it is not
/// known. The sync (mail::sync) drops the cached mails that are not in it.
pub const ALL_IDS: &str = "@kopermail.ids";
/// a bigger folder gives no list, it would cost too much at every sync
pub const MAX_ALL_IDS: u32 = 20_000;

/// longest mailbox name taken from an id, longer is no real folder
const MAX_MAILBOX: usize = 1000;

fn clean(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_MAILBOX && !name.chars().any(char::is_control)
}

pub fn folder_id(mailbox: &str) -> String {
    format!("f.{}", B64.encode(mailbox))
}

/// The mailbox of a folder id, None for something that is no folder id of ours.
pub fn mailbox_of(id: &str) -> Option<String> {
    let raw = B64.decode(id.strip_prefix("f.")?).ok()?;
    String::from_utf8(raw).ok().filter(|n| clean(n))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsgRef {
    pub mailbox: String,
    pub validity: u32,
    pub uid: u32,
}

pub fn message_id(r: &MsgRef) -> String {
    format!("m.{}.{}.{}", B64.encode(&r.mailbox), r.validity, r.uid)
}

pub fn parse_message_id(id: &str) -> Option<MsgRef> {
    let mut parts = id.strip_prefix("m.")?.split('.');
    let mailbox = String::from_utf8(B64.decode(parts.next()?).ok()?).ok()?;
    let validity = parts.next()?.parse().ok()?;
    let uid = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !clean(&mailbox) || uid == 0 {
        return None;
    }
    Some(MsgRef {
        mailbox,
        validity,
        uid,
    })
}

/// The name people see: imap names are "modified utf-7" (RFC 3501 5.1.3), so
/// "Envoy&AOk-s" is "Envoyés". A broken part stays as it is.
pub fn display_name(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('-') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let chunk = &after[..end];
        if chunk.is_empty() {
            out.push('&');
        } else {
            match decode_utf16_b64(chunk) {
                Some(s) => out.push_str(&s),
                None => out.push_str(&rest[start..start + end + 2]),
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn decode_utf16_b64(chunk: &str) -> Option<String> {
    let std = chunk.replace(',', "/");
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(std.as_bytes())
        .ok()?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

/// The other way: a name as people typed it to "modified utf-7" for CREATE.
pub fn encode_mailbox(name: &str) -> String {
    let mut out = String::new();
    let mut wide: Vec<u16> = Vec::new();
    let flush = |wide: &mut Vec<u16>, out: &mut String| {
        if wide.is_empty() {
            return;
        }
        let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_be_bytes()).collect();
        let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes);
        out.push('&');
        out.push_str(&b64.replace('/', ","));
        out.push('-');
        wide.clear();
    };
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut wide, &mut out);
            if c == '&' {
                out.push_str("&-");
            } else {
                out.push(c);
            }
        } else {
            let mut buf = [0u16; 2];
            wide.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut wide, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailbox_names_encode_and_back() {
        assert_eq!(encode_mailbox("Envoyés"), "Envoy&AOk-s");
        assert_eq!(encode_mailbox("Werk & co"), "Werk &- co");
        for n in ["Envoyés", "Werk & co", "日本語", "plain", "a😀b"] {
            assert_eq!(display_name(&encode_mailbox(n)), n);
        }
    }

    #[test]
    fn ids_go_round() {
        let f = folder_id("INBOX/Werk & co");
        assert_eq!(mailbox_of(&f).as_deref(), Some("INBOX/Werk & co"));
        assert!(!f.contains('/'));
        let m = MsgRef {
            mailbox: "[Gmail]/Sent Mail".into(),
            validity: 7,
            uid: 42,
        };
        assert_eq!(parse_message_id(&message_id(&m)), Some(m));
        assert_eq!(parse_message_id("m.x.1"), None);
        assert_eq!(mailbox_of("inbox"), None);
        // a line break in a name could end an imap command
        assert_eq!(mailbox_of(&folder_id("a\r\nb")), None);
    }

    #[test]
    fn utf7_names_are_readable() {
        assert_eq!(display_name("Envoy&AOk-s"), "Envoyés");
        assert_eq!(display_name("Tom &- Jerry"), "Tom & Jerry");
        assert_eq!(display_name("INBOX"), "INBOX");
        assert_eq!(display_name("bad &!!-"), "bad &!!-");
    }
}
