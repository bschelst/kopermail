// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Help for the search operators: the list of operators under the box while one is
//! typed, the question mark with the whole syntax, and the active filters as chips
//! above the results, a click on the x takes one out.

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

/// the tooltip of the question mark beside the search box
const HELP: &str = "Search operators, all of them must match:\n\
from:ana   to:bob   cc:jan\n\
subject:report   body:invoice\n\
has:attachment\n\
is:unread  is:read  is:flagged  is:pinned\n\
in:inbox   in:\"Old projects\"\n\
category:red\n\
before:2026-11-30   after:yesterday   on:today\n\
size:>2m   size:<100k\n\
\"a whole phrase\"   -word  -from:x (leave out)\n\
Other words search everywhere. Enter searches the server.";

/// height of the hint list, more rows scroll
const HINTS_MAX_H: f32 = 260.;
/// height of the chip row, more chips scroll
const CHIPS_MAX_H: f32 = 64.;

impl Shell {
    /// The question mark with the syntax as its tooltip.
    pub(crate) fn search_help_button(&self) -> Button {
        Button::new("search-help")
            .icon(IconName::CircleQuestionMark)
            .xsmall()
            .ghost()
            .tooltip(HELP)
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
                        .w(px(130.))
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
            .w(px(520.))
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
                .top(px(crate::views::shell::TOP_BAR_H))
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
                        .tooltip("Remove this filter")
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
                        .child("Made by AI, check it, Enter runs the search")
                }))
                .into_any_element(),
        )
    }
}
