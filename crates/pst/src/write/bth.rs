// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Building a BTH ([MS-PST] 2.3.2) in a heap: leaf items full of sorted records and
//! index levels on top until one item is left.

use super::heap::HeapBuilder;
use crate::error::{Error, Result};
use crate::ltp::heap::{CLIENT_BTH, MAX_ITEM};

/// Writes the header and the tree; `records` are key + data, sorted on the key.
/// Gives the HID of the BTHHEADER.
pub(crate) fn build(heap: &mut HeapBuilder, key_size: u8, data_size: u8, records: &[Vec<u8>]) -> Result<u32> {
    let header = heap.alloc(&[0; 8])?;
    fill(heap, header, key_size, data_size, records)?;
    Ok(header)
}

/// Same as `build`, the 8 byte header item made before by the caller.
pub(crate) fn fill(heap: &mut HeapBuilder, header: u32, key_size: u8, data_size: u8, records: &[Vec<u8>]) -> Result<()> {
    let rec = usize::from(key_size) + usize::from(data_size);
    if records.iter().any(|r| r.len() != rec) {
        return Err(Error::Invalid("bth record size"));
    }
    let (root, levels) = if records.is_empty() { (0, 0) } else { tree(heap, usize::from(key_size), records)? };
    let mut h = vec![CLIENT_BTH, key_size, data_size, levels];
    h.extend_from_slice(&root.to_le_bytes());
    heap.set(header, &h)
}

fn tree(heap: &mut HeapBuilder, key: usize, records: &[Vec<u8>]) -> Result<(u32, u8)> {
    let mut level: Vec<(Vec<u8>, u32)> = Vec::new();
    for group in records.chunks(MAX_ITEM / records[0].len()) {
        let hid = heap.alloc(&group.concat())?;
        level.push((group[0][..key].to_vec(), hid));
    }
    let mut depth = 0u8;
    while level.len() > 1 {
        depth += 1;
        let mut up = Vec::new();
        for group in level.chunks(MAX_ITEM / (key + 4)) {
            let bytes: Vec<u8> = group.iter().flat_map(|(k, hid)| k.iter().copied().chain(hid.to_le_bytes())).collect();
            up.push((group[0].0.clone(), heap.alloc(&bytes)?));
        }
        level = up;
    }
    Ok((level[0].1, depth))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::bth;
    use crate::ltp::heap::Heap;

    #[test]
    fn big_bth_reads_back_in_order() {
        let mut h = HeapBuilder::new();
        let records: Vec<Vec<u8>> = (0..5000u32).map(|k| [k.to_le_bytes(), (k * 3).to_le_bytes()].concat()).collect();
        let hid = build(&mut h, 4, 4, &records).unwrap();
        let heap = Heap::parse(h.build(0xB5, hid)).unwrap();
        let t = bth::read(&heap, hid).unwrap();
        assert_eq!(t.records.len(), 5000);
        assert_eq!(bth::key_of(t.records[4999], 4), 4999);
        let empty = build(&mut HeapBuilder::new(), 2, 6, &[]).unwrap();
        assert_eq!(empty, 0x20);
    }
}
