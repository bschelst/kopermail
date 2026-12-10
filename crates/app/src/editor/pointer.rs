// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mouse over the text: the link under it (for the status line, with the real
//! address of a protected link), and the selection that goes on while the page
//! scrolls under a drag (see views/drag_scroll.rs).

use gpui::{Context, Pixels, Point};

use super::RichEditor;

impl RichEditor {
    /// a selection drag is on now
    pub fn is_dragging(&self) -> bool {
        self.dragging || self.is_resizing()
    }

    /// The drag ended outside the text.
    pub fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.dragging = false;
        self.end_resize(cx);
        cx.notify();
    }

    /// The end of the selection to the point under the mouse (a window point, also
    /// above or below the text: the nearest line).
    pub fn drag_head_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.is_resizing() {
            self.resize_to(at, cx);
            return;
        }
        if !self.dragging {
            return;
        }
        if let Some(p) = self.hit(at) {
            let p = self.doc.clamp(p);
            if p != self.head {
                self.head = p;
                cx.notify();
            }
        }
    }

    /// Keep the link under the mouse, None over plain text.
    pub(super) fn follow_link(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let now = self
            .hit(at)
            .map(|p| self.doc.clamp(p))
            .and_then(|p| {
                // the hit is the gap before a char: the char after it is the one under
                // the mouse, nothing at the very end
                let next = self.doc.next_char(p);
                if next == p { None } else { self.doc.style_at(next).link }
            })
            .filter(|l| !l.trim().is_empty());
        if now != self.hover_link {
            self.hover_link = now;
            cx.notify();
        }
    }

    /// The link under the mouse now.
    pub fn hover_link(&self) -> Option<&str> {
        self.hover_link.as_deref()
    }

    pub(crate) fn leave_link(&mut self, cx: &mut Context<Self>) {
        if self.hover_link.take().is_some() {
            cx.notify();
        }
    }
}
