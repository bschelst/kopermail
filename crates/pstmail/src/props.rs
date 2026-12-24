// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading the MAPI values we need out of the pst types: text, numbers, times.

use pst::{Properties, PropertyValue, Row, Table};

// the MAPI property ids we use (MS-OXPROPS)
pub(crate) const IMPORTANCE: u16 = 0x0017;
pub(crate) const SUBJECT: u16 = 0x0037;
pub(crate) const CLIENT_SUBMIT_TIME: u16 = 0x0039;
pub(crate) const SENT_REPR_NAME: u16 = 0x0042;
pub(crate) const TRANSPORT_HEADERS: u16 = 0x007D;
pub(crate) const SENDER_NAME: u16 = 0x0C1A;
pub(crate) const SENDER_EMAIL: u16 = 0x0C1F;
pub(crate) const RECIPIENT_TYPE: u16 = 0x0C15;
pub(crate) const DISPLAY_TO: u16 = 0x0E04;
pub(crate) const DELIVERY_TIME: u16 = 0x0E06;
pub(crate) const MESSAGE_FLAGS: u16 = 0x0E07;
pub(crate) const MESSAGE_SIZE: u16 = 0x0E08;
pub(crate) const HAS_ATTACHMENTS: u16 = 0x0E1B;
pub(crate) const BODY: u16 = 0x1000;
pub(crate) const RTF_COMPRESSED: u16 = 0x1009;
pub(crate) const HTML: u16 = 0x1013;
pub(crate) const INTERNET_MESSAGE_ID: u16 = 0x1035;
pub(crate) const REFERENCES: u16 = 0x1039;
pub(crate) const IN_REPLY_TO: u16 = 0x1042;
pub(crate) const FLAG_STATUS: u16 = 0x1090;
pub(crate) const DISPLAY_NAME: u16 = 0x3001;
pub(crate) const EMAIL_ADDRESS: u16 = 0x3003;
pub(crate) const CONTENT_COUNT: u16 = 0x3602;
pub(crate) const CONTENT_UNREAD: u16 = 0x3603;
pub(crate) const CONTAINER_CLASS: u16 = 0x3613;
pub(crate) const ATTACH_FILENAME: u16 = 0x3704;
pub(crate) const ATTACH_METHOD: u16 = 0x3705;
pub(crate) const ATTACH_LONG_FILENAME: u16 = 0x3707;
pub(crate) const ATTACH_MIME_TAG: u16 = 0x370E;
pub(crate) const ATTACH_CONTENT_ID: u16 = 0x3712;
pub(crate) const ATTACH_FLAGS: u16 = 0x3714;
pub(crate) const SMTP_ADDRESS: u16 = 0x39FE;
pub(crate) const INTERNET_CODEPAGE: u16 = 0x3FDE;
pub(crate) const MESSAGE_CODEPAGE: u16 = 0x3FFD;
pub(crate) const SENDER_SMTP: u16 = 0x5D01;
pub(crate) const SENT_REPR_SMTP: u16 = 0x5D02;
pub(crate) const ATTACHMENT_HIDDEN: u16 = 0x7FFE;

pub(crate) const MSGFLAG_READ: i32 = 0x01;
pub(crate) const MSGFLAG_UNSENT: i32 = 0x08;
pub(crate) const FLAGGED: i32 = 2;
/// PidTagAttachMethod of an attached mail
pub(crate) const ATTACH_EMBEDDED: i32 = 5;

/// seconds between 1601-01-01 and 1970-01-01
const EPOCH_DIFF: i64 = 11_644_473_600;
const TICKS: i64 = 10_000_000;

pub(crate) fn filetime_to_unix(ft: i64) -> i64 {
    (ft / TICKS).saturating_sub(EPOCH_DIFF)
}

pub(crate) fn unix_to_filetime(t: i64) -> i64 {
    t.saturating_add(EPOCH_DIFF).saturating_mul(TICKS)
}

/// 8 bit text without a known code page: utf-8 when it is that, else windows-1252.
pub(crate) fn ansi(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => pst::decode_string8(b, 1252),
    }
}

