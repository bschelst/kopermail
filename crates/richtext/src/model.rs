// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Document model and edit operations. Positions are a block index plus a byte offset in
//! the text of that block. Every operation leaves the document valid: at least one block,
//! offsets on char boundaries, no empty runs except the one of an empty block.
//! Tables are flat too: a block can carry a cell address, see table.rs.

pub use crate::table::Cell;

/// An inline picture is this one character in the text, its run carries the picture id.
pub const IMAGE_CHAR: char = '\u{FFFC}';

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// 0xRRGGBB
    pub color: Option<u32>,
    pub highlight: Option<u32>,
    pub font: Option<String>,
    /// points
    pub size: Option<u16>,
    pub link: Option<String>,
    /// content id of an inline picture, the run text is IMAGE_CHAR then
    pub image: Option<String>,
    /// border, shadow and size of that picture, None is as it is
    pub image_fx: Option<crate::ImageFx>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Paragraph,
    /// 1 to 3
    Heading(u8),
    Quote,
    Bullet,
    Numbered,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub align: Align,
    /// steps of 40px, like the indent button in outlook
    pub indent: u8,
    pub runs: Vec<Run>,
    /// the table cell this block is in, None outside a table
    pub cell: Option<Cell>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub block: usize,
    pub offset: usize,
}

impl Pos {
    pub fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

pub const MAX_INDENT: u8 = 8;

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

impl Block {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.runs.iter().map(|r| r.text.len()).sum()
    }

    /// `offset` capped to the block and rounded down to a char boundary.
    fn floor(&self, offset: usize) -> usize {
        let mut at = 0;
        for r in &self.runs {
            let len = r.text.len();
            if offset < at + len {
                return at + floor_boundary(&r.text, offset - at);
            }
            at += len;
        }
        at
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// An empty block like this one, same kind, alignment and indent.
    fn empty_like(&self) -> Block {
        Block {
            kind: self.kind,
            align: self.align,
            indent: self.indent,
            runs: Vec::new(),
            // enter in a cell stays in that cell
            cell: self.cell,
        }
    }

    /// Split the run at `offset` so a run starts there. Returns that run index.
    fn split_at(&mut self, offset: usize) -> usize {
        let mut at = 0;
        for i in 0..self.runs.len() {
            let len = self.runs[i].text.len();
            if offset == at {
                return i;
            }
            if offset < at + len {
                let cut = floor_boundary(&self.runs[i].text, offset - at);
                if cut == 0 {
                    return i;
                }
                let tail = self.runs[i].text.split_off(cut);
                let style = self.runs[i].style.clone();
                self.runs.insert(i + 1, Run { text: tail, style });
                return i + 1;
            }
            at += len;
        }
        self.runs.len()
    }

    /// Glue runs with the same style, drop empty ones. Pictures stay one run each.
    fn normalize(&mut self) {
        self.runs.retain(|r| !r.text.is_empty());
        let mut out: Vec<Run> = Vec::with_capacity(self.runs.len());
        for r in self.runs.drain(..) {
            match out.last_mut() {
                Some(last) if last.style == r.style && r.style.image.is_none() => {
                    last.text.push_str(&r.text)
                }
                _ => out.push(r),
            }
        }
        self.runs = out;
    }

    /// Runs in the byte range, split at its edges, as an index range.
    fn runs_in(&mut self, start: usize, end: usize) -> std::ops::Range<usize> {
        let a = self.split_at(start);
        let b = self.split_at(end);
        a..b
    }

    /// Style of the text right before `offset`, or of the first run at the start.
    pub fn style_at(&self, offset: usize) -> Style {
        let mut at = 0;
        let mut found = None;
        for r in &self.runs {
            if at < offset || found.is_none() {
                found = Some(&r.style);
            }
            at += r.text.len();
            if at >= offset {
                break;
            }
        }
        let mut s = found.cloned().unwrap_or_default();
        // typing after a picture or a link does not continue them
        s.image = None;
        s.image_fx = None;
        s
    }
}

impl Doc {
    pub fn new() -> Self {
        Self {
            blocks: vec![Block::default()],
        }
    }

