// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The local size of every account at the top of the statistics page: the cache file,
//! with the part of it that are kept full texts and offline files, as one bar per
//! account and a total. Biggest first, the page scrolls with many accounts.

use gpui::{
    Div, FontWeight, InteractiveElement as _, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, div, px,
    relative,
};
use gpui_kit::component::{h_flex, v_flex};

use super::AccountStats;
use crate::settings::human_size;
use crate::theme::Palette;

/// the name column, the bars take the rest
const NAME_W: f32 = 260.;
const VALUE_W: f32 = 96.;
const BAR_H: f32 = 10.;

/// The parts of one account, in bytes: texts, files, the rest of the cache file.
/// Texts and files are counted from the rows, the file can be a bit smaller than
/// their sum right after a cleanup (free pages): never a negative rest then.
pub(super) fn parts(a: &AccountStats) -> (u64, u64, u64) {
    let total = a.cache_bytes.max(a.text_bytes.saturating_add(a.file_bytes));
    let rest = total
        .saturating_sub(a.text_bytes)
        .saturating_sub(a.file_bytes);
    (a.text_bytes, a.file_bytes, rest)
}

/// what one account takes on this computer
pub(super) fn local_total(a: &AccountStats) -> u64 {
    let (t, f, r) = parts(a);
    t + f + r
}

/// share of `part` in `whole` as a width, 0 when there is nothing
fn share(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.
    } else {
        (part as f64 / whole as f64).clamp(0., 1.) as f32
    }
}

fn swatch(color: gpui::Hsla, label: &str, p: &Palette) -> Div {
    h_flex()
        .gap_1p5()
        .items_center()
        .text_xs()
        .text_color(p.muted)
        .child(div().size(px(8.)).rounded_sm().bg(color))
        .child(label.to_owned())
}

pub(super) fn local_sizes(accts: &[AccountStats], p: &Palette) -> Div {
    let mut list: Vec<&AccountStats> = accts.iter().filter(|a| a.failed.is_none()).collect();
    list.sort_by(|a, b| local_total(b).cmp(&local_total(a)).then_with(|| a.label.cmp(&b.label)));
    let biggest = list.iter().map(|a| local_total(a)).max().unwrap_or(0);
    let total: u64 = list.iter().map(|a| local_total(a)).sum();
    // the rest grey: a faded accent was hardly to see on the dark page
    let (texts_c, files_c, rest_c) = (p.accent, p.warning, p.muted.opacity(0.7));
    let mut rows = v_flex().gap_0();
    for (i, a) in list.iter().enumerate() {
        let (t, f, r) = parts(a);
        let all = t + f + r;
        // the bar is as long as this account against the biggest one
        let len = share(all, biggest);
        let tip: SharedString = format!(
            "{}: full texts {}, offline files {}, mail list and index {}",
            a.label,
            human_size(t),
            human_size(f),
            human_size(r)
        )
        .into();
        let bar = h_flex()
            .h(px(BAR_H))
            .w(relative(len))
            .rounded_sm()
            .overflow_hidden()
            .child(div().h_full().w(relative(share(t, all))).bg(texts_c))
            .child(div().h_full().w(relative(share(f, all))).bg(files_c))
            .child(div().h_full().w(relative(share(r, all))).bg(rest_c));
        rows = rows.child(
            h_flex()
                .id(("local-size", i))
                .gap_4()
                .py_2()
                .items_center()
                .border_b_1()
                .border_color(p.border)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .child(
                    v_flex()
                        .w(px(NAME_W))
                        .flex_none()
                        .min_w_0()
                        .child(div().text_sm().text_color(p.text).truncate().child(a.label.clone()))
                        .when_address(&a.address, &a.label, p),
                )
                .child(div().flex_1().min_w_0().child(bar))
                .child(
                    div()
                        .w(px(VALUE_W))
                        .flex_none()
                        .text_right()
                        .text_sm()
                        .text_color(p.text)
                        .child(human_size(all)),
                ),
        );
    }
    rows = rows.child(
        h_flex()
            .gap_4()
            .pt_3()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("Total on this computer"),
            )
            .child(
                div()
                    .w(px(VALUE_W))
                    .flex_none()
                    .text_right()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(human_size(total)),
            ),
    );
    let failed = accts.iter().filter(|a| a.failed.is_some()).count();
    v_flex()
        .gap_3()
        .child(super::view::section_title("Local size per account", p))
        .child(div().text_sm().text_color(p.muted).child(
            "What each account keeps on this computer: the cache file with its mail list, the full texts and the files of offline mail.",
        ))
        .child(
            h_flex()
                .gap_4()
                .flex_wrap()
                .child(swatch(texts_c, "Full texts", p))
                .child(swatch(files_c, "Offline files", p))
                .child(swatch(rest_c, "Mail list and index", p)),
        )
        .child(rows)
        .children((failed > 0).then(|| {
            div()
                .text_xs()
                .text_color(p.muted)
                .child(format!("{failed} account(s) left out, their cache could not be read"))
        }))
}

/// the address under the name, only when it says more than the name
trait WhenAddress {
    fn when_address(self, address: &str, label: &str, p: &Palette) -> Self;
}

impl WhenAddress for gpui::Div {
    fn when_address(self, address: &str, label: &str, p: &Palette) -> Self {
        if address.is_empty() || address == label {
            return self;
        }
        self.child(
            div()
                .text_xs()
                .text_color(p.muted)
                .truncate()
                .child(address.to_owned()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_is_never_negative() {
        let a = AccountStats {
            cache_bytes: 100,
            text_bytes: 80,
            file_bytes: 50,
            ..AccountStats::default()
        };
        assert_eq!(parts(&a), (80, 50, 0));
        assert_eq!(local_total(&a), 130);
        let b = AccountStats {
            cache_bytes: 1000,
            text_bytes: 300,
            file_bytes: 100,
            ..AccountStats::default()
        };
        assert_eq!(parts(&b), (300, 100, 600));
    }

    #[test]
    fn share_of_nothing_is_zero() {
        assert_eq!(share(5, 0), 0.);
        assert_eq!(share(5, 10), 0.5);
        assert_eq!(share(50, 10), 1.);
    }
}
