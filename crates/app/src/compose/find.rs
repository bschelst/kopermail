// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find in the mail you write, the quoted mail under it too: a field over the text,
//! the hit gets selected and scrolled in sight, Enter goes to the next one.

use lang::tr;
use gpui::{Entity, Window, px};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use super::*;

#[derive(Default)]
pub(crate) struct ComposeFind {
    pub open: bool,
    input: Option<Entity<InputState>>,
    /// the hit that is current, counted from 0
    index: usize,
    _sub: Option<gpui::Subscription>,
}

impl ComposeView {
    fn find_query(&self, cx: &gpui::App) -> Option<String> {
        if !self.find.open {
            return None;
        }
        let q = self.find.input.as_ref()?.read(cx).value().trim().to_owned();
        (!q.is_empty()).then_some(q)
    }

    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Find in this mail")));
            let sub = cx.subscribe_in(&input, window, |v, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => {
                        v.find.index = 0;
                        v.find_select(cx);
                    }
                    InputEvent::PressEnter { shift, .. } => v.find_step(!shift, cx),
                    _ => {}
                }
                let _ = window;
                cx.notify();
            });
            self.find.input = Some(input);
            self.find._sub = Some(sub);
        }
        // the preview has no cursor to show a hit with
        self.preview_on = false;
        self.find.open = true;
        if let Some(i) = &self.find.input {
            i.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        // back in the text, the hit stays selected
        let focus = self.editor.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The find field has the keys now.
    pub(crate) fn find_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.open
            && self
                .find
                .input
                .as_ref()
                .is_some_and(|i| gpui::Focusable::focus_handle(i.read(cx), cx).is_focused(window))
    }

    fn find_hits(&self, cx: &gpui::App) -> Vec<(richtext::Pos, richtext::Pos)> {
        match self.find_query(cx) {
            Some(q) => self.editor.read(cx).find_hits(&q),
            None => Vec::new(),
        }
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.find_hits(cx).len();
        if n == 0 {
            return;
        }
        self.find.index = if forward {
            (self.find.index + 1) % n
        } else {
            (self.find.index + n - 1) % n
        };
        self.find_select(cx);
        cx.notify();
    }

    /// The current hit selected, the page scrolled so it is a third from the top.
    fn find_select(&mut self, cx: &mut Context<Self>) {
        let hits = self.find_hits(cx);
        let Some(&(a, b)) = hits.get(self.find.index) else {
            return;
        };
        let at = self.editor.update(cx, |e, cx| {
            e.select_range(a, b, cx);
            e.point_of(a)
        });
        let Some((pt, h)) = at else {
            return;
        };
        let view = self.page.handle.bounds();
        if view.size.height <= px(0.) {
            return;
        }
        // in sight already: the page stays where it is
        let top = view.origin.y + px(8.);
        let bottom = view.origin.y + view.size.height - px(8.);
        if pt.y >= top && pt.y + h <= bottom {
            return;
        }
        let offset = self.page.handle.offset();
        let want = view.origin.y + view.size.height / 3.;
        // set_offset clamps nothing: not past the end of the page
        let max = self.page.handle.max_offset().y;
        let next = (offset.y - (pt.y - want)).min(px(0.)).max(-max);
        self.page.handle.set_offset(gpui::point(offset.x, next));
    }

    /// The bar over the text: field, "2 of 7", up, down, close.
    pub(crate) fn find_bar(&self, p: &theme::Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.find.open {
            return None;
        }
        let input = self.find.input.as_ref()?;
        let n = self.find_hits(cx).len();
        let has_q = self.find_query(cx).is_some();
        let count = match (has_q, n) {
            (false, _) => String::new(),
            (true, 0) => tr!("No results").into(),
            (true, n) => tr!("{i} of {n}", i = self.find.index.min(n - 1) + 1, n = n),
        };
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().w(crate::theme::spx(260.)).child(Input::new(input).small()))
                .child(
                    div()
                        .text_sm()
                        .text_color(if has_q && n == 0 { p.danger } else { p.muted })
                        .child(count),
                )
                .child(
                    Button::new("c-find-prev")
                        .icon(IconName::ChevronUp)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Previous (Shift+Enter)"))
                        .on_click(cx.listener(|v, _, _, cx| v.find_step(false, cx))),
                )
                .child(
                    Button::new("c-find-next")
                        .icon(IconName::ChevronDown)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Next (Enter)"))
                        .on_click(cx.listener(|v, _, _, cx| v.find_step(true, cx))),
                )
                .child(
                    Button::new("c-find-close")
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Close find (Esc)"))
                        .on_click(cx.listener(|v, _, window, cx| v.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }
}
