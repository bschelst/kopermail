// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The node b-tree (NBT) and block b-tree (BBT) of [MS-PST] 2.2.2.7.7: 512 byte pages,
//! looked up from the root in the header. Each step down must be one level lower, so a
//! lookup ends after at most 9 pages whatever the file says.

use super::reader::Ndb;
use super::{BID_RESERVED, Bref, Format, MAX_BT_LEVEL, PAGE};
use crate::crc::crc32;
use crate::error::{Error, Result};
use crate::le::{u8_at, u16_at, u32_at, uint_at};

pub(crate) const PTYPE_BBT: u8 = 0x80;
pub(crate) const PTYPE_NBT: u8 = 0x81;

/// A leaf entry of the NBT ([MS-PST] 2.2.2.7.7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NbtEntry {
    pub(crate) nid: u32,
    pub(crate) bid_data: u64,
    pub(crate) bid_sub: u64,
    pub(crate) parent: u32,
}

/// A leaf entry of the BBT ([MS-PST] 2.2.2.7.7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BbtEntry {
    pub(crate) bref: Bref,
    pub(crate) cb: u16,
}

/// The parsed fixed part of a BTPAGE.
pub(crate) struct BtPage {
    pub(crate) bytes: std::sync::Arc<[u8]>,
    pub(crate) count: usize,
    pub(crate) size: usize,
    pub(crate) level: u8,
}

/// Size of the entry area and where the cEnt.. bytes are.
pub(crate) fn page_area(format: Format) -> usize {
    if format.wide() { 488 } else { 496 }
}

/// Checks the page trailer (type, crc, bid) and reads the counts.
pub(crate) fn read_page(ndb: &Ndb, bref: Bref, ptype: u8) -> Result<BtPage> {
    let format = ndb.format();
    let bytes = ndb.page_bytes(bref.ib)?;
    let t = PAGE - format.trailer_size();
    if u8_at(&bytes, t, "page")? != ptype || u8_at(&bytes, t + 1, "page")? != ptype {
        return Err(Error::Corrupt("b-tree page of the wrong type"));
    }
    let (crc, bid) = if format.wide() {
        (u32_at(&bytes, t + 4, "page")?, uint_at(&bytes, t + 8, true, "page")?)
    } else {
        (u32_at(&bytes, t + 8, "page")?, uint_at(&bytes, t + 4, false, "page")?)
    };
    if crc32(&bytes[..t]) != crc {
        return Err(Error::Crc("b-tree page"));
    }
    if bid & !BID_RESERVED != bref.bid & !BID_RESERVED {
        return Err(Error::Corrupt("b-tree page has another id"));
    }
    let area = page_area(format);
    let count = usize::from(u8_at(&bytes, area, "page")?);
    let size = usize::from(u8_at(&bytes, area + 2, "page")?);
    let level = u8_at(&bytes, area + 3, "page")?;
    if level > MAX_BT_LEVEL || size == 0 || count.checked_mul(size).is_none_or(|n| n > area) {
        return Err(Error::Corrupt("b-tree page counts"));
    }
    Ok(BtPage { bytes, count, size, level })
}

fn entry(page: &BtPage, i: usize) -> &[u8] {
    // count * size <= area was checked
    &page.bytes[i * page.size..(i + 1) * page.size]
}

/// The leaf entry bytes for `key`, walking down from `root`.
fn lookup<'a>(ndb: &Ndb, root: Bref, ptype: u8, key: u64, min_leaf: usize, out: &'a mut Option<BtPage>) -> Result<Option<&'a [u8]>> {
    let wide = ndb.format().wide();
    let w = ndb.format().id_size();
    let mut bref = root;
    let mut want_level: Option<u8> = None;
    loop {
        let page = read_page(ndb, bref, ptype)?;
        if want_level.is_some_and(|l| l != page.level) {
            return Err(Error::Corrupt("b-tree levels do not go down by one"));
        }
        if page.level == 0 {
            if page.size < min_leaf {
                return Err(Error::Corrupt("b-tree leaf entry too small"));
            }
            let hit = (0..page.count).find(|i| uint_at(entry(&page, *i), 0, wide, "entry").ok() == Some(key));
            return Ok(match hit {
                Some(i) => {
                    let p = out.insert(page);
                    Some(entry(p, i))
                }
                None => None,
            });
        }
        if page.size < 3 * w {
            return Err(Error::Corrupt("b-tree entry too small"));
        }
        // the last child whose key is not above the one we look for
        let mut next = None;
        for i in 0..page.count {
            let e = entry(&page, i);
            if uint_at(e, 0, wide, "entry")? > key {
                break;
            }
            next = Some(Bref { bid: uint_at(e, w, wide, "entry")?, ib: uint_at(e, 2 * w, wide, "entry")? });
        }
        let Some(child) = next else { return Ok(None) };
        want_level = Some(page.level - 1);
        bref = child;
    }
}

impl Ndb {
    /// The NBT entry of a top level node.
    pub(crate) fn node(&self, nid: u32) -> Result<NbtEntry> {
        let wide = self.format().wide();
        let w = self.format().id_size();
        let mut keep = None;
        let min = if wide { 28 } else { 16 };
        let e = lookup(self, self.header.root.nbt, PTYPE_NBT, u64::from(nid), min, &mut keep)?.ok_or(Error::NotFound("node"))?;
        Ok(NbtEntry {
            nid,
            bid_data: uint_at(e, w, wide, "nbt entry")?,
            bid_sub: uint_at(e, 2 * w, wide, "nbt entry")?,
            parent: u32_at(e, 3 * w, "nbt entry")?,
        })
    }

    /// The BBT entry of a block; the reserved bit of the id is ignored.
    pub(crate) fn block_entry(&self, bid: u64) -> Result<BbtEntry> {
        let wide = self.format().wide();
        let w = self.format().id_size();
        let key = bid & !BID_RESERVED;
        let mut keep = None;
        let e = lookup(self, self.header.root.bbt, PTYPE_BBT, key, 2 * w + 4, &mut keep)?.ok_or(Error::NotFound("block"))?;
        Ok(BbtEntry {
            bref: Bref { bid: uint_at(e, 0, wide, "bbt entry")?, ib: uint_at(e, w, wide, "bbt entry")? },
            cb: u16_at(e, 2 * w, "bbt entry")?,
        })
    }
}
