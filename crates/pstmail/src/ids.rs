// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ids the app knows pst folders and mails by: "pst:<slot>:f<node>" and
//! "pst:<slot>:m<node>". The slot is which opened file, the node is the one in the file.

/// folder and mail ids of an opened .pst start with this
pub const FOLDER_PREFIX: &str = "pst:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PstId {
    Folder { slot: usize, nid: u32 },
    Mail { slot: usize, nid: u32 },
}

pub fn folder_id(slot: usize, nid: u32) -> String {
    format!("{FOLDER_PREFIX}{slot}:f{nid:x}")
}

pub fn message_id(slot: usize, nid: u32) -> String {
    format!("{FOLDER_PREFIX}{slot}:m{nid:x}")
}

/// The slot and node of a pst id, None for anything else (also odd or too long ones).
pub fn parse_id(id: &str) -> Option<PstId> {
    let rest = id.strip_prefix(FOLDER_PREFIX)?;
    if rest.len() > 32 {
        return None;
    }
    let (slot, node) = rest.split_once(':')?;
    let slot: usize = slot.parse().ok()?;
    let (kind, hex) = node.split_at_checked(1)?;
    let nid = u32::from_str_radix(hex, 16).ok()?;
    match kind {
        "f" => Some(PstId::Folder { slot, nid }),
        "m" => Some(PstId::Mail { slot, nid }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_go_round() {
        assert_eq!(parse_id(&folder_id(3, 0x8022)), Some(PstId::Folder { slot: 3, nid: 0x8022 }));
        assert_eq!(parse_id(&message_id(0, 0x200024)), Some(PstId::Mail { slot: 0, nid: 0x200024 }));
        for bad in ["", "pst:", "pst:x:f1", "pst:1:q1", "pst:1:f", "pst:1:fzz", "archive:1"] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }
}
