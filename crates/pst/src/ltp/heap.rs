// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading a heap-on-node ([MS-PST] 2.3.1): the data blocks of a node with a page map
//! at the end of each, items found by HID.

use crate::error::{Error, Result};
use crate::le::{u8_at, u16_at, u32_at};

pub(crate) const HN_SIG: u8 = 0xEC;
pub(crate) const CLIENT_TC: u8 = 0x7C;
pub(crate) const CLIENT_BTH: u8 = 0xB5;
pub(crate) const CLIENT_PC: u8 = 0xBC;
/// a heap item is never bigger ([MS-PST] 2.3.3.3)
pub(crate) const MAX_ITEM: usize = 3580;
/// hidBlockIndex is 16 bits ([MS-PST] 2.3.1.6.2)
pub(crate) const MAX_HEAP_BLOCKS: usize = 1 << 16;

pub(crate) struct Heap {
    blocks: Vec<Vec<u8>>,
    /// rgibAlloc of every block: cAlloc + 1 offsets
    maps: Vec<Vec<u16>>,
    pub(crate) client: u8,
    pub(crate) user_root: u32,
}

fn page_map(block: &[u8]) -> Result<Vec<u16>> {
    let at = usize::from(u16_at(block, 0, "heap page")?);
    let count = usize::from(u16_at(block, at, "heap page map")?);
    let mut offs = Vec::with_capacity(count + 1);
    for i in 0..=count {
        offs.push(u16_at(block, at + 4 + i * 2, "heap page map")?);
    }
    // offsets go up and stay before the map
    if offs.windows(2).any(|w| w[0] > w[1]) || offs.last().is_some_and(|l| usize::from(*l) > at) {
        return Err(Error::Corrupt("heap page map"));
    }
    Ok(offs)
}

impl Heap {
    pub(crate) fn parse(blocks: Vec<Vec<u8>>) -> Result<Heap> {
        if blocks.is_empty() || blocks.len() > MAX_HEAP_BLOCKS {
            return Err(Error::Corrupt("heap blocks"));
        }
        let first = &blocks[0];
        if u8_at(first, 2, "heap header")? != HN_SIG {
            return Err(Error::Corrupt("heap signature"));
        }
        let client = u8_at(first, 3, "heap header")?;
        let user_root = u32_at(first, 4, "heap header")?;
        let maps = blocks.iter().map(|b| page_map(b)).collect::<Result<Vec<_>>>()?;
        Ok(Heap { blocks, maps, client, user_root })
    }

    /// The bytes of heap item `hid`; HID 0 is an empty item.
    pub(crate) fn item(&self, hid: u32) -> Result<&[u8]> {
        if hid == 0 {
            return Ok(&[]);
        }
        if hid & 0x1F != 0 {
            return Err(Error::Corrupt("not a heap id"));
        }
        let index = ((hid >> 5) & 0x7FF) as usize;
        let block = (hid >> 16) as usize;
        let map = self.maps.get(block).ok_or(Error::Corrupt("heap id block"))?;
        if index == 0 || index >= map.len() {
            return Err(Error::Corrupt("heap id index"));
        }
        let (start, end) = (usize::from(map[index - 1]), usize::from(map[index]));
        self.blocks[block].get(start..end).ok_or(Error::Corrupt("heap item"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::samples::SAMPLE_STORE_HN;

    #[test]
    fn sample_heap_of_the_spec() {
        // [MS-PST] 3.8: 8 items, the first (HID 0x20) the bth header at 0x0C..0x14
        let h = Heap::parse(vec![SAMPLE_STORE_HN.to_vec()]).unwrap();
        assert_eq!(h.client, CLIENT_PC);
        assert_eq!(h.user_root, 0x20);
        assert_eq!(h.item(0x20).unwrap(), &[0xB5, 0x02, 0x06, 0x00, 0x40, 0x00, 0x00, 0x00]);
        assert_eq!(h.item(0x40).unwrap().len(), 0x58);
        assert_eq!(h.item(0x100).unwrap().len(), 0xEC - 0xD4);
        assert!(h.item(0x120).is_err());
        assert!(h.item(0x10020).is_err());
        assert!(h.item(0x21).is_err());
    }

    #[test]
    fn broken_page_maps_error() {
        let mut b = SAMPLE_STORE_HN.to_vec();
        b[0] = 0xFF; // map offset past the end
        assert!(Heap::parse(vec![b]).is_err());
        let mut b = SAMPLE_STORE_HN.to_vec();
        b[0xEC + 4] = 0x50; // offsets out of order
        assert!(Heap::parse(vec![b]).is_err());
        assert!(Heap::parse(Vec::new()).is_err());
    }
}