/// The code page of the 8 bit text of a mail: PidTagMessageCodepage, or else the
/// windows code page for the same script as PidTagInternetCodepage (an ANSI file has
/// its text in the windows code page of the pc that wrote it).
pub(crate) fn codepage_of(p: &Properties) -> Option<u32> {
    let known = |cp: i32| u32::try_from(cp).ok().filter(|c| *c != 0 && pst::codepage_encoding(*c).is_some());
    if let Some(cp) = int_of(p.get(MESSAGE_CODEPAGE)).and_then(known) {
        return Some(cp);
    }
    // the internet code page needs no decoder of its own, only its script
    int_of(p.get(INTERNET_CODEPAGE)).and_then(|c| u32::try_from(c).ok()).and_then(windows_codepage)
}

/// The windows (ANSI) code page of the script of an internet code page. None for
/// utf-8 and the like: those say nothing of the windows code page.
fn windows_codepage(cp: u32) -> Option<u32> {
    Some(match cp {
        932 | 20932 | 50220..=50222 | 51932 => 932,
        936 | 20936 | 52936 | 54936 => 936,
        949 | 20949 | 50225 | 51949 => 949,
        950 | 20000 | 10002 => 950,
        866 | 1251 | 10007 | 20866 | 21866 | 28595 => 1251,
        1250 | 28592 => 1250,
        1253 | 28597 => 1253,
        1254 | 28599 => 1254,
        1255 | 28598 | 38598 => 1255,
        1256 | 28596 => 1256,
        1257 | 28594 | 28603 => 1257,
        874 | 1258 => cp,
        1252 | 20127 | 28591 | 28605 => 1252,
        _ => return None,
    })
}

pub(crate) fn text_of(v: Option<&PropertyValue>) -> String {
    text_in(v, None)
}

/// Text of a value; 8 bit strings in code page `cp` when we know it.
pub(crate) fn text_in(v: Option<&PropertyValue>, cp: Option<u32>) -> String {
    let s = match (v, cp) {
        (Some(PropertyValue::String(s)), _) => s.clone(),
        (Some(PropertyValue::String8(s)), Some(cp)) => pst::decode_string8(s, cp),
        (Some(PropertyValue::String8(s)), None) => ansi(s),
        _ => return String::new(),
    };
    s.trim_end_matches('\0').to_owned()
}

/// most bytes of a name, address or subject that is kept for a list. A file can point a
/// lot of rows to one very long text, each row would get its own copy of it.
pub(crate) const MAX_FIELD: usize = 1024;

/// At most `max` bytes of `s`, never half a letter.
pub(crate) fn short(mut s: String, max: usize) -> String {
    if s.len() > max {
        s.truncate(s.floor_char_boundary(max));
        s.shrink_to_fit();
    }
    s
}

