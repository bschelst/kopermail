// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Help for the search operators: the list of operators under the box while one is
//! typed, the question mark with the whole syntax, and the active filters as chips
//! above the results, a click on the x takes one out.

use lang::{tk, tr};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use outlook_core::search_query::{complete, completions, without_span};

use crate::state::Shell;
use crate::theme::Palette;

/// the operators in the panel of the question mark: example, what it finds
const HELP_ROWS: [(&str, &str); 13] = [
    ("from:ana", tk!("from this sender")),
    ("to:bob   cc:jan", tk!("sent to this person")),
    ("subject:report", tk!("word in the subject")),
    ("body:invoice", tk!("word in the text")),
    ("has:attachment", tk!("with attachments")),
    ("is:unread   is:read", tk!("read or not")),
    ("is:flagged   is:pinned", tk!("flagged or pinned")),
    ("in:inbox   in:\"Old projects\"", tk!("in one folder")),
    ("category:red", tk!("with this category")),
    ("before:2026-11-30   after:yesterday", tk!("older or newer")),
    ("on:today", tk!("on one day")),
    ("size:>2m   size:<100k", tk!("bigger or smaller")),
    ("\"a whole phrase\"   -word   -from:x", tk!("exact words, leave out")),
];
/// width of the example column in the panel
const HELP_OP_W: f32 = 250.;

/// height of the hint list, more rows scroll
const HINTS_MAX_H: f32 = 260.;
/// height of the chip row, more chips scroll
const CHIPS_MAX_H: f32 = 64.;

impl Shell {
    /// The question mark, a click opens the panel with all operators.
    pub(crate) fn search_help_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("search-help")
            .icon(IconName::CircleQuestionMark)
            .xsmall()
            .ghost()
            .tooltip(tr!("Search operators"))
            .on_click(cx.listener(|s, _, _, cx| {
                s.search_help_open = true;
                cx.notify();
            }))
    }

    /// All search operators under the search box, open from the question mark. A click
    /// outside or the x closes it.
    pub(crate) fn search_help_panel(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.search_help_open {
            return None;
        }
        let rows = HELP_ROWS.iter().map(|(op, what)| {
            h_flex()
                .gap_3()
                .px_3()
                .py_1()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .w(crate::theme::spx(HELP_OP_W))
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(*op),
                )
                .child(div().flex_1().min_w_0().text_xs().text_color(p.muted).child(lang::text(what)))
        });
        let close = cx.listener(|s, _, _, cx| {
            s.search_help_open = false;
            cx.notify();
        });
        let head = h_flex()
            .px_3()
            .pt_2()
            .pb_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("Search operators")),
            )
            .child(
                Button::new("search-help-close")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Close"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.search_help_open = false;
                        cx.notify();
                    })),
            );
        let foot = div()
            .px_3()
            .pt_1()
            .pb_2()
            .text_xs()
            .text_color(p.muted)
            .child(tr!("All of them must match. Other words search everywhere, Enter searches the server."));
        let panel = v_flex()
            .id("search-help-panel")
            .w(crate::theme::spx(560.))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(move |ev, window, cx| close(ev, window, cx))
            .child(head)
            .children(rows)
            .child(foot);
        Some(
            div()
                .absolute()
                .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(panel)
                .into_any_element(),
        )
    }

    /// The operators that fit the word being typed, under the search box. None when
    /// the box has no focus or nothing fits.
    pub(crate) fn search_hint_panel(
        &self,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.search.read(cx);
        if !gpui::Focusable::focus_handle(state, cx).is_focused(window) {
            return None;
        }
        let text = state.value().to_string();
        let fits = completions(&text);
        if fits.is_empty() {
            return None;
        }
        let hover = p.raised;
        let rows = fits.into_iter().enumerate().map(|(i, (op, what))| {
            let next = complete(&text, op);
            h_flex()
                .id(("search-hint", i))
                .gap_3()
                .px_3()
                .py_1()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                // on mouse down: on click the box has lost its focus and the list is gone
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.search_set_text(next.clone(), window, cx);
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .w(crate::theme::spx(130.))
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(op),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(p.muted)
                        .child(what),
                )
        });
        let list = v_flex()
            .id("search-hints")
            .max_h(px(HINTS_MAX_H))
            .overflow_y_scroll()
            .py_1()
            .children(rows);
        // the AI row stays under the list, it does not scroll away
        let panel = v_flex()
            .w(crate::theme::spx(520.))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_lg()
            .child(list)
            .children(self.search_ai_row(p, cx));
        Some(
            div()
                .absolute()
                .top(crate::theme::spx(crate::views::shell::TOP_BAR_H))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(panel)
                .into_any_element(),
        )
    }

    /// The active filters of the search box as chips. None for plain words.
    pub(crate) fn search_chips(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        // also for a line of the AI that did not run yet: the user sees what it does
        let pending = self.search_ai.pending.is_some();
        if self.search_results.is_none() && !pending {
            return None;
        }
        let text = self.search.read(cx).value().to_string();
        let q = crate::search_ops::parse(&text);
        if !q.has_operators() {
            return None;
        }
        let chips = q.operators().enumerate().map(|(i, t)| {
            let rest = without_span(&text, t.span);
            let (bg, fg) = if t.negated {
                (p.raised, p.muted)
            } else {
                (p.selected, p.text)
            };
            h_flex()
                .gap_1()
                .pl_2()
                .pr_0p5()
                .py_0p5()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(p.border)
                .bg(bg)
                .text_xs()
                .text_color(fg)
                .child(SharedString::from(t.label()))
                .child(
                    Button::new(("search-chip-x", i))
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Remove this filter"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search_set_text(rest.clone(), window, cx);
                        })),
                )
        });
        Some(
            h_flex()
                .id("search-chips")
                .flex_wrap()
                .gap_1()
                .px_2()
                .py_1()
                .max_h(px(CHIPS_MAX_H))
                .overflow_y_scroll()
                .border_b_1()
                .border_color(p.border)
                .child(
                    div()
                        .text_color(p.muted)
                        .child(IconName::Funnel),
                )
                .children(chips)
                .children(pending.then(|| {
                    div()
                        .ml_2()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("Made by AI, check it, Enter runs the search"))
                }))
                .into_any_element(),
        )
    }
}
