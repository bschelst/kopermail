// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find in the text being written: where a word is, and the hit selected.

use gpui::{Context, Pixels, Point};
use richtext::Pos;

use super::RichEditor;

impl RichEditor {
    /// Where `q` is in the text, case does not matter. Per block, a hit over two
    /// paragraphs is not found (like outlook).
    pub fn find_hits(&self, q: &str) -> Vec<(Pos, Pos)> {
        let mut out = Vec::new();
        for (i, b) in self.doc.blocks.iter().enumerate() {
            let text = b.text();
            for r in crate::views::find::text_hits(&text, q) {
                out.push((Pos::new(i, r.start), Pos::new(i, r.end)));
                if out.len() >= crate::views::find::MAX_HITS {
                    return out;
                }
            }
        }
        out
    }

    /// Select a hit, the text stays as it is.
    pub fn select_range(&mut self, a: Pos, b: Pos, cx: &mut Context<Self>) {
        self.anchor = self.doc.clamp(a);
        self.head = self.doc.clamp(b);
        self.pending = None;
        self.goal_x = None;
        self.marked = None;
        cx.notify();
    }

    /// A place in window coordinates with its line height, from the last paint.
    pub fn point_of(&self, p: Pos) -> Option<(Point<Pixels>, Pixels)> {
        let c = self.cache.borrow();
        let (pt, h) = c.layout.as_ref()?.caret(p)?;
        Some((c.origin + pt, h))
    }
}