    pub fn from_text(text: &str) -> Self {
        let mut d = Self::new();
        d.insert(Pos::default(), text, &Style::default());
        d
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(Block::is_empty)
    }

    pub fn end(&self) -> Pos {
        let last = self.blocks.len() - 1;
        Pos::new(last, self.blocks[last].len())
    }

    /// The nearest valid position. Only the run that holds the offset is looked at,
    /// this runs on every key and every mouse move.
    pub fn clamp(&self, p: Pos) -> Pos {
        let block = p.block.min(self.blocks.len() - 1);
        Pos::new(block, self.blocks[block].floor(p.offset))
    }

    /// All text with a newline between blocks, the way the ime and the clipboard see it.
    pub fn flat_text(&self) -> String {
        self.blocks
            .iter()
            .map(Block::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn to_flat(&self, p: Pos) -> usize {
        let p = self.clamp(p);
        self.blocks[..p.block]
            .iter()
            .map(|b| b.len() + 1)
            .sum::<usize>()
            + p.offset
    }

    pub fn from_flat(&self, mut flat: usize) -> Pos {
        for (i, b) in self.blocks.iter().enumerate() {
            let len = b.len();
            if flat <= len {
                return self.clamp(Pos::new(i, flat));
            }
            flat -= len + 1;
        }
        self.end()
    }

    pub fn text_between(&self, a: Pos, b: Pos) -> String {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let flat = self.flat_text();
        flat[self.to_flat(a)..self.to_flat(b)].to_owned()
    }

    pub fn style_at(&self, p: Pos) -> Style {
        let p = self.clamp(p);
        self.blocks[p.block].style_at(p.offset)
    }

    /// Insert text, a newline starts a new block. Returns the position after it.
    pub fn insert(&mut self, p: Pos, text: &str, style: &Style) -> Pos {
        let mut p = self.clamp(p);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                p = self.split_block(p);
            }
            let clean: String = line
                .chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control() && *c != IMAGE_CHAR)
                .collect();
            if clean.is_empty() {
                continue;
            }
            let block = &mut self.blocks[p.block];
            let at = block.split_at(p.offset);
            block.runs.insert(
                at,
                Run {
                    text: clean.clone(),
                    style: Style {
                        image: None,
                        image_fx: None,
                        ..style.clone()
                    },
                },
            );
            block.normalize();
            p.offset += clean.len();
        }
        p
    }

    /// An inline picture at `p`.
    pub fn insert_image(&mut self, p: Pos, cid: &str) -> Pos {
        let p = self.clamp(p);
        let block = &mut self.blocks[p.block];
        let at = block.split_at(p.offset);
        block.runs.insert(
            at,
            Run {
                text: IMAGE_CHAR.to_string(),
                style: Style {
                    image: Some(cid.to_owned()),
                    ..Style::default()
                },
            },
        );
        block.normalize();
        Pos::new(p.block, p.offset + IMAGE_CHAR.len_utf8())
    }

    /// The picture that starts at `p`: its id and its format.
    pub fn picture_at(&self, p: Pos) -> Option<(String, Option<crate::ImageFx>)> {
        let block = self.blocks.get(p.block)?;
        let mut at = 0;
        for r in &block.runs {
            if at == p.offset
                && let Some(cid) = &r.style.image
            {
                return Some((cid.clone(), r.style.image_fx));
            }
            at += r.text.len();
            if at > p.offset {
                break;
            }
        }
        None
    }

    /// New format for the picture that starts at `p`, a plain one is stored as None.
    pub fn set_picture_fx(&mut self, p: Pos, fx: Option<crate::ImageFx>) -> bool {
        let fx = fx.filter(|f| !f.is_plain());
        let Some(block) = self.blocks.get_mut(p.block) else {
            return false;
        };
        let mut at = 0;
        for r in &mut block.runs {
            if at == p.offset && r.style.image.is_some() {
                r.style.image_fx = fx;
                return true;
            }
            at += r.text.len();
            if at > p.offset {
                break;
            }
        }
        false
    }

