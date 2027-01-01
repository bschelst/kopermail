// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Connections section of Settings > Gateway: totals, the throughput graph with
//! its range switch, and the table of open connections. Plain gpui divs, as the
//! graphs of the statistics page.

use lang::tr;
use gpui::{
    Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use session::remote::stats::GatewayStats;
use session::remote::stats_view::{
    COLUMNS, Chart, Range, bar_px, chart, nice_top, rate_text, row, size_text, totals,
};

use super::gateway_stats::StatsView;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const PLOT_H: f32 = 160.;
const AXIS_W: f32 = 76.;
const ROW_H: f32 = 30.;

/// A box with a title and what to do, for the states without numbers.
fn state_box(title: &str, text: &str, color: Hsla, p: &Palette) -> Div {
    v_flex()
        .gap_1()
        .p_3()
        .border_1()
        .border_color(color)
        .rounded_md()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(title.to_owned()),
        )
        .child(div().text_sm().text_color(p.text).child(text.to_owned()))
}

fn totals_row(s: &GatewayStats, p: &Palette) -> Div {
    let mut out = v_flex().gap_3();
    for three in totals(s).chunks(3) {
        let mut line = h_flex().flex_wrap().gap_x_8().gap_y_3();
        for (label, value) in three.iter().cloned() {
            line = line.child(
                v_flex()
                    .flex_1()
                    .min_w(crate::theme::spx(190.))
                    .child(ui::caption(label, p))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .whitespace_nowrap()
                            .child(value),
                    ),
            );
        }
        out = out.child(line);
    }
    out
}

fn swatch(color: Hsla, label: &str, p: &Palette) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .child(div().size(px(10.)).rounded(px(2.)).bg(color))
        .child(div().text_xs().text_color(p.muted).child(label.to_owned()))
}

/// The stacked bars: in at the bottom, out on top, hover says the numbers.
fn graph(c: &Chart, p: &Palette) -> Div {
    let peak = c.peak();
    let top = nice_top(peak);
    let fmt = |v: u64| {
        if c.is_rate {
            rate_text(v)
        } else {
            size_text(v)
        }
    };
    // out is the most by far (the pages come back), it gets the accent
    let (inn, out) = (p.text.opacity(0.55), p.accent);
    let grid = |at: f32| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(at))
            .h(px(1.))
            .bg(p.border)
    };
    let y_label = |at: f32, v: u64| {
        div()
            .absolute()
            .right(px(8.))
            .top(px(at - 8.))
            .text_xs()
            .text_color(p.muted)
            .whitespace_nowrap()
            .child(fmt(v))
    };
    let axis = div()
        .relative()
        .flex_none()
        .w(px(AXIS_W))
        .h(px(PLOT_H))
        // a empty graph has no scale, only its zero line
        .when(peak > 0, |d| {
            d.child(y_label(0., top))
                .child(y_label(PLOT_H / 2., top / 2))
        })
        .child(y_label(PLOT_H, 0));
    let mut bars = h_flex().absolute().inset_0().items_end().gap(px(1.));
    for (i, b) in c.points.iter().enumerate() {
        let total = bar_px(b.total(), top, PLOT_H as u32) as f32;
        let hin = if b.total() == 0 {
            0.
        } else {
            (f64::from(total) * b.inn as f64 / b.total() as f64) as f32
        };
        let tip: SharedString = c.tip(i).into();
        let col = div()
            .id(ElementId::named_usize("gw-bar", i))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .hover(|s| s.bg(p.raised))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(div().w_full().h(px(total - hin)).bg(out))
            .child(div().w_full().h(px(hin)).bg(inn));
        bars = bars.child(col);
    }
    let plot = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(PLOT_H))
        .when(peak > 0, |d| d.child(grid(0.)).child(grid(PLOT_H / 2.)))
        .child(grid(PLOT_H - 1.))
        .child(bars)
        .when(peak == 0, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("No traffic in this time")),
            )
        });
    let label = |t: &str| {
        div()
            .text_xs()
            .text_color(p.muted)
            .whitespace_nowrap()
            .child(t.to_owned())
    };
    let what = if c.is_rate { tr!("Throughput") } else { tr!("Per day") };
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .gap_4()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text)
                        .child(tr!("{what}, peak {amount}", what = what, amount = fmt(peak))),
                )
                .child(swatch(inn, tr!("in"), p))
                .child(swatch(out, tr!("out"), p)),
        )
        .child(
            v_flex()
                .pt(px(8.))
                .child(h_flex().w_full().child(axis).child(plot)),
        )
        .child(
            h_flex()
                .w_full()
                .child(div().flex_none().w(px(AXIS_W)))
                .child(
                    h_flex()
                        .flex_1()
                        .justify_between()
                        .children(c.labels.iter().map(|t| label(t))),
                ),
        )
}

