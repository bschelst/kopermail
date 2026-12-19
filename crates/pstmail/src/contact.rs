// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A contact out of a .pst shows as a card in stead of a empty mail: the name, the
//! mail addresses, the work and the phone numbers ([MS-OXOCNTC]).

use pst::{NameMap, Properties, PropertyName};

use crate::props::{DISPLAY_NAME, text_in, codepage_of};

/// PidTagMessageClass, IPM.Contact for a contact
pub(crate) const MESSAGE_CLASS: u16 = 0x001A;

/// PSETID_Address, bytes as stored ({00062004-0000-0000-C000-000000000046})
const PSETID_ADDRESS: [u8; 16] = [0x04, 0x20, 0x06, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// PidLidEmail1EmailAddress, 2 and 3
const EMAIL_LIDS: [u32; 3] = [0x8083, 0x8093, 0x80A3];

/// Tagged properties of the card, in the order they show
const FIELDS: [(&str, u16); 6] = [
    ("Company", 0x3A16),
    ("Job title", 0x3A17),
    ("Department", 0x3A18),
    ("Work phone", 0x3A08),
    ("Mobile", 0x3A1C),
    ("Home phone", 0x3A09),
];

/// True for a contact (IPM.Contact and the classes under it).
pub(crate) fn is_contact(p: &Properties) -> bool {
    let class = text_in(p.get(MESSAGE_CLASS), codepage_of(p));
    let class = class.to_ascii_lowercase();
    class == "ipm.contact" || class.starts_with("ipm.contact.")
}

/// The ids the card asks besides the tagged ones: the mail addresses are named
/// properties, every file has its own id for them.
pub(crate) fn email_ids(names: &NameMap) -> Vec<u16> {
    EMAIL_LIDS
        .iter()
        .filter_map(|lid| names.find(&PSETID_ADDRESS, &PropertyName::Id(*lid)))
        .collect()
}

/// The card as text, one "Label: value" a line. None when there is nothing to show.
pub(crate) fn card(p: &Properties, email_ids: &[u16]) -> Option<String> {
    let cp = codepage_of(p);
    let text = |id| text_in(p.get(id), cp).trim().to_owned();
    let mut lines = Vec::new();
    let name = text(DISPLAY_NAME);
    if !name.is_empty() {
        lines.push(format!("Name: {name}"));
    }
    for (i, id) in email_ids.iter().enumerate() {
        let addr = text(*id);
        // an exchange contact has a x.500 name here (/o=...), no address a person can use
        if !addr.is_empty() && !addr.starts_with('/') {
            let label = if i == 0 { "Email".to_owned() } else { format!("Email {}", i + 1) };
            lines.push(format!("{label}: {addr}"));
        }
    }
    for (label, id) in FIELDS {
        let v = text(id);
        if !v.is_empty() {
            lines.push(format!("{label}: {v}"));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_set_is_the_right_guid() {
        // {00062004-0000-0000-C000-000000000046}: the first three parts little endian
        assert_eq!(&PSETID_ADDRESS[..4], &[0x04, 0x20, 0x06, 0x00]);
        assert_eq!(PSETID_ADDRESS[15], 0x46);
    }
}
