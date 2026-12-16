// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Line layout of the document: every block wraps on its own, pieces of one style are
//! shaped by gpui, different fonts and sizes can sit on one line with a shared baseline.
//! The same layout answers where the caret is and which position a click hits.

mod fonts;
mod build;

pub use fonts::{Fonts, ink, light_marker, pt_to_px};
use fonts::{hsla, marker_style};
pub use build::layout;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    Font, FontStyle, FontWeight, Hsla, Image, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, TextRun, UnderlineStyle, Window, px, rgb,
};
use richtext::{Align, Block, Doc, ImageFx, Kind, Pos, Style};

use super::picfx;

pub const PAD: f32 = 14.;
pub const INDENT: f32 = 40.;
const LIST_GUTTER: f32 = 26.;
const QUOTE_GUTTER: f32 = 14.;
/// line spacing like "single" in outlook
const LINE_FACTOR: f32 = 1.2;
pub const DEFAULT_PT: u16 = 11;

/// A picture known to the editor: the pixels and its natural size.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct Piece {
    /// byte range in the block text
    pub range: Range<usize>,
    pub x: Pixels,
    pub width: Pixels,
    pub ascent: Pixels,
    pub descent: Pixels,
    /// shared: a line copied out of the memo is cheap (a shaped line is big)
    pub shaped: Option<std::rc::Rc<ShapedLine>>,
    pub picture: Option<Picture>,
    /// a picture run: its id, format and the size of the picture inside the box
    pub image: Option<PieceImage>,
}

#[derive(Clone)]
pub struct PieceImage {
    pub cid: String,
    pub fx: Option<ImageFx>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct LineBox {
    pub block: usize,
    pub start: usize,
    pub end: usize,
    /// top of the line, from the top of the editor
    pub y: Pixels,
    pub height: Pixels,
    /// baseline from `y`
    pub baseline: Pixels,
    /// where text starts when the line is empty
    pub x0: Pixels,
    pub pieces: Vec<Piece>,
    /// the line continues in the next line box (wrapped)
    pub wrapped: bool,
    /// in a table: index in `Layout::tables` and the cell (row * cols + col)
    pub cell: Option<(usize, usize)>,
}

/// Where a table sits: the grid lines and which lines are in which cell.
pub struct TableBox {
    /// x of the column borders, one more than columns
    pub xs: Vec<Pixels>,
    /// y of the row borders, one more than rows
    pub ys: Vec<Pixels>,
    pub cols: usize,
    /// per cell (row major) the range of `Layout::lines`
    pub cells: Vec<Range<usize>>,
    /// clicks between these y belong to the table (the gap around it too)
    pub top: Pixels,
    pub bottom: Pixels,
}

pub struct Marker {
    pub shaped: ShapedLine,
    pub x: Pixels,
    pub baseline_y: Pixels,
    pub ascent: Pixels,
}

#[derive(Default)]
pub struct Layout {
    pub lines: Vec<LineBox>,
    pub markers: Vec<Marker>,
    /// x and y range of the quote bars
    pub bars: Vec<(Pixels, Pixels, Pixels)>,
    pub tables: Vec<TableBox>,
    pub height: Pixels,
}

/// cell padding and the room above and under a table
const CELL_PAD_X: f32 = 6.;
const CELL_PAD_Y: f32 = 3.;
const TABLE_GAP: f32 = 6.;

/// the colours of a variable token: light accent behind, accent text
const VAR_BG: u32 = 0xdbe7fb;
const VAR_INK: u32 = 0x1a56c4;

impl LineBox {
    /// Some of the line is between the two y.
    pub fn in_rows(&self, rows: &Range<Pixels>) -> bool {
        self.y + self.height >= rows.start && self.y <= rows.end
    }
}

impl Layout {
    /// The blocks with a line between the two y, in order, each once.
    pub fn blocks_in(&self, rows: &Range<Pixels>) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .lines
            .iter()
            .filter(|l| l.in_rows(rows))
            .map(|l| l.block)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn x_in_line(line: &LineBox, offset: usize) -> Pixels {
        for p in &line.pieces {
            if offset >= p.range.start && offset <= p.range.end {
                return match &p.shaped {
                    Some(s) => p.x + s.x_for_index(offset - p.range.start),
                    None if offset == p.range.start => p.x,
                    None => p.x + p.width,
                };
            }
        }
        line.pieces.last().map_or(line.x0, |p| p.x + p.width)
    }