    /// Enter: the block splits. After a heading comes a normal paragraph, like outlook.
    pub fn split_block(&mut self, p: Pos) -> Pos {
        let p = self.clamp(p);
        let block = &mut self.blocks[p.block];
        let at = block.split_at(p.offset);
        let tail: Vec<Run> = block.runs.split_off(at);
        let mut next = block.empty_like();
        if matches!(next.kind, Kind::Heading(_)) {
            next.kind = Kind::Paragraph;
        }
        next.runs = tail;
        block.normalize();
        next.normalize();
        self.blocks.insert(p.block + 1, next);
        Pos::new(p.block + 1, 0)
    }

    /// Delete between two positions, blocks in between go, the two ends join. Over table
    /// cells only the text goes, the grid stays. A table that is all inside the range,
    /// with text around it selected too, goes as a whole.
    pub fn delete(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        if a == b {
            return a;
        }
        if a.block == b.block {
            return self.delete_plain(a, b);
        }
        let b = self.drop_covered_tables(a, b);
        if a >= b {
            return self.clamp(a);
        }
        // from the back: every run of blocks of the same cell (or outside a table)
        // joins on its own, so no cell ever joins another one
        let mut hi = b.block;
        loop {
            let key = self.blocks.get(hi).and_then(|x| x.cell);
            let mut lo = hi;
            while lo > a.block && self.blocks.get(lo - 1).and_then(|x| x.cell) == key {
                lo -= 1;
            }
            let start = if lo == a.block { a.offset } else { 0 };
            let end = if hi == b.block {
                b.offset
            } else {
                self.blocks.get(hi).map_or(0, Block::len)
            };
            self.delete_plain(Pos::new(lo, start), Pos::new(hi, end));
            if lo <= a.block {
                break;
            }
            hi = lo - 1;
        }
        self.clamp(a)
    }

    /// Tables fully between a and b, with more than the table selected, go. Returns the
    /// new end of the range.
    fn drop_covered_tables(&mut self, a: Pos, mut b: Pos) -> Pos {
        let mut i = a.block;
        while i <= b.block && i < self.blocks.len() {
            let Some((s, e)) = self.table_span(i) else {
                i += 1;
                continue;
            };
            let last = e - 1;
            let covered = Pos::new(s, 0) >= a
                && (last < b.block || (last == b.block && b.offset >= self.blocks[last].len()));
            let beyond = a.block < s || b.block >= e;
            if !(covered && beyond) {
                i = e;
                continue;
            }
            self.blocks.drain(s..e);
            if b.block >= e {
                b.block -= e - s;
            } else {
                // b was the end of the table, now it is the end of the block before it
                let prev = s.saturating_sub(1);
                b = Pos::new(prev, self.blocks.get(prev).map_or(0, Block::len));
            }
            if self.blocks.is_empty() {
                self.blocks.push(Block::default());
                return Pos::default();
            }
            i = s;
        }
        self.clamp(b)
    }

    /// The delete of before tables: blocks in between go, the two ends join.
    pub(crate) fn delete_plain(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        if a == b {
            return a;
        }
        if a.block == b.block {
            let block = &mut self.blocks[a.block];
            let r = block.runs_in(a.offset, b.offset);
            block.runs.drain(r);
            block.normalize();
            return a;
        }
        let tail = {
            let last = &mut self.blocks[b.block];
            let at = last.split_at(b.offset);
            last.runs.split_off(at)
        };
        let first = &mut self.blocks[a.block];
        let at = first.split_at(a.offset);
        first.runs.truncate(at);
        first.runs.extend(tail);
        first.normalize();
        self.blocks.drain(a.block + 1..=b.block);
        a
    }

