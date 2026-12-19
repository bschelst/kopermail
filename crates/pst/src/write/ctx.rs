// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What all node writers share: the blocks, the node id counters and the node b-tree
//! entries to be.

use super::blocks::{Blocks, SubRef};
use super::heap::HeapBuilder;
use crate::error::{Error, Result};
use crate::ltp::heap::MAX_ITEM;
use crate::ndb::btree::NbtEntry;
use crate::ndb::nid;

/// The data and subnodes of a written node.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NodeOut {
    pub(crate) bid_data: u64,
    pub(crate) bid_sub: u64,
}

pub(crate) struct Ctx {
    pub(crate) blocks: Blocks,
    /// next free index per node type (the rgnid of the header)
    pub(crate) counters: [u32; 32],
    pub(crate) nodes: Vec<NbtEntry>,
}

/// First index per type when a file is new ([MS-PST] 2.2.2.6 rgnid).
fn first_counters() -> [u32; 32] {
    let mut c = [0x400u32; 32];
    c[usize::from(nid::TYPE_SEARCH_FOLDER)] = 0x4000;
    c[usize::from(nid::TYPE_NORMAL_MESSAGE)] = 0x10000;
    c[usize::from(nid::TYPE_ASSOC_MESSAGE)] = 0x8000;
    c
}

/// A subnode id that is new in this subnode tree. Subnode ids are local to their node
/// and dont come from the rgnid counters ([MS-PST] 2.6.1.2.2); every id given out here
/// is pushed in `subs` before the next one is asked, so the length counts up.
pub(crate) fn local_nid(subs: &[SubRef], kind: u8) -> Result<u32> {
    let index = u32::try_from(subs.len()).ok().and_then(|n| n.checked_add(0x400)).filter(|n| *n < 0x07FF_FFFF);
    index.map(|n| nid::make(kind, n)).ok_or(Error::TooLarge("subnodes of one node"))
}

impl Ctx {
    pub(crate) fn new(blocks: Blocks) -> Ctx {
        Ctx { blocks, counters: first_counters(), nodes: Vec::new() }
    }

    /// A new node id of type `kind`.
    pub(crate) fn new_nid(&mut self, kind: u8) -> Result<u32> {
        // the counter holds the last index given out, like rgnid ([MS-PST] 2.2.2.6)
        let c = &mut self.counters[usize::from(kind & 0x1F)];
        if *c >= 0x07FF_FFFF {
            return Err(Error::TooLarge("node ids of one type"));
        }
        *c += 1;
        Ok(nid::make(kind, *c))
    }

    /// Makes sure counters stay above an id used by hand.
    pub(crate) fn mark_used(&mut self, id: u32) {
        let c = &mut self.counters[usize::from(nid::kind(id))];
        *c = (*c).max(nid::index(id));
    }

    pub(crate) fn add_node(&mut self, id: u32, out: NodeOut, parent: u32) {
        self.mark_used(id);
        self.nodes.push(NbtEntry { nid: id, bid_data: out.bid_data, bid_sub: out.bid_sub, parent });
    }

    /// The HNID of a value: a heap item when it fits, else a subnode of its own.
    pub(crate) fn hnid(&mut self, heap: &mut HeapBuilder, subs: &mut Vec<SubRef>, bytes: &[u8]) -> Result<u32> {
        if bytes.len() <= MAX_ITEM {
            return heap.alloc(bytes);
        }
        let id = local_nid(subs, nid::TYPE_LTP)?;
        let bid_data = self.blocks.stream(bytes)?;
        subs.push(SubRef { nid: id, bid_data, bid_sub: 0 });
        Ok(id)
    }

    /// Writes a heap as the data of a node, with the subnodes it needs.
    pub(crate) fn heap_node(&mut self, heap: &HeapBuilder, client: u8, root: u32, subs: &mut [SubRef]) -> Result<NodeOut> {
        let blocks = heap.build(client, root);
        let parts: Vec<&[u8]> = blocks.iter().map(Vec::as_slice).collect();
        let bid_data = self.blocks.tree(&parts)?;
        let bid_sub = self.blocks.subnodes(subs)?;
        Ok(NodeOut { bid_data, bid_sub })
    }
}
