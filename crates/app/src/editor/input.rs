// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The text input of the system, also for accents and other alphabets.

use super::*;

pub(super) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// utf16 index in `s` to a byte index. An index inside a surrogate pair goes past it.
pub(super) fn byte_of_utf16(s: &str, u16: usize) -> usize {
    let mut count = 0;
    for (i, c) in s.char_indices() {
        if count >= u16 {
            return i;
        }
        count += c.len_utf16();
    }
    s.len()
}

impl gpui::EntityInputHandler for RichEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let flat = self.doc.flat_text();
        let (s, e) = (
            byte_of_utf16(&flat, range.start),
            byte_of_utf16(&flat, range.end),
        );
        *adjusted = Some(utf16_len(&flat[..s])..utf16_len(&flat[..e.max(s)]));
        Some(flat[s..e.max(s)].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let flat = self.doc.flat_text();
        let (a, b) = self.selection();
        Some(UTF16Selection {
            range: self.pos_to_utf16(&flat, a)..self.pos_to_utf16(&flat, b),
            reversed: self.head < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let flat = self.doc.flat_text();
        self.marked_utf16(&flat)
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flat = self.doc.flat_text();
        if let Some(r) = range.or_else(|| self.marked_utf16(&flat)) {
            self.anchor = self.flat_utf16_to_pos(&flat, r.start);
            self.head = self.flat_utf16_to_pos(&flat, r.end);
        }
        let composing = self.marked.take().is_some();
        // newlines from the ime or a paste become new blocks, other control chars go
        self.edit(EditKind::Typing, cx, |e| {
            e.replace_selection(text);
        });
        if !composing {
            self.auto_emoticon(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flat = self.doc.flat_text();
        if let Some(r) = range.or_else(|| self.marked_utf16(&flat)) {
            self.anchor = self.flat_utf16_to_pos(&flat, r.start);
            self.head = self.flat_utf16_to_pos(&flat, r.end);
        }
        self.edit(EditKind::Typing, cx, |e| {
            let (start, end) = e.replace_selection(text);
            let (s, t) = (e.doc.to_flat(start), e.doc.to_flat(end));
            e.marked = (!text.is_empty()).then_some(s..t);
            if let Some(sel) = new_selected {
                let inserted = e.doc.flat_text();
                let base = utf16_len(&inserted[..s]);
                e.anchor = e.flat_utf16_to_pos(&inserted, base + sel.start);
                e.head = e.flat_utf16_to_pos(&inserted, base + sel.end);
            }
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: gpui::Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let flat = self.doc.flat_text();
        let p = self.flat_utf16_to_pos(&flat, range.start);
        let (pt, h) = self.layout_do(|l| l.caret(p))?;
        Some(gpui::Bounds::new(
            element_bounds.origin + pt,
            gpui::size(gpui::px(2.), h),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let p = self.hit(point)?;
        let flat = self.doc.flat_text();
        Some(self.pos_to_utf16(&flat, p))
    }
}

impl RichEditor {
    /// The ime range in utf16, safe when the text changed under it.
    fn marked_utf16(&self, flat: &str) -> Option<Range<usize>> {
        let m = self.marked.as_ref()?;
        let fl = |i: usize| {
            let mut i = i.min(flat.len());
            while !flat.is_char_boundary(i) {
                i -= 1;
            }
            utf16_len(&flat[..i])
        };
        Some(fl(m.start)..fl(m.end.max(m.start)))
    }

    fn flat_utf16_to_pos(&self, flat: &str, u16: usize) -> Pos {
        self.doc.from_flat(byte_of_utf16(flat, u16))
    }

    fn pos_to_utf16(&self, flat: &str, p: Pos) -> usize {
        utf16_len(&flat[..self.doc.to_flat(p).min(flat.len())])
    }
}
