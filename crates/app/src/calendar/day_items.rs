// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The events inside one day column: blocks side by side, the "+N" block with its
//! list, and the long events as a thin strip on the left. Where they go: layout.rs.

use chrono::NaiveDate;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};

use super::layout::{Block, More, STRIP_W};
use super::view::time_label;
use super::{hour_h, MoreOpen, fit};
use crate::state::Shell;
use crate::theme::Palette;

/// width of the "+N" list
const MORE_LIST_W: f32 = 280.;
/// the list scrolls above this height
const MORE_LIST_MAX_H: f32 = 320.;

fn top_of(min: f32) -> f32 {
    min / 60. * hour_h()
}

fn height_of(start: f32, end: f32) -> f32 {
    ((end - start) / 60. * hour_h() - 2.).max(14.)
}

impl Shell {
    /// Width in px of one of `n` day columns, a guess until the grid was measured once.
    pub(super) fn cal_col_px(&self, n: usize) -> f32 {
        let w = fit::col_width(self.cal.grid_width.get(), self.cal_gutter(), n);
        if w <= 0. { 240. } else { w.max(fit::MIN_DAY_COL) }
    }

    /// The timed events of one day column on top of `col`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cal_day_events(
        &self,
        mut col: gpui::Stateful<Div>,
        day: NaiveDate,
        start: i64,
        only: Option<&str>,
        width: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let lay = super::place_day_in(&self.cal.events, start, only, width);
        let lane_w = lay.lanes() as f32 * STRIP_W;
        let room = (width - lane_w).max(1.);
        for s in &lay.strips {
            col = col.children(self.cal_strip(s, p, cx));
        }
        // blocks right of the strips; a plain div, the slots under it still get the mouse
        let mut area = div().absolute().top_0().bottom_0().right_0().left(px(lane_w));
        for b in &lay.blocks {
            let Some(e) = self.cal.events.get(b.id) else {
                continue;
            };
            let frac = 1. / b.cols.max(1) as f32;
            let h = height_of(b.start, b.end);
            area = area.child(
                div()
                    .absolute()
                    .top(px(top_of(b.start)))
                    .h(px(h))
                    .left(gpui::relative(b.col as f32 * frac))
                    .w(gpui::relative(frac))
                    .px_0p5()
                    .child(self.cal_block(b.id, e, (room * frac, h), p, cx)),
            );
        }
        for (k, m) in lay.more.iter().enumerate() {
            area = area.child(self.cal_more_block(k, m, day, only, p, cx));
        }
        col = col.child(area);
        let open = self
            .cal
            .more
            .as_ref()
            .filter(|m| m.day == day && m.only.as_deref() == only);
        if let Some(m) = open {
            col = col.child(
                div()
                    .absolute()
                    .top(px(top_of(m.start)))
                    .left(px(lane_w))
                    .child(gpui::deferred(
                        gpui::anchored()
                            .snap_to_window_with_margin(px(8.))
                            .child(self.cal_more_list(m, p, cx)),
                    )),
            );
        }
        col
    }

    /// A long event (a whole working day): a thin strip in its colour on the left.
    fn cal_strip(&self, s: &Block, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let e = self.cal.events.get(s.id)?;
        let (_, bar) = self.cal_colors(e, p);
        let id = e.id.clone();
        let menu_ev = e.clone();
        let drag_ev = e.clone();
        let this = cx.entity().downgrade();
        let tip = SharedString::from(format!(
            "{}\n{} - {}",
            e.subject,
            time_label(e.start),
            time_label(e.end)
        ));
        let open = self.cal.open.as_deref() == Some(e.id.as_str());
        Some(
            div()
                .id(("cal-strip", s.id))
                .absolute()
                .top(px(top_of(s.start)))
                .h(px(height_of(s.start, s.end)))
                .left(px(s.col as f32 * STRIP_W + 1.))
                .w(px(STRIP_W - 2.))
                .rounded_sm()
                .bg(bar)
                .when(open, |d| d.border_1().border_color(p.text))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        // like a block: the slot under it tells where it was grabbed
                        this.cal_drag_start(&drag_ev, cx);
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.cal.form = None;
                    this.cal.open = Some(id.clone());
                    cx.notify();
                }))
                .context_menu(move |menu, window, cx| {
                    super::menu::event_menu(menu, &menu_ev, &this, window, cx)
                }),
        )
    }

    /// "+N": the events that had no room, a click shows them in a list.
    fn cal_more_block(
        &self,
        k: usize,
        m: &More,
        day: NaiveDate,
        only: Option<&str>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let frac = 1. / m.cols.max(1) as f32;
        let n = m.hidden.len();
        let ids: Vec<String> = m
            .hidden
            .iter()
            .filter_map(|i| self.cal.events.get(*i).map(|e| e.id.clone()))
            .collect();
        let open = MoreOpen {
            day,
            only: only.map(str::to_owned),
            start: m.start,
            ids,
        };
        let is_open = self.cal.more.as_ref() == Some(&open);
        let accent = p.accent;
        let text = p.text;
        let tip = SharedString::from(if n == 1 {
            "1 more event".to_owned()
        } else {
            format!("{n} more events")
        });
        div()
            .absolute()
            .top(px(top_of(m.start)))
            .h(px(height_of(m.start, m.end)))
            .left(gpui::relative(m.col as f32 * frac))
            .w(gpui::relative(frac))
            .px_0p5()
            .child(
                div()
                    .id(("cal-more", k))
                    .size_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .justify_center()
                    .pt_0p5()
                    .bg(p.surface)
                    .border_1()
                    .border_color(if is_open { accent } else { p.border })
                    .rounded_sm()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    // quiet until you point at it, it is not an event itself
                    .text_color(if is_open { text } else { p.muted })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| s.border_color(accent).text_color(text))
                    // no tip while its list is open, it sat on top of the list
                    .when(!is_open, |d| {
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    // no slot selection or drag from under it
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.cal.more = if this.cal.more.as_ref() == Some(&open) {
                            None
                        } else {
                            Some(open.clone())
                        };
                        cx.notify();
                    }))
                    .child(format!("+{n}")),
            )
    }

    /// The list of an open "+N": time, colour and title, a click opens the event.
    fn cal_more_list(&self, m: &MoreOpen, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        for (i, id) in m.ids.iter().enumerate() {
            let Some(e) = self.cal.events.iter().find(|e| e.id == *id) else {
                continue;
            };
            let (_, bar) = self.cal_colors(e, p);
            let hover = p.selected;
            let id = id.clone();
            rows.push(
                h_flex()
                    .id(("cal-more-row", i))
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(div().flex_none().size(px(8.)).rounded_sm().bg(bar))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{} - {}", time_label(e.start), time_label(e.end))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(e.subject.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.cal.more = None;
                        this.cal.form = None;
                        this.cal.open = Some(id.clone());
                        cx.notify();
                    })),
            );
        }
        let n = rows.len();
        // the raised colour is see-through, the list must cover the grid
        let mut bg = p.bg;
        bg.a = 1.;
        v_flex()
            .id("cal-more-list")
            .occlude()
            .w(px(MORE_LIST_W))
            .max_h(px(MORE_LIST_MAX_H))
            .p_1()
            .gap_0p5()
            .bg(bg)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .text_color(p.text)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.cal.more = None;
                cx.notify();
            }))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(p.muted)
                    .child(format!("{n} more at this time")),
            )
            .children(rows)
            // a bar you can see: 12 more in a list of 9 rows did not show there was more
            .overflow_y_scrollbar()
    }
}