/// The texts of a multi valued string (categories), a single string counts as one.
/// Empty ones and doubles go, a odd file can have both.
pub(crate) fn texts_in(v: Option<&PropertyValue>, cp: Option<u32>) -> Vec<String> {
    let all: Vec<String> = match v {
        Some(PropertyValue::Multiple(_, vals)) => vals.iter().map(|x| text_in(Some(x), cp)).collect(),
        one => vec![text_in(one, cp)],
    };
    let mut out: Vec<String> = Vec::new();
    for t in all {
        let t = t.trim().to_owned();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

pub(crate) fn int_of(v: Option<&PropertyValue>) -> Option<i32> {
    match v {
        Some(PropertyValue::Integer32(n)) => Some(*n),
        Some(PropertyValue::Integer16(n)) => Some(i32::from(*n)),
        _ => None,
    }
}

pub(crate) fn bool_of(v: Option<&PropertyValue>) -> Option<bool> {
    match v {
        Some(PropertyValue::Boolean(b)) => Some(*b),
        _ => None,
    }
}

pub(crate) fn time_of(v: Option<&PropertyValue>) -> Option<i64> {
    match v {
        Some(PropertyValue::Time(t)) if *t > 0 => Some(filetime_to_unix(*t)),
        _ => None,
    }
}

pub(crate) fn binary_of(v: Option<&PropertyValue>) -> Option<&[u8]> {
    match v {
        Some(PropertyValue::Binary(b)) => Some(b),
        _ => None,
    }
}

/// Values of one row of a table by property id; a table has its own column order.
pub(crate) struct Cols<'t> {
    table: &'t Table,
    ids: Vec<u16>,
    /// code page for 8 bit text in the rows
    codepage: Option<u32>,
    /// a cell that could not be read was logged already (once per table is enough)
    warned: std::cell::Cell<bool>,
}

impl<'t> Cols<'t> {
    pub(crate) fn new(table: &'t Table) -> Self {
        Self { table, ids: table.columns().iter().map(|c| c.prop_id()).collect(), codepage: None, warned: std::cell::Cell::new(false) }
    }

    /// Rows with 8 bit text in code page `cp`.
    pub(crate) fn in_codepage(table: &'t Table, cp: Option<u32>) -> Self {
        Self { codepage: cp, ..Self::new(table) }
    }

    pub(crate) fn has(&self, id: u16) -> bool {
        self.ids.contains(&id)
    }

    pub(crate) fn get(&self, row: &Row, id: u16) -> Option<PropertyValue> {
        let at = self.ids.iter().position(|c| *c == id)?;
        match self.table.value(row, at) {
            Ok(v) => v,
            Err(e) => {
                if !self.warned.replace(true) {
                    tracing::warn!("pst: a table cell can not be read (row {:#x}, property {id:#06x}): {e}", row.id());
                }
                None
            }
        }
    }

    pub(crate) fn text(&self, row: &Row, id: u16) -> String {
        text_in(self.get(row, id).as_ref(), self.codepage)
    }

    pub(crate) fn int(&self, row: &Row, id: u16) -> Option<i32> {
        int_of(self.get(row, id).as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut_on_a_letter() {
        assert_eq!(short("abc".into(), 3), "abc");
        assert_eq!(short("abé".into(), 3), "ab");
        assert_eq!(short("日本".into(), 1), "");
    }

    #[test]
    fn times_go_round() {
        let t = 1_700_000_000;
        assert_eq!(filetime_to_unix(unix_to_filetime(t)), t);
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), 0);
    }

    #[test]
    fn ansi_text_is_utf8_or_1252() {
        assert_eq!(ansi("café".as_bytes()), "café");
        assert_eq!(ansi(&[b'c', 0xE9]), "cé");
        assert_eq!(ansi(&[0x80]), "€");
    }

    #[test]
    fn eight_bit_text_follows_the_code_page_of_the_mail() {
        let s8 = |b: &[u8]| PropertyValue::String8(b.to_vec());
        assert_eq!(codepage_of(&Properties::default()), None);
        assert_eq!(text_in(Some(&s8(b"\xcf\xf0\xe8\xe2\xe5\xf2")), Some(1251)), "Привет");
        assert_eq!(text_in(Some(&s8(b"\x80 5\0")), Some(1252)), "€ 5");
        assert_eq!(text_in(Some(&s8(b"\x93\xfa\x96\x7b")), Some(932)), "日本");
        assert_eq!(text_in(Some(&s8(b"caf\xe9")), None), "café");
        assert_eq!(windows_codepage(50220), Some(932));
        assert_eq!(windows_codepage(20866), Some(1251));
        assert_eq!(windows_codepage(65001), None);
        assert_eq!(windows_codepage(50225), Some(949));
        // every answer is a code page we can decode
        for cp in [932, 20932, 50221, 936, 20936, 52936, 949, 20949, 950, 20000, 10002, 866, 10007, 28595, 1250, 1253, 1254, 1255, 38598, 1256, 1257, 28603, 874, 1258, 1252, 28605] {
            let w = windows_codepage(cp).unwrap();
            assert!(pst::codepage_encoding(w).is_some(), "{cp} -> {w}");
        }
    }
}
