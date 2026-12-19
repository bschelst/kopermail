// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing a table context ([MS-PST] 2.3.4): TCINFO, the row index BTH and the row
//! matrix, in the heap when it is small, else in a subnode.

use super::blocks::{BLOCK_DATA, SubRef};
use super::bth;
use super::ctx::{Ctx, NodeOut, local_nid};
use super::heap::HeapBuilder;
use crate::error::{Error, Result};
use crate::ltp::PropertyValue;
use crate::ltp::heap::{CLIENT_TC, MAX_ITEM};
use crate::ltp::prop_type::{self as t, fixed_size};
use crate::ndb::nid;

pub(crate) const ROW_ID: u32 = 0x67F2_0003;
pub(crate) const ROW_VER: u32 = 0x67F3_0003;

/// One row to write: its id and the cells it has.
pub(crate) struct TcRow {
    pub(crate) id: u32,
    pub(crate) cells: Vec<(u32, PropertyValue)>,
}

#[derive(Debug, Clone, Copy)]
struct Col {
    tag: u32,
    offset: u16,
    size: u8,
    bit: u8,
}

fn cell_size(tag: u32) -> usize {
    let ptype = tag as u16;
    match fixed_size(ptype) {
        Some(n) if n <= 8 && ptype & t::MULTIPLE == 0 => n,
        _ => 4,
    }
}

/// Places the columns: row id and version first, then 8, 4, 2 and 1 byte cells, then
/// the cell existence bits. Gives the columns sorted by tag and the 4 rgib ends.
fn layout(tags: &[u32]) -> Result<(Vec<Col>, [u16; 4])> {
    let mut rest: Vec<u32> = tags.iter().copied().filter(|t| *t != ROW_ID && *t != ROW_VER).collect();
    rest.sort_unstable();
    rest.dedup();
    if rest.len() + 2 > 255 {
        return Err(Error::Invalid("too many table columns"));
    }
    let mut cols = vec![Col { tag: ROW_ID, offset: 0, size: 4, bit: 0 }, Col { tag: ROW_VER, offset: 4, size: 4, bit: 1 }];
    let mut at = 8usize;
    let mut ends = [0u16; 4];
    let groups: [&[usize]; 3] = [&[8, 4], &[2], &[1]];
    for (group, sizes) in groups.iter().enumerate() {
        for size in sizes.iter().copied() {
            for tag in rest.iter().filter(|t| cell_size(**t) == size) {
                let bit = cols.len() as u8;
                cols.push(Col { tag: *tag, offset: at as u16, size: size as u8, bit });
                at += size;
            }
        }
        ends[group] = at as u16;
    }
    ends[3] = (at + cols.len().div_ceil(8)) as u16;
    cols.sort_by_key(|c| c.tag);
    Ok((cols, ends))
}

/// Writes a TC node with these columns and rows.
pub(crate) fn write(ctx: &mut Ctx, tags: &[u32], rows: &[TcRow]) -> Result<NodeOut> {
    let (cols, ends) = layout(tags)?;
    let row_size = usize::from(ends[3]);
    let mut heap = HeapBuilder::new();
    let mut subs = Vec::new();
    let info = heap.alloc(&vec![0u8; 22 + cols.len() * 8])?;
    let mut matrix = Vec::with_capacity(rows.len() * row_size);
    let mut index = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        matrix.extend_from_slice(&row_bytes(ctx, &mut heap, &mut subs, &cols, ends, row, i as u32)?);
        index.push((row.id, i as u32));
    }
    // keys are numbers: sort on the value, not on the little endian bytes
    index.sort_unstable();
    if index.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Invalid("two table rows with the same id"));
    }
    let records: Vec<Vec<u8>> = index.iter().map(|(id, at)| [id.to_le_bytes(), at.to_le_bytes()].concat()).collect();
    let row_index = bth::build(&mut heap, 4, 4, &records)?;
    let rows_hnid = matrix_hnid(ctx, &mut heap, &mut subs, &matrix, row_size)?;
    heap.set(info, &info_bytes(&cols, ends, row_index, rows_hnid))?;
    ctx.heap_node(&heap, CLIENT_TC, info, &mut subs)
}

