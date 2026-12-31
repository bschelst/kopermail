// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The overview on the Help page (F1): every command with the keys it has now, also
//! the typing keys of the editor that can not be changed.

use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::component::scroll::ScrollableElement as _;

use super::keys;
use super::page::keycaps;
use super::registry::{COMMANDS, Group};
use crate::settings::Section;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// a long list, it scrolls in the page
const OVERVIEW_MAX_H: f32 = 360.;

impl Shell {
    pub(crate) fn shortcuts_overview(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col();
        for g in Group::ALL {
            list = list.child(
                div()
                    .pt_3()
                    .pb_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(g.label()),
            );
            for c in COMMANDS.iter().filter(|c| c.group == g) {
                let now = keys::keys_of(&self.settings.shortcuts, c);
                let mut caps = gpui_kit::component::h_flex().gap_2().flex_wrap();
                if now.is_empty() {
                    caps = caps.child(div().text_xs().text_color(p.muted).child(lang::tr!("No key")));
                }
                for k in &now {
                    caps = caps.child(keycaps(k, p));
                }
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1()
                        .pr_3()
                        .child(div().flex_1().min_w_0().text_sm().text_color(p.text).child(lang::text(c.label)))
                        .child(div().w(crate::theme::spx(260.)).child(caps)),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .pb_6()
            .child(
                gpui_kit::component::h_flex()
                    .items_center()
                    .child(div().flex_1().text_lg().text_color(p.text).child(lang::tr!("Keyboard shortcuts")))
                    .child(
                        ui::button("help-change-keys", lang::tr!("Change shortcuts"), false).on_click(
                            cx.listener(|s, _, window, cx| {
                                s.open_section(Section::Shortcuts, window, cx);
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("help-keys")
                    .mt_2()
                    .max_h(px(OVERVIEW_MAX_H))
                    .overflow_y_scrollbar()
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.border)
                    .child(list),
            )
    }
}