    /// The line a position shows on. At a wrap the caret goes to the next line.
    pub fn line_of(&self, pos: Pos) -> Option<usize> {
        let mut last = None;
        for (i, l) in self.lines.iter().enumerate() {
            if l.block == pos.block && pos.offset >= l.start && pos.offset <= l.end {
                if pos.offset < l.end || !l.wrapped {
                    return Some(i);
                }
                last = Some(i);
            }
        }
        last
    }

    /// Top-left of the caret and its height, from the top-left of the editor.
    pub fn caret(&self, pos: Pos) -> Option<(Point<Pixels>, Pixels)> {
        let i = self.line_of(pos)?;
        let l = &self.lines[i];
        Some((Point::new(Self::x_in_line(l, pos.offset), l.y), l.height))
    }

    /// The picture under a point (editor coordinates): where it starts in the text.
    pub fn picture_at(&self, p: Point<Pixels>) -> Option<Pos> {
        self.lines.iter().find_map(|line| {
            let base = line.y + line.baseline;
            line.pieces.iter().find_map(|piece| {
                let inside = piece.image.is_some()
                    && p.x >= piece.x
                    && p.x < piece.x + piece.width
                    && p.y >= base - piece.ascent
                    && p.y < base;
                inside.then(|| Pos::new(line.block, piece.range.start))
            })
        })
    }

    /// Box of the picture that starts at `pos`, without the room for its shadow: x, y,
    /// width, height.
    pub fn picture_box(&self, pos: Pos) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        self.lines
            .iter()
            .filter(|l| l.block == pos.block)
            .find_map(|line| {
                let base = line.y + line.baseline;
                line.pieces
                    .iter()
                    .find(|p| p.image.is_some() && p.range.start == pos.offset)
                    .map(|p| {
                        let fx = p.image.as_ref().and_then(|i| i.fx);
                        let m = fx.map(|f| picfx::shadow_margins(&f));
                        let (l, t, r, b) =
                            m.map_or((0., 0., 0., 0.), |m| (m.left, m.top, m.right, m.bottom));
                        (
                            p.x + px(l),
                            base - p.ascent + px(t),
                            p.width - px(l + r),
                            p.ascent - px(t + b),
                        )
                    })
            })
    }

    /// The position under a point (editor coordinates).
    pub fn hit(&self, p: Point<Pixels>) -> Pos {
        if let Some(t) = self.tables.iter().find(|t| p.y >= t.top && p.y < t.bottom)
            && let Some(pos) = self.hit_table(t, p)
        {
            return pos;
        }
        // the lines outside tables go down the page in order, table lines do not
        let flow: Vec<&LineBox> = self.lines.iter().filter(|l| l.cell.is_none()).collect();
        let lines: Vec<&LineBox> = if flow.is_empty() {
            self.lines.iter().collect()
        } else {
            flow
        };
        let Some(first) = lines.first().copied() else {
            return Pos::default();
        };
        let line = lines
            .iter()
            .copied()
            .find(|l| p.y < l.y + l.height)
            .unwrap_or_else(|| lines.last().copied().unwrap_or(first));
        if p.y < first.y {
            return Pos::new(first.block, first.start);
        }
        Pos::new(line.block, Self::offset_in_line(line, p.x))
    }

    /// The cell under the point, then the line in it.
    fn hit_table(&self, t: &TableBox, p: Point<Pixels>) -> Option<Pos> {
        let cols = t.cols.max(1);
        let rows = t.ys.len().saturating_sub(1).max(1);
        let col =
            t.xs.windows(2)
                .position(|w| p.x < w[1])
                .unwrap_or(cols - 1)
                .min(cols - 1);
        let row =
            t.ys.windows(2)
                .position(|w| p.y < w[1])
                .unwrap_or(rows - 1)
                .min(rows - 1);
        let range = t.cells.get(row * cols + col)?.clone();
        let lines = self.lines.get(range)?;
        let line = lines
            .iter()
            .find(|l| p.y < l.y + l.height)
            .or_else(|| lines.last())?;
        Some(Pos::new(line.block, Self::offset_in_line(line, p.x)))
    }