fn info_bytes(cols: &[Col], ends: [u16; 4], row_index: u32, rows: u32) -> Vec<u8> {
    let mut b = vec![CLIENT_TC, cols.len() as u8];
    for e in ends {
        b.extend_from_slice(&e.to_le_bytes());
    }
    b.extend_from_slice(&row_index.to_le_bytes());
    b.extend_from_slice(&rows.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    for c in cols {
        b.extend_from_slice(&c.tag.to_le_bytes());
        b.extend_from_slice(&c.offset.to_le_bytes());
        b.extend_from_slice(&[c.size, c.bit]);
    }
    b
}

fn row_bytes(ctx: &mut Ctx, heap: &mut HeapBuilder, subs: &mut Vec<SubRef>, cols: &[Col], ends: [u16; 4], row: &TcRow, ver: u32) -> Result<Vec<u8>> {
    let mut b = vec![0u8; usize::from(ends[3])];
    let ceb = usize::from(ends[2]);
    for c in cols {
        let value = match c.tag {
            ROW_ID => PropertyValue::Integer32(row.id as i32),
            ROW_VER => PropertyValue::Integer32(ver as i32),
            tag => match row.cells.iter().rev().find(|(t, _)| *t == tag) {
                Some((_, v)) if v.prop_type() == tag as u16 => v.clone(),
                _ => continue,
            },
        };
        let bytes = value.encode()?;
        let cell = if is_inline(c.tag) {
            bytes
        } else {
            ctx.hnid(heap, subs, &bytes)?.to_le_bytes().to_vec()
        };
        let at = usize::from(c.offset);
        b[at..at + usize::from(c.size)].copy_from_slice(&cell[..usize::from(c.size)]);
        let bit = usize::from(c.bit);
        b[ceb + bit / 8] |= 0x80 >> (bit % 8);
    }
    Ok(b)
}

/// Fixed values of 8 bytes or less live in the row itself.
fn is_inline(tag: u32) -> bool {
    let ptype = tag as u16;
    matches!(fixed_size(ptype), Some(n) if n <= 8) && ptype & t::MULTIPLE == 0
}

/// The row matrix in the heap when it fits in one item, else in a subnode where each
/// block holds whole rows ([MS-PST] 2.3.4.4.1).
fn matrix_hnid(ctx: &mut Ctx, heap: &mut HeapBuilder, subs: &mut Vec<SubRef>, matrix: &[u8], row_size: usize) -> Result<u32> {
    if matrix.is_empty() {
        return Ok(0);
    }
    if matrix.len() <= MAX_ITEM {
        return heap.alloc(matrix);
    }
    let per_block = (BLOCK_DATA / row_size) * row_size;
    let chunks: Vec<&[u8]> = matrix.chunks(per_block).collect();
    let last = chunks.len() - 1;
    let padded: Vec<Vec<u8>> = chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut v = c.to_vec();
            if i < last {
                v.resize(BLOCK_DATA, 0);
            }
            v
        })
        .collect();
    let parts: Vec<&[u8]> = padded.iter().map(Vec::as_slice).collect();
    let id = local_nid(subs, nid::TYPE_LTP)?;
    let bid_data = ctx.blocks.tree(&parts)?;
    subs.push(SubRef { nid: id, bid_data, bid_sub: 0 });
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_puts_row_id_first_and_bits_last() {
        let (cols, ends) = layout(&[0x3001_001F, ROW_ID, 0x0E33_0014, 0x360A_000B, ROW_VER, 0x3602_0003]).unwrap();
        let find = |tag| cols.iter().find(|c| c.tag == tag).copied().unwrap();
        assert_eq!((find(ROW_ID).offset, find(ROW_ID).bit), (0, 0));
        assert_eq!((find(ROW_VER).offset, find(ROW_VER).bit), (4, 1));
        assert_eq!(find(0x0E33_0014).offset, 8);
        assert_eq!(find(0x360A_000B).size, 1);
        assert_eq!(ends, [24, 24, 25, 26]);
        assert!(cols.windows(2).all(|w| w[0].tag < w[1].tag));
    }
}
