// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Messages ([MS-PST] 2.4.5): a PC with the recipient and attachment tables and the
//! attachment objects as subnodes. An embedded message is again a message node, in
//! a subnode of its attachment ([MS-PST] 2.4.6.2).

use std::sync::Arc;

use crate::error::{Error, Result};
use crate::ltp::node::{Budget, LtpNode};
use crate::ltp::{Properties, PropertyValue, Table, pc, prop_type};
use crate::ndb::nid;
use crate::ndb::reader::Ndb;
use crate::ndb::subnode::SubMap;

/// PidTagAttachDataBinary / PidTagAttachDataObject share this id
const ATTACH_DATA: u16 = 0x3701;
/// PidTagAttachMethod: 1 by value, 5 embedded message, 6 OLE
const ATTACH_METHOD: u16 = 0x3705;
const ATTACH_EMBEDDED: i32 = 5;

/// A message and its subnodes.
#[derive(Clone)]
pub struct Message {
    ndb: Arc<Ndb>,
    props: Properties,
    subs: Arc<SubMap>,
    /// the data and subnode blocks it was read from
    blocks: (u64, u64),
}

impl Message {
    pub(crate) fn load(ndb: &Arc<Ndb>, bid_data: u64, bid_sub: u64) -> Result<Message> {
        let node = LtpNode::load(ndb, bid_data, bid_sub)?;
        let props = pc::read(&node, None)?;
        Ok(Message { ndb: ndb.clone(), props, subs: Arc::new(node.subs), blocks: (bid_data, bid_sub) })
    }

    pub fn properties(&self) -> &Properties {
        &self.props
    }

    /// Where the message lives in the file. Two messages with the same value are the
    /// same data, so a walk over attached mails can see it comes round.
    pub fn data_id(&self) -> (u64, u64) {
        self.blocks
    }

    fn sub_table(&self, id: u32) -> Result<Option<Table>> {
        match self.subs.get(&id) {
            Some(e) => Table::read(LtpNode::load_sub(&self.ndb, *e)?).map(Some),
            None => Ok(None),
        }
    }

    /// The recipients (To, Cc, Bcc); None when the message has no table.
    pub fn recipient_table(&self) -> Result<Option<Table>> {
        self.sub_table(nid::RECIPIENT_TABLE)
    }

    /// One row per attachment, the row id is the attachment node id.
    pub fn attachment_table(&self) -> Result<Option<Table>> {
        self.sub_table(nid::ATTACHMENT_TABLE)
    }

    /// The attachment objects among the subnodes of the message ([MS-PST] 2.4.6.2), also
    /// those the attachment table does not list.
    pub fn attachment_nodes(&self) -> Vec<u32> {
        self.subs.keys().copied().filter(|id| nid::kind(*id) == nid::TYPE_ATTACHMENT).collect()
    }

    /// One attachment by the row id of the attachment table. Its data is read only
    /// when asked for.
    pub fn attachment(&self, id: u32) -> Result<Attachment> {
        let e = self.subs.get(&id).ok_or(Error::NotFound("attachment"))?;
        let node = LtpNode::load_sub(&self.ndb, *e)?;
        let mut data = None;
        let mut props = Properties::default();
        let budget = Budget::for_node(&node);
        for (pid, ptype, raw) in pc::records(&node.heap)? {
            if pid == ATTACH_DATA {
                data = Some((ptype, raw));
            } else {
                props.insert(pid, pc::value(&node, ptype, raw, &budget)?);
            }
        }
        Ok(Attachment { node: Arc::new(node), props, data })
    }
}

/// What an attachment holds.
pub enum AttachmentData {
    /// no data (a link, or an empty attachment)
    None,
    Binary(Vec<u8>),
    /// an attached mail, with its own recipients and attachments
    Message(Box<Message>),
}

pub struct Attachment {
    node: Arc<LtpNode>,
    /// all properties but the data
    props: Properties,
    /// type and raw record of the data property
    data: Option<(u16, u32)>,
}

impl Attachment {
    /// The properties without the data itself.
    pub fn properties(&self) -> &Properties {
        &self.props
    }

    fn embedded(&self, raw: u32) -> Result<(u32, u32)> {
        match pc::value(&self.node, prop_type::OBJECT, raw, &Budget::for_node(&self.node))? {
            PropertyValue::Object { nid, size } => Ok((nid, size)),
            _ => Err(Error::Corrupt("attachment object")),
        }
    }

    /// Bytes of the data, without reading it: from the heap or the top block of its tree.
    pub fn data_size(&self) -> Result<u64> {
        match self.data {
            Some((prop_type::BINARY, raw)) if raw & 0x1F == 0 => Ok(self.node.heap.item(raw)?.len() as u64),
            Some((prop_type::BINARY, raw)) => {
                let e = self.node.subs.get(&raw).ok_or(Error::NotFound("attachment data"))?;
                self.node.ndb.stream_size(e.bid_data)
            }
            Some((prop_type::OBJECT, raw)) => self.embedded(raw).map(|(_, size)| u64::from(size)),
            _ => Ok(0),
        }
    }

    /// The data of the attachment: bytes, or the embedded message.
    pub fn data(&self) -> Result<AttachmentData> {
        let method = self.props.get(ATTACH_METHOD).and_then(PropertyValue::as_i32);
        let budget = Budget::for_node(&self.node);
        match self.data {
            Some((prop_type::BINARY, raw)) => Ok(AttachmentData::Binary(self.node.hnid_bytes(raw, &budget)?.into_owned())),
            Some((prop_type::OBJECT, raw)) => {
                let (nid, _) = self.embedded(raw)?;
                let e = self.node.subs.get(&nid).ok_or(Error::NotFound("embedded message"))?;
                if method.is_some_and(|m| m != ATTACH_EMBEDDED) {
                    // an OLE object in a subnode: give its bytes
                    return Ok(AttachmentData::Binary(self.node.sub_bytes(nid, &budget)?));
                }
                Message::load(&self.node.ndb, e.bid_data, e.bid_sub).map(|m| AttachmentData::Message(Box::new(m)))
            }
            _ => Ok(AttachmentData::None),
        }
    }
}
