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
pub(crate) const ATTACH_LONG_FILENAME: u16 = 0x3707;
pub(crate) const ATTACH_MIME_TAG: u16 = 0x370E;
pub(crate) const ATTACH_CONTENT_ID: u16 = 0x3712;
pub(crate) const ATTACH_FLAGS: u16 = 0x3714;
pub(crate) const SMTP_ADDRESS: u16 = 0x39FE;
pub(crate) const INTERNET_CODEPAGE: u16 = 0x3FDE;
pub(crate) const SENDER_SMTP: u16 = 0x5D01;
pub(crate) const SENT_REPR_SMTP: u16 = 0x5D02;
pub(crate) const ATTACHMENT_HIDDEN: u16 = 0x7FFE;

pub(crate) const MSGFLAG_READ: i32 = 0x01;
pub(crate) const MSGFLAG_UNSENT: i32 = 0x08;
pub(crate) const FLAGGED: i32 = 2;

/// seconds between 1601-01-01 and 1970-01-01
const EPOCH_DIFF: i64 = 11_644_473_600;
const TICKS: i64 = 10_000_000;

pub(crate) fn filetime_to_unix(ft: i64) -> i64 {
    (ft / TICKS).saturating_sub(EPOCH_DIFF)
}

pub(crate) fn unix_to_filetime(t: i64) -> i64 {
    t.saturating_add(EPOCH_DIFF).saturating_mul(TICKS)
}

/// 8 bit text of an ansi file: utf-8 when it is that, else windows-1252 like (latin-1).
pub(crate) fn ansi(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => b.iter().map(|c| char::from(*c)).collect(),
    }
}

pub(crate) fn text_of(v: Option<&PropertyValue>) -> String {
    let s = match v {
        Some(PropertyValue::Unicode(s)) => String::from_utf16_lossy(s.buffer()),
        Some(PropertyValue::String8(s)) => ansi(s.buffer()),
        _ => return String::new(),
    };
    s.trim_end_matches('\0').to_owned()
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
        Some(PropertyValue::Binary(b)) => Some(b.buffer()),
        _ => None,
    }
}

/// A property set, by id, as text.
pub(crate) fn text(p: &Properties, id: u16) -> String {
    text_of(p.get(id))
}

/// Values of one row of a table by property id; a table has its own column order.
pub(crate) struct Cols<'t> {
    table: &'t Table,
    ids: Vec<u16>,
}

impl<'t> Cols<'t> {
    pub(crate) fn new(table: &'t Table) -> Self {
        Self { table, ids: table.columns().iter().map(|c| c.prop_id()).collect() }
    }

    pub(crate) fn has(&self, id: u16) -> bool {
        self.ids.contains(&id)
    }

    pub(crate) fn get(&self, row: &Row, id: u16) -> Option<PropertyValue> {
        let at = self.ids.iter().position(|c| *c == id)?;
        self.table.value(row, at)
    }

    pub(crate) fn text(&self, row: &Row, id: u16) -> String {
        text_of(self.get(row, id).as_ref())
    }

    pub(crate) fn int(&self, row: &Row, id: u16) -> Option<i32> {
        int_of(self.get(row, id).as_ref())
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_go_round() {
        let t = 1_700_000_000;
        assert_eq!(filetime_to_unix(unix_to_filetime(t)), t);
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), 0);
    }

    #[test]
    fn ansi_text_is_utf8_or_latin1() {
        assert_eq!(ansi("café".as_bytes()), "café");
        assert_eq!(ansi(&[b'c', 0xE9]), "cé");
    }
}
