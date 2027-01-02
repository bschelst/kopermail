// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tables in the flat document. There is no tree: a block knows its table, row and
//! column. Blocks next to each other with the same table id make one table, one cell
//! can have more blocks (paragraphs). After `fix_tables` every table is a full grid in
//! row order, with a normal paragraph after a table at the end of the doc.

use std::collections::HashSet;

use crate::model::{Block, Doc, Pos, order};

/// biggest table the editor makes or takes in
pub const MAX_ROWS: usize = 200;
pub const MAX_COLS: usize = 20;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cell {
    pub table: u32,
    pub row: u16,
    pub col: u16,
}

fn cell_block(table: u32, row: usize, col: usize) -> Block {
    Block {
        cell: Some(Cell {
            table,
            row: row.min(MAX_ROWS - 1) as u16,
            col: col.min(MAX_COLS - 1) as u16,
        }),
        ..Block::default()
    }
}

/// The blocks of one table as a full grid in row order: missing cells come empty,
/// rows and columns past the limits go into the last ones.
fn fix_grid(mut group: Vec<Block>) -> Vec<Block> {
    let Some(table) = group.iter().find_map(|b| b.cell).map(|c| c.table) else {
        return group;
    };
    for b in &mut group {
        let c = b.cell.get_or_insert(Cell::default());
        c.table = table;
        c.row = c.row.min(MAX_ROWS as u16 - 1);
        c.col = c.col.min(MAX_COLS as u16 - 1);
    }
    // stable: the paragraphs of one cell keep their order
    group.sort_by_key(|b| b.cell.map(|c| (c.row, c.col)));
    let rows = group.iter().filter_map(|b| b.cell).map(|c| c.row as usize + 1).max().unwrap_or(1);
    let cols = group.iter().filter_map(|b| b.cell).map(|c| c.col as usize + 1).max().unwrap_or(1);
    let mut out = Vec::with_capacity(group.len().max(rows * cols));
    let mut it = group.into_iter().peekable();
    for r in 0..rows {
        for c in 0..cols {
            let want = (r as u16, c as u16);
            let mut any = false;
            while let Some(b) = it.next_if(|b| b.cell.map(|x| (x.row, x.col)) == Some(want)) {
                out.push(b);
                any = true;
            }
            if !any {
                out.push(cell_block(table, r, c));
            }
        }
    }
    out
}

impl Doc {
    /// First block and end (not included) of the table that block `bi` is in.
    pub fn table_span(&self, bi: usize) -> Option<(usize, usize)> {
        let id = self.blocks.get(bi)?.cell?.table;
        let same = |b: &Block| b.cell.is_some_and(|c| c.table == id);
        let mut s = bi;
        while s > 0 && same(&self.blocks[s - 1]) {
            s -= 1;
        }
        let mut e = bi + 1;
        while e < self.blocks.len() && same(&self.blocks[e]) {
            e += 1;
        }
        Some((s, e))
    }

    /// The lines `a..b` out when a whole table is at the start or the end of them, `delete`
    /// only makes the cells of it empty. Empty cells just outside count too. An empty line
    /// comes in the place when it starts with the table, None (nothing changed) when there is
    /// no whole table.
    pub fn take_out_tables(&mut self, a: Pos, b: Pos) -> Option<Pos> {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let (first, last) = (self.table_span(a.block), self.table_span(b.block));
        if (first.is_none() && last.is_none()) || b.offset < self.blocks[b.block].len() {
            return None;
        }
        // from in the text above it: to the real end of the table, then `delete` takes it whole
        if let Some((_, e)) = last
            && first.is_none()
            && self.blocks[b.block + 1..e].iter().all(Block::is_empty)
        {
            return Some(self.delete(a, Pos::new(e - 1, self.blocks[e - 1].len())));
        }
        if a.offset > 0 {
            return None;
        }
        let lo = first.map_or(a.block, |(s, _)| s);
        let hi = last.map_or(b.block + 1, |(_, e)| e);
        let mut outside = self.blocks[lo..a.block].iter().chain(&self.blocks[b.block + 1..hi]);
        if !outside.all(Block::is_empty) {
            return None;
        }
        self.blocks.splice(lo..hi, [Block::default()]);
        Some(Pos::new(lo, 0))
    }

