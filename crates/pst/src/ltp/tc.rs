// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Table contexts ([MS-PST] 2.3.4): TCINFO with the columns, a row index BTH and the
//! row matrix, in the heap or in a subnode. Cells are decoded when asked, not before.

use std::sync::Arc;

use super::bth;
use super::heap::CLIENT_TC;
use super::node::{Budget, LtpNode};
use super::prop_type::{self as t, fixed_size};
use super::value::PropertyValue;
use crate::error::{Error, Result};
use crate::le::{u8_at, u16_at, u32_at};

/// most rows we accept in one table
const MAX_ROWS: usize = 1 << 21;

/// One column of a table (TCOLDESC, [MS-PST] 2.3.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    pub tag: u32,
    pub offset: u16,
    pub size: u8,
    pub bit: u8,
}

impl Column {
    pub fn prop_id(&self) -> u16 {
        (self.tag >> 16) as u16
    }

    pub fn prop_type(&self) -> u16 {
        self.tag as u16
    }
}

/// A row: its place in the row matrix and its row id (for most tables a node id).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub index: u32,
    pub id: u32,
}

impl Row {
    pub fn id(&self) -> u32 {
        self.id
    }
}

pub struct Table {
    node: Arc<LtpNode>,
    columns: Vec<Column>,
    rows: Vec<Row>,
    /// the row matrix in its blocks
    matrix: Vec<Vec<u8>>,
    /// hid of the row index bth
    row_index: u32,
    row_size: usize,
    ceb_at: usize,
    rows_per_block: usize,
}

fn columns(info: &[u8], count: usize, row_size: usize) -> Result<Vec<Column>> {
    let mut cols = Vec::with_capacity(count);
    for i in 0..count {
        let at = 22 + i * 8;
        let col = Column {
            tag: u32_at(info, at, "tcoldesc")?,
            offset: u16_at(info, at + 4, "tcoldesc")?,
            size: u8_at(info, at + 6, "tcoldesc")?,
            bit: u8_at(info, at + 7, "tcoldesc")?,
        };
        if usize::from(col.offset) + usize::from(col.size) > row_size || usize::from(col.bit) >= count {
            return Err(Error::Corrupt("table column outside the row"));
        }
        cols.push(col);
    }
    Ok(cols)
}

impl Table {
    pub(crate) fn read(node: LtpNode) -> Result<Table> {
        if node.heap.client != CLIENT_TC {
            return Err(Error::Corrupt("not a table context"));
        }
        let info = node.heap.item(node.heap.user_root)?;
        if u8_at(info, 0, "tcinfo")? != CLIENT_TC {
            return Err(Error::Corrupt("tcinfo type"));
        }
        let count = usize::from(u8_at(info, 1, "tcinfo")?);
        let ceb_at = usize::from(u16_at(info, 6, "tcinfo")?);
        let row_size = usize::from(u16_at(info, 8, "tcinfo")?);
        let row_index = u32_at(info, 10, "tcinfo")?;
        let rows_hnid = u32_at(info, 14, "tcinfo")?;
        // every row starts with its 4 byte dwRowID ([MS-PST] 2.3.4.4)
        if ceb_at + count.div_ceil(8) > row_size || row_size < 4 {
            return Err(Error::Corrupt("tcinfo row size"));
        }
        let columns = columns(info, count, row_size)?;
        let max_data = node.ndb.format().max_block_data();
        let rows_per_block = max_data / row_size;
        if rows_per_block == 0 {
            return Err(Error::Corrupt("table row bigger then a block"));
        }
        let matrix = matrix_blocks(&node, rows_hnid)?;
        let rows = row_ids(&node, row_index)?;
        let mut table = Table { node: Arc::new(node), columns, rows, matrix, row_index, row_size, ceb_at, rows_per_block };
        table.drop_bad_rows();
        Ok(table)
    }

    /// Rows that point outside the row matrix are left out, the rest of the table
    /// can still be read.
    fn drop_bad_rows(&mut self) {
        let before = self.rows.len();
        let rows = std::mem::take(&mut self.rows);
        self.rows = rows.into_iter().filter(|r| self.row_bytes(r).is_ok()).collect();
        if self.rows.len() != before {
            tracing::warn!(skipped = before - self.rows.len(), "table rows outside the row matrix skipped");
        }
    }

