// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Tables in the editor: insert one, Tab from cell to cell, the right click menu with
//! rows and columns. The doc does the work (richtext table.rs), this is the keys and
//! the caret around it.

use lang::tr;
use gpui::Context;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use richtext::{Block, Pos};

use super::{EditKind, RichEditor};

/// What the right click menu of a cell does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableCmd {
    RowAbove,
    RowBelow,
    ColLeft,
    ColRight,
    DeleteRow,
    DeleteCol,
    DeleteTable,
}

impl RichEditor {
    /// Is the caret in a table cell?
    pub fn in_table(&self) -> bool {
        self.doc
            .blocks
            .get(self.head.block)
            .is_some_and(|b| b.cell.is_some())
    }

    /// A new table at the caret, the selection goes first. False when it can not go
    /// there (in a table) or the size is out of the limits, then nothing changes.
    pub fn insert_table(&mut self, rows: usize, cols: usize, cx: &mut Context<Self>) -> bool {
        let ok = (1..=richtext::MAX_ROWS).contains(&rows) && (1..=richtext::MAX_COLS).contains(&cols);
        if !ok || self.in_table() {
            return false;
        }
        self.edit(EditKind::Other, cx, |e| {
            let (a, b) = e.selection();
            let at = e.doc.delete(a, b);
            if let Some(p) = e.doc.insert_table(at, rows, cols) {
                e.anchor = p;
                e.head = p;
            }
        });
        true
    }

    /// A row or column in or out, for the cell of the caret. One undo step.
    pub fn table_cmd(&mut self, cmd: TableCmd, cx: &mut Context<Self>) {
        if !self.in_table() {
            return;
        }
        let bi = self.head.block;
        self.edit(EditKind::Other, cx, |e| {
            let at = match cmd {
                TableCmd::RowAbove => e.doc.insert_row(bi, false),
                TableCmd::RowBelow => e.doc.insert_row(bi, true),
                TableCmd::ColLeft => e.doc.insert_col(bi, false),
                TableCmd::ColRight => e.doc.insert_col(bi, true),
                TableCmd::DeleteRow => e.doc.delete_row(bi),
                TableCmd::DeleteCol => e.doc.delete_col(bi),
                TableCmd::DeleteTable => e.doc.delete_table(bi),
            };
            if let Some(p) = at {
                e.anchor = p;
                e.head = p;
            }
        });
    }

    /// Tab and Shift+Tab in a cell: the next or previous cell gets selected. Tab in the
    /// last cell adds a row, like outlook. False outside a table.
    pub(super) fn tab_in_table(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !self.in_table() {
            return false;
        }
        let p = self.head;
        let to = if forward {
            self.doc.next_cell(p)
        } else {
            self.doc.prev_cell(p)
        };
        match to {
            Some((a, b)) => {
                self.set_cursor(a, false, cx);
                self.set_cursor(b, true, cx);
            }
            None if forward => {
                self.edit(EditKind::Other, cx, |e| {
                    if let Some(at) = e.doc.insert_row(p.block, true) {
                        e.anchor = at;
                        e.head = at;
                    }
                });
            }
            None => {}
        }
        true
    }

    /// Enter at the very start of a table that is at the top: a line comes above it.
    pub(super) fn enter_above_table(&mut self, cx: &mut Context<Self>) -> bool {
        let p = self.head;
        if self.has_selection() || p.offset != 0 || !self.in_table() {
            return false;
        }
        let mut doc = self.doc.clone();
        let Some(at) = doc.line_before_table(p) else {
            return false;
        };
        self.edit(EditKind::Other, cx, |e| {
            e.doc = doc;
            e.anchor = at;
            e.head = at;
        });
        true
    }

    /// The block before `bi` is another cell, or in or out of a table.
    fn other_cell_before(&self, bi: usize) -> bool {
        let cell = |i: usize| self.doc.blocks.get(i).map(|b| b.cell);
        bi > 0 && cell(bi - 1) != cell(bi)
    }

    /// Backspace at the start of a cell does nothing, at the start of the line under a
    /// table it goes into the table (an empty line goes away). True when handled.
    pub(super) fn backspace_at_edge(&mut self, cx: &mut Context<Self>) -> bool {
        let p = self.head;
        if self.has_selection() || p.offset != 0 || !self.other_cell_before(p.block) {
            return false;
        }
        let Some(blk) = self.doc.blocks.get(p.block) else {
            return false;
        };
        if blk.cell.is_some() {
            return true;
        }
        let prev = p.block - 1;
        let end = Pos::new(prev, self.doc.blocks.get(prev).map_or(0, Block::len));
        let last = p.block + 1 >= self.doc.blocks.len();
        if blk.is_empty() && !last {
            self.edit(EditKind::Other, cx, |e| {
                e.doc.blocks.remove(p.block);
                e.anchor = end;
                e.head = end;
            });
        } else {
            self.set_cursor(end, false, cx);
        }
        true
    }

    /// Delete at the end of a cell does nothing, an empty line right above a table goes.
    pub(super) fn delete_at_edge(&mut self, cx: &mut Context<Self>) -> bool {
        let p = self.head;
        let Some(blk) = self.doc.blocks.get(p.block) else {
            return false;
        };
        let edge = p.block + 1 < self.doc.blocks.len() && self.other_cell_before(p.block + 1);
        if self.has_selection() || p.offset < blk.len() || !edge {
            return false;
        }
        if blk.cell.is_none() && blk.is_empty() {
            self.edit(EditKind::Other, cx, |e| {
                e.doc.blocks.remove(p.block);
                let at = Pos::new(p.block, 0);
                e.anchor = at;
                e.head = at;
            });
        }
        true
    }

    /// A right click in a cell puts the caret there, unless it is in the selection.
    pub(super) fn right_click_cell(&mut self, p: Pos, cx: &mut Context<Self>) {
        let in_cell = self.doc.blocks.get(p.block).is_some_and(|b| b.cell.is_some());
        let (a, b) = self.selection();
        if in_cell && !(a <= p && p <= b && a != b) {
            self.set_cursor(p, false, cx);
        }
    }
}

/// The table part of the right click menu, only when the caret is in a cell.
pub(super) fn table_menu(menu: PopupMenu, this: &gpui::WeakEntity<RichEditor>) -> PopupMenu {
    let item = |label: &'static str, icon: IconName, cmd: TableCmd| {
        let e = this.clone();
        PopupMenuItem::new(label).icon(icon).on_click(move |_, _, cx| {
            let _ = e.update(cx, |ed, cx| ed.table_cmd(cmd, cx));
        })
    };
    menu.separator()
        .item(item(tr!("Insert row above"), IconName::BetweenHorizontalStart, TableCmd::RowAbove))
        .item(item(tr!("Insert row below"), IconName::BetweenHorizontalEnd, TableCmd::RowBelow))
        .item(item(tr!("Insert column left"), IconName::BetweenVerticalStart, TableCmd::ColLeft))
        .item(item(tr!("Insert column right"), IconName::BetweenVerticalEnd, TableCmd::ColRight))
        .separator()
        .item(item(tr!("Delete row"), IconName::Rows3, TableCmd::DeleteRow))
        .item(item(tr!("Delete column"), IconName::Columns3, TableCmd::DeleteCol))
        .item(item(tr!("Delete table"), IconName::Trash, TableCmd::DeleteTable))
}