    /// Rows and columns of the table of block `bi`.
    pub fn table_size(&self, bi: usize) -> Option<(usize, usize)> {
        let (s, e) = self.table_span(bi)?;
        let cells = self.blocks[s..e].iter().filter_map(|b| b.cell);
        let (mut rows, mut cols) = (1, 1);
        for c in cells {
            rows = rows.max(c.row as usize + 1);
            cols = cols.max(c.col as usize + 1);
        }
        Some((rows, cols))
    }

    pub(crate) fn next_table_id(&self) -> u32 {
        self.blocks
            .iter()
            .filter_map(|b| b.cell)
            .map(|c| c.table.saturating_add(1))
            .max()
            .unwrap_or(0)
    }

    /// Every table a full grid, see the top of this file. Cheap without tables.
    pub fn fix_tables(&mut self) {
        if self.blocks.iter().all(|b| b.cell.is_none()) {
            return;
        }
        self.fix_grids();
        // a table at the end: a line under it, else there is no place to type there
        if self.blocks.last().is_some_and(|b| b.cell.is_some()) {
            self.blocks.push(Block::default());
        }
    }

    /// The grid part of `fix_tables`, without the line at the end.
    pub(crate) fn fix_grids(&mut self) {
        let mut next = self.next_table_id();
        let mut seen = HashSet::new();
        let blocks = std::mem::take(&mut self.blocks);
        let mut out = Vec::with_capacity(blocks.len());
        let mut it = blocks.into_iter().peekable();
        while let Some(b) = it.next() {
            let Some(c) = b.cell else {
                out.push(b);
                continue;
            };
            let mut group = vec![b];
            while let Some(n) = it.next_if(|n| n.cell.is_some_and(|x| x.table == c.table)) {
                group.push(n);
            }
            // the same id further on is another table
            if !seen.insert(c.table) {
                for g in &mut group {
                    if let Some(x) = &mut g.cell {
                        x.table = next;
                    }
                }
                seen.insert(next);
                next = next.saturating_add(1);
            }
            out.extend(fix_grid(group));
        }
        if out.is_empty() {
            out.push(Block::default());
        }
        self.blocks = out;
    }

    /// Start and end of the cell `row`, `col` of the table in `s..e`.
    fn cell_bounds(&self, s: usize, e: usize, row: usize, col: usize) -> Option<(Pos, Pos)> {
        let want = |b: &Block| b.cell.is_some_and(|c| c.row as usize == row && c.col as usize == col);
        let first = (s..e).find(|&i| want(&self.blocks[i]))?;
        let mut last = first;
        while last + 1 < e && want(&self.blocks[last + 1]) {
            last += 1;
        }
        Some((Pos::new(first, 0), Pos::new(last, self.blocks[last].len())))
    }

    /// Start and end of the cell that `p` is in.
    // only the tests use it, not in the app
    #[cfg(test)]
    pub fn cell_range(&self, p: Pos) -> Option<(Pos, Pos)> {
        let c = self.blocks.get(p.block)?.cell?;
        let (s, e) = self.table_span(p.block)?;
        self.cell_bounds(s, e, c.row as usize, c.col as usize)
    }

    /// The cell after the one of `p` (Tab), None in the last cell or outside a table.
    pub fn next_cell(&self, p: Pos) -> Option<(Pos, Pos)> {
        self.step_cell(p, true)
    }

    /// The cell before the one of `p` (Shift+Tab).
    pub fn prev_cell(&self, p: Pos) -> Option<(Pos, Pos)> {
        self.step_cell(p, false)
    }