    /// Change the style of everything between a and b.
    // the index is the block number, compared with a and b
    #[allow(clippy::needless_range_loop)]
    pub fn format(&mut self, a: Pos, b: Pos, f: impl Fn(&mut Style)) {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        for i in a.block..=b.block {
            let block = &mut self.blocks[i];
            let start = if i == a.block { a.offset } else { 0 };
            let end = if i == b.block { b.offset } else { block.len() };
            let r = block.runs_in(start, end);
            for run in &mut block.runs[r] {
                if run.style.image.is_none() {
                    f(&mut run.style);
                }
            }
            block.normalize();
        }
    }

    /// Does all text between a and b have this? Pictures do not count.
    // the index is the block number, compared with a and b
    #[allow(clippy::needless_range_loop)]
    pub fn all(&self, a: Pos, b: Pos, pred: impl Fn(&Style) -> bool) -> bool {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let mut any = false;
        for i in a.block..=b.block {
            let block = &self.blocks[i];
            let start = if i == a.block { a.offset } else { 0 };
            let end = if i == b.block { b.offset } else { block.len() };
            let mut at = 0;
            for r in &block.runs {
                let (rs, re) = (at, at + r.text.len());
                at = re;
                if re <= start || rs >= end || r.style.image.is_some() {
                    continue;
                }
                any = true;
                if !pred(&r.style) {
                    return false;
                }
            }
        }
        any
    }

    /// Change the blocks a and b are in (heading, list, alignment, indent).
    pub fn blocks_mut(&mut self, a: Pos, b: Pos, mut f: impl FnMut(&mut Block)) {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        for block in &mut self.blocks[a.block..=b.block] {
            f(block);
        }
    }

    /// Put another document in at `p` (a signature, a template, a paste with style).
    /// Its first block joins the current one, the rest follow as their own blocks.
    pub fn insert_doc(&mut self, p: Pos, other: &Doc) -> Pos {
        let p = self.clamp(p);
        // the blocks field is public, an empty list must not panic below
        if other.blocks.is_empty() || (other.is_empty() && other.blocks.len() == 1) {
            return p;
        }
        let here = self.blocks[p.block].cell;
        let mut incoming = other.blocks.clone();
        if let Some(c) = here {
            // no table in a table: all of it lands in this cell
            for b in &mut incoming {
                b.cell = Some(c);
            }
            return self.join_blocks(p, incoming);
        }
        if incoming.iter().all(|b| b.cell.is_none()) {
            return self.join_blocks(p, incoming);
        }
        self.insert_with_tables(p, incoming)
    }

    /// A pasted table: fresh ids, its own blocks between the two halves of this one.
    fn insert_with_tables(&mut self, p: Pos, incoming: Vec<Block>) -> Pos {
        let mut part = Doc { blocks: incoming };
        part.fix_grids();
        // the empty line under a pasted table: the rest of this line follows already
        let n = part.blocks.len();
        if n >= 2 && part.blocks[n - 1].is_empty() && part.blocks[n - 1].cell.is_none() && part.blocks[n - 2].cell.is_some() {
            part.blocks.pop();
        }
        let mut next = self.next_table_id();
        let mut ids = std::collections::HashMap::new();
        for b in &mut part.blocks {
            if let Some(c) = &mut b.cell {
                c.table = *ids.entry(c.table).or_insert_with(|| {
                    let n = next;
                    next = next.saturating_add(1);
                    n
                });
            }
        }
        let head_empty = self.blocks[p.block].is_empty();
        let tail = self.split_block(p);
        let n = part.blocks.len();
        self.blocks.splice(tail.block..tail.block, part.blocks);
        let mut at = tail.block + n;
        if head_empty {
            self.blocks.remove(p.block);
            at -= 1;
        }
        self.fix_tables();
        self.clamp(Pos::new(at, 0))
    }

