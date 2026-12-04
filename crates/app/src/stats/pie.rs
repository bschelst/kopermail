// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Donut charts on a gpui canvas, with a legend. The part under the mouse (on the ring
//! or on its legend line) shows its value and share in the hole of the ring.

use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

use gpui::{
    App, Bounds, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    MouseMoveEvent, ParentElement, PathBuilder, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{h_flex, v_flex};

use super::view::pct;
use crate::theme::Palette;

/// One part of a donut.
pub struct Slice {
    pub label: String,
    pub value: u64,
    pub color: Hsla,
}

/// the ring is this part of the radius, the rest is the hole for the readout
const HOLE: f32 = 0.64;
/// points per full turn of the ring: smooth at any size we draw
const STEPS: f32 = 240.;
/// the legend columns of the value and the share
const VALUE_W: f32 = 58.;
const PCT_W: f32 = 36.;

/// The colours of the parts, from the app palette: the accent first, then the account
/// colours (made for light and dark both), "other" gets the muted grey.
pub fn colors(p: &Palette) -> Vec<Hsla> {
    let mut out = vec![p.accent];
    // blue, teal, gold, purple, pink, green, red: far from each other and from the accent
    for i in [0usize, 5, 7, 4, 6, 1, 3] {
        let (_, h, s, l) = crate::views::ACCOUNT_PALETTE[i];
        out.push(gpui::hsla(h, s, l, 1.));
    }
    out
}

/// "a rest" colour: the muted text at half strength, a neutral that is no data colour
pub fn rest_color(p: &Palette) -> Hsla {
    p.muted.opacity(0.45)
}

/// the share of each slice of the turn, 0 when there is nothing
fn shares(values: &[u64]) -> Vec<f32> {
    let total: u64 = values.iter().sum();
    values
        .iter()
        .map(|v| if total == 0 { 0. } else { (*v as f64 / total as f64) as f32 })
        .collect()
}

/// The slice at a point, measured from the middle of the ring: None off the ring.
fn slice_at(dx: f32, dy: f32, radius: f32, shares: &[f32]) -> Option<usize> {
    let r = (dx * dx + dy * dy).sqrt();
    if r > radius || r < radius * HOLE {
        return None;
    }
    // clockwise from twelve o'clock, like the drawing
    let mut a = dx.atan2(-dy);
    if a < 0. {
        a += TAU;
    }
    let turn = a / TAU;
    let mut from = 0.;
    for (i, s) in shares.iter().enumerate() {
        if *s > 0. && turn >= from && turn < from + s {
            return Some(i);
        }
        from += s;
    }
    None
}

fn ring_point(c: gpui::Point<Pixels>, r: f32, turn: f32) -> gpui::Point<Pixels> {
    let a = turn * TAU - PI / 2.;
    point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
}

/// paint the ring in `b`; the hovered slice a bit out, the others a bit faded
fn paint(b: Bounds<Pixels>, shares: &[f32], colors: &[Hsla], hovered: Option<usize>, window: &mut Window) {
    let size = f32::from(b.size.width).min(f32::from(b.size.height));
    let c = b.center();
    let outer = size / 2. - 3.;
    let inner = outer * HOLE;
    let mut from = 0.;
    for (i, (s, color)) in shares.iter().zip(colors).enumerate() {
        if *s <= 0. {
            continue;
        }
        let on = hovered == Some(i);
        let (o, ir) = if on { (outer + 3., inner) } else { (outer, inner) };
        // a thin gap between the parts, not when one part is the whole ring
        let gap = if *s < 1. { 0.0025 } else { 0. };
        let (a0, a1) = (from + gap, from + s - gap);
        let steps = ((a1 - a0) * STEPS).ceil().max(2.) as usize;
        let mut path = PathBuilder::fill();
        path.move_to(ring_point(c, o, a0));
        for k in 1..=steps {
            path.line_to(ring_point(c, o, a0 + (a1 - a0) * k as f32 / steps as f32));
        }
        for k in (0..=steps).rev() {
            path.line_to(ring_point(c, ir, a0 + (a1 - a0) * k as f32 / steps as f32));
        }
        path.close();
        if let Ok(built) = path.build() {
            let faded = hovered.is_some() && !on;
            window.paint_path(built, if faded { color.opacity(0.55) } else { *color });
        }
        from += s;
    }
}

/// What a donut needs besides its slices.
pub struct Donut<'a> {
    pub id: &'a str,
    pub size: f32,
    /// under the number in the hole: "mails", "on the server"...
    pub unit: &'a str,
    /// the hole shows the share of this slice in stead of the total (with `unit` as
    /// its name, "unread"), so not every donut repeats the same total
    pub focus: Option<usize>,
    pub value_text: fn(u64) -> String,
    pub hovered: Option<usize>,
}

