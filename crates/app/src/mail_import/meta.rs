// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Small things about one imported mail: is it a mail, its Message-ID for the
//! de-duplication of one import run, and the read / flag state the source kept.

use std::collections::HashSet;

use sha2::{Digest as _, Sha256};

/// keys kept per run (32 bytes each, about 16 MB at most). After that the dedupe
/// stops, the import goes on and the mails that were not checked are counted
const MAX_SEEN: usize = 500_000;

/// Something mail-parser can read as headers, with at least one header in it.
pub(crate) fn looks_like_mail(raw: &[u8]) -> bool {
    !raw.is_empty()
        && mail_parser::MessageParser::new()
            .parse_headers(raw)
            .is_some_and(|m| !m.headers().is_empty())
}

/// The Message-ID without brackets, None when there is none or it is odd.
pub(crate) fn message_id(raw: &[u8]) -> Option<String> {
    let m = mail_parser::MessageParser::new().parse_headers(raw)?;
    let id = m.message_id()?.trim();
    (!id.is_empty() && id.len() <= 998 && !id.chars().any(char::is_control)).then(|| id.to_owned())
}

/// The mails of one run seen so far: a sha-256 of the Message-ID, or else of the
/// bytes. Never the raw id, a crafted file with long ids can not fill the memory.
#[derive(Default)]
pub(crate) struct Dedupe {
    seen: HashSet<[u8; 32]>,
    /// mails after the cap, not checked for a copy
    unchecked: usize,
}

impl Dedupe {
    /// true the first time, false for a copy
    pub(crate) fn first(&mut self, raw: &[u8]) -> bool {
        if self.seen.len() >= MAX_SEEN {
            self.unchecked += 1;
            return true;
        }
        let mut h = Sha256::new();
        match message_id(raw) {
            Some(id) => {
                h.update(b"id:");
                h.update(id.as_bytes());
            }
            None => {
                h.update(b"raw:");
                h.update(raw);
            }
        }
        self.seen.insert(h.finalize().into())
    }

    /// how many mails came after the cap and were not checked for a copy
    pub(crate) fn unchecked(&self) -> usize {
        self.unchecked
    }
}

/// (read, flagged) from a maildir file name: "...:2,FS" (or "!2," on windows tools).
/// A mail in new/ is unread whatever the name says.
pub(crate) fn maildir_flags(name: &str, in_new: bool) -> (bool, bool) {
    if in_new {
        return (false, false);
    }
    let info = name
        .rsplit_once(":2,")
        .or_else(|| name.rsplit_once("!2,"))
        .map(|(_, f)| f)
        .unwrap_or("");
    (info.contains('S'), info.contains('F'))
}

/// (read, flagged) from the header block of an mbox mail: "Status: RO" of most mail
/// programs and "X-Mozilla-Status" (hex, 0x1 read, 0x4 flagged) of Thunderbird.
pub(crate) fn mbox_flags(raw: &[u8]) -> (bool, bool) {
    let mut read = false;
    let mut flagged = false;
    for line in raw.split(|b| *b == b'\n').take(500) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        let text = String::from_utf8_lossy(line);
        let Some((name, value)) = text.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("status") {
            read |= value.contains('R');
        } else if name.eq_ignore_ascii_case("x-mozilla-status")
            && let Ok(bits) = u32::from_str_radix(value, 16)
        {
            read |= bits & 0x1 != 0;
            flagged |= bits & 0x4 != 0;
        }
    }
    (read, flagged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupe_on_message_id() {
        let a = b"Message-ID: <x@y>\r\nSubject: a\r\n\r\nbody";
        let b = b"Message-ID: <x@y>\r\nSubject: other copy\r\n\r\nbody 2";
        let c = b"Message-ID: <z@y>\r\nSubject: c\r\n\r\nbody";
        let mut d = Dedupe::default();
        assert!(d.first(a));
        assert!(!d.first(b));
        assert!(d.first(c));
        assert_eq!(message_id(a).as_deref(), Some("x@y"));
    }

    #[test]
    fn dedupe_stops_at_the_cap_and_counts() {
        let mut d = Dedupe {
            seen: (0..MAX_SEEN as u32)
                .map(|i| {
                    let mut k = [0u8; 32];
                    k[..4].copy_from_slice(&i.to_le_bytes());
                    k
                })
                .collect(),
            ..Default::default()
        };
        let a = b"Message-ID: <x@y>\r\n\r\nbody";
        assert!(d.first(a));
        assert!(d.first(a), "after the cap no dedupe");
        assert_eq!(d.unchecked(), 2);
        assert_eq!(d.seen.len(), MAX_SEEN);
    }

    #[test]
    fn dedupe_without_id_uses_the_bytes() {
        let a = b"Subject: no id\r\n\r\nbody";
        let mut d = Dedupe::default();
        assert!(d.first(a));
        assert!(!d.first(a));
        assert!(d.first(b"Subject: no id\r\n\r\nother body"));
    }

    #[test]
    fn flags() {
        assert_eq!(maildir_flags("1234.host:2,FS", false), (true, true));
        assert_eq!(maildir_flags("1234.host:2,S", true), (false, false));
        assert_eq!(maildir_flags("1234.host", false), (false, false));
        assert_eq!(
            mbox_flags(b"Subject: x\nStatus: RO\n\nbody Status: R"),
            (true, false)
        );
        assert_eq!(mbox_flags(b"X-Mozilla-Status: 0005\n\n"), (true, true));
        assert_eq!(mbox_flags(b"Subject: x\n\nStatus: RO\n"), (false, false));
    }

    #[test]
    fn mail_or_not() {
        assert!(looks_like_mail(b"Subject: hi\r\n\r\nbody"));
        assert!(!looks_like_mail(b""));
    }
}