    /// The old way of `insert_doc`: the first block joins the one at `p`.
    fn join_blocks(&mut self, p: Pos, mut incoming: Vec<Block>) -> Pos {
        if incoming.is_empty() {
            return p;
        }
        let tail_pos = self.split_block(p);
        let mut tail = self.blocks.remove(tail_pos.block);
        let first = incoming.remove(0);
        let head = &mut self.blocks[p.block];
        head.runs.extend(first.runs);
        head.normalize();
        let mut at = p.block;
        for b in incoming {
            at += 1;
            self.blocks.insert(at, b);
        }
        let end = Pos::new(at, self.blocks[at].len());
        let last = &mut self.blocks[at];
        last.runs.append(&mut tail.runs);
        last.normalize();
        end
    }

    /// Number shown in front of a numbered item: its place among the numbered items
    /// right above it with the same indent.
    pub fn number_of(&self, block: usize) -> usize {
        let me = &self.blocks[block];
        let mut n = 1;
        for b in self.blocks[..block].iter().rev() {
            // a list in a table cell counts on its own
            if b.cell != me.cell {
                break;
            }
            if b.kind == Kind::Numbered && b.indent == me.indent {
                n += 1;
            } else if b.kind == Kind::Numbered && b.indent > me.indent {
                continue;
            } else {
                break;
            }
        }
        n
    }