/// The donut and its legend side by side (the legend goes under it when narrow).
/// `on_hover` gets the slice under the mouse, None when it leaves.
pub fn donut(
    d: Donut<'_>,
    slices: Vec<Slice>,
    on_hover: impl Fn(Option<usize>, &mut Window, &mut App) + Clone + 'static,
    p: &Palette,
) -> Div {
    let values: Vec<u64> = slices.iter().map(|s| s.value).collect();
    let total: u64 = values.iter().sum();
    let shares = shares(&values);
    let colors: Vec<Hsla> = slices.iter().map(|s| s.color).collect();
    let hovered = d.hovered.filter(|i| *i < slices.len());
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let ring = {
        let (bounds, shares, colors) = (bounds.clone(), shares.clone(), colors.clone());
        canvas(
            move |b, _, _| bounds.set(Some(b)),
            move |b, _, window, _| paint(b, &shares, &colors, hovered, window),
        )
        .absolute()
        .inset_0()
    };
    // the readout in the hole: the part under the mouse, the focus part or the total
    let focus = d.focus.filter(|i| *i < slices.len());
    let (big, small) = match (hovered, focus) {
        (Some(i), _) => (pct(slices[i].value, total), (d.value_text)(slices[i].value)),
        (None, Some(i)) => (pct(slices[i].value, total), d.unit.to_owned()),
        (None, None) => ((d.value_text)(total), d.unit.to_owned()),
    };
    let hole = v_flex()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .whitespace_nowrap()
                .child(big),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.muted)
                .whitespace_nowrap()
                .child(small),
        );
    let radius = d.size / 2. - 3.;
    let mv = on_hover.clone();
    let out = on_hover.clone();
    let shares_m = shares;
    let chart = div()
        .id(ElementId::Name(format!("{}-ring", d.id).into()))
        .relative()
        .flex_none()
        .size(px(d.size))
        .child(ring)
        .child(hole)
        .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
            let Some(b) = bounds.get() else { return };
            let c = b.center();
            let (dx, dy) = (f32::from(ev.position.x - c.x), f32::from(ev.position.y - c.y));
            let at = slice_at(dx, dy, radius, &shares_m);
            if at != hovered {
                mv(at, window, cx);
            }
        })
        .on_hover(move |h: &bool, window, cx| {
            if !*h {
                out(None, window, cx);
            }
        });
    let mut legend = v_flex()
        .flex_1()
        .min_w(px(180.))
        .max_w(px(360.))
        .gap(px(2.));
    let raised = p.raised;
    for (i, s) in slices.into_iter().enumerate() {
        // "<1%" for a sliver, like the other numbers of the page
        let pct = pct(s.value, total);
        let tip: SharedString = format!("{}: {} ({pct})", s.label, (d.value_text)(s.value)).into();
        let on = on_hover.clone();
        let row = h_flex()
            .id(ElementId::named_usize(format!("{}-leg", d.id), i))
            .w_full()
            .gap_1p5()
            .px_1()
            .py(px(2.))
            .rounded_sm()
            .text_sm()
            .when(hovered == Some(i), |r| r.bg(raised))
            .hover(move |r| r.bg(raised))
            .on_hover(move |h: &bool, window, cx| on(h.then_some(i), window, cx))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(div().flex_none().size(px(10.)).rounded_full().bg(s.color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text)
                    .child(s.label),
            )
            // fixed columns, so the numbers stand under each other in every donut
            .child(
                div()
                    .flex_none()
                    .w(px(VALUE_W))
                    .text_right()
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child((d.value_text)(s.value)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(PCT_W))
                    .text_right()
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(pct),
            );
        legend = legend.child(row);
    }
    // the legend starts level with the top of the ring
    h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .gap_x_4()
        .gap_y_3()
        .child(chart)
        .child(legend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_add_up_and_survive_zero() {
        assert_eq!(shares(&[1, 3]), vec![0.25, 0.75]);
        assert_eq!(shares(&[0, 0]), vec![0., 0.]);
        assert!(shares(&[]).is_empty());
    }

    #[test]
    fn the_mouse_finds_its_slice_clockwise_from_the_top() {
        let s = shares(&[1, 1, 2]);
        // right of the middle on the ring: a quarter turn, the first slice ends there
        assert_eq!(slice_at(90., 0.1, 100., &s), Some(1));
        assert_eq!(slice_at(1., -90., 100., &s), Some(0));
        // left: three quarters, in the big last one
        assert_eq!(slice_at(-90., 0., 100., &s), Some(2));
        // in the hole and outside the ring: nothing
        assert_eq!(slice_at(10., 10., 100., &s), None);
        assert_eq!(slice_at(200., 0., 100., &s), None);
        assert_eq!(slice_at(90., 0., 100., &shares(&[0, 0])), None);
    }
}
