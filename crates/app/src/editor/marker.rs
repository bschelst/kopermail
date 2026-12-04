// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the template variables need of the editor: the {{ word that is typed now,
//! the cursor mark of {{KM_Cursor}}, and the variables shown as coloured tokens.

use gpui::Context;
use richtext::Pos;

use super::RichEditor;

/// A key for the list of the owner while `popup_open`: "enter", "tab", "up", "down".
pub struct PopupKey(pub &'static str);

impl gpui::EventEmitter<PopupKey> for RichEditor {}

impl RichEditor {
    /// The key goes to the owner when a list is open. True: it went there.
    pub(super) fn popup_key(&mut self, key: &'static str, cx: &mut Context<Self>) -> bool {
        if self.popup_open {
            cx.emit(PopupKey(key));
        }
        self.popup_open
    }

    /// The {{ word right before the cursor (nothing selected), with where it starts.
    pub fn typed_var(&self) -> Option<(Pos, Pos, String)> {
        if self.anchor != self.head {
            return None;
        }
        let head = self.doc.clamp(self.head);
        let text = self.doc.blocks.get(head.block)?.text();
        let before = text.get(..head.offset)?;
        let (at, token) = crate::tvars::typed_token(before).map(|(a, t)| (a, t.to_owned()))?;
        Some((Pos::new(head.block, at), head, token))
    }

    /// Take out the mark that {{KM_Cursor}} left and put the cursor there. False when
    /// there was none.
    pub fn take_marker(&mut self, mark: char, cx: &mut Context<Self>) -> bool {
        let found = self.doc.blocks.iter().enumerate().find_map(|(bi, b)| {
            b.text().find(mark).map(|off| Pos::new(bi, off))
        });
        let Some(at) = found else {
            return false;
        };
        let end = Pos::new(at.block, at.offset + mark.len_utf8());
        let start = self.doc.delete(at, end);
        self.changed(cx);
        self.set_cursor(start, false, cx);
        true
    }

    /// Show {{ variables as coloured tokens (the template editor), only on screen.
    pub fn set_show_vars(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut c = self.cache.borrow_mut();
        if c.vars != on {
            c.vars = on;
            drop(c);
            self.version = self.version.wrapping_add(1);
            cx.notify();
        }
    }
}