    /// The row with row id `id`, looked up in the row index.
    pub fn row_by_id(&self, id: u32) -> Result<Option<Row>> {
        if self.row_index == 0 {
            return Ok(None);
        }
        let Some(rec) = bth::find(&self.node.heap, self.row_index, u64::from(id))? else { return Ok(None) };
        let index = if rec.len() >= 8 { u32_at(rec, 4, "row index")? } else { u32::from(u16_at(rec, 4, "row index")?) };
        // rows are sorted on their index, so a binary search
        let at = self.rows.binary_search_by_key(&index, |r| r.index).ok();
        Ok(at.map(|i| self.rows[i]).filter(|r| r.id == id))
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows in row matrix order.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Index of the column with property id `id`.
    pub fn column(&self, id: u16) -> Option<usize> {
        self.columns.iter().position(|c| c.prop_id() == id)
    }

    fn row_bytes(&self, row: &Row) -> Result<&[u8]> {
        let i = row.index as usize;
        let block = self.matrix.get(i / self.rows_per_block).ok_or(Error::Corrupt("row past the row matrix"))?;
        let at = (i % self.rows_per_block) * self.row_size;
        block.get(at..at + self.row_size).ok_or(Error::Corrupt("row past the row matrix"))
    }

    /// The cell of column `col` in `row`; None when the cell is not set.
    pub fn value(&self, row: &Row, col: usize) -> Result<Option<PropertyValue>> {
        let c = self.columns.get(col).ok_or(Error::Invalid("column number"))?;
        let bytes = self.row_bytes(row)?;
        let bit = usize::from(c.bit);
        let ceb = bytes[self.ceb_at + bit / 8];
        if ceb & (0x80 >> (bit % 8)) == 0 {
            return Ok(None);
        }
        let cell = &bytes[usize::from(c.offset)..usize::from(c.offset) + usize::from(c.size)];
        let ptype = c.prop_type();
        match fixed_size(ptype) {
            Some(n) if n <= 8 && ptype & t::MULTIPLE == 0 => PropertyValue::decode(ptype, cell).map(Some),
            _ => {
                // a budget for this one cell: a table can give out many
                let hnid = u32_at(cell, 0, "table cell")?;
                let budget = Budget::for_node(&self.node);
                let data = self.node.hnid_bytes(hnid, &budget)?;
                budget.decoded(PropertyValue::decode(ptype, &data)?, data.len()).map(Some)
            }
        }
    }

    /// The cell of property `id` in `row`.
    pub fn get(&self, row: &Row, id: u16) -> Result<Option<PropertyValue>> {
        match self.column(id) {
            Some(col) => self.value(row, col),
            None => Ok(None),
        }
    }
}

fn matrix_blocks(node: &LtpNode, hnid: u32) -> Result<Vec<Vec<u8>>> {
    if hnid == 0 {
        return Ok(Vec::new());
    }
    if hnid & 0x1F == 0 {
        return Ok(vec![node.heap.item(hnid)?.to_vec()]);
    }
    let entry = node.subs.get(&hnid).ok_or(Error::NotFound("row matrix subnode"))?;
    node.ndb.stream_blocks(entry.bid_data)
}

/// The rows from the row index BTH (row id -> row index), sorted by index.
fn row_ids(node: &LtpNode, hid: u32) -> Result<Vec<Row>> {
    if hid == 0 {
        return Ok(Vec::new());
    }
    let tree = bth::read(&node.heap, hid)?;
    if tree.key_size != 4 || !matches!(tree.data_size, 2 | 4) {
        return Err(Error::Corrupt("row index record size"));
    }
    if tree.records.len() > MAX_ROWS {
        return Err(Error::TooLarge("table rows"));
    }
    let mut rows = tree
        .records
        .iter()
        .map(|r| {
            let index = if tree.data_size == 4 { u32_at(r, 4, "row index")? } else { u32::from(u16_at(r, 4, "row index")?) };
            Ok(Row { id: u32_at(r, 0, "row index")?, index })
        })
        .collect::<Result<Vec<_>>>()?;
    rows.sort_by_key(|r| r.index);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ltp::heap::Heap;
    use crate::ltp::samples::SAMPLE_ROOT_HIERARCHY_TC;

    #[test]
    fn sample_hierarchy_table_of_the_spec() {
        // [MS-PST] 3.11: 13 columns and the 3 folders under the root
        let heap = Heap::parse(vec![SAMPLE_ROOT_HIERARCHY_TC.to_vec()]).unwrap();
        let info = heap.item(heap.user_root).unwrap();
        let cols = columns(info, usize::from(info[1]), 0x37).unwrap();
        assert_eq!(cols.len(), 13);
        assert_eq!(cols[0].tag, 0x0E30_0102);
        assert!(cols.iter().any(|c| c.tag == 0x67F2_0003 && c.offset == 0 && c.bit == 0));
        let tree = bth::read(&heap, u32_at(info, 10, "t").unwrap()).unwrap();
        let ids: Vec<u64> = tree.records.iter().map(|r| bth::key_of(r, 4)).collect();
        assert_eq!(ids.len(), 3);
        for nid in [0x8022, 0x8042, 0x2223] {
            assert!(ids.contains(&nid));
        }
    }

    #[test]
    fn row_index_is_sorted_on_the_number() {
        use crate::write::{NewMessage, Writer, WriterOptions};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rows.pst");
        let mut w = Writer::create(&path, &WriterOptions::default()).unwrap();
        let top = w.ipm_subtree();
        let inbox = w.create_folder(top, "Inbox", "IPM.Note").unwrap();
        // message ids 0x200024, 0x200044 ... differ in the low byte and the second
        // byte, so a sort on the bytes puts them wrong
        for k in 0..300 {
            w.add_message(inbox, NewMessage { subject: format!("m {k}"), ..Default::default() }).unwrap();
        }
        w.finish().unwrap();
        let pst = crate::Pst::open(&path).unwrap();
        let table = pst.contents_table(inbox).unwrap().unwrap();
        let tree = bth::read(&table.node.heap, table.row_index).unwrap();
        let keys: Vec<u64> = tree.records.iter().map(|r| bth::key_of(r, 4)).collect();
        assert_eq!(keys.len(), 300);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        for r in table.rows() {
            assert_eq!(table.row_by_id(r.id).unwrap(), Some(*r));
        }
        assert_eq!(table.row_by_id(0x7).unwrap(), None);
        // a table that lives long gives every cell again and again: the budget is per
        // cell, not for the life of the table
        let small = crate::Pst::open_with(&path, &crate::OpenOptions { max_value: 64 << 10 }).unwrap();
        let table = small.contents_table(inbox).unwrap().unwrap();
        for _ in 0..50 {
            for r in table.rows() {
                assert!(table.get(r, 0x0037).unwrap().is_some());
            }
        }
    }
}
