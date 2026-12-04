// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Small pieces to write a mime mail by hand: header words, addresses, base64 lines.
//! Used for the mails the app makes itself (a read receipt, an unsubscribe mail).

use std::hash::{BuildHasher as _, Hasher as _};

use base64::Engine as _;

/// longest address kept (RFC 5321 path limit)
const MAX_ADDRESS: usize = 254;

/// One line, no control chars (no header injection), at most `max` chars.
pub fn clean_line(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A plain address like a@b.c: one @, a dot in the domain, nothing that breaks a header.
pub fn valid_address(a: &str) -> bool {
    let ok_chars = !a.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '<' | '>' | '"' | ',' | ';' | '(' | ')' | '\\')
    });
    let parts = a.split_once('@');
    ok_chars
        && a.len() <= MAX_ADDRESS
        && a.matches('@').count() == 1
        && parts.is_some_and(|(u, d)| {
            !u.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
        })
}

/// A header text as is when it is plain ascii, else as RFC 2047 words (utf-8, base64).
pub fn encode_word(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) {
        return s.to_owned();
    }
    // 45 bytes give 60 base64 chars, with the =?UTF-8?B??= the word stays under 75
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in s.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(word(&chunk));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(word(&chunk));
    }
    words.join("\r\n ")
}

fn word(s: &str) -> String {
    format!(
        "=?UTF-8?B?{}?=",
        base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
    )
}

/// `Name <a@b.c>` for a header, the name quoted or encoded. Only the address without a name.
pub fn mailbox(name: &str, address: &str) -> String {
    let name = clean_line(name, 200);
    if name.is_empty() || name.eq_ignore_ascii_case(address) {
        return format!("<{address}>");
    }
    if name.is_ascii() {
        let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{quoted}\" <{address}>")
    } else {
        format!("{} <{address}>", encode_word(&name))
    }
}

/// Bytes as base64 in lines of 76, each with CRLF.
pub fn base64_lines(bytes: &[u8]) -> String {
    let all = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut out = String::with_capacity(all.len() + all.len() / 38 + 2);
    for line in all.as_bytes().chunks(76) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push_str("\r\n");
    }
    out
}

/// Text with CRLF line ends only (a lone LF or CR becomes CRLF).
pub fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// Now, without the clock feature of chrono.
pub fn now() -> chrono::DateTime<chrono::Utc> {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(d.as_secs()).unwrap_or_default();
    chrono::DateTime::from_timestamp(secs, d.subsec_nanos()).unwrap_or_default()
}

/// Something random enough for a boundary or a message id.
pub fn token() -> String {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(now().timestamp_nanos_opt().unwrap_or_default());
    format!("{:016x}", h.finish())
}

/// A new Message-ID at the domain of `address`.
pub fn message_id(address: &str) -> String {
    let domain = address.rsplit_once('@').map_or("localhost", |(_, d)| d);
    format!("<{}.{}@{domain}>", token(), now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_words() {
        assert_eq!(encode_word("Hello"), "Hello");
        let w = encode_word("Café");
        assert!(w.starts_with("=?UTF-8?B?") && w.ends_with("?="), "{w}");
        // a long one is cut in words, never in the middle of a char
        let long = encode_word(&"é".repeat(60));
        assert!(long.split("\r\n ").all(|w| w.len() <= 75));
        assert_eq!(long.split("\r\n ").count(), 3);
    }

    #[test]
    fn addresses_and_names() {
        assert!(valid_address("ann@example.com"));
        for bad in [
            "",
            "ann",
            "a@b",
            "a b@c.d",
            "a@b.c\r\nBcc: x@y.z",
            "<a@b.c>",
            "a@@b.c",
            "a@.c",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }
        assert_eq!(mailbox("", "a@b.c"), "<a@b.c>");
        assert_eq!(mailbox("Ann \"A\"", "a@b.c"), "\"Ann \\\"A\\\"\" <a@b.c>");
        assert!(mailbox("Zoë", "a@b.c").starts_with("=?UTF-8?B?"));
        assert_eq!(clean_line("x\r\nBcc: y", 100), "x  Bcc: y");
    }

    #[test]
    fn lines_and_ids() {
        assert_eq!(crlf("a\nb\r\nc\rd"), "a\r\nb\r\nc\r\nd");
        let b = base64_lines(&[0u8; 100]);
        assert!(b.lines().all(|l| l.len() <= 76));
        let id = message_id("me@example.com");
        assert!(id.starts_with('<') && id.ends_with("@example.com>"));
        assert_ne!(token(), token());
    }
}
