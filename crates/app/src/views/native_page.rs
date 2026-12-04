// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A mail of the new engine as own elements: boxes, borders, text and pictures, each
//! absolute on the page in css px. Selection, links and find lay on top like with the
//! picture, they use the same places.

use gpui::{AnyElement, Div, FontWeight, ObjectFit, Styled, div, prelude::*, px};
use htmldraw::{Item, Rgba, TextRun};

use crate::mail_view::Native;

/// thinner than this is not drawn
const MIN_SIZE: f32 = 0.01;

/// The elements of the page, in paint order. `w` and `h` is the page, nothing is
/// placed outside it.
pub(crate) fn elements(native: &Native, w: f32, h: f32) -> Vec<AnyElement> {
    let mut out = Vec::with_capacity(native.items.len());
    for item in &native.items {
        match item {
            Item::Rect {
                x,
                y,
                w: bw,
                h: bh,
                color,
                radii,
            } => {
                if let Some(d) = placed(*x, *y, *bw, *bh, w, h) {
                    out.push(rounded(d.bg(color_of(*color)), *radii).into_any_element());
                }
            }
            Item::Border {
                x,
                y,
                w: bw,
                h: bh,
                widths,
                colors,
                radii,
            } => border(
                &mut out,
                (*x, *y, *bw, *bh),
                *widths,
                *colors,
                *radii,
                (w, h),
            ),
            Item::Text(run) => {
                if let Some(e) = text(run, w, h) {
                    out.push(e);
                }
            }
            Item::Image {
                x,
                y,
                w: iw,
                h: ih,
                picture,
            } => {
                let Some(pic) = native.pictures.get(*picture) else {
                    continue;
                };
                if inside(*x, *y, *iw, *ih, w, h) {
                    out.push(
                        gpui::img(pic.clone())
                            .absolute()
                            .left(px(*x))
                            .top(px(*y))
                            .w(px(*iw))
                            .h(px(*ih))
                            .object_fit(ObjectFit::Fill)
                            .into_any_element(),
                    );
                }
            }
        }
    }
    out
}

fn color_of(c: Rgba) -> gpui::Rgba {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// a box that is somewhere on the page and not empty or broken
fn inside(x: f32, y: f32, w: f32, h: f32, page_w: f32, page_h: f32) -> bool {
    [x, y, w, h].iter().all(|v| v.is_finite())
        && w > MIN_SIZE
        && h > MIN_SIZE
        && x < page_w
        && y < page_h
        && x + w > 0.
        && y + h > 0.
}

fn placed(x: f32, y: f32, w: f32, h: f32, page_w: f32, page_h: f32) -> Option<Div> {
    inside(x, y, w, h, page_w, page_h)
        .then(|| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)))
}

fn rounded(d: Div, [tl, tr, br, bl]: [f32; 4]) -> Div {
    d.rounded_tl(px(tl))
        .rounded_tr(px(tr))
        .rounded_br(px(br))
        .rounded_bl(px(bl))
}

/// One element when all sides have the same colour (then corners can be round),
/// else a thin box per side.
fn border(
    out: &mut Vec<AnyElement>,
    (x, y, w, h): (f32, f32, f32, f32),
    [t, r, b, l]: [f32; 4],
    colors: [Rgba; 4],
    radii: [f32; 4],
    (page_w, page_h): (f32, f32),
) {
    if colors.iter().all(|c| *c == colors[0]) {
        if let Some(d) = placed(x, y, w, h, page_w, page_h) {
            let d = d
                .border_t(px(t))
                .border_r(px(r))
                .border_b(px(b))
                .border_l(px(l))
                .border_color(color_of(colors[0]));
            out.push(rounded(d, radii).into_any_element());
        }
        return;
    }
    let sides = [
        (x, y, w, t, colors[0]),
        (x + w - r, y, r, h, colors[1]),
        (x, y + h - b, w, b, colors[2]),
        (x, y, l, h, colors[3]),
    ];
    for (sx, sy, sw, sh, c) in sides {
        if c.a > 0.
            && let Some(d) = placed(sx, sy, sw, sh, page_w, page_h)
        {
            out.push(d.bg(color_of(c)).into_any_element());
        }
    }
}

/// A piece of text at its place, one line, in its own font when gpui has it.
fn text(run: &TextRun, page_w: f32, page_h: f32) -> Option<AnyElement> {
    let ok = run.size.is_finite() && run.size > 0.5 && run.size < 500.;
    if !ok || !inside(run.x, run.y, run.w.max(1.), run.h, page_w, page_h) {
        return None;
    }
    let mut d = div()
        .absolute()
        .left(px(run.x))
        .top(px(run.y))
        .h(px(run.h))
        .line_height(px(run.h))
        .text_size(px(run.size))
        .font_weight(FontWeight(run.weight.clamp(100., 900.)))
        .text_color(color_of(run.color))
        .whitespace_nowrap();
    if let Some(f) = &run.family {
        d = d.font_family(f.clone());
    }
    if run.italic {
        d = d.italic();
    }
    if run.underline {
        d = d.underline();
    }
    if run.strike {
        d = d.line_through();
    }
    Some(d.child(run.text.clone()).into_any_element())
}
