// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find in the mail of this window, the same as in the reading pane: a field above the
//! mail, the hits light up on the picture, Enter goes to the next one.

use lang::tr;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use super::*;
use crate::views::find::{box_hits, text_hits};

#[derive(Default)]
pub(super) struct WinFind {
    open: bool,
    input: Option<Entity<InputState>>,
    /// the hit that is current, counted from 0
    index: usize,
    _sub: Option<gpui::Subscription>,
}

impl MailWindow {
    fn find_query(&self, cx: &gpui::App) -> Option<String> {
        if !self.find.open {
            return None;
        }
        let q = self.find.input.as_ref()?.read(cx).value().trim().to_owned();
        (!q.is_empty()).then_some(q)
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Find in this mail")));
            let sub = cx.subscribe_in(&input, window, |w, _, ev: &InputEvent, _, cx| {
                match ev {
                    InputEvent::Change => {
                        w.find.index = 0;
                        w.find_jump(cx);
                    }
                    InputEvent::PressEnter { shift, .. } => w.find_step(!shift, cx),
                    _ => {}
                }
                cx.notify();
            });
            self.find.input = Some(input);
            self.find._sub = Some(sub);
        }
        self.find.open = true;
        if let Some(i) = &self.find.input {
            i.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        // the keys of the window (ctrl+c, PgDn) work again
        if let Some(f) = &self.focus {
            window.focus(f, cx);
        }
        cx.notify();
    }

    pub(super) fn find_is_open(&self) -> bool {
        self.find.open
    }

    /// The find field has the keys now.
    pub(super) fn find_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.find.open
            && self
                .find
                .input
                .as_ref()
                .is_some_and(|i| gpui::Focusable::focus_handle(i.read(cx), cx).is_focused(window))
    }

    /// The hits on the drawn mail, empty for a mail that is still text.
    pub(super) fn find_boxes(&self, cx: &gpui::App) -> Vec<(f32, f32, f32, f32)> {
        match (self.find_query(cx), &self.drawn) {
            (Some(q), Some((_, m))) => box_hits(&m.text, &q),
            _ => Vec::new(),
        }
    }

    fn find_count(&self, cx: &gpui::App) -> usize {
        let Some(q) = self.find_query(cx) else {
            return 0;
        };
        if self.drawn.is_some() {
            return self.find_boxes(cx).len();
        }
        let text = self.body.as_ref().map(|b| b.text.as_str()).unwrap_or_default();
        text_hits(text, &q).len()
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.find_count(cx);
        if n == 0 {
            return;
        }
        self.find.index = if forward {
            (self.find.index + 1) % n
        } else {
            (self.find.index + n - 1) % n
        };
        self.find_jump(cx);
        cx.notify();
    }

    /// Scroll so the current hit is a third from the top of the mail area.
    fn find_jump(&mut self, cx: &gpui::App) {
        let hits = self.find_boxes(cx);
        let (Some(hit), Some(origin)) = (hits.get(self.find.index), self.pics.origin.get()) else {
            return;
        };
        let view = self.sel.scroll.bounds();
        let offset = self.sel.scroll.offset();
        let y = origin.y + px(hit.1);
        let want = view.origin.y + view.size.height / 3.;
        // set_offset clamps nothing: not past the end of the mail
        let max = self.sel.scroll.max_offset().y;
        let next = (offset.y - (y - want)).min(px(0.)).max(-max);
        self.sel.scroll.set_offset(gpui::point(offset.x, next));
    }

    /// The bar above the mail: field, "2 of 7", up, down, close.
    pub(super) fn find_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.find.open {
            return None;
        }
        let input = self.find.input.as_ref()?;
        let n = self.find_count(cx);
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
                    Button::new("w-find-prev")
                        .icon(IconName::ChevronUp)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Previous (Shift+Enter)"))
                        .on_click(cx.listener(|w, _, _, cx| w.find_step(false, cx))),
                )
                .child(
                    Button::new("w-find-next")
                        .icon(IconName::ChevronDown)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Next (Enter)"))
                        .on_click(cx.listener(|w, _, _, cx| w.find_step(true, cx))),
                )
                .child(
                    Button::new("w-find-close")
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Close find (Esc)"))
                        .on_click(cx.listener(|w, _, window, cx| w.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// The light over the hits on the picture, the current one stronger.
    pub(super) fn find_overlay(&self, cx: &gpui::App) -> Vec<gpui::AnyElement> {
        let current = self.find.index;
        self.find_boxes(cx)
            .into_iter()
            .enumerate()
            .map(|(i, (x, y, w, h))| {
                let c = if i == current {
                    gpui::hsla(0.08, 1., 0.5, 0.55)
                } else {
                    gpui::hsla(0.15, 1., 0.5, 0.4)
                };
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w.max(2.)))
                    .h(px(h))
                    .bg(c)
                    .into_any_element()
            })
            .collect()
    }
}