    /// Start of the word before `p` in its block, or the end of the block before.
    pub fn word_left(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        if p.offset == 0 {
            return if p.block == 0 {
                p
            } else {
                Pos::new(p.block - 1, self.blocks[p.block - 1].len())
            };
        }
        let text = self.blocks[p.block].text();
        let before = &text[..p.offset];
        let trimmed = before.trim_end();
        let start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8());
        Pos::new(p.block, start)
    }

    pub fn word_right(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        let text = self.blocks[p.block].text();
        if p.offset >= text.len() {
            return if p.block + 1 < self.blocks.len() {
                Pos::new(p.block + 1, 0)
            } else {
                p
            };
        }
        let after = &text[p.offset..];
        let skip_space = after.len() - after.trim_start().len();
        let rest = &after[skip_space..];
        let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
        Pos::new(p.block, p.offset + skip_space + word)
    }

    /// The word around `p`, for a double click.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let p = self.clamp(p);
        let text = self.blocks[p.block].text();
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '@' || c == '.';
        let start = text[..p.offset]
            .char_indices()
            .rev()
            .find(|(_, c)| !is_word(*c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = text[p.offset..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(text.len(), |(i, _)| p.offset + i);
        (Pos::new(p.block, start), Pos::new(p.block, end))
    }

    pub fn prev_char(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        if p.offset == 0 {
            return if p.block == 0 {
                p
            } else {
                Pos::new(p.block - 1, self.blocks[p.block - 1].len())
            };
        }
        let text = self.blocks[p.block].text();
        let len = text[..p.offset]
            .chars()
            .next_back()
            .map_or(0, char::len_utf8);
        Pos::new(p.block, p.offset - len)
    }

    pub fn next_char(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        let text = self.blocks[p.block].text();
        if p.offset >= text.len() {
            return if p.block + 1 < self.blocks.len() {
                Pos::new(p.block + 1, 0)
            } else {
                p
            };
        }
        let len = text[p.offset..].chars().next().map_or(0, char::len_utf8);
        Pos::new(p.block, p.offset + len)
    }
}

pub fn order(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> Style {
        Style {
            bold: true,
            ..Style::default()
        }
    }

    #[test]
    fn insert_split_and_delete() {
        let mut d = Doc::from_text("hello world\nsecond");
        assert_eq!(d.blocks.len(), 2);
        assert_eq!(d.flat_text(), "hello world\nsecond");
        let p = d.insert(Pos::new(0, 5), ",", &Style::default());
        assert_eq!(p, Pos::new(0, 6));
        let end = d.delete(Pos::new(0, 6), Pos::new(1, 3));
        assert_eq!(end, Pos::new(0, 6));
        assert_eq!(d.flat_text(), "hello,ond");
        let p = d.split_block(Pos::new(0, 6));
        assert_eq!(d.flat_text(), "hello,\nond");
        assert_eq!(d.prev_char(p), Pos::new(0, 6));
    }

    #[test]
    fn formatting_splits_and_merges_runs() {
        let mut d = Doc::from_text("one two three");
        d.format(Pos::new(0, 4), Pos::new(0, 7), |s| s.bold = true);
        assert_eq!(d.blocks[0].runs.len(), 3);
        assert!(d.all(Pos::new(0, 4), Pos::new(0, 7), |s| s.bold));
        assert!(!d.all(Pos::new(0, 0), Pos::new(0, 7), |s| s.bold));
        d.format(Pos::new(0, 0), Pos::new(0, 13), |s| s.bold = true);
        assert_eq!(d.blocks[0].runs.len(), 1);
        assert_eq!(d.style_at(Pos::new(0, 3)), bold());
    }

    #[test]
    fn headings_end_on_enter_and_lists_number() {
        let mut d = Doc::from_text("Title");
        d.blocks_mut(Pos::default(), Pos::default(), |b| {
            b.kind = Kind::Heading(1)
        });
        let p = d.split_block(d.end());
        assert_eq!(d.blocks[p.block].kind, Kind::Paragraph);
        let mut l = Doc::from_text("a\nb\nc");
        l.blocks_mut(Pos::new(0, 0), Pos::new(2, 0), |b| b.kind = Kind::Numbered);
        l.blocks[1].indent = 1;
        assert_eq!((l.number_of(0), l.number_of(1), l.number_of(2)), (1, 1, 2));
    }

    #[test]
    fn unicode_is_safe() {
        let mut d = Doc::from_text("héllo 😀 x");
        let p = d.clamp(Pos::new(0, 2)); // inside é
        assert_eq!(p, Pos::new(0, 1));
        assert_eq!(d.next_char(Pos::new(0, 6)).offset, 7);
        assert_eq!(d.next_char(Pos::new(0, 7)).offset, 11);
        d.format(Pos::new(0, 2), Pos::new(0, 8), |s| s.italic = true);
        assert_eq!(d.flat_text(), "héllo 😀 x");
        assert_eq!(d.word_left(Pos::new(0, 6)), Pos::new(0, 0));
        assert_eq!(d.word_right(Pos::new(0, 0)), Pos::new(0, 6));
    }

    #[test]
    fn picture_format_sits_on_the_run() {
        let mut d = Doc::from_text("ab");
        d.insert_image(Pos::new(0, 1), "img1");
        let fx = crate::ImageFx {
            shadow: true,
            ..crate::ImageFx::default()
        };
        assert!(d.set_picture_fx(Pos::new(0, 1), Some(fx)));
        assert_eq!(d.picture_at(Pos::new(0, 1)), Some(("img1".into(), Some(fx))));
        // not on a picture: nothing happens
        assert!(!d.set_picture_fx(Pos::new(0, 0), Some(fx)));
        assert_eq!(d.picture_at(Pos::new(0, 0)), None);
        // typing after it does not take the format along
        assert!(d.style_at(Pos::new(0, 4)).image_fx.is_none());
        // plain is stored as nothing
        d.set_picture_fx(Pos::new(0, 1), Some(crate::ImageFx::default()));
        assert_eq!(d.picture_at(Pos::new(0, 1)), Some(("img1".into(), None)));
    }

    #[test]
    fn insert_doc_and_images() {
        let mut d = Doc::from_text("ab");
        let mut sig = Doc::from_text("x\ny");
        sig.format(Pos::default(), sig.end(), |s| s.italic = true);
        let end = d.insert_doc(Pos::new(0, 1), &sig);
        assert_eq!(d.flat_text(), "ax\nyb");
        assert_eq!(end, Pos::new(1, 1));
        let p = d.insert_image(Pos::new(0, 0), "img1");
        assert_eq!(p.offset, 3);
        assert_eq!(d.blocks[0].runs[0].style.image.as_deref(), Some("img1"));
        assert!(d.style_at(p).image.is_none());
        // a pasted object character is no picture
        let mut t = Doc::new();
        t.insert(Pos::default(), "a\u{FFFC}b\tc", &Style::default());
        assert_eq!(t.flat_text(), "ab c");
    }
}
