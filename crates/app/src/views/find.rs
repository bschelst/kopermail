// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Find in the open mail (F4, or the Find button), like the find of outlook: a bar with
//! the count and arrows. On a drawn mail the hits get a box over the picture and the
//! reader scrolls to the current one; in the text of a mail they get a colour.

use lang::tr;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, HighlightStyle, IntoElement as _, ParentElement as _, Pixels,
    Point, ScrollHandle, Styled as _, Window, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex};
use session::TextBox;

use crate::state::Shell;
use crate::theme::Palette;

/// hits counted at most, a find on "e" in a newsletter stays cheap
pub(crate) const MAX_HITS: usize = 500;

#[derive(Default)]
pub(crate) struct FindState {
    pub open: bool,
    pub input: Option<Entity<InputState>>,
    /// the hit that is current, counted from 0
    pub index: usize,
    /// the scroll of the reader, to jump to a hit
    pub scroll: ScrollHandle,
    /// where the mail picture is in the window, set while it is drawn
    pub page_origin: Rc<Cell<Option<Point<Pixels>>>>,
    _sub: Option<gpui::Subscription>,
}

/// Where `q` is in `text`, ignoring case, as byte ranges of `text`.
pub(crate) fn text_hits(text: &str, q: &str) -> Vec<Range<usize>> {
    let q = q.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let ql = q.to_lowercase();
    // lowercase can change the length of a few letters: then no hits, never a wrong range
    if lower.len() != text.len() {
        return Vec::new();
    }
    lower
        .match_indices(&ql)
        .take(MAX_HITS)
        .map(|(i, m)| i..i + m.len())
        .filter(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        .collect()
}

/// The style ranges of a text with the hits of find laid over them. StyledText wants
/// them in order and not overlapping: cut at every edge, a piece in a hit gets the
/// mark on top of its own style.
pub(crate) fn with_marks(
    base: Vec<(Range<usize>, HighlightStyle)>,
    hits: &[Range<usize>],
    mark: HighlightStyle,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if hits.is_empty() {
        return base;
    }
    let mut edges: Vec<usize> = base
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .chain(hits.iter().flat_map(|r| [r.start, r.end]))
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut out = Vec::new();
    for w in edges.windows(2) {
        let piece = w[0]..w[1];
        let own = base
            .iter()
            .find(|(r, _)| r.start <= piece.start && piece.end <= r.end)
            .map(|(_, s)| *s);
        let hit = hits
            .iter()
            .any(|r| r.start <= piece.start && piece.end <= r.end);
        let style = match (own, hit) {
            (Some(s), true) => s.highlight(mark),
            (None, true) => mark,
            (Some(s), false) => s,
            (None, false) => continue,
        };
        out.push((piece, style));
    }
    out
}

/// The boxes of the hits on a drawn mail: x, y, w, h on the picture. A hit inside a
/// piece gets its share of the width of that piece.
pub(crate) fn box_hits(boxes: &[TextBox], q: &str) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for b in boxes {
        let cuts = super::selection::cuts(b);
        for r in text_hits(&b.text, q) {
            let before = b.text[..r.start].chars().count();
            let len = b.text[r.clone()].chars().count();
            let (x0, x1) = (cuts[before], cuts[before + len]);
            out.push((x0, b.y, x1 - x0, b.h));
            if out.len() >= MAX_HITS {
                return out;
            }
        }
    }
    out
}

