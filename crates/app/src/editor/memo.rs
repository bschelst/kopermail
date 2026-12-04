// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The wrapped lines of every block from the layout before. Typing in a long mail laid
//! out and shaped the whole text on every key, now only the changed block is new.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use std::rc::Rc;

use gpui::{Pixels, ShapedLine};
use richtext::{Block, Kind, Style};

use super::layout::LineBox;

struct Entry {
    block: Block,
    x0: Pixels,
    avail: Pixels,
    lines: Vec<LineBox>,
    /// the layout that used it last
    used: u64,
}

impl Entry {
    fn fits(&self, block: &Block, x0: Pixels, avail: Pixels) -> bool {
        self.x0 == x0 && self.avail == avail && same_text(&self.block, block)
    }
}

/// what the wrap looks at: the cell does not change the lines
fn same_text(a: &Block, b: &Block) -> bool {
    a.kind == b.kind && a.align == b.align && a.indent == b.indent && a.runs == b.runs
}

fn key(block: &Block, x0: Pixels, avail: Pixels) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    block.kind.hash(&mut h);
    block.align.hash(&mut h);
    block.indent.hash(&mut h);
    for r in &block.runs {
        r.text.hash(&mut h);
        r.style.hash(&mut h);
    }
    f32::from(x0).to_bits().hash(&mut h);
    f32::from(avail).to_bits().hash(&mut h);
    h.finish()
}

/// a frame lays out at a few widths (the size probes of the flex layout, then the real
/// one), what one of the last layouts used stays
const KEEP_LAYOUTS: u64 = 6;

/// Lines per block of the last layouts. What was not used by one of them is dropped,
/// so this stays a few times the text at most.
#[derive(Default)]
pub struct BlockMemo {
    entries: HashMap<u64, Vec<Entry>>,
    /// count of layouts
    generation: u64,
    /// the look the lines were made with, another look starts empty
    look: Option<(bool, bool)>,
}

impl BlockMemo {
    /// Start a layout: the dark page and the token look colour the shaped text.
    pub fn begin(&mut self, dark: bool, vars: bool) {
        if self.look != Some((dark, vars)) {
            self.entries.clear();
            self.look = Some((dark, vars));
        }
        self.generation += 1;
    }

    /// End a layout: what the last layouts did not use goes.
    pub fn end(&mut self) {
        let keep_from = self.generation.saturating_sub(KEEP_LAYOUTS - 1);
        self.entries.retain(|_, v| {
            v.retain(|e| e.used >= keep_from);
            !v.is_empty()
        });
    }

    /// The lines of a block, from before when it did not change, else `make` makes them.
    pub fn lines(
        &mut self,
        block: &Block,
        bi: usize,
        x0: Pixels,
        avail: Pixels,
        make: impl FnOnce() -> Vec<LineBox>,
    ) -> Vec<LineBox> {
        let k = key(block, x0, avail);
        let generation = self.generation;
        let slot = self.entries.entry(k).or_default();
        // the same block twice (empty lines) shares one entry
        let lines = if let Some(e) = slot.iter_mut().find(|e| e.fits(block, x0, avail)) {
            e.used = generation;
            e.lines.clone()
        } else {
            let lines = make();
            slot.push(Entry {
                block: block.clone(),
                x0,
                avail,
                lines: lines.clone(),
                used: generation,
            });
            lines
        };
        lines
            .into_iter()
            .map(|mut l| {
                l.block = bi;
                l
            })
            .collect()
    }
}

struct Shape {
    text: String,
    style: Style,
    kind: Kind,
    shaped: Rc<ShapedLine>,
    used: u64,
}

/// Every word shaped once and shared by the layouts at all widths: a frame lays out
/// at a few widths, each of them had its own copy of all the shaped words (a long
/// reply took hundreds of MB).
#[derive(Default)]
pub struct ShapeCache {
    entries: HashMap<u64, Vec<Shape>>,
    generation: u64,
    look: Option<(bool, bool)>,
}

fn shape_key(text: &str, style: &Style, kind: Kind) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    style.hash(&mut h);
    kind.hash(&mut h);
    h.finish()
}

impl ShapeCache {
    pub fn begin(&mut self, dark: bool, vars: bool) {
        if self.look != Some((dark, vars)) {
            self.entries.clear();
            self.look = Some((dark, vars));
        }
        self.generation += 1;
    }

    pub fn end(&mut self) {
        let keep_from = self.generation.saturating_sub(KEEP_LAYOUTS - 1);
        self.entries.retain(|_, v| {
            v.retain(|e| e.used >= keep_from);
            !v.is_empty()
        });
    }

