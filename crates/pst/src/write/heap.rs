// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Building a heap-on-node ([MS-PST] 2.3.1): items in blocks of at most one data block,
//! each block with its header and a page map at the end.

use super::blocks::BLOCK_DATA;
use crate::error::{Error, Result};
use crate::ltp::heap::{HN_SIG, MAX_HEAP_BLOCKS, MAX_ITEM};

/// items in one heap block: the HID index is 11 bits
const MAX_ITEMS: usize = 2047;

struct HeapBlock {
    /// the items one after the other, offsets are from the block start
    data: Vec<u8>,
    starts: Vec<usize>,
}

pub(crate) struct HeapBuilder {
    blocks: Vec<HeapBlock>,
}

/// Header size of heap block `i` ([MS-PST] 2.3.1.2 - 2.3.1.4).
fn header_size(i: usize) -> usize {
    if i == 0 {
        12
    } else if i >= 8 && (i - 8).is_multiple_of(128) {
        66
    } else {
        2
    }
}

/// Page map size with `n` items, on a 2 byte boundary.
fn map_size(n: usize) -> usize {
    4 + 2 * (n + 1)
}

/// The fill level nibble for `free` bytes in a block ([MS-PST] 2.3.1.5).
fn fill_level(free: usize) -> u8 {
    const STEPS: [usize; 15] = [3584, 2560, 2048, 1792, 1536, 1280, 1024, 768, 512, 256, 128, 64, 32, 16, 8];
    STEPS.iter().position(|s| free >= *s).unwrap_or(15) as u8
}

impl HeapBuilder {
    pub(crate) fn new() -> HeapBuilder {
        HeapBuilder { blocks: vec![HeapBlock { data: Vec::new(), starts: Vec::new() }] }
    }

    fn fits(&self, i: usize, len: usize) -> bool {
        let b = &self.blocks[i];
        let end = (header_size(i) + b.data.len() + len).div_ceil(2) * 2;
        b.starts.len() < MAX_ITEMS && end + map_size(b.starts.len() + 1) <= BLOCK_DATA
    }

    /// A new item; gives its HID.
    pub(crate) fn alloc(&mut self, bytes: &[u8]) -> Result<u32> {
        if bytes.len() > MAX_ITEM {
            return Err(Error::Invalid("heap item too big"));
        }
        let mut i = self.blocks.len() - 1;
        if !self.fits(i, bytes.len()) {
            if self.blocks.len() >= MAX_HEAP_BLOCKS {
                return Err(Error::TooLarge("heap"));
            }
            self.blocks.push(HeapBlock { data: Vec::new(), starts: Vec::new() });
            i += 1;
        }
        let b = &mut self.blocks[i];
        b.starts.push(header_size(i) + b.data.len());
        b.data.extend_from_slice(bytes);
        let index = b.starts.len() as u32;
        Ok(((i as u32) << 16) | (index << 5))
    }

    /// Replaces an item by bytes of the same length.
    pub(crate) fn set(&mut self, hid: u32, bytes: &[u8]) -> Result<()> {
        let i = (hid >> 16) as usize;
        let index = ((hid >> 5) & 0x7FF) as usize;
        let b = self.blocks.get_mut(i).ok_or(Error::Invalid("heap id"))?;
        let start = *b.starts.get(index.wrapping_sub(1)).ok_or(Error::Invalid("heap id"))? - header_size(i);
        let end = b.starts.get(index).map_or(b.data.len(), |s| s - header_size(i));
        if end - start != bytes.len() {
            return Err(Error::Invalid("heap item size changed"));
        }
        b.data[start..end].copy_from_slice(bytes);
        Ok(())
    }

    /// The blocks of the heap, ready to be the data of a node.
    pub(crate) fn build(&self, client: u8, user_root: u32) -> Vec<Vec<u8>> {
        let levels: Vec<u8> = self.blocks.iter().enumerate().map(|(i, b)| {
            let used = (header_size(i) + b.data.len()).div_ceil(2) * 2 + map_size(b.starts.len());
            fill_level(BLOCK_DATA.saturating_sub(used))
        }).collect();
        self.blocks.iter().enumerate().map(|(i, b)| block_bytes(i, b, client, user_root, &levels)).collect()
    }
}

/// Fill levels of `count` blocks from `first`, two per byte, the first in the low nibble
/// (the spec does not say the nibble order, readers do not use it).
fn pack_levels(levels: &[u8], first: usize, count: usize) -> Vec<u8> {
    let mut out = vec![0u8; count / 2];
    for (k, l) in levels.iter().skip(first).take(count).enumerate() {
        out[k / 2] |= l << ((k % 2) * 4);
    }
    out
}

fn block_bytes(i: usize, b: &HeapBlock, client: u8, user_root: u32, levels: &[u8]) -> Vec<u8> {
    let h = header_size(i);
    let map_at = (h + b.data.len()).div_ceil(2) * 2;
    let mut out = vec![0u8; map_at + map_size(b.starts.len())];
    out[h..h + b.data.len()].copy_from_slice(&b.data);
    out[0..2].copy_from_slice(&(map_at as u16).to_le_bytes());
    if i == 0 {
        out[2] = HN_SIG;
        out[3] = client;
        out[4..8].copy_from_slice(&user_root.to_le_bytes());
        out[8..12].copy_from_slice(&pack_levels(levels, 0, 8));
    } else if h == 66 {
        out[2..66].copy_from_slice(&pack_levels(levels, i, 128));
    }
    let n = b.starts.len();
    out[map_at..map_at + 2].copy_from_slice(&(n as u16).to_le_bytes());
    for (k, s) in b.starts.iter().chain(std::iter::once(&(h + b.data.len()))).enumerate() {
        let at = map_at + 4 + k * 2;
        out[at..at + 2].copy_from_slice(&(*s as u16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::heap::Heap;

    #[test]
    fn built_heap_reads_back() {
        let mut h = HeapBuilder::new();
        let a = h.alloc(b"hello").unwrap();
        let b = h.alloc(&[]).unwrap();
        let c = h.alloc(&[7u8; 3000]).unwrap();
        assert_eq!(a, 0x20);
        h.set(a, b"HELLO").unwrap();
        assert!(h.set(a, b"toolong").is_err());
        // enough to need more blocks
        let many: Vec<u32> = (0..20).map(|k| h.alloc(&[k as u8; 3000]).unwrap()).collect();
        let heap = Heap::parse(h.build(0xBC, a)).unwrap();
        assert_eq!(heap.client, 0xBC);
        assert_eq!(heap.item(a).unwrap(), b"HELLO");
        assert_eq!(heap.item(b).unwrap(), b"");
        assert_eq!(heap.item(c).unwrap().len(), 3000);
        assert_eq!(heap.item(many[19]).unwrap(), &[19u8; 3000][..]);
        assert!(many[19] >> 16 >= 8);
        assert!(h.alloc(&[0; 3581]).is_err());
    }

    #[test]
    fn blocks_fit_in_a_data_block() {
        let mut h = HeapBuilder::new();
        for _ in 0..5000 {
            h.alloc(&[1, 2, 3]).unwrap();
        }
        for b in h.build(0x7C, 0x20) {
            assert!(b.len() <= BLOCK_DATA);
        }
        assert_eq!(fill_level(5000), 0);
        assert_eq!(fill_level(3), 15);
        assert_eq!(fill_level(100), 0xB);
    }
}