    fn step_cell(&self, p: Pos, forward: bool) -> Option<(Pos, Pos)> {
        let c = self.blocks.get(p.block)?.cell?;
        let (s, e) = self.table_span(p.block)?;
        let (rows, cols) = self.table_size(p.block)?;
        let at = c.row as usize * cols + c.col as usize;
        let to = if forward { at + 1 } else { at.checked_sub(1)? };
        if to >= rows * cols {
            return None;
        }
        self.cell_bounds(s, e, to / cols, to % cols)
    }

    /// A new empty table at `p`, the caret goes in its first cell. None in a cell (no
    /// table in a table) or when the size is out of the limits.
    pub fn insert_table(&mut self, p: Pos, rows: usize, cols: usize) -> Option<Pos> {
        if !(1..=MAX_ROWS).contains(&rows) || !(1..=MAX_COLS).contains(&cols) {
            return None;
        }
        let p = self.clamp(p);
        let block = &self.blocks[p.block];
        if block.cell.is_some() {
            return None;
        }
        let id = self.next_table_id();
        // an empty line stays under the table, text gets split at the caret
        let at = if block.is_empty() || p.offset == 0 {
            p.block
        } else {
            self.split_block(p).block
        };
        let new: Vec<Block> = (0..rows)
            .flat_map(|r| (0..cols).map(move |c| cell_block(id, r, c)))
            .collect();
        self.blocks.splice(at..at, new);
        self.fix_tables();
        Some(Pos::new(at, 0))
    }

    /// Take the blocks of the table of `bi` out, change them and put them back sorted.
    /// Returns where the table starts and how many blocks it has now.
    fn regrid(&mut self, bi: usize, f: impl FnOnce(&mut Vec<Block>)) -> Option<(usize, usize)> {
        let (s, e) = self.table_span(bi)?;
        let mut blocks: Vec<Block> = self.blocks.drain(s..e).collect();
        f(&mut blocks);
        blocks.sort_by_key(|b| b.cell.map(|c| (c.row, c.col)));
        let n = blocks.len();
        self.blocks.splice(s..s, blocks);
        Some((s, n))
    }

    fn start_of(&self, s: usize, n: usize, row: usize, col: usize) -> Option<Pos> {
        self.cell_bounds(s, s + n, row, col).map(|(a, _)| a)
    }

    /// A row above or below the one of block `bi`. Where the caret goes: the first new
    /// cell. None outside a table or at the limit.
    pub fn insert_row(&mut self, bi: usize, below: bool) -> Option<Pos> {
        let c = self.blocks.get(bi)?.cell?;
        let (rows, cols) = self.table_size(bi)?;
        if rows >= MAX_ROWS {
            return None;
        }
        let new_row = c.row as usize + usize::from(below);
        let (s, n) = self.regrid(bi, |blocks| {
            for b in blocks.iter_mut() {
                if let Some(x) = &mut b.cell
                    && x.row as usize >= new_row
                {
                    x.row += 1;
                }
            }
            blocks.extend((0..cols).map(|col| cell_block(c.table, new_row, col)));
        })?;
        self.start_of(s, n, new_row, 0)
    }

    /// A column left or right of the one of block `bi`.
    pub fn insert_col(&mut self, bi: usize, right: bool) -> Option<Pos> {
        let c = self.blocks.get(bi)?.cell?;
        let (rows, cols) = self.table_size(bi)?;
        if cols >= MAX_COLS {
            return None;
        }
        let new_col = c.col as usize + usize::from(right);
        let (s, n) = self.regrid(bi, |blocks| {
            for b in blocks.iter_mut() {
                if let Some(x) = &mut b.cell
                    && x.col as usize >= new_col
                {
                    x.col += 1;
                }
            }
            blocks.extend((0..rows).map(|row| cell_block(c.table, row, new_col)));
        })?;
        self.start_of(s, n, c.row as usize, new_col)
    }

