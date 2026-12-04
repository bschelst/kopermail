// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The bar graphs of the statistics page, plain gpui divs: a column chart with an
//! axis and a list of horizontal bars. Every bar has its value on hover. The donuts
//! are in pie.rs.

use gpui::{
    Div, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_kit::component::{h_flex, v_flex};

use super::{count_text, nice_max};
use crate::theme::Palette;

/// the y axis labels need this much room left of the plot
const AXIS_W: f32 = 48.;
/// half the line height of a text_xs label, to put it on its grid line
const LABEL_HALF: f32 = 8.;

/// a tooltip with plain text on a stateful element
fn tip<E: gpui::StatefulInteractiveElement>(el: E, text: SharedString) -> E {
    el.tooltip(move |window, cx| {
        gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
    })
}

/// One column chart: `values` as bars over a y axis from 0 to a round top. `ticks`
/// are the x labels (index, text), `tips` the hover text per bar.
pub fn columns(
    id: &str,
    values: &[u64],
    ticks: &[(usize, String)],
    tips: Vec<String>,
    height: f32,
    p: &Palette,
) -> Div {
    let top = nice_max(values.iter().copied().max().unwrap_or(0));
    let grid = |at: f32| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(at))
            .h(px(1.))
            .bg(p.border)
    };
    let y_label = |at: f32, n: u64| {
        div()
            .absolute()
            .right(px(6.))
            .top(px(at - LABEL_HALF))
            .text_xs()
            .text_color(p.muted)
            .whitespace_nowrap()
            .child(count_text(n))
    };
    let axis = div()
        .relative()
        .flex_none()
        .w(px(AXIS_W))
        .h(px(height))
        .child(y_label(0., top))
        .when(top >= 2, |d| d.child(y_label(height / 2., top / 2)))
        .child(y_label(height, 0));
    let (accent, raised) = (p.accent, p.raised);
    let mut bars = h_flex()
        .absolute()
        .inset_0()
        .items_end()
        .gap(px(2.));
    for (i, (v, t)) in values.iter().zip(tips).enumerate() {
        let h = (*v as f64 / top as f64 * f64::from(height)) as f32;
        let col = div()
            .id(ElementId::named_usize(format!("{id}-bar"), i))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .rounded_t(px(2.))
            .hover(move |s| s.bg(raised))
            .child(
                div()
                    .w_full()
                    .h(px(h.max(if *v > 0 { 1. } else { 0. })))
                    .rounded_t(px(2.))
                    .bg(accent),
            );
        bars = bars.child(tip(col, t.into()));
    }
    let plot = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .child(grid(0.))
        .when(top >= 2, |d| d.child(grid(height / 2.)))
        .child(grid(height - 1.))
        .child(bars);
    // the x labels in the same columns as the bars, out of the flow so a long label
    // does not make its column wider
    let mut xs = h_flex().flex_1().min_w_0().h(px(18.)).gap(px(2.));
    let last = values.len().saturating_sub(1);
    for i in 0..values.len() {
        let label = ticks.iter().find(|(at, _)| *at == i).map(|(_, t)| t.clone());
        xs = xs.child(
            div().relative().flex_1().min_w_0().h_full().children(label.map(|t| {
                div()
                    .absolute()
                    .top(px(3.))
                    // the last one ends at its bar, else it sticks out on the right
                    .map(|d| if i == last { d.right_0() } else { d.left_0() })
                    .text_xs()
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(t)
            })),
        );
    }
    v_flex()
        .w_full()
        .pt(px(LABEL_HALF))
        .child(h_flex().w_full().child(axis).child(plot))
        .child(h_flex().w_full().child(div().flex_none().w(px(AXIS_W))).child(xs))
}

/// One row of a bar list.
pub struct BarRow {
    pub label: String,
    /// the full text on hover (a cut name, the address of a sender)
    pub hover: String,
    pub value: u64,
    pub value_text: String,
    /// a muted bar, for a number that is only partly known
    pub faint: bool,
}

/// Horizontal bars, one per row, scaled to the biggest one.
pub fn bar_list(id: &str, rows: Vec<BarRow>, p: &Palette) -> Div {
    let max = rows.iter().map(|r| r.value).max().unwrap_or(0).max(1);
    let mut list = v_flex().w_full().gap(px(6.));
    let raised = p.raised;
    for (i, r) in rows.into_iter().enumerate() {
        let share = (r.value as f64 / max as f64) as f32;
        let fill = if r.faint { p.muted } else { p.accent };
        let row = h_flex()
            .id(ElementId::named_usize(format!("{id}-row"), i))
            .w_full()
            .gap_2()
            // no side padding: the names start on the line of the heading
            .py(px(1.))
            .rounded_sm()
            .text_sm()
            .hover(move |s| s.bg(raised))
            .child(
                div()
                    .flex_none()
                    .w(relative(0.38))
                    .min_w_0()
                    .truncate()
                    .text_color(p.text)
                    .child(r.label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(10.))
                    .child(
                        div()
                            .h_full()
                            .w(relative(share.clamp(0., 1.)))
                            .min_w(px(if r.value > 0 { 2. } else { 0. }))
                            .rounded_r(px(2.))
                            .bg(fill),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(64.))
                    .text_right()
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(r.value_text),
            );
        list = list.child(tip(row, r.hover.into()));
    }
    list
}

/// The frame of one graph: a title, the graph and a small note on where it comes
/// from. No box around it, the space between the graphs does that.
/// `min_w` decides how many fit next to each other before they wrap. The note sits at
/// the bottom, so in a stretched row the notes of all graphs end on one line.
pub fn card(title: &str, note: String, body: impl IntoElement, min_w: f32, p: &Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(min_w))
        .gap_3()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title.to_owned()),
        )
        .child(body)
        .child(note_line(note, p))
}

/// the small note under a graph, pushed down to the end of its column
pub fn note_line(note: impl Into<SharedString>, p: &Palette) -> Div {
    div().mt_auto().text_xs().text_color(p.muted).child(note.into())
}
