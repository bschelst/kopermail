// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Subnode b-trees ([MS-PST] 2.2.2.8.3.3): an SLBLOCK, or an SIBLOCK over SLBLOCKs,
//! read into a map from local node id to its data and subnode blocks.

use std::collections::BTreeMap;

use super::block::BTYPE_SUBNODE;
use super::reader::Ndb;
use super::is_internal;
use crate::error::{Error, Result};
use crate::le::{u8_at, u16_at, uint_at};

/// One subnode: its data block (or tree) and its own subnodes (0 for none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubEntry {
    pub(crate) bid_data: u64,
    pub(crate) bid_sub: u64,
}

pub(crate) type SubMap = BTreeMap<u32, SubEntry>;

impl Ndb {
    /// All subnodes under `bid` (0 gives none).
    pub(crate) fn subnodes(&self, bid: u64) -> Result<SubMap> {
        let mut out = SubMap::new();
        if bid != 0 {
            self.sub_block(bid, 1, &mut out)?;
        }
        Ok(out)
    }

    fn sub_block(&self, bid: u64, max_level: u8, out: &mut SubMap) -> Result<()> {
        if !is_internal(bid) {
            return Err(Error::Corrupt("subnode block not marked internal"));
        }
        let format = self.format();
        let (wide, w) = (format.wide(), format.id_size());
        let b = self.block(bid)?;
        if u8_at(&b, 0, "subnode block")? != BTYPE_SUBNODE {
            return Err(Error::Corrupt("not a subnode block"));
        }
        let level = u8_at(&b, 1, "subnode block")?;
        if level > max_level {
            return Err(Error::Corrupt("subnode block level"));
        }
        let count = usize::from(u16_at(&b, 2, "subnode block")?);
        let start = if wide { 8 } else { 4 };
        if level == 1 {
            // SIENTRY: nid, bid of an SLBLOCK
            for i in 0..count {
                let sl = uint_at(&b, start + i * 2 * w + w, wide, "sientry")?;
                self.sub_block(sl, 0, out)?;
            }
            return Ok(());
        }
        // SLENTRY: nid, data, sub
        for i in 0..count {
            let at = start + i * 3 * w;
            let nid = uint_at(&b, at, wide, "slentry")? as u32;
            let entry = SubEntry { bid_data: uint_at(&b, at + w, wide, "slentry")?, bid_sub: uint_at(&b, at + 2 * w, wide, "slentry")? };
            out.entry(nid).or_insert(entry);
        }
        Ok(())
    }
}
