// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The small block of numbers on top of the menu (and hover card) of an account or a
//! folder: two columns of label and value, and one clear line with what it takes on
//! this computer.


use lang::tr;
use gpui::{Div, FontWeight, Hsla, ParentElement as _, Styled as _, div};
use gpui_kit::component::{h_flex, v_flex};

use crate::settings::human_size;

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub text: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
}

impl Colors {
    pub(crate) fn of(p: &crate::theme::Palette) -> Self {
        Self {
            text: p.text,
            muted: p.muted,
            border: p.border,
        }
    }
}

/// one cell: muted label left, value right
fn cell(k: &'static str, v: &str, c: Colors) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_3()
        .justify_between()
        .items_center()
        .child(div().text_xs().text_color(c.muted).truncate().child(k))
        .child(div().flex_none().text_sm().text_color(c.text).child(v.to_owned()))
}

/// The numbers in two columns under a thin rule, then the local size on its own line.
pub(crate) fn block(rows: &[(&'static str, String)], local: Option<u64>, c: Colors) -> Div {
    let mut grid = v_flex()
        .gap_1()
        .pt_2()
        .mt_1()
        .border_t_1()
        .border_color(c.border);
    for pair in rows.chunks(2) {
        let mut line = h_flex().gap_6();
        for &(k, ref v) in pair {
            line = line.child(cell(k, v.as_str(), c));
        }
        // an odd last one keeps its half, not the whole width
        if pair.len() == 1 {
            line = line.child(div().flex_1());
        }
        grid = grid.child(line);
    }
    if let Some(bytes) = local {
        grid = grid.child(
            h_flex()
                .mt_1()
                .pt_1p5()
                .border_t_1()
                .border_color(c.border)
                .justify_between()
                .items_center()
                .child(div().text_xs().text_color(c.muted).child(tr!("Local storage used")))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text)
                        .child(human_size(bytes)),
                ),
        );
    }
    grid
}

impl crate::state::Shell {
    /// "Statistics" in the menu of a account: the numbers in a small window, like the
    /// folder menu does. They used to sit on top of the menu itself.
    pub(crate) fn show_account_stats(&mut self, cx: &mut gpui::Context<Self>) {
        let card = self.account_card();
        self.inform_card(card, cx);
    }
}