    /// The line to go to in a cell of table `ti`: its first line going down, its last
    /// going up. The column is the one under `x`.
    fn line_in_cell(&self, ti: usize, row: usize, x: Pixels, down: bool) -> Option<usize> {
        let t = self.tables.get(ti)?;
        let cols = t.cols.max(1);
        let col =
            t.xs.windows(2)
                .position(|w| x < w[1])
                .unwrap_or(cols - 1)
                .min(cols - 1);
        let r = t.cells.get(row * cols + col)?;
        if r.start >= r.end {
            return None;
        }
        Some(if down { r.start } else { r.end - 1 })
    }

    /// Up or down from line `i` that is in cell `ci` of table `ti`.
    fn vertical_in_table(
        &self,
        i: usize,
        ti: usize,
        ci: usize,
        x: Pixels,
        down: bool,
    ) -> Option<usize> {
        let t = self.tables.get(ti)?;
        let range = t.cells.get(ci)?.clone();
        let j = if down { Some(i + 1) } else { i.checked_sub(1) };
        // first the other lines of this cell
        if let Some(j) = j
            && range.contains(&j)
        {
            return Some(j);
        }
        let cols = t.cols.max(1);
        let rows = t.ys.len().saturating_sub(1).max(1);
        let row = ci / cols;
        let next_row = if down {
            Some(row + 1)
        } else {
            row.checked_sub(1)
        };
        if let Some(r) = next_row.filter(|r| *r < rows) {
            let col = ci % cols;
            let cell = t.cells.get(r * cols + col)?;
            if cell.start < cell.end {
                return Some(if down { cell.start } else { cell.end - 1 });
            }
            return self.line_in_cell(ti, r, x, down);
        }
        // out of the table, under or above it
        let first = t
            .cells
            .iter()
            .filter(|c| c.start < c.end)
            .map(|c| c.start)
            .min()?;
        let last = t
            .cells
            .iter()
            .filter(|c| c.start < c.end)
            .map(|c| c.end)
            .max()?;
        if down {
            Some(last)
        } else {
            first.checked_sub(1)
        }
    }

    fn offset_in_line(line: &LineBox, x: Pixels) -> usize {
        for piece in &line.pieces {
            if x < piece.x + piece.width {
                return match &piece.shaped {
                    _ if x <= piece.x => piece.range.start,
                    Some(s) => piece.range.start + s.closest_index_for_x(x - piece.x),
                    None if x < piece.x + piece.width / 2. => piece.range.start,
                    None => piece.range.end,
                };
            }
        }
        // past the end of a wrapped line: before its last char (the space it broke at),
        // the editor rounds this down to a char boundary
        if line.wrapped {
            return line.end.saturating_sub(1).max(line.start);
        }
        line.end
    }

    /// Same x one line up or down. None at the top or bottom.
    pub fn vertical(&self, pos: Pos, goal_x: Pixels, down: bool) -> Option<Pos> {
        let i = self.line_of(pos)?;
        let mut j = match self.lines.get(i)?.cell {
            Some((ti, ci)) => self.vertical_in_table(i, ti, ci, goal_x, down)?,
            None if down => i + 1,
            None => i.checked_sub(1)?,
        };
        // into a table from above or below: the cell under the goal x
        if self.lines.get(i)?.cell.map(|c| c.0) != self.lines.get(j)?.cell.map(|c| c.0)
            && let Some((ti, _)) = self.lines.get(j)?.cell
            && let Some(t) = self.tables.get(ti)
        {
            let rows = t.ys.len().saturating_sub(1).max(1);
            let row = if down { 0 } else { rows - 1 };
            if let Some(k) = self.line_in_cell(ti, row, goal_x, down) {
                j = k;
            }
        }
        let line = self.lines.get(j)?;
        Some(Pos::new(line.block, Self::offset_in_line(line, goal_x)))
    }