    /// The row of block `bi` goes, the last row takes the whole table along.
    pub fn delete_row(&mut self, bi: usize) -> Option<Pos> {
        let c = self.blocks.get(bi)?.cell?;
        let (rows, _) = self.table_size(bi)?;
        if rows <= 1 {
            return self.delete_table(bi);
        }
        let row = c.row;
        let (s, n) = self.regrid(bi, |blocks| {
            blocks.retain(|b| b.cell.is_none_or(|x| x.row != row));
            for b in blocks.iter_mut() {
                if let Some(x) = &mut b.cell
                    && x.row > row
                {
                    x.row -= 1;
                }
            }
        })?;
        self.start_of(s, n, (row as usize).min(rows - 2), c.col as usize)
    }

    /// The column of block `bi` goes, the last column takes the whole table along.
    pub fn delete_col(&mut self, bi: usize) -> Option<Pos> {
        let c = self.blocks.get(bi)?.cell?;
        let (_, cols) = self.table_size(bi)?;
        if cols <= 1 {
            return self.delete_table(bi);
        }
        let col = c.col;
        let (s, n) = self.regrid(bi, |blocks| {
            blocks.retain(|b| b.cell.is_none_or(|x| x.col != col));
            for b in blocks.iter_mut() {
                if let Some(x) = &mut b.cell
                    && x.col > col
                {
                    x.col -= 1;
                }
            }
        })?;
        self.start_of(s, n, c.row as usize, (col as usize).min(cols - 2))
    }

    /// The whole table of block `bi` goes, the caret lands on a normal line there.
    pub fn delete_table(&mut self, bi: usize) -> Option<Pos> {
        let (s, e) = self.table_span(bi)?;
        self.blocks.drain(s..e);
        if self.blocks.get(s).is_none_or(|b| b.cell.is_some()) {
            self.blocks.insert(s, Block::default());
        }
        Some(Pos::new(s, 0))
    }

    /// Enter at the very start of a table that has no line above it: an empty line
    /// comes before the table. Returns that line, None when there is no need.
    pub fn line_before_table(&mut self, p: Pos) -> Option<Pos> {
        let (s, _) = self.table_span(p.block)?;
        let above_free = s > 0 && self.blocks[s - 1].cell.is_none();
        if p.block != s || p.offset != 0 || above_free {
            return None;
        }
        self.blocks.insert(s, Block::default());
        Some(Pos::new(s, 0))
    }

    /// Text for a plain text mail: a table row is one line, cells split by " | ".
    pub fn plain_text(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        let mut i = 0;
        while i < self.blocks.len() {
            let Some((s, e)) = self.table_span(i) else {
                lines.push(self.blocks[i].text());
                i += 1;
                continue;
            };
            let mut row: Option<u16> = None;
            let mut cells: Vec<String> = Vec::new();
            let mut j = s;
            while j < e {
                let c = self.blocks[j].cell.unwrap_or_default();
                if row.is_some_and(|r| r != c.row) {
                    lines.push(std::mem::take(&mut cells).join(" | "));
                }
                row = Some(c.row);
                let mut parts = Vec::new();
                while j < e && self.blocks[j].cell == Some(c) {
                    let t = self.blocks[j].text();
                    if !t.trim().is_empty() {
                        parts.push(t.trim().to_owned());
                    }
                    j += 1;
                }
                cells.push(parts.join(" "));
            }
            lines.push(cells.join(" | "));
            i = e;
        }
        lines.join("\n")
    }

