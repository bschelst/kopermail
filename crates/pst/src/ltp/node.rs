// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A node seen by the LTP layer: its data as a heap and its subnodes, so an HNID can be
//! turned into bytes ([MS-PST] 2.3.3.2).

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use super::heap::Heap;
use super::value::PropertyValue;
use crate::error::{Error, Result};
use crate::ndb::reader::Ndb;
use crate::ndb::subnode::{SubEntry, SubMap};

/// one read may take its max value size this many times (body, html and rtf of one
/// big mail fit, the same 128 MB value a 1000 times not)
const BUDGET_TIMES: u64 = 2;

/// What one read may still allocate: all values of one PC read, or one table cell, or
/// one attachment data. Made new for every call, so a table that lives long and gives
/// many cells does not run dry; within one call many properties that point to the
/// same big HNID can not add up to terabytes.
pub(crate) struct Budget {
    left: Cell<u64>,
}

impl Budget {
    pub(crate) fn new(bytes: u64) -> Budget {
        Budget { left: Cell::new(bytes) }
    }

    pub(crate) fn for_node(node: &LtpNode) -> Budget {
        Budget::new(node.ndb.max_value.saturating_mul(BUDGET_TIMES))
    }

    pub(crate) fn spend(&self, size: u64) -> Result<()> {
        let left = self.left.get().checked_sub(size).ok_or(Error::TooLarge("values of one read together"))?;
        self.left.set(left);
        Ok(())
    }

    /// A value decoded out of `raw` bytes (taken already): what it holds more then
    /// those bytes is taken too (a multi value of small numbers grows many times).
    pub(crate) fn decoded(&self, v: PropertyValue, raw: usize) -> Result<PropertyValue> {
        self.spend(v.heap_size().saturating_sub(raw as u64))?;
        Ok(v)
    }
}

pub(crate) struct LtpNode {
    pub(crate) ndb: Arc<Ndb>,
    pub(crate) heap: Heap,
    pub(crate) subs: SubMap,
}

impl LtpNode {
    pub(crate) fn load(ndb: &Arc<Ndb>, bid_data: u64, bid_sub: u64) -> Result<LtpNode> {
        let blocks = ndb.stream_blocks(bid_data)?;
        let heap = Heap::parse(blocks)?;
        let subs = ndb.subnodes(bid_sub)?;
        Ok(LtpNode { ndb: ndb.clone(), heap, subs })
    }

    pub(crate) fn load_sub(ndb: &Arc<Ndb>, entry: SubEntry) -> Result<LtpNode> {
        Self::load(ndb, entry.bid_data, entry.bid_sub)
    }

    /// The bytes an HNID points at: a heap item or the stream of a subnode. Its size is
    /// taken from `budget` before anything is read.
    pub(crate) fn hnid_bytes(&self, hnid: u32, budget: &Budget) -> Result<Cow<'_, [u8]>> {
        if hnid & 0x1F == 0 {
            let item = self.heap.item(hnid)?;
            budget.spend(item.len() as u64)?;
            return Ok(Cow::Borrowed(item));
        }
        self.sub_bytes(hnid, budget).map(Cow::Owned)
    }

    /// The stream of subnode `nid`, its size taken from `budget` first.
    pub(crate) fn sub_bytes(&self, nid: u32, budget: &Budget) -> Result<Vec<u8>> {
        let entry = self.subs.get(&nid).ok_or(Error::NotFound("subnode of a value"))?;
        budget.spend(self.ndb.stream_size(entry.bid_data)?)?;
        self.ndb.stream(entry.bid_data)
    }
}