/// The table as columns of cells: every column is as wide as its widest text, so
/// nothing is cut and there is no empty room. Too wide: it scrolls sideways.
fn table(s: &GatewayStats, p: &Palette) -> Div {
    if s.conns.is_empty() {
        return div().text_sm().text_color(p.muted).child(
            tr!("No open connections right now. They show here while an account uses the gateway."),
        );
    }
    let rows: Vec<[String; 6]> = s.conns.iter().map(|c| row(c, s.now)).collect();
    let cell = |text: String, head: bool, last: bool| {
        div()
            .h(px(ROW_H))
            .px_2p5()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_sm()
            .border_b_1()
            .border_color(p.border)
            .when(head, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .bg(p.surface)
            })
            .when(!head, |d| d.text_color(p.text))
            .when(last, |d| d.border_b_0())
            .child(text)
    };
    // the numbers stay whole always, only user and from give way with a ... when
    // the page is narrow. A sideways scroll had a bar you only saw on hover, so in
    // a 1300 px window in/out and now where just gone
    let mut cols = h_flex().w_full().items_start();
    for (ci, name) in COLUMNS.iter().enumerate() {
        let gives = SHRINKS.contains(&ci);
        let mut col = v_flex().child(cell(lang::text(name).to_owned(), true, false));
        for (ri, r) in rows.iter().enumerate() {
            let text = r[ci].clone();
            // a giving cell gets its text in a truncating div, not twice
            let c = cell(
                if gives { String::new() } else { text.clone() },
                false,
                ri + 1 == rows.len(),
            );
            col = col.child(if gives {
                c.id(("gw-cell", ci * 10_000 + ri))
                    .overflow_hidden()
                    .child(div().truncate().child(text.clone()))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                    })
                    .into_any_element()
            } else {
                c.into_any_element()
            });
        }
        cols = cols.child(if gives {
            col.flex_shrink_1().min_w(px(SHRINK_MIN)).overflow_hidden()
        } else if ci + 1 == COLUMNS.len() {
            // the last one takes the rest, so the row lines go to the right edge
            col.flex_grow_1()
        } else {
            col.flex_none()
        });
    }
    div()
        .border_1()
        .border_color(p.border)
        .rounded_md()
        .overflow_hidden()
        .child(cols)
}

/// user and from: the columns that may get a ... on a narrow page
const SHRINKS: [usize; 2] = [1, 2];
const SHRINK_MIN: f32 = 90.;

impl Shell {
    fn range_switch(&self, cx: &mut Context<Self>) -> Div {
        let mut out = h_flex().gap_1();
        for (i, r) in Range::ALL.into_iter().enumerate() {
            out = out.child(
                Button::new(("gateway-range", i))
                    .label(r.label())
                    .small()
                    .map(|b| {
                        if self.gateway_stats.range == r {
                            b.primary()
                        } else {
                            b.outline()
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_gateway_range(r, cx))),
            );
        }
        out
    }

    pub(super) fn gateway_connections(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let st = &self.gateway_stats;
        // with more gateways: say which one the numbers are of
        let title = match self.stats_gateway() {
            Some(g) if self.settings.general.gateways.len() > 1 => {
                tr!("Connections of {name}", name = g.shown_name())
            }
            _ => tr!("Connections").to_owned(),
        };
        let mut out = v_flex().gap_3().pb_4().child(ui::section_title(title, p));
        let retry = tr!("Kopermail asks again every 5 seconds while this page is open.");
        let body = match &st.view {
            StatsView::Loading => state_box(
                tr!("Asking the gateway…"),
                tr!("The open connections and the throughput come in a moment."),
                p.muted,
                p,
            ),
            StatsView::NotSetUp => state_box(
                tr!("No gateway yet"),
                tr!("Save a gateway above. Its open connections and throughput then show here."),
                p.muted,
                p,
            ),
            StatsView::Offline(e) => {
                state_box(tr!("Gateway offline"), &format!("{e}\n{retry}"), p.danger, p)
            }
            StatsView::AuthFailed(e) => state_box(
                tr!("Sign-in refused"),
                &tr!("{error}. Check the user and password above, then Save.", error = e),
                p.danger,
                p,
            ),
            StatsView::Refused(e) => state_box(tr!("No statistics"), e, p.warning, p),
            StatsView::Ready(s) => {
                let addr = self
                    .stats_gateway()
                    .map(|g| g.address.clone())
                    .unwrap_or_default();
                let ago = st.fetched.map_or(0, |t| t.elapsed().as_secs());
                let when = if ago < 2 {
                    tr!("just now").to_owned()
                } else {
                    tr!("{n} s ago", n = ago)
                };
                v_flex()
                    .gap_4()
                    .child(ui::caption(
                        if self.demo {
                            tr!("Demo: made-up numbers. Only your own connections, and only how much goes through, never what.").to_owned()
                        } else {
                            tr!("Live from {addr}, updated {when}. Only your own connections, and only how much goes through, never what.", addr = addr, when = when)
                        },
                        p,
                    ))
                    .child(totals_row(s, p))
                    .child(self.range_switch(cx))
                    .child(graph(&chart(s, st.range), p))
                    .child(table(s, p))
            }
        };
        out = out.child(body);
        out
    }
}
