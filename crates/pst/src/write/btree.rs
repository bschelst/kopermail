// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing the NBT and BBT ([MS-PST] 2.2.2.7.7): full leaf pages of sorted entries,
//! then index pages on top until one root page is left.

use super::blocks::BlockEntry;
use super::space::{PAGE, Space};
use crate::crc::crc32;
use crate::error::{Error, Result};
use crate::ndb::btree::{NbtEntry, PTYPE_BBT, PTYPE_NBT};
use crate::ndb::{Bref, MAX_BT_LEVEL, signature};

/// entry area of a Unicode BTPAGE
const AREA: usize = 488;
const BTENTRY: usize = 24;

/// Page ids come from their own counter, one by one.
pub(crate) struct PageIds {
    pub(crate) next: u64,
}

impl PageIds {
    fn take(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }
}

/// A 512 byte page with its trailer: crc over the first 496 bytes, signature of ib and bid.
pub(crate) fn page_bytes(mut body: Vec<u8>, ptype: u8, ib: u64, bid: u64, signed: bool) -> Vec<u8> {
    body.resize(PAGE as usize, 0);
    let sig = if signed { signature(ib, bid) } else { 0 };
    let crc = crc32(&body[..496]);
    body[496] = ptype;
    body[497] = ptype;
    body[498..500].copy_from_slice(&sig.to_le_bytes());
    body[500..504].copy_from_slice(&crc.to_le_bytes());
    body[504..512].copy_from_slice(&bid.to_le_bytes());
    body
}

fn write_page(space: &mut Space, ids: &mut PageIds, ptype: u8, entries: &[Vec<u8>], size: usize, max: usize, level: u8) -> Result<Bref> {
    let mut body = Vec::with_capacity(PAGE as usize);
    for e in entries {
        body.extend_from_slice(e);
    }
    body.resize(AREA, 0);
    body.extend_from_slice(&[entries.len() as u8, max as u8, size as u8, level, 0, 0, 0, 0]);
    let ib = space.alloc(PAGE, PAGE)?;
    let bid = ids.take();
    space.write(ib, &page_bytes(body, ptype, ib, bid, true))?;
    Ok(Bref { bid, ib })
}

/// Pages for sorted (key, entry) pairs; gives the root.
fn tree(space: &mut Space, ids: &mut PageIds, ptype: u8, leafs: &[(u64, Vec<u8>)], size: usize) -> Result<Bref> {
    let max = AREA / size;
    let mut level: Vec<(u64, Bref)> = Vec::new();
    let groups: Vec<&[(u64, Vec<u8>)]> = if leafs.is_empty() { vec![&[]] } else { leafs.chunks(max).collect() };
    for group in groups {
        let entries: Vec<Vec<u8>> = group.iter().map(|(_, e)| e.clone()).collect();
        let key = group.first().map_or(0, |g| g.0);
        level.push((key, write_page(space, ids, ptype, &entries, size, max, 0)?));
    }
    let mut depth = 0u8;
    while level.len() > 1 {
        depth += 1;
        if depth > MAX_BT_LEVEL {
            return Err(Error::TooLarge("b-tree"));
        }
        let mut up = Vec::new();
        for group in level.chunks(AREA / BTENTRY) {
            let entries: Vec<Vec<u8>> = group.iter().map(|(k, b)| [k.to_le_bytes(), b.bid.to_le_bytes(), b.ib.to_le_bytes()].concat()).collect();
            up.push((group[0].0, write_page(space, ids, ptype, &entries, BTENTRY, AREA / BTENTRY, depth)?));
        }
        level = up;
    }
    Ok(level[0].1)
}

pub(crate) fn write_nbt(space: &mut Space, ids: &mut PageIds, nodes: &mut [NbtEntry]) -> Result<Bref> {
    nodes.sort_by_key(|n| n.nid);
    if nodes.windows(2).any(|w| w[0].nid == w[1].nid) {
        return Err(Error::Invalid("two nodes with the same id"));
    }
    let leafs: Vec<(u64, Vec<u8>)> = nodes
        .iter()
        .map(|n| {
            let e = [u64::from(n.nid).to_le_bytes(), n.bid_data.to_le_bytes(), n.bid_sub.to_le_bytes(), u64::from(n.parent).to_le_bytes()].concat();
            (u64::from(n.nid), e)
        })
        .collect();
    tree(space, ids, PTYPE_NBT, &leafs, 32)
}

pub(crate) fn write_bbt(space: &mut Space, ids: &mut PageIds, blocks: &mut [BlockEntry]) -> Result<Bref> {
    blocks.sort_by_key(|b| b.bref.bid);
    let leafs: Vec<(u64, Vec<u8>)> = blocks
        .iter()
        .map(|b| {
            let mut e = [b.bref.bid.to_le_bytes(), b.bref.ib.to_le_bytes()].concat();
            e.extend_from_slice(&b.cb.to_le_bytes());
            // cRef 2: the bbt entry itself and the one that points to it ([MS-PST] 2.2.2.7.7.3.1)
            e.extend_from_slice(&2u16.to_le_bytes());
            e.extend_from_slice(&[0; 4]);
            (b.bref.bid, e)
        })
        .collect();
    tree(space, ids, PTYPE_BBT, &leafs, 24)
}
