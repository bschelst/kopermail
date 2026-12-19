// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The node database layer ([MS-PST] 2.2): header, b-trees of nodes and blocks,
//! blocks, data trees and subnode trees.

pub(crate) mod block;
pub(crate) mod btree;
pub(crate) mod header;
pub(crate) mod reader;
pub(crate) mod subnode;

/// ANSI (the old 32 bit one) or Unicode (64 bit) file ([MS-PST] 2.2.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Ansi,
    Unicode,
}

impl Format {
    pub(crate) fn wide(self) -> bool {
        self == Format::Unicode
    }

    /// size of a BID or IB
    pub(crate) fn id_size(self) -> usize {
        if self.wide() { 8 } else { 4 }
    }

    /// BLOCKTRAILER and PAGETRAILER are the same size
    pub(crate) fn trailer_size(self) -> usize {
        if self.wide() { 16 } else { 12 }
    }

    /// most bytes of data one block can hold ([MS-PST] 2.2.2.8.3.2)
    pub(crate) fn max_block_data(self) -> usize {
        MAX_BLOCK - self.trailer_size()
    }
}

/// How data blocks are encoded (bCryptMethod, [MS-PST] 2.2.2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Crypt {
    #[default]
    None,
    Permute,
    Cyclic,
}

impl Crypt {
    pub(crate) fn from_byte(b: u8) -> Option<Crypt> {
        match b {
            0 => Some(Crypt::None),
            1 => Some(Crypt::Permute),
            2 => Some(Crypt::Cyclic),
            _ => None,
        }
    }

    pub(crate) fn byte(self) -> u8 {
        match self {
            Crypt::None => 0,
            Crypt::Permute => 1,
            Crypt::Cyclic => 2,
        }
    }
}

pub(crate) const PAGE: usize = 512;
pub(crate) const MAX_BLOCK: usize = 8192;
/// a b-tree has at most 8 intermediate levels ([MS-PST] 2.2.2.7.7)
pub(crate) const MAX_BT_LEVEL: u8 = 8;

/// BID bit 0 is reserved, bit 1 marks an internal block ([MS-PST] 2.2.2.2)
pub(crate) const BID_RESERVED: u64 = 1;
pub(crate) const BID_INTERNAL: u64 = 2;

pub(crate) fn is_internal(bid: u64) -> bool {
    bid & BID_INTERNAL != 0
}

/// The block / page signature of [MS-PST] 5.5.
pub(crate) fn signature(ib: u64, bid: u64) -> u16 {
    let x = ib ^ bid;
    ((x >> 16) as u16) ^ (x as u16)
}

/// A BREF: the id of a block or page and where it is in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Bref {
    pub(crate) bid: u64,
    pub(crate) ib: u64,
}

/// Node ids ([MS-PST] 2.2.2.1, 2.4.1): the type is in the low 5 bits.
pub mod nid {
    pub const TYPE_HID: u8 = 0x00;
    pub const TYPE_INTERNAL: u8 = 0x01;
    pub const TYPE_NORMAL_FOLDER: u8 = 0x02;
    pub const TYPE_SEARCH_FOLDER: u8 = 0x03;
    pub const TYPE_NORMAL_MESSAGE: u8 = 0x04;
    pub const TYPE_ATTACHMENT: u8 = 0x05;
    pub const TYPE_ASSOC_MESSAGE: u8 = 0x08;
    pub const TYPE_HIERARCHY_TABLE: u8 = 0x0D;
    pub const TYPE_CONTENTS_TABLE: u8 = 0x0E;
    pub const TYPE_ASSOC_CONTENTS_TABLE: u8 = 0x0F;
    pub const TYPE_SEARCH_CONTENTS_TABLE: u8 = 0x10;
    pub const TYPE_ATTACHMENT_TABLE: u8 = 0x11;
    pub const TYPE_RECIPIENT_TABLE: u8 = 0x12;
    pub const TYPE_LTP: u8 = 0x1F;

    pub const MESSAGE_STORE: u32 = 0x21;
    pub const NAME_TO_ID_MAP: u32 = 0x61;
    pub const NORMAL_FOLDER_TEMPLATE: u32 = 0xA1;
    pub const SEARCH_FOLDER_TEMPLATE: u32 = 0xC1;
    pub const ROOT_FOLDER: u32 = 0x122;
    pub const SEARCH_MANAGEMENT_QUEUE: u32 = 0x1E1;
    pub const SEARCH_ACTIVITY_LIST: u32 = 0x201;
    pub const SEARCH_DOMAIN_OBJECT: u32 = 0x261;
    pub const HIERARCHY_TABLE_TEMPLATE: u32 = 0x60D;
    pub const CONTENTS_TABLE_TEMPLATE: u32 = 0x60E;
    pub const ASSOC_CONTENTS_TABLE_TEMPLATE: u32 = 0x60F;
    pub const SEARCH_CONTENTS_TABLE_TEMPLATE: u32 = 0x610;
    /// the attachment table: the template node and the subnode in a mail
    pub const ATTACHMENT_TABLE: u32 = 0x671;
    /// the recipient table: the template node and the subnode in a mail
    pub const RECIPIENT_TABLE: u32 = 0x692;

    /// The type part of a node id.
    pub fn kind(nid: u32) -> u8 {
        (nid & 0x1F) as u8
    }

    /// The index part of a node id.
    pub fn index(nid: u32) -> u32 {
        nid >> 5
    }

    /// A node id from type and index (the index is cut to 27 bits).
    pub fn make(kind: u8, index: u32) -> u32 {
        ((index & 0x07FF_FFFF) << 5) | u32::from(kind & 0x1F)
    }

    /// The same object with another type: a folder pc to its tables and back.
    pub fn with_kind(nid: u32, kind: u8) -> u32 {
        make(kind, index(nid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nids_split_and_join() {
        assert_eq!(nid::kind(0x122), nid::TYPE_NORMAL_FOLDER);
        assert_eq!(nid::with_kind(0x122, nid::TYPE_HIERARCHY_TABLE), 0x12D);
        assert_eq!(nid::make(nid::TYPE_NORMAL_MESSAGE, 0x10000), 0x20_0004);
        assert_eq!(nid::index(0x8022), 0x401);
    }

    #[test]
    fn signature_xors_halves() {
        assert_eq!(signature(0, 0), 0);
        assert_eq!(signature(0x1_0000, 0), 1);
        assert_eq!(signature(0x5000, 0x4), 0x5004);
    }
}