    /// PgUp and PgDn: line by line until `step` high is passed, at the same x. The
    /// same pos when there is no line further.
    pub fn page(&self, pos: Pos, goal_x: Pixels, down: bool, step: Pixels) -> Option<Pos> {
        let start_y = self.caret(pos)?.0.y;
        let mut p = pos;
        // never more steps as there are lines, also with a table that loops
        for _ in 0..=self.lines.len() {
            let Some(q) = self.vertical(p, goal_x, down) else { break };
            if q == p {
                break;
            }
            p = q;
            let y = self.caret(p)?.0.y;
            if (y - start_y).abs() >= step {
                break;
            }
        }
        Some(p)
    }

    /// Start and end of the visual line of `pos`, for Home and End.
    pub fn line_bounds(&self, pos: Pos) -> Option<(Pos, Pos)> {
        let l = &self.lines[self.line_of(pos)?];
        let end = if l.wrapped {
            l.end.saturating_sub(1).max(l.start)
        } else {
            l.end
        };
        Some((Pos::new(l.block, l.start), Pos::new(l.block, end)))
    }

    /// Rectangles (x, y, w, h) that show the selection between a and b.
    pub fn selection_rects(&self, a: Pos, b: Pos) -> Vec<(Pixels, Pixels, Pixels, Pixels)> {
        let mut out = Vec::new();
        for l in &self.lines {
            let line_start = Pos::new(l.block, l.start);
            let line_end = Pos::new(l.block, l.end);
            if line_end < a || line_start > b {
                continue;
            }
            // starts right at the wrap of this line: nothing of it is picked, else a
            // word at the start of the next line got a bit of red line here too
            if a == line_end && l.end > l.start && b > line_end {
                continue;
            }
            let from = if a > line_start { a.offset } else { l.start };
            let to = if b < line_end { b.offset } else { l.end };
            let x1 = Self::x_in_line(l, from);
            let mut x2 = Self::x_in_line(l, to);
            // the selection goes on past this line: show the line break too
            if b > line_end {
                x2 += px(6.);
            }
            if x2 > x1 {
                out.push((x1, l.y, x2 - x1, l.height));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::chunks;
    use super::*;

    #[test]
    fn chunks_break_after_spaces() {
        let c = chunks("ab cd  ef");
        assert_eq!(c, vec![0..3, 3..7, 7..9]);
        assert!(chunks("").is_empty());
        assert_eq!(chunks("  x"), vec![0..2, 2..3]);
    }

    #[test]
    fn pictures_fit() {
        let fit = |w, h, a| picfx::image_size(w, h, None, a);
        assert_eq!(fit(1000., 500., 500.), (500., 250.));
        assert_eq!(fit(100., 2000., 500.), (24., 480.));
        assert_eq!(fit(10., 10., 500.), (10., 10.));
    }

    #[test]
    fn light_highlights_keep_dark_text() {
        let underlined = Style {
            underline: true,
            strike: true,
            bold: true,
            highlight: Some(0xffff00),
            ..Style::default()
        };
        let m = marker_style(underlined.clone());
        assert!(!m.underline && !m.strike && m.highlight.is_none());
        assert_eq!(m.bold, underlined.bold, "the dot stays as bold as the text");
        assert!(light_marker(0xffff00));
        assert!(light_marker(0x00ff00));
        assert!(light_marker(0xd9d9d9));
        assert!(!light_marker(0x003966));
    }

    #[test]
    fn ink_lightens_dark_text_only_on_the_dark_page() {
        assert_eq!(ink(0x000000, false), 0x000000);
        assert_eq!(ink(0x000000, true), 0xe6e6e6);
        assert_eq!(ink(0x0563c1, true), 0x6cb6ff);
        // light colours stay
        assert_eq!(ink(0xffd700, true), 0xffd700);
        // a middle red gets lighter, still red
        let red = ink(0xa00000, true);
        assert!(red >> 16 > 0xa0 && red & 0xff < 0x90);
    }
}
