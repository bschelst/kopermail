// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Text helpers: 8 bit strings by code page and the subject prefix marker.

use encoding_rs::Encoding;

/// The encoding of a windows code page number (PidTagMessageCodepage,
/// PidTagInternetCodepage). None when we dont know it.
pub fn codepage_encoding(codepage: u32) -> Option<&'static Encoding> {
    use encoding_rs as e;
    Some(match codepage {
        65001 => e::UTF_8,
        1200 => e::UTF_16LE,
        1201 => e::UTF_16BE,
        // 0 = not known, 20127 = us-ascii, 28591 = latin-1: windows-1252 reads all of them
        0 | 1252 | 20127 | 28591 => e::WINDOWS_1252,
        874 => e::WINDOWS_874,
        932 => e::SHIFT_JIS,
        936 => e::GBK,
        949 | 51949 => e::EUC_KR,
        950 => e::BIG5,
        866 => e::IBM866,
        1250 => e::WINDOWS_1250,
        1251 => e::WINDOWS_1251,
        1253 => e::WINDOWS_1253,
        1254 | 28599 => e::WINDOWS_1254,
        1255 => e::WINDOWS_1255,
        1256 => e::WINDOWS_1256,
        1257 => e::WINDOWS_1257,
        1258 => e::WINDOWS_1258,
        10000 => e::MACINTOSH,
        10007 => e::X_MAC_CYRILLIC,
        20866 => e::KOI8_R,
        21866 => e::KOI8_U,
        20932 | 51932 => e::EUC_JP,
        28592 => e::ISO_8859_2,
        28593 => e::ISO_8859_3,
        28594 => e::ISO_8859_4,
        28595 => e::ISO_8859_5,
        28596 => e::ISO_8859_6,
        28597 => e::ISO_8859_7,
        28598 => e::ISO_8859_8,
        38598 => e::ISO_8859_8_I,
        28600 => e::ISO_8859_10,
        28603 => e::ISO_8859_13,
        28604 => e::ISO_8859_14,
        28605 => e::ISO_8859_15,
        28606 => e::ISO_8859_16,
        50220..=50222 => e::ISO_2022_JP,
        54936 => e::GB18030,
        _ => return None,
    })
}

/// A PtypString8 (or other 8 bit text) as text in its code page. A code page we dont
/// know is read as windows-1252, bytes that do not fit become U+FFFD. Trailing NULs go.
pub fn decode_string8(bytes: &[u8], codepage: u32) -> String {
    let wide = matches!(codepage, 1200 | 1201);
    let mut end = bytes.len();
    // trailing NULs, for utf-16 per whole unit
    while end >= if wide { 2 } else { 1 } && bytes[end - if wide { 2 } else { 1 }..end].iter().all(|b| *b == 0) {
        end -= if wide { 2 } else { 1 };
    }
    let enc = codepage_encoding(codepage).unwrap_or(encoding_rs::WINDOWS_1252);
    enc.decode_without_bom_handling(&bytes[..end]).0.into_owned()
}

/// PidTagSubject without the prefix marker. A subject that starts with the char 0x01
/// has the prefix length + 1 in the next char, those two are only meta data
/// ([MS-PST] 2.5.3.1.1.1). What is left is the whole subject, prefix included.
pub fn display_subject(subject: &str) -> &str {
    let mut chars = subject.chars();
    if chars.next() == Some('\u{1}') {
        chars.next();
        return chars.as_str();
    }
    subject
}

/// PidTagSubjectPrefix and PidTagNormalizedSubject out of PidTagSubject
/// ([MS-PST] 2.5.3.1.1.1 and 2.5.3.1.1.2).
pub fn subject_parts(subject: &str) -> (&str, &str) {
    let mut chars = subject.chars();
    if chars.next() == Some('\u{1}') {
        let Some(n) = chars.next() else { return ("", "") };
        let rest = chars.as_str();
        // the encoded length is one more then the prefix, separator included
        let len = (n as usize).saturating_sub(1);
        let cut = rest.char_indices().nth(len).map_or(rest.len(), |(i, _)| i);
        return rest.split_at(cut);
    }
    parse_prefix(subject)
}

/// One to three chars that are no space and no digit, a colon, then spaces.
fn parse_prefix(subject: &str) -> (&str, &str) {
    let Some(colon) = subject.char_indices().take(4).find(|(_, c)| *c == ':').map(|(i, _)| i) else {
        return ("", subject);
    };
    let head = &subject[..colon];
    let count = head.chars().count();
    if !(1..=3).contains(&count) || head.chars().any(|c| c == ' ' || c.is_numeric()) {
        return ("", subject);
    }
    let after = colon + 1;
    let spaces = subject[after..].bytes().take_while(|b| *b == b' ').count();
    subject.split_at(after + spaces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_pages() {
        assert_eq!(decode_string8(b"caf\xe9\0\0", 1252), "café");
        // 0x80 is the euro sign in windows-1252
        assert_eq!(decode_string8(b"\x80 5", 1252), "€ 5");
        assert_eq!(decode_string8("café".as_bytes(), 65001), "café");
        assert_eq!(decode_string8(b"\xe9", 28591), "é");
        assert_eq!(decode_string8(b"", 1252), "");
        // cyrillic in 1251
        assert_eq!(decode_string8(b"\xcf\xf0\xe8\xe2\xe5\xf2", 1251), "Привет");
        // japanese in shift_jis (932)
        assert_eq!(decode_string8(b"\x93\xfa\x96\x7b", 932), "日本");
        assert_eq!(decode_string8(b"h\0i\0\0\0", 1200), "hi");
        // unknown code page: windows-1252 and no panic
        assert_eq!(decode_string8(b"\x80", 4242), "€");
        assert!(codepage_encoding(4242).is_none());
    }

    #[test]
    fn subject_marker() {
        assert_eq!(display_subject("\u{1}\u{5}RE: hi"), "RE: hi");
        assert_eq!(display_subject("plain"), "plain");
        assert_eq!(display_subject("\u{1}"), "");
    }

    #[test]
    fn subject_prefix_and_normalized() {
        // the sample of the spec: length 5 for the prefix "RE: "
        assert_eq!(subject_parts("\u{1}\u{5}RE: SUB"), ("RE: ", "SUB"));
        assert_eq!(subject_parts("\u{1}\u{1}hello"), ("", "hello"));
        assert_eq!(subject_parts("\u{1}\u{50}short"), ("short", ""));
        assert_eq!(subject_parts("\u{1}"), ("", ""));
        assert_eq!(subject_parts("RE:  hi"), ("RE:  ", "hi"));
        assert_eq!(subject_parts("Fwd: x"), ("Fwd: ", "x"));
        assert_eq!(subject_parts("Ticket 12: x"), ("", "Ticket 12: x"));
        assert_eq!(subject_parts("A1: x"), ("", "A1: x"));
        assert_eq!(subject_parts("AW:x"), ("AW:", "x"));
        assert_eq!(subject_parts(": x"), ("", ": x"));
        assert_eq!(subject_parts("plain"), ("", "plain"));
    }
}