    /// The shaped text of one word with its style, `make` shapes it when it is new.
    pub fn get(
        &mut self,
        text: &str,
        style: &Style,
        kind: Kind,
        make: impl FnOnce() -> ShapedLine,
    ) -> Rc<ShapedLine> {
        let generation = self.generation;
        let slot = self.entries.entry(shape_key(text, style, kind)).or_default();
        if let Some(e) = slot.iter_mut().find(|e| e.kind == kind && e.text == text && &e.style == style) {
            e.used = generation;
            return e.shaped.clone();
        }
        let shaped = Rc::new(make());
        slot.push(Shape {
            text: text.to_owned(),
            style: style.clone(),
            kind,
            shaped: shaped.clone(),
            used: generation,
        });
        shaped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;
    use richtext::{Run, Style};

    fn block(text: &str) -> Block {
        Block {
            runs: vec![Run { text: text.into(), style: Style::default() }],
            ..Default::default()
        }
    }

    fn line(start: usize) -> LineBox {
        LineBox {
            block: 0,
            start,
            end: start,
            y: px(0.),
            height: px(10.),
            baseline: px(8.),
            x0: px(0.),
            pieces: Vec::new(),
            wrapped: false,
            cell: None,
        }
    }

    #[test]
    fn an_unchanged_block_is_not_made_again() {
        let mut m = BlockMemo::default();
        let mut made = 0;
        for round in 0..3 {
            m.begin(false, false);
            let got = m.lines(&block("hello"), round, px(14.), px(500.), || {
                made += 1;
                vec![line(0)]
            });
            m.end();
            assert_eq!(got.len(), 1);
            // the index of the block follows where it is now
            assert_eq!(got[0].block, round);
        }
        assert_eq!(made, 1);
    }

    #[test]
    fn changed_text_width_or_look_makes_new_lines() {
        let mut m = BlockMemo::default();
        let mut made = 0;
        let mut run = |m: &mut BlockMemo, text: &str, w: f32, dark: bool| {
            m.begin(dark, false);
            m.lines(&block(text), 0, px(14.), px(w), || {
                made += 1;
                vec![line(0)]
            });
            m.end();
        };
        run(&mut m, "a", 500., false);
        run(&mut m, "ab", 500., false);
        run(&mut m, "ab", 400., false);
        run(&mut m, "ab", 400., true);
        run(&mut m, "ab", 400., true);
        assert_eq!(made, 4);
    }

    #[test]
    fn only_what_the_last_layouts_used_stays() {
        let mut m = BlockMemo::default();
        m.begin(false, false);
        for (i, t) in ["a", "b", "c"].iter().enumerate() {
            m.lines(&block(t), i, px(14.), px(500.), || vec![line(0)]);
        }
        m.end();
        for _ in 0..KEEP_LAYOUTS {
            m.begin(false, false);
            m.lines(&block("a"), 0, px(14.), px(500.), || vec![line(0)]);
            m.end();
        }
        let n: usize = m.entries.values().map(Vec::len).sum();
        assert_eq!(n, 1);
    }

    #[test]
    fn two_widths_in_turn_both_stay() {
        let mut m = BlockMemo::default();
        let mut made = 0;
        for _ in 0..4 {
            for w in [400., 500.] {
                m.begin(false, false);
                m.lines(&block("a"), 0, px(14.), px(w), || {
                    made += 1;
                    vec![line(0)]
                });
                m.end();
            }
        }
        assert_eq!(made, 2);
    }

    #[test]
    fn a_word_is_shaped_once_for_all_widths() {
        let mut c = ShapeCache::default();
        let mut made = 0;
        for _ in 0..3 {
            c.begin(false, false);
            for w in ["hello ", "world", "hello "] {
                c.get(w, &Style::default(), Kind::Paragraph, || {
                    made += 1;
                    ShapedLine::default()
                });
            }
            c.end();
        }
        assert_eq!(made, 2);
        // bold is another shape
        c.begin(false, false);
        let bold = Style { bold: true, ..Style::default() };
        c.get("hello ", &bold, Kind::Paragraph, || {
            made += 1;
            ShapedLine::default()
        });
        assert_eq!(made, 3);
        // another look starts empty
        c.begin(true, false);
        c.get("hello ", &bold, Kind::Paragraph, || {
            made += 1;
            ShapedLine::default()
        });
        assert_eq!(made, 4);
    }
}
