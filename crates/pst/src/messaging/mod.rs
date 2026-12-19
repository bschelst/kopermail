// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The messaging layer ([MS-PST] 2.4): the store, folders with their tables, messages
//! with recipients and attachments, and the named property map.

mod message;
mod named;
mod text;

use std::path::Path;
use std::sync::Arc;

pub use message::{Attachment, AttachmentData, Message};
pub use named::{NameMap, NamedProperty, PS_PUBLIC_STRINGS, PropertyName};
pub use text::{codepage_encoding, decode_string8, display_subject, subject_parts};

use crate::error::{Error, Result};
use crate::ltp::node::LtpNode;
use crate::ltp::{Properties, Table, pc};
use crate::ndb::reader::Ndb;
use crate::ndb::{Crypt, Format, nid};

/// PidTagIpmSubTreeEntryId, the entry id of "Top of Personal Folders"
const IPM_SUBTREE_ENTRY_ID: u16 = 0x35E0;
/// a store entry id: 4 flag bytes, the 16 byte store uid and the node id
pub(crate) const ENTRY_ID_LEN: usize = 24;

/// The biggest single value (a body, an attachment) read by default. A writer should
/// not put bigger values in a file it wants to read back with the defaults.
pub const DEFAULT_MAX_VALUE: u64 = 128 << 20;

/// Limits for reading a file that is not trusted.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    /// biggest value, table or attachment read in one go (bytes)
    pub max_value: u64,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { max_value: DEFAULT_MAX_VALUE }
    }
}

/// An opened .pst file. Cheap to clone, all clones share the file.
#[derive(Clone)]
pub struct Pst {
    ndb: Arc<Ndb>,
}

impl Pst {
    pub fn open(path: impl AsRef<Path>) -> Result<Pst> {
        Self::open_with(path, &OpenOptions::default())
    }

    pub fn open_with(path: impl AsRef<Path>, options: &OpenOptions) -> Result<Pst> {
        let ndb = Ndb::open(path.as_ref(), options.max_value)?;
        Ok(Pst { ndb: Arc::new(ndb) })
    }

    pub fn format(&self) -> Format {
        self.ndb.format()
    }

    pub fn crypt(&self) -> Crypt {
        self.ndb.crypt()
    }

    fn node(&self, id: u32) -> Result<LtpNode> {
        let e = self.ndb.node(id)?;
        LtpNode::load(&self.ndb, e.bid_data, e.bid_sub)
    }

    /// The node exists in the node b-tree.
    pub fn has_node(&self, id: u32) -> bool {
        self.ndb.node(id).is_ok()
    }

    /// Parent folder of a folder or message node as the node b-tree has it.
    pub fn parent_of(&self, id: u32) -> Result<u32> {
        Ok(self.ndb.node(id)?.parent)
    }

    pub fn store_properties(&self) -> Result<Properties> {
        pc::read(&self.node(nid::MESSAGE_STORE)?, None)
    }

    /// The node id of the IPM subtree, the top of the folders a user sees.
    pub fn ipm_subtree(&self) -> Result<u32> {
        let props = pc::read(&self.node(nid::MESSAGE_STORE)?, Some(&[IPM_SUBTREE_ENTRY_ID]))?;
        let id = props.get(IPM_SUBTREE_ENTRY_ID).and_then(|v| v.as_bytes()).ok_or(Error::NotFound("ipm subtree"))?;
        entry_id_nid(id).ok_or(Error::Corrupt("ipm subtree entry id"))
    }

    pub fn folder_properties(&self, folder: u32) -> Result<Properties> {
        pc::read(&self.node(folder)?, None)
    }

    fn table(&self, folder: u32, kind: u8) -> Result<Option<Table>> {
        match self.ndb.node(nid::with_kind(folder, kind)) {
            Ok(e) => Table::read(LtpNode::load(&self.ndb, e.bid_data, e.bid_sub)?).map(Some),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The subfolders of a folder; None when the folder has no such table.
    pub fn hierarchy_table(&self, folder: u32) -> Result<Option<Table>> {
        self.table(folder, nid::TYPE_HIERARCHY_TABLE)
    }

    /// The messages of a folder.
    pub fn contents_table(&self, folder: u32) -> Result<Option<Table>> {
        self.table(folder, nid::TYPE_CONTENTS_TABLE)
    }

    /// The hidden (associated) messages of a folder.
    pub fn assoc_contents_table(&self, folder: u32) -> Result<Option<Table>> {
        self.table(folder, nid::TYPE_ASSOC_CONTENTS_TABLE)
    }

    /// Only the listed properties of a message, cheap for a list.
    pub fn message_properties(&self, message: u32, ids: &[u16]) -> Result<Properties> {
        pc::read(&self.node(message)?, Some(ids))
    }

    /// A message with all its properties; recipients and attachments on demand.
    pub fn message(&self, message: u32) -> Result<Message> {
        let e = self.ndb.node(message)?;
        Message::load(&self.ndb, e.bid_data, e.bid_sub)
    }

    /// The named property map of the store.
    pub fn named_properties(&self) -> Result<NameMap> {
        NameMap::read(&pc::read(&self.node(nid::NAME_TO_ID_MAP)?, None)?)
    }
}

/// The node id in a store entry id (the last 4 bytes).
pub fn entry_id_nid(id: &[u8]) -> Option<u32> {
    if id.len() != ENTRY_ID_LEN {
        return None;
    }
    Some(u32::from_le_bytes([id[20], id[21], id[22], id[23]]))
}
