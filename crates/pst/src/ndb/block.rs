// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Blocks ([MS-PST] 2.2.2.8): one block with its trailer checked, and data trees of
//! XBLOCKs and XXBLOCKs read into the list of their data blocks.

use super::reader::Ndb;
use super::{BID_RESERVED, Format, is_internal};
use crate::crc::crc32;
use crate::crypt;
use crate::error::{Error, Result};
use crate::le::{u8_at, u16_at, u32_at, uint_at};

/// btype of XBLOCK/XXBLOCK and of SLBLOCK/SIBLOCK
pub(crate) const BTYPE_XBLOCK: u8 = 0x01;
pub(crate) const BTYPE_SUBNODE: u8 = 0x02;

/// Bytes a block takes in the file: data and trailer, rounded up to 64.
pub(crate) fn block_size(format: Format, cb: usize) -> usize {
    (cb + format.trailer_size()).div_ceil(64) * 64
}

/// What a data tree walk has seen so far, checked against the top lcbTotal.
struct Walk {
    /// blocks named so far: a tree names no block twice
    seen: std::collections::HashSet<u64>,
    total: u64,
    lcb: Option<u64>,
    blocks: usize,
    max_blocks: usize,
}

impl Ndb {
    /// The data of one block, its trailer and crc checked and an external block decoded.
    pub(crate) fn block(&self, bid: u64) -> Result<Vec<u8>> {
        let format = self.format();
        let entry = self.block_entry(bid)?;
        let cb = usize::from(entry.cb);
        if cb > format.max_block_data() {
            return Err(Error::Corrupt("block size"));
        }
        let size = block_size(format, cb);
        let mut buf = self.read_at(entry.bref.ib, size)?;
        let t = size - format.trailer_size();
        let (crc, tbid) = if format.wide() {
            (u32_at(&buf, t + 4, "block trailer")?, uint_at(&buf, t + 8, true, "block trailer")?)
        } else {
            (u32_at(&buf, t + 8, "block trailer")?, uint_at(&buf, t + 4, false, "block trailer")?)
        };
        if usize::from(u16_at(&buf, t, "block trailer")?) != cb {
            return Err(Error::Corrupt("block trailer size"));
        }
        if tbid & !BID_RESERVED != bid & !BID_RESERVED {
            return Err(Error::Corrupt("block trailer has another id"));
        }
        buf.truncate(cb);
        let internal = is_internal(bid);
        if crc32(&buf) != crc {
            // the crc is of the bytes as stored; a file that took it over the plain
            // bytes is let through too
            let mut plain = buf.clone();
            if !internal {
                crypt::decode(self.crypt(), bid, &mut plain);
            }
            if internal || crc32(&plain) != crc {
                return Err(Error::Crc("block"));
            }
            return Ok(plain);
        }
        if !internal {
            crypt::decode(self.crypt(), bid, &mut buf);
        }
        Ok(buf)
    }

    /// The data blocks of a node or subnode in order: one block, or the leafs of an
    /// XBLOCK / XXBLOCK tree. All together at most `max_value` bytes.
    pub(crate) fn stream_blocks(&self, bid: u64) -> Result<Vec<Vec<u8>>> {
        if bid == 0 {
            return Ok(Vec::new());
        }
        if !is_internal(bid) {
            return Ok(vec![self.block(bid)?]);
        }
        let mut out = Vec::new();
        self.walk_tree(bid, &mut |b| out.push(b))?;
        Ok(out)
    }

    fn walk_tree(&self, bid: u64, sink: &mut dyn FnMut(Vec<u8>)) -> Result<()> {
        let mut walk = Walk { seen: Default::default(), total: 0, lcb: None, blocks: 0, max_blocks: 0 };
        self.tree(bid, 2, sink, &mut walk)?;
        if Some(walk.total) != walk.lcb {
            return Err(Error::Corrupt("data tree size"));
        }
        Ok(())
    }

    /// One XBLOCK (level 1) or XXBLOCK (level 2), its data blocks put in `out`.
    fn tree(&self, bid: u64, max_level: u8, out: &mut dyn FnMut(Vec<u8>), walk: &mut Walk) -> Result<()> {
        let format = self.format();
        let b = self.block(bid)?;
        if u8_at(&b, 0, "xblock")? != BTYPE_XBLOCK {
            return Err(Error::Corrupt("not a data tree block"));
        }
        let level = u8_at(&b, 1, "xblock")?;
        if level == 0 || level > max_level {
            return Err(Error::Corrupt("data tree level"));
        }
        let count = usize::from(u16_at(&b, 2, "xblock")?);
        let lcb = u32_at(&b, 4, "xblock")?;
        if u64::from(lcb) > self.max_value {
            return Err(Error::TooLarge("value in the data file"));
        }
        if walk.lcb.is_none() {
            // a sane tree has full blocks, so the block count follows from the size
            walk.lcb = Some(u64::from(lcb));
            walk.max_blocks = (lcb as usize) / 1024 + 16;
        }
        let w = format.id_size();
        for i in 0..count {
            let child = uint_at(&b, 8 + i * w, format.wide(), "xblock")?;
            if !walk.seen.insert(child & !BID_RESERVED) {
                return Err(Error::Corrupt("data tree names a block twice"));
            }
            if level == 2 {
                if !is_internal(child) {
                    return Err(Error::Corrupt("xxblock points to data"));
                }
                self.tree(child, 1, out, walk)?;
            } else {
                if is_internal(child) {
                    return Err(Error::Corrupt("xblock points to an inner block"));
                }
                let data = self.block(child)?;
                walk.total = walk.total.saturating_add(data.len() as u64);
                walk.blocks += 1;
                if Some(walk.total) > walk.lcb {
                    return Err(Error::Corrupt("data tree bigger then it says"));
                }
                out(data);
            }
            if walk.blocks > walk.max_blocks {
                return Err(Error::Corrupt("data tree bigger then it says"));
            }
        }
        Ok(())
    }

    /// Size of a stream from its top block only (lcbTotal of a data tree).
    pub(crate) fn stream_size(&self, bid: u64) -> Result<u64> {
        if bid == 0 {
            return Ok(0);
        }
        if !is_internal(bid) {
            return Ok(u64::from(self.block_entry(bid)?.cb));
        }
        let b = self.block(bid)?;
        if u8_at(&b, 0, "xblock")? != BTYPE_XBLOCK {
            return Err(Error::Corrupt("not a data tree block"));
        }
        Ok(u64::from(u32_at(&b, 4, "xblock")?))
    }

    /// A node or subnode stream as one buffer, filled in place (no second copy).
    pub(crate) fn stream(&self, bid: u64) -> Result<Vec<u8>> {
        if bid == 0 {
            return Ok(Vec::new());
        }
        if !is_internal(bid) {
            return self.block(bid);
        }
        let size = self.stream_size(bid)?;
        if size > self.max_value {
            return Err(Error::TooLarge("value in the data file"));
        }
        let mut out = Vec::with_capacity(size as usize);
        self.walk_tree(bid, &mut |b| out.extend_from_slice(&b))?;
        Ok(out)
    }
}
