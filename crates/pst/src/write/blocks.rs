// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing blocks ([MS-PST] 2.2.2.8): data blocks with their trailer, data trees of
//! XBLOCKs / XXBLOCKs for streams over one block, and subnode trees (SLBLOCK, SIBLOCK).

use super::space::Space;
use crate::crc::crc32;
use crate::crypt;
use crate::error::{Error, Result};
use crate::ndb::block::{BTYPE_SUBNODE, BTYPE_XBLOCK, block_size};
use crate::ndb::{BID_INTERNAL, Bref, Crypt, Format, signature};

const FORMAT: Format = Format::Unicode;
/// data of one block in a Unicode file
pub(crate) const BLOCK_DATA: usize = 8176;
/// bids in one XBLOCK / XXBLOCK: (8176 - 8) / 8
const X_FANOUT: usize = 1021;
/// SLENTRYs in one SLBLOCK and SIENTRYs in one SIBLOCK
const SL_FANOUT: usize = 340;
const SI_FANOUT: usize = 510;
/// lcbTotal is 32 bits
const MAX_STREAM: u64 = u32::MAX as u64;

/// A leaf entry of the BBT to be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockEntry {
    pub(crate) bref: Bref,
    pub(crate) cb: u16,
}

/// One subnode of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubRef {
    pub(crate) nid: u32,
    pub(crate) bid_data: u64,
    pub(crate) bid_sub: u64,
}

pub(crate) struct Blocks {
    pub(crate) space: Space,
    crypt: Crypt,
    /// the next block bid counter, bids step by 4
    next_bid: u64,
    pub(crate) entries: Vec<BlockEntry>,
}

impl Blocks {
    pub(crate) fn new(space: Space, crypt: Crypt) -> Blocks {
        Blocks { space, crypt, next_bid: 1, entries: Vec::new() }
    }

    /// bidNextB for the header
    pub(crate) fn next_bid(&self) -> u64 {
        self.next_bid << 2
    }

    /// One block. External data is encoded, internal blocks never are.
    pub(crate) fn block(&mut self, data: &[u8], internal: bool) -> Result<u64> {
        if data.len() > BLOCK_DATA {
            return Err(Error::Invalid("block data too big"));
        }
        let bid = (self.next_bid << 2) | if internal { BID_INTERNAL } else { 0 };
        self.next_bid += 1;
        let size = block_size(FORMAT, data.len());
        let ib = self.space.alloc(size as u64, 64)?;
        let mut buf = vec![0u8; size];
        buf[..data.len()].copy_from_slice(data);
        if !internal {
            crypt::encode(self.crypt, bid, &mut buf[..data.len()]);
        }
        let crc = crc32(&buf[..data.len()]);
        let t = size - 16;
        buf[t..t + 2].copy_from_slice(&(data.len() as u16).to_le_bytes());
        buf[t + 2..t + 4].copy_from_slice(&signature(ib, bid).to_le_bytes());
        buf[t + 4..t + 8].copy_from_slice(&crc.to_le_bytes());
        buf[t + 8..t + 16].copy_from_slice(&bid.to_le_bytes());
        self.space.write(ib, &buf)?;
        self.entries.push(BlockEntry { bref: Bref { bid, ib }, cb: data.len() as u16 });
        Ok(bid)
    }

    /// A stream cut in full blocks; 0 for no data.
    pub(crate) fn stream(&mut self, data: &[u8]) -> Result<u64> {
        if data.is_empty() {
            return Ok(0);
        }
        let parts: Vec<&[u8]> = data.chunks(BLOCK_DATA).collect();
        self.tree(&parts)
    }

    /// Data blocks as given (a heap keeps its own block cuts), with a data tree over
    /// them when there is more then one.
    pub(crate) fn tree(&mut self, parts: &[&[u8]]) -> Result<u64> {
        let total: u64 = parts.iter().map(|p| p.len() as u64).sum();
        if total > MAX_STREAM {
            return Err(Error::TooLarge("stream over 4 GB"));
        }
        if parts.len() == 1 {
            return self.block(parts[0], false);
        }
        if parts.len() > X_FANOUT * X_FANOUT {
            return Err(Error::TooLarge("stream"));
        }
        let mut level1 = Vec::new();
        for group in parts.chunks(X_FANOUT) {
            let mut bids = Vec::with_capacity(group.len());
            for p in group {
                bids.push(self.block(p, false)?);
            }
            let lcb: u64 = group.iter().map(|p| p.len() as u64).sum();
            level1.push((self.xblock(1, &bids, lcb)?, lcb));
        }
        if level1.len() == 1 {
            return Ok(level1[0].0);
        }
        let bids: Vec<u64> = level1.iter().map(|x| x.0).collect();
        self.xblock(2, &bids, total)
    }

    fn xblock(&mut self, level: u8, bids: &[u64], lcb: u64) -> Result<u64> {
        let mut b = Vec::with_capacity(8 + bids.len() * 8);
        b.extend_from_slice(&[BTYPE_XBLOCK, level]);
        b.extend_from_slice(&(bids.len() as u16).to_le_bytes());
        b.extend_from_slice(&(lcb as u32).to_le_bytes());
        for bid in bids {
            b.extend_from_slice(&bid.to_le_bytes());
        }
        self.block(&b, true)
    }

    /// The subnode tree of a node; 0 when it has none.
    pub(crate) fn subnodes(&mut self, subs: &mut [SubRef]) -> Result<u64> {
        if subs.is_empty() {
            return Ok(0);
        }
        subs.sort_by_key(|s| s.nid);
        if subs.windows(2).any(|w| w[0].nid == w[1].nid) {
            return Err(Error::Invalid("two subnodes with the same id"));
        }
        let mut sls = Vec::new();
        for group in subs.chunks(SL_FANOUT) {
            let mut b = vec![BTYPE_SUBNODE, 0];
            b.extend_from_slice(&(group.len() as u16).to_le_bytes());
            b.extend_from_slice(&[0; 4]);
            for s in group {
                b.extend_from_slice(&u64::from(s.nid).to_le_bytes());
                b.extend_from_slice(&s.bid_data.to_le_bytes());
                b.extend_from_slice(&s.bid_sub.to_le_bytes());
            }
            sls.push((group[0].nid, self.block(&b, true)?));
        }
        if sls.len() == 1 {
            return Ok(sls[0].1);
        }
        if sls.len() > SI_FANOUT {
            return Err(Error::TooLarge("subnodes of one node"));
        }
        let mut b = vec![BTYPE_SUBNODE, 1];
        b.extend_from_slice(&(sls.len() as u16).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        for (nid, bid) in &sls {
            b.extend_from_slice(&u64::from(*nid).to_le_bytes());
            b.extend_from_slice(&bid.to_le_bytes());
        }
        self.block(&b, true)
    }
}