impl Shell {
    pub(crate) fn find_query(&self, cx: &gpui::App) -> Option<String> {
        if !self.find.open {
            return None;
        }
        let q = self.find.input.as_ref()?.read(cx).value().trim().to_owned();
        (!q.is_empty()).then_some(q)
    }

    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Find in this mail")));
            let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                match ev {
                    InputEvent::Change => {
                        this.find.index = 0;
                        this.find_jump(cx);
                    }
                    InputEvent::PressEnter { .. } => this.find_step(true, cx),
                    _ => {}
                }
                cx.notify();
            });
            self.find.input = Some(input);
            self.find._sub = Some(sub);
        }
        self.find.open = true;
        self.unfold_quote(cx);
        if let Some(i) = &self.find.input {
            i.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, cx: &mut Context<Self>) {
        self.find.open = false;
        cx.notify();
    }

    /// The hits on the drawn mail now on screen, empty for a mail in text.
    pub(crate) fn find_boxes(&self, cx: &gpui::App) -> Vec<(f32, f32, f32, f32)> {
        let Some(q) = self.find_query(cx) else {
            return Vec::new();
        };
        match self
            .mail_view
            .current()
            .filter(|_| !self.mail_view.text_only)
        {
            Some(d) => box_hits(&d.texts, &q),
            None => Vec::new(),
        }
    }

    /// How many hits, on the picture or in the text.
    fn find_count(&self, cx: &gpui::App) -> usize {
        let Some(q) = self.find_query(cx) else {
            return 0;
        };
        if self.mail_view.current().is_some() && !self.mail_view.text_only {
            return self.find_boxes(cx).len();
        }
        let text = self
            .body
            .as_ref()
            .map(|b| b.text.as_str())
            .unwrap_or_default();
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

    /// PgUp, PgDn, Home and End on the open mail scroll the reader. A page is the
    /// view less one line, so the last line stays in sight. False when not handled.
    pub(crate) fn reader_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        page_scroll(&self.find.scroll, key, cx)
    }

    /// Scroll the reader so the current hit on the picture is in view.
    fn find_jump(&mut self, cx: &mut Context<Self>) {
        let hits = self.find_boxes(cx);
        let (Some(hit), Some(origin)) = (hits.get(self.find.index), self.find.page_origin.get())
        else {
            return;
        };
        let view = self.find.scroll.bounds();
        let offset = self.find.scroll.offset();
        // the hit in window points, then a third from the top of the reader
        let y = origin.y + px(hit.1);
        let want = view.origin.y + view.size.height / 3.;
        let next = (offset.y - (y - want)).min(px(0.));
        self.find.scroll.set_offset(gpui::point(offset.x, next));
    }

    /// The bar above the mail: field, "2 of 7", up, down, close.
    pub(crate) fn find_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.find.open {
            return None;
        }
        let input = self.find.input.as_ref()?;
        let n = self.find_count(cx);
        let has_q = self.find_query(cx).is_some();
        let count = match (has_q, n) {
            (false, _) => String::new(),
            (true, 0) => tr!("No results").into(),
            (true, n) => tr!("{at} of {n}", at = self.find.index.min(n - 1) + 1, n = n),
        };
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .pb_2()
                .child(div().w(crate::theme::spx(260.)).child(Input::new(input).small()))
                .child(
                    div()
                        .text_sm()
                        .text_color(if has_q && n == 0 { p.danger } else { p.muted })
                        .child(count),
                )
                .child(
                    Button::new("find-prev")
                        .icon(IconName::ChevronUp)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Previous"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
                )
                .child(
                    Button::new("find-next")
                        .icon(IconName::ChevronDown)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Next (Enter)"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
                )
                .child(
                    Button::new("find-close")
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("Close find"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_find(cx))),
                )
                .into_any_element(),
        )
    }

    /// The boxes over the drawn mail, the current hit stronger.
    pub(crate) fn find_overlay(&self, cx: &gpui::App) -> Vec<gpui::AnyElement> {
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

/// PgUp, PgDn, Home and End on a scroll area. A page is the view less one line, so
/// the last line stays in sight. False when the key is not one of those.
pub(crate) fn page_scroll<T: 'static>(s: &ScrollHandle, key: &str, cx: &mut Context<T>) -> bool {
    let view = s.bounds().size.height;
    if view <= px(0.) {
        return false;
    }
    let off = s.offset();
    let max = s.max_offset().y.max(px(0.));
    let step = (view - px(40.)).max(px(40.));
    let y = match key {
        "pagedown" => off.y - step,
        "pageup" => off.y + step,
        "home" => px(0.),
        "end" => -max,
        _ => return false,
    };
    s.set_offset(gpui::point(off.x, y.max(-max).min(px(0.))));
    cx.notify();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_ignore_case_and_stay_on_letters() {
        assert_eq!(text_hits("Budget and BUDGET", "budget"), vec![0..6, 11..17]);
        assert!(text_hits("abc", "  ").is_empty());
        assert_eq!(text_hits("café café", "café").len(), 2);
    }

    #[test]
    fn marks_and_styles_never_overlap() {
        let bold = HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            ..Default::default()
        };
        let mark = HighlightStyle {
            background_color: Some(gpui::hsla(0.15, 1., 0.5, 0.4)),
            ..Default::default()
        };
        let out = with_marks(vec![(0..10, bold)], std::slice::from_ref(&(5..15)), mark);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, vec![0..5, 5..10, 10..15]);
        assert_eq!(out[1].1.font_weight, Some(gpui::FontWeight::BOLD));
        assert!(out[1].1.background_color.is_some());
        assert!(out[0].1.background_color.is_none());
    }

    #[test]
    fn a_hit_gets_its_share_of_the_box() {
        let b = TextBox {
            x: 10.,
            y: 5.,
            w: 100.,
            h: 12.,
            text: "abcdefghij".into(),
            mono: true,
            ..TextBox::default()
        };
        let hits = box_hits(&[b], "cde");
        assert_eq!(hits, vec![(30., 5., 30., 12.)]);
    }
}

