// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading a b-tree-on-heap ([MS-PST] 2.3.2): all leaf records, walking the index
//! levels. bIdxLevels says how deep it is, each step must be one lower.

use super::heap::{CLIENT_BTH, Heap};
use crate::error::{Error, Result};
use crate::le::{u8_at, u32_at};

/// most index levels we follow (the spec gives no limit, files have 0..2)
const MAX_LEVELS: u8 = 8;

pub(crate) struct Bth<'h> {
    pub(crate) key_size: usize,
    pub(crate) data_size: usize,
    /// leaf records, each key_size + data_size bytes
    pub(crate) records: Vec<&'h [u8]>,
}

pub(crate) fn read(heap: &Heap, hid: u32) -> Result<Bth<'_>> {
    let h = heap.item(hid)?;
    if u8_at(h, 0, "bth header")? != CLIENT_BTH {
        return Err(Error::Corrupt("bth header type"));
    }
    let key_size = usize::from(u8_at(h, 1, "bth header")?);
    let data_size = usize::from(u8_at(h, 2, "bth header")?);
    let levels = u8_at(h, 3, "bth header")?;
    let root = u32_at(h, 4, "bth header")?;
    if !matches!(key_size, 2 | 4 | 8 | 16) || data_size == 0 || data_size > 32 || levels > MAX_LEVELS {
        return Err(Error::Corrupt("bth header"));
    }
    let mut records = Vec::new();
    if root != 0 {
        let mut visits = 0usize;
        walk(heap, root, levels, (key_size, data_size), &mut visits, &mut records)?;
    }
    Ok(Bth { key_size, data_size, records })
}

/// heap items one bth may visit, and records it may give
const MAX_VISITS: usize = 1 << 16;
const MAX_RECORDS: usize = 1 << 21;

fn walk<'h>(heap: &'h Heap, hid: u32, level: u8, (key, data): (usize, usize), visits: &mut usize, out: &mut Vec<&'h [u8]>) -> Result<()> {
    *visits += 1;
    if *visits > MAX_VISITS {
        return Err(Error::TooLarge("bth walk"));
    }
    let item = heap.item(hid)?;
    if level == 0 {
        let size = key + data;
        if item.len() % size != 0 {
            return Err(Error::Corrupt("bth leaf size"));
        }
        out.extend(item.chunks_exact(size));
        return Ok(());
    }
    let size = key + 4;
    if item.len() % size != 0 {
        return Err(Error::Corrupt("bth index size"));
    }
    for rec in item.chunks_exact(size) {
        let next = u32_at(rec, key, "bth index")?;
        walk(heap, next, level - 1, (key, data), visits, out)?;
        if out.len() > MAX_RECORDS {
            return Err(Error::TooLarge("bth records"));
        }
    }
    Ok(())
}

/// One record by its key, going down the index levels like a b-tree. Gives None
/// when the key is not there (or the tree is not sorted as it must be).
pub(crate) fn find(heap: &Heap, hid: u32, key: u64) -> Result<Option<&[u8]>> {
    let h = heap.item(hid)?;
    let key_size = usize::from(u8_at(h, 1, "bth header")?);
    let data_size = usize::from(u8_at(h, 2, "bth header")?);
    let mut level = u8_at(h, 3, "bth header")?;
    let mut at = u32_at(h, 4, "bth header")?;
    if u8_at(h, 0, "bth header")? != CLIENT_BTH || !matches!(key_size, 2 | 4 | 8) || data_size == 0 || level > MAX_LEVELS {
        return Err(Error::Corrupt("bth header"));
    }
    while at != 0 {
        let item = heap.item(at)?;
        let size = if level == 0 { key_size + data_size } else { key_size + 4 };
        if item.len() % size != 0 {
            return Err(Error::Corrupt("bth record size"));
        }
        let recs: Vec<&[u8]> = item.chunks_exact(size).collect();
        // the last record with a key not above the one we look for
        let n = recs.partition_point(|r| key_of(r, key_size) <= key);
        if level == 0 {
            return Ok(n.checked_sub(1).map(|i| recs[i]).filter(|r| key_of(r, key_size) == key));
        }
        let Some(i) = n.checked_sub(1) else { return Ok(None) };
        at = u32_at(recs[i], key_size, "bth index")?;
        level -= 1;
    }
    Ok(None)
}

/// The key of a record as a number (keys are 2, 4 or 8 bytes in practice).
pub(crate) fn key_of(rec: &[u8], key_size: usize) -> u64 {
    rec.iter().take(key_size.min(8)).rev().fold(0u64, |acc, b| (acc << 8) | u64::from(*b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::samples::SAMPLE_STORE_HN;

    #[test]
    fn sample_bth_of_the_spec() {
        // [MS-PST] 3.9: 11 records of 2 + 6 bytes
        let heap = Heap::parse(vec![SAMPLE_STORE_HN.to_vec()]).unwrap();
        let bth = read(&heap, heap.user_root).unwrap();
        assert_eq!((bth.key_size, bth.data_size), (2, 6));
        assert_eq!(bth.records.len(), 11);
        assert_eq!(key_of(bth.records[0], 2), 0x0E34);
        assert_eq!(key_of(bth.records[10], 2), 0x67FF);
    }
}
