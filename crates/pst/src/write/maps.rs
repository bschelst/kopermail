// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The allocation maps at the end of writing: AMap, PMap, FMap and FPMap pages for
//! every section ([MS-PST] 2.2.2.7.2 - 2.2.2.7.6) and the DList at 0x4200.

use super::btree::page_bytes;
use super::space::{PAGE, Space, map_pages, section_start};
use crate::error::Result;

const PTYPE_FMAP: u8 = 0x82;
const PTYPE_PMAP: u8 = 0x83;
const PTYPE_AMAP: u8 = 0x84;
const PTYPE_FPMAP: u8 = 0x85;
const PTYPE_DLIST: u8 = 0x86;
const DLIST_AT: u64 = 0x4200;
/// DLISTPAGEENTs that fit: 476 / 4
const DLIST_MAX: usize = 119;

pub(crate) struct MapsOut {
    pub(crate) amap_last: u64,
    pub(crate) amap_free: u64,
}

fn free_slots(bits: &[u8]) -> u64 {
    bits.iter().map(|b| u64::from(b.count_zeros())).sum()
}

/// Longest run of free slots, what an FMap byte holds (at most 255).
fn longest_free(bits: &[u8]) -> u8 {
    let (mut best, mut run) = (0u32, 0u32);
    for slot in 0..bits.len() * 8 {
        if bits[slot / 8] & (0x80 >> (slot % 8)) == 0 {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best.min(255) as u8
}

/// Writes all map pages and the DList from the bitmaps the allocator kept.
pub(crate) fn write(space: &mut Space, page_bid: &mut u64) -> Result<MapsOut> {
    let bitmaps = space.bitmaps().to_vec();
    let free: Vec<u64> = bitmaps.iter().map(|b| free_slots(b)).collect();
    let runs: Vec<u8> = bitmaps.iter().map(|b| longest_free(b)).collect();
    for (n, bits) in bitmaps.into_iter().enumerate() {
        let n = n as u64;
        let start = section_start(n);
        space.write_now(start, &page_bytes(bits, PTYPE_AMAP, start, start, false))?;
        let pages = map_pages(n);
        let mut at = start + PAGE;
        if pages.pmap {
            // pages are never handed out by page map, all marked as taken
            space.write_now(at, &page_bytes(vec![0xFF; 496], PTYPE_PMAP, at, at, false))?;
            at += PAGE;
        }
        if pages.fmap {
            let fm: Vec<u8> = (0..496u64).map(|k| runs.get((n + k) as usize).copied().unwrap_or(0)).collect();
            space.write_now(at, &page_bytes(fm, PTYPE_FMAP, at, at, false))?;
            at += PAGE;
        }
        if pages.fpmap {
            space.write_now(at, &page_bytes(vec![0xFF; 496], PTYPE_FPMAP, at, at, false))?;
        }
    }
    write_dlist(space, &free, page_bid)?;
    let last = free.len().saturating_sub(1) as u64;
    Ok(MapsOut { amap_last: section_start(last), amap_free: free.iter().sum::<u64>() * 64 })
}

/// The DList: the sections with free room, most free first ([MS-PST] 2.2.2.7.4).
fn write_dlist(space: &mut Space, free: &[u64], page_bid: &mut u64) -> Result<()> {
    let mut list: Vec<(usize, u64)> = free.iter().copied().enumerate().filter(|(_, f)| *f > 0).collect();
    list.sort_by_key(|l| std::cmp::Reverse(l.1));
    list.truncate(DLIST_MAX);
    let mut body = vec![0u8; 496];
    body[0] = 0x01; // DFL_BACKFILL_COMPLETE
    body[1] = list.len() as u8;
    let current = list.first().map_or(free.len().saturating_sub(1), |l| l.0) as u32;
    body[4..8].copy_from_slice(&current.to_le_bytes());
    for (k, (page, slots)) in list.iter().enumerate() {
        let e = (*page as u32 & 0xF_FFFF) | ((*slots as u32 & 0xFFF) << 20);
        body[8 + k * 4..12 + k * 4].copy_from_slice(&e.to_le_bytes());
    }
    let bid = *page_bid;
    *page_bid += 1;
    space.write_now(DLIST_AT, &page_bytes(body, PTYPE_DLIST, DLIST_AT, bid, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_room_from_the_bits() {
        let mut bits = vec![0xFFu8; 496];
        bits[3] = 0b1000_0001;
        bits[10] = 0;
        bits[11] = 0x0F;
        assert_eq!(free_slots(&bits), 6 + 8 + 4);
        assert_eq!(longest_free(&bits), 12);
        assert_eq!(longest_free(&[0; 496]), 255);
        assert_eq!(longest_free(&[0xFF; 496]), 0);
    }
}