    /// A copy of `a..b` as its own doc, for the clipboard. Inside one cell it is plain
    /// text, over more cells the part of the table comes along as a smaller table.
    pub fn slice(&self, a: Pos, b: Pos) -> Doc {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let mut part = Doc {
            blocks: self.blocks[a.block..=b.block].to_vec(),
        };
        let last = part.blocks.len() - 1;
        let end = Pos::new(last, part.blocks[last].len());
        part.delete_plain(Pos::new(last, b.offset), end);
        part.delete_plain(Pos::new(0, 0), Pos::new(0, a.offset));
        let first = part.blocks[0].cell;
        if first.is_some() && part.blocks.iter().all(|x| x.cell == first) {
            for x in &mut part.blocks {
                x.cell = None;
            }
            return part;
        }
        // the cut off table starts at row and column 0 again
        let ids: HashSet<u32> = part.blocks.iter().filter_map(|x| x.cell).map(|c| c.table).collect();
        for id in ids {
            let cells = || part.blocks.iter().filter_map(|x| x.cell).filter(|c| c.table == id);
            let r0 = cells().map(|c| c.row).min().unwrap_or(0);
            let c0 = cells().map(|c| c.col).min().unwrap_or(0);
            for x in &mut part.blocks {
                if let Some(c) = &mut x.cell
                    && c.table == id
                {
                    c.row -= r0;
                    c.col -= c0;
                }
            }
        }
        part.fix_grids();
        part
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Style;

    fn grid(d: &Doc) -> Vec<(u16, u16)> {
        d.blocks.iter().filter_map(|b| b.cell).map(|c| (c.row, c.col)).collect()
    }

    #[test]
    fn insert_table_splits_and_keeps_a_line_after() {
        let mut d = Doc::from_text("hello world");
        let p = d.insert_table(Pos::new(0, 5), 2, 3).unwrap();
        assert_eq!(p, Pos::new(1, 0));
        assert_eq!(d.blocks[0].text(), "hello");
        assert_eq!(grid(&d).len(), 6);
        assert_eq!(d.blocks[7].text(), " world");
        assert!(d.blocks[7].cell.is_none());
        // at the end of the doc a line comes after it
        let mut e = Doc::new();
        let p = e.insert_table(Pos::default(), 1, 2).unwrap();
        assert_eq!(p, Pos::new(0, 0));
        assert_eq!(e.blocks.len(), 3);
        assert!(e.blocks[2].cell.is_none());
        // limits and no table in a table
        assert!(e.insert_table(Pos::default(), 0, 2).is_none());
        assert!(e.insert_table(Pos::default(), 2, 21).is_none());
        assert!(e.insert_table(Pos::default(), 201, 2).is_none());
        assert!(e.insert_table(Pos::new(0, 0), 2, 2).is_none());
    }

    #[test]
    fn whole_tables_go_out_half_ones_do_not() {
        let mut d = Doc::from_text("hi");
        d.insert_table(Pos::new(0, 2), 1, 3).unwrap();
        d.insert(Pos::new(2, 0), "logo", &Style::default());
        let whole = d.clone();
        // the cells next to it are empty
        assert_eq!(d.take_out_tables(Pos::new(2, 0), Pos::new(2, 4)), Some(Pos::new(1, 0)));
        assert!(d.blocks.iter().all(|b| b.cell.is_none()));
        assert_eq!(d.blocks[0].text(), "hi");
        // typed in an other cell: the table stays
        let mut d = whole.clone();
        d.insert(Pos::new(3, 0), "x", &Style::default());
        let before = d.clone();
        assert_eq!(d.take_out_tables(Pos::new(2, 0), Pos::new(2, 4)), None);
        // two tables after each other, with the text under them not pulled up
        let cell = |table| Block { cell: Some(Cell { table, row: 0, col: 0 }), ..Doc::from_text("x").blocks.remove(0) };
        let mut two = Doc { blocks: vec![cell(1), cell(2), Doc::from_text("under").blocks.remove(0)] };
        assert_eq!(two.take_out_tables(Pos::new(0, 0), Pos::new(1, 1)), Some(Pos::new(0, 0)));
        assert_eq!(two.flat_text(), "\nunder");
        // a part of a line, and no table at all
        assert_eq!(d.take_out_tables(Pos::new(2, 1), Pos::new(3, 1)), None);
        assert_eq!(d.take_out_tables(Pos::new(0, 0), Pos::new(0, 2)), None);
        assert_eq!(d, before);
    }

    #[test]
    fn rows_and_columns_come_and_go() {
        let mut d = Doc::new();
        d.insert_table(Pos::default(), 2, 2);
        d.insert(Pos::new(0, 0), "a", &Style::default());
        d.insert(Pos::new(3, 0), "d", &Style::default());
        let p = d.insert_row(0, true).unwrap();
        assert_eq!(d.table_size(0), Some((3, 2)));
        assert_eq!(p, Pos::new(2, 0));
        assert_eq!(d.blocks[5].text(), "d");
        let p = d.insert_col(0, false).unwrap();
        assert_eq!(d.table_size(0), Some((3, 3)));
        assert_eq!(p, Pos::new(0, 0));
        assert_eq!(d.blocks[1].text(), "a");
        assert_eq!(grid(&d)[..3], [(0, 0), (0, 1), (0, 2)]);
        d.delete_col(1).unwrap();
        assert_eq!(d.table_size(0), Some((3, 2)));
        assert_eq!(d.blocks[0].text(), "");
        d.delete_row(0).unwrap();
        assert_eq!(d.table_size(0), Some((2, 2)));
        assert_eq!(d.blocks[3].text(), "d");
        // the last row takes the table along, a line stays
        d.delete_row(0).unwrap();
        let p = d.delete_row(0).unwrap();
        assert_eq!(p, Pos::new(0, 0));
        assert!(d.blocks.iter().all(|b| b.cell.is_none()));
        // outside a table nothing happens
        assert!(d.insert_row(0, true).is_none());
        assert!(d.delete_table(0).is_none());
    }

    #[test]
    fn tab_goes_cell_to_cell() {
        let mut d = Doc::new();
        d.insert_table(Pos::default(), 2, 2);
        // a cell with two paragraphs
        d.insert(Pos::new(0, 0), "x\ny", &Style::default());
        assert_eq!(d.blocks[1].cell, d.blocks[0].cell);
        assert_eq!(d.next_cell(Pos::new(0, 0)), Some((Pos::new(2, 0), Pos::new(2, 0))));
        assert_eq!(d.prev_cell(Pos::new(2, 0)), Some((Pos::new(0, 0), Pos::new(1, 1))));
        assert_eq!(d.next_cell(Pos::new(4, 0)), None);
        assert_eq!(d.prev_cell(Pos::new(0, 0)), None);
        assert_eq!(d.next_cell(Pos::new(5, 0)), None);
        assert_eq!(d.cell_range(Pos::new(1, 0)), Some((Pos::new(0, 0), Pos::new(1, 1))));
    }

    #[test]
    fn delete_over_cells_keeps_the_grid() {
        let mut d = Doc::from_text("before");
        d.split_block(d.end());
        d.insert_table(Pos::new(1, 0), 2, 2);
        for (i, t) in ["a1", "b1", "a2", "b2"].iter().enumerate() {
            d.insert(Pos::new(1 + i, 0), t, &Style::default());
        }
        let blocks = d.blocks.len();
        // backspace at the start of a cell does nothing
        assert_eq!(d.delete(Pos::new(1, 2), Pos::new(2, 0)), Pos::new(1, 2));
        assert_eq!(d.blocks.len(), blocks);
        // a selection from the middle of a1 to the middle of a2 clears text only
        d.delete(Pos::new(1, 1), Pos::new(3, 1));
        assert_eq!(d.blocks.len(), blocks);
        assert_eq!(
            d.blocks[1..5].iter().map(Block::text).collect::<Vec<_>>(),
            ["a", "", "2", "b2"]
        );
        // from text before to text after: the table goes as a whole
        d.insert(Pos::new(5, 0), "after", &Style::default());
        d.delete(Pos::new(0, 3), Pos::new(5, 2));
        assert_eq!(d.flat_text(), "befter");
        assert!(d.blocks.iter().all(|b| b.cell.is_none()));
    }

    #[test]
    fn select_all_and_delete_takes_a_leading_table() {
        let mut d = Doc::new();
        d.insert_table(Pos::default(), 2, 2);
        d.insert(Pos::new(4, 0), "tail", &Style::default());
        let end = d.end();
        let p = d.delete(Pos::default(), end);
        assert_eq!(p, Pos::default());
        assert_eq!(d.blocks.len(), 1);
        assert!(d.is_empty());
    }

    #[test]
    fn paste_of_a_table_gets_its_own_blocks_and_id() {
        let mut d = Doc::new();
        d.insert_table(Pos::default(), 1, 2);
        let mut t = Doc::new();
        t.insert_table(Pos::default(), 1, 1);
        // into the line under the table: a second table with a new id
        let p = d.insert_doc(Pos::new(2, 0), &t);
        let ids: HashSet<u32> = d.blocks.iter().filter_map(|b| b.cell).map(|c| c.table).collect();
        assert_eq!(ids.len(), 2);
        assert!(d.blocks.last().unwrap().cell.is_none());
        assert!(d.blocks[p.block].cell.is_none());
        // into a cell: only the text, no table in a table
        let mut x = Doc::from_text("hi");
        x.insert_table(Pos::new(0, 2), 1, 1);
        let mut d2 = Doc::new();
        d2.insert_table(Pos::default(), 1, 1);
        d2.insert_doc(Pos::new(0, 0), &x);
        let ids: HashSet<u32> = d2.blocks.iter().filter_map(|b| b.cell).map(|c| c.table).collect();
        assert_eq!(ids.len(), 1);
    }

    #[test]
    fn a_broken_grid_gets_fixed() {
        let mut d = Doc {
            blocks: vec![
                cell_block(7, 1, 1),
                cell_block(7, 0, 0),
                Block::default(),
                cell_block(7, 0, 0),
                Block {
                    cell: Some(Cell { table: 9, row: 999, col: 999 }),
                    ..Block::default()
                },
            ],
        };
        d.fix_tables();
        assert_eq!(grid(&d)[..4], [(0, 0), (0, 1), (1, 0), (1, 1)]);
        // the second group with id 7 is a table of its own
        let (s, e) = d.table_span(5).unwrap();
        assert_eq!((s, e), (5, 6));
        assert_ne!(d.blocks[5].cell.unwrap().table, 7);
        // the giant one is capped, not 1000x1000 cells
        let (rows, cols) = d.table_size(6).unwrap();
        assert_eq!((rows, cols), (MAX_ROWS, MAX_COLS));
        assert!(d.blocks.last().unwrap().cell.is_none());
    }

    #[test]
    fn plain_text_and_slices() {
        let mut d = Doc::from_text("top");
        d.insert_table(Pos::new(0, 3), 2, 2);
        for (i, t) in ["a", "b", "c", "d"].iter().enumerate() {
            d.insert(Pos::new(1 + i, 0), t, &Style::default());
        }
        assert_eq!(d.plain_text(), "top\na | b\nc | d\n");
        // the flat text the ime sees stays one line per block
        assert_eq!(d.flat_text(), "top\na\nb\nc\nd\n");
        // in one cell: plain text
        let s = d.slice(Pos::new(2, 0), Pos::new(2, 1));
        assert!(s.blocks.iter().all(|b| b.cell.is_none()));
        // b to c: a small table again, from row 0
        let s = d.slice(Pos::new(2, 0), Pos::new(3, 1));
        assert_eq!(grid(&s), [(0, 0), (0, 1), (1, 0), (1, 1)]);
    }

    #[test]
    fn enter_at_the_start_of_a_leading_table() {
        let mut d = Doc::new();
        d.insert_table(Pos::default(), 1, 1);
        assert_eq!(d.line_before_table(Pos::new(0, 0)), Some(Pos::new(0, 0)));
        assert!(d.blocks[0].cell.is_none());
        // there is a line now, no second one
        assert_eq!(d.line_before_table(Pos::new(1, 0)), None);
    }
}
