// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Where an emoji or a variable goes: the field that had the cursor before the picker
//! or menu took the focus (subject, the To/Cc/Bcc line or the text), not always the text.

use gpui::{Context, Entity, Window};
use gpui_kit::component::input::InputState;

use super::ComposeView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Field {
    #[default]
    Body,
    Subject,
    To,
    Cc,
    Bcc,
}

/// what waits for the next frame to go in a field (a pick without a window at hand)
#[derive(Debug, Default)]
pub(crate) struct FocusMemo {
    pub last: Field,
    pending: Option<(Field, String)>,
}

/// Only text without line breaks goes in a one line field.
pub(crate) fn one_line(text: &str) -> String {
    text.split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

impl ComposeView {
    fn field_state(&self, f: Field) -> Option<Entity<InputState>> {
        match f {
            Field::Body => None,
            Field::Subject => Some(self.subject.clone()),
            Field::To => Some(self.to.clone()),
            Field::Cc => Some(self.cc.clone()),
            Field::Bcc => Some(self.bcc.clone()),
        }
    }

    /// Each frame: keep the field with the cursor, and put in what waits.
    pub(super) fn track_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((f, text)) = self.focus_memo.pending.take() {
            self.put_in_field(f, &text, window, cx);
        }
        let on = |e: &Entity<InputState>, cx: &Context<Self>| {
            gpui::Focusable::focus_handle(e.read(cx), cx).is_focused(window)
        };
        let now = if self.editor.read(cx).focus.is_focused(window) {
            Some(Field::Body)
        } else if on(&self.subject, cx) {
            Some(Field::Subject)
        } else if on(&self.to, cx) {
            Some(Field::To)
        } else if on(&self.cc, cx) {
            Some(Field::Cc)
        } else if on(&self.bcc, cx) {
            Some(Field::Bcc)
        } else {
            None
        };
        if let Some(f) = now {
            self.focus_memo.last = f;
        }
    }

    fn put_in_field(&mut self, f: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.field_state(f) else {
            return;
        };
        let text = one_line(text);
        input.update(cx, |s, cx| {
            s.replace(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Put `text` in the last field with the cursor. False: that was the text of the
    /// mail, the caller puts it there (with its formatting).
    pub(super) fn insert_at_focus(&mut self, text: &str, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let f = self.focus_memo.last;
        if f == Field::Body {
            return false;
        }
        match window {
            Some(w) => self.put_in_field(f, text, w, cx),
            None => {
                // two in one frame: both go in
                let before = self.focus_memo.pending.take().filter(|w| w.0 == f).map(|w| w.1);
                self.focus_memo.pending = Some((f, before.unwrap_or_default() + text));
                cx.notify();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_for_a_field() {
        assert_eq!(one_line("Kind regards,\nPat\r\n"), "Kind regards, Pat");
        assert_eq!(one_line("😀"), "😀");
        assert_eq!(one_line("\n\n"), "");
    }

    #[test]
    fn body_is_the_start() {
        assert_eq!(FocusMemo::default().last, Field::Body);
    }
}
