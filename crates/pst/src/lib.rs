// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Outlook data files (.pst), written from the public [MS-PST] spec.
//!
//! Three layers like the spec has them:
//! - `ndb`: header, the node and block b-trees, blocks, data trees and subnodes
//! - `ltp`: heap-on-node, b-tree-on-heap, property contexts and table contexts
//! - `messaging`: the store, folders, mails, recipients, attachments, named props
//!
//! Reading works on ANSI and Unicode files with every encoding the spec knows.
//! Writing makes a new Unicode file (see [`write::Writer`]).
//!
//! The input file is never trusted: every offset and size is checked, trees have a
//! depth limit and nothing bigger then [`OpenOptions::max_value`] is read in one go.

#![forbid(unsafe_code)]

mod crc;
mod crypt;
mod error;
mod le;
mod ltp;
mod messaging;
mod ndb;
pub mod write;

pub use crc::crc32;
pub use error::{Error, Result};
pub use ltp::{Column, Properties, PropertyValue, Row, Table, prop_type};
pub use messaging::{
    Attachment, AttachmentData, DEFAULT_MAX_VALUE, Message, NameMap, NamedProperty, OpenOptions, PS_PUBLIC_STRINGS, PropertyName, Pst,
    codepage_encoding,
    decode_string8, display_subject, entry_id_nid, subject_parts,
};
pub use ndb::{Crypt, Format, nid};
