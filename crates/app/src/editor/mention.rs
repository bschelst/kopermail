// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the @mention of the compose window needs of the editor: the @word that is
//! typed now, where the caret is on screen, the mention put in as a mailto link, and
//! undo / redo for the buttons at the top.

use gpui::{Context, Pixels, Point};
use richtext::{Pos, Style};

use super::{EditKind, RichEditor};

/// longest text after the @ we still look up
const MAX_QUERY: usize = 40;

/// The @word right before the caret: (byte where the @ is, the text after it). Only at
/// the start of a word, so the @ in a@b.com never opens the list.
pub(crate) fn typed_mention(before: &str) -> Option<(usize, &str)> {
    let at = before.rfind('@')?;
    let query = before.get(at + 1..)?;
    if query.chars().count() > MAX_QUERY || query.chars().any(char::is_whitespace) {
        return None;
    }
    if query.contains('@') {
        return None;
    }
    let prev = before.get(..at)?.chars().next_back();
    let word_start = prev.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\''));
    word_start.then_some((at, query))
}

impl RichEditor {
    /// The @word before the cursor (nothing selected): from the @, the cursor, the text
    /// after the @.
    pub fn typed_mention(&self) -> Option<(Pos, Pos, String)> {
        if self.anchor != self.head {
            return None;
        }
        let head = self.doc.clamp(self.head);
        let text = self.doc.blocks.get(head.block)?.text();
        let before = text.get(..head.offset)?;
        let (at, query) = typed_mention(before)?;
        Some((Pos::new(head.block, at), head, query.to_owned()))
    }

    /// The text of the line before the cursor (or before the selection).
    pub fn text_before(&self) -> String {
        let at = self.doc.clamp(self.selection().0);
        let line = self.doc.blocks.get(at.block).map(|b| b.text().to_string());
        line.and_then(|t| t.get(..at.offset).map(str::to_owned)).unwrap_or_default()
    }

    /// The caret in window coordinates with the line height, from the last paint.
    pub fn caret_point(&self) -> Option<(Point<Pixels>, Pixels)> {
        let c = self.cache.borrow();
        let (pt, h) = c.layout.as_ref()?.caret(self.head)?;
        Some((c.origin + pt, h))
    }

    /// The name as a mailto link in place of the typed @word, a space after it. False
    /// when that part changed meanwhile.
    pub fn insert_mention(
        &mut self,
        a: Pos,
        b: Pos,
        was: &str,
        name: &str,
        url: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let (a, b) = (self.doc.clamp(a), self.doc.clamp(b));
        if self.doc.text_between(a, b) != was || name.trim().is_empty() {
            return false;
        }
        let plain = Style {
            link: None,
            ..self.doc.style_at(a)
        };
        let linked = Style {
            link: Some(url.to_owned()),
            ..plain.clone()
        };
        self.edit(EditKind::Other, cx, |e| {
            let start = e.doc.delete(a, b);
            let mid = e.doc.insert(start, name, &linked);
            let end = e.doc.insert(mid, " ", &plain);
            e.anchor = end;
            e.head = end;
            e.pending = Some(plain);
        });
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// Undo from a button, the same as ctrl+z.
    pub fn undo_step(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.history.back(self.snapshot()) {
            self.restore(s, cx);
        }
    }

    pub fn redo_step(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.history.forward(self.snapshot()) {
            self.restore(s, cx);
        }
    }
}

/// The byte ranges of the links in a block (the @mentions are mailto links). The
/// spelling skips them, a name like Kowalczyk got a red line before.
pub(crate) fn link_spans(b: &richtext::Block) -> Vec<std::ops::Range<usize>> {
    let mut at = 0;
    let mut out = Vec::new();
    for r in &b.runs {
        let end = at + r.text.len();
        if r.style.link.is_some() {
            out.push(at..end);
        }
        at = end;
    }
    out
}

/// A wrong word that is not inside a link.
pub(crate) fn outside_links(r: &std::ops::Range<usize>, links: &[std::ops::Range<usize>]) -> bool {
    !links.iter().any(|l| r.start < l.end && l.start < r.end)
}

#[cfg(test)]
mod tests {
    use super::{link_spans, outside_links, typed_mention};

    #[test]
    fn at_only_at_a_word_start() {
        assert_eq!(typed_mention("@"), Some((0, "")));
        assert_eq!(typed_mention("hi @an"), Some((3, "an")));
        assert_eq!(typed_mention("(@an"), Some((1, "an")));
        // inside an address it is no mention
        assert_eq!(typed_mention("mail a@b.c"), None);
        assert_eq!(typed_mention("a@"), None);
        // a space ends it
        assert_eq!(typed_mention("@an x"), None);
        assert_eq!(typed_mention("no at here"), None);
    }

    #[test]
    fn spelling_skips_the_mention_link() {
        let run = |t: &str, link: Option<&str>| richtext::Run {
            text: t.into(),
            style: richtext::Style { link: link.map(Into::into), ..Default::default() },
        };
        let b = richtext::Block {
            runs: vec![run("Hi ", None), run("Kowalczyk", Some("mailto:a@example.com")), run(" x", None)],
            ..Default::default()
        };
        let links = link_spans(&b);
        assert_eq!(links, vec![3..12]);
        assert!(!outside_links(&(3..12), &links));
        assert!(outside_links(&(0..2), &links));
        assert!(outside_links(&(13..14), &links));
    }
}
