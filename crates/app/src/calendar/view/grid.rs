// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The day and week grid: hours, columns and the blocks in it.

use lang::tr;
use super::*;

impl Shell {
    /// Day, work week and week: the all day row and the hours.
    /// The calendars side by side for one day, like the split view of outlook: own
    /// calendars that are shown, then the other accounts that have meetings.
    fn cal_split(&self, day: NaiveDate, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut cols: Vec<(String, String)> = self
            .cal
            .calendars
            .iter()
            .filter(|c| !self.cal.hidden.contains(&c.id))
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        for e in &self.cal.all {
            if let Some(acct) = super::super::foreign_account(&e.calendar_id)
                && !cols.iter().any(|(id, _)| *id == e.calendar_id)
            {
                let name = self
                    .others
                    .iter()
                    .find(|o| o.id == acct)
                    .map(|o| o.label())
                    .unwrap_or_else(|| tr!("Other account").into());
                cols.push((e.calendar_id.clone(), name));
            }
        }
        cols.truncate(8);
        if cols.is_empty() {
            // only the hours and nothing else looked broken, say why it is empty
            let text = if self.cal.calendars.is_empty() {
                tr!("No calendars yet. Sign in, or wait until they are loaded.")
            } else {
                tr!("All calendars are switched off. Switch one on under My calendars.")
            };
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .p_8()
                .text_color(p.muted)
                .child(div().text_lg().child(tr!("Split view")))
                .child(div().text_sm().child(text));
        }
        let start = local_midnight(day);
        let is_today = day == Local::now().date_naive();
        let col_px = self.cal_col_px(cols.len());
        let mut head = h_flex().child(self.cal_zone_head(p));
        let mut all_day = h_flex().child(div().w(px(self.cal_gutter())).flex_none());
        let mut columns = h_flex().items_start().child(self.cal_hours(day, p));
        for (id, name) in &cols {
            let color = self.calendar_color(id, p);
            head = head.child(
                v_flex()
                    .flex_1()
                    .min_w(px(fit::MIN_DAY_COL))
                    .px_2()
                    .py_1()
                    .border_l_1()
                    .border_color(p.border)
                    .border_t_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(div().size(px(10.)).rounded_sm().bg(color))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(day.format_localized(lang::date("%A %-d %B"), lang::locale()).to_string()),
                    ),
            );
            let mut cell = v_flex()
                .flex_1()
                .min_w(px(fit::MIN_DAY_COL))
                .gap_0p5()
                .p_0p5()
                .min_h(px(24.))
                .border_l_1()
                .border_color(p.border);
            for i in all_day_on(&self.cal.events, day) {
                if self.cal.events[i].calendar_id == *id {
                    cell = cell.child(self.cal_chip(i, &self.cal.events[i], p, cx));
                }
            }
            all_day = all_day.child(cell);
            columns = columns.child(self.cal_day_column(
                day,
                start,
                is_today,
                Some(id),
                col_px,
                p,
                cx,
            ));
        }
        self.cal_frame(head, all_day, columns, cols.len(), p, cx)
    }

    pub(super) fn cal_grid(
        &self,
        first: NaiveDate,
        last: NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.cal.split {
            return self.cal_split(first, p, cx);
        }
        let days: Vec<NaiveDate> = first.iter_days().take_while(|d| *d <= last).collect();
        let today = Local::now().date_naive();
        let col_w = fit::col_width(self.cal.grid_width.get(), self.cal_gutter(), days.len());
        let col_px = self.cal_col_px(days.len());
        let mut head = h_flex().child(self.cal_zone_head(p));
        let mut all_day = h_flex().child(div().w(px(self.cal_gutter())).flex_none());
        let mut columns = h_flex().items_start().child(self.cal_hours(first, p));
        for day in &days {
            let day = *day;
            let start = local_midnight(day);
            let is_today = day == today;
            head = head.child(
                v_flex()
                    .flex_1()
                    .min_w(px(fit::MIN_DAY_COL))
                    .px_2()
                    .py_1()
                    .border_l_1()
                    .border_color(p.border)
                    .when(is_today, |d| d.border_t_2().border_color(p.accent))
                    .child(
                        div()
                            .text_xl()
                            .text_color(if is_today { p.accent } else { p.text })
                            .font_weight(if is_today {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(day.day().to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(if is_today { p.accent } else { p.muted })
                            .child(fit::day_name(day, col_w)),
                    ),
            );
            let mut cell = v_flex()
                .flex_1()
                .min_w(px(fit::MIN_DAY_COL))
                .gap_0p5()
                .p_0p5()
                .min_h(px(24.))
                .border_l_1()
                .border_color(p.border);
            for i in all_day_on(&self.cal.events, day) {
                cell = cell.child(self.cal_chip(i, &self.cal.events[i], p, cx));
            }
            cell = cell.children(self.holiday_chips(day, p));
            all_day = all_day.child(cell);
            let column = self.cal_day_column(day, start, is_today, None, col_px, p, cx);
            columns = columns.child(column);
        }
        self.cal_frame(head, all_day, columns, days.len(), p, cx)
    }

    /// Head, all day row and the hours under each other. Too many columns for the
    /// width: it all scrolls sideways together, the columns keep their minimum.
    fn cal_frame(
        &self,
        head: Div,
        all_day: Div,
        columns: Div,
        n: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let need = self.cal_gutter() + n as f32 * fit::MIN_DAY_COL;
        v_flex().flex_1().min_h_0().size_full().child(
            div()
                .id("cal-hscroll")
                .relative()
                .size_full()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(self.cal_measure(cx))
                .child(
                    v_flex()
                        .h_full()
                        .w_full()
                        .min_w(px(need))
                        .child(head.border_b_1().border_color(p.border))
                        .child(all_day.border_b_1().border_color(p.border))
                        .child(
                            div()
                                .id("cal-scroll")
                                .flex_1()
                                .min_h_0()
                                .child(columns)
                                // a real scrollbar, there was none to see or drag
                                .overflow_y_scrollbar()
                                .track_scroll(&self.cal.scroll),
                        ),
                ),
        )
    }

    fn cal_zone(&self) -> Option<(chrono_tz::Tz, String)> {
        let name = self.settings.general.second_time_zone.as_deref()?;
        super::super::zones::parse(Some(name)).map(|tz| (tz, super::super::zones::short_name(name)))
    }

    /// width of the hours on the left: one column, two with a second time zone
    pub(in crate::calendar) fn cal_gutter(&self) -> f32 {
        if self.cal_zone().is_some() {
            TIME_COL * 2. * crate::theme::text_scale()
        } else {
            TIME_COL * crate::theme::text_scale()
        }
    }

    /// Above the hours: empty, or the names of both zones.
    fn cal_zone_head(&self, p: &Palette) -> Div {
        let Some((_, name)) = self.cal_zone() else {
            return div().w(crate::theme::spx(TIME_COL)).flex_none();
        };
        let label = |t: String| {
            div()
                .w(crate::theme::spx(TIME_COL))
                .pr_2()
                .text_xs()
                .text_color(p.muted)
                .text_right()
                .truncate()
                .child(t)
        };
        h_flex()
            .flex_none()
            .items_end()
            .pb_1()
            .child(label(name))
            .child(label(tr!("Here").into()))
    }

    /// The hours on the left; with a second time zone its times stand before ours.
    fn cal_hours(&self, day: NaiveDate, p: &Palette) -> Div {
        let zone = self.cal_zone();
        let cell = |t: String| {
            div()
                .w(crate::theme::spx(TIME_COL))
                .h(px(hour_h()))
                .pr_2()
                .text_xs()
                .text_color(p.muted)
                .text_right()
                .child(t)
        };
        let mut col = v_flex().flex_none();
        for h in 0..24 {
            let mut row = h_flex();
            if let Some((tz, _)) = zone {
                row = row.child(cell(super::super::zones::hour_in(tz, day, h)));
            }
            col = col.child(row.child(cell(format!("{h:02}:00"))));
        }
        col
    }

    #[allow(clippy::too_many_arguments)]
    fn cal_day_column(
        &self,
        day: NaiveDate,
        start: i64,
        is_today: bool,
        only: Option<&str>,
        width: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let mut col = div()
            .id(SharedString::from(format!(
                "col-{day}-{}",
                only.unwrap_or_default()
            )))
            .relative()
            .flex_1()
            .min_w(px(fit::MIN_DAY_COL))
            .h(px(hour_h() * 24.))
            .border_l_1()
            .border_color(p.border)
            // outside working hours a bit darker, under the rest
            .children(self.cal_off_hours(day, p))
            // the half hours: click selects, double click is a new event there
            .children(self.cal_slots(day, p, cx));
        for h in 0..24 {
            col = col.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(h as f32 * hour_h()))
                    .h(px(1.))
                    .bg(p.border),
            );
        }
        col = self.cal_day_events(col, day, start, only, width, p, cx);
        if is_today {
            let now = Local::now();
            let min = (now.hour() * 60 + now.minute()) as f32;
            col = col.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(min / 60. * hour_h()))
                    .h(px(2.))
                    .bg(p.accent),
            );
        }
        // last, so it lies over the events while one is dragged
        col.children(self.cal_drag_layer(day, only, p, cx))
    }

    /// An event in the time grid, `w` and `h` its size in px.
    pub(in crate::calendar) fn cal_block(
        &self,
        i: usize,
        e: &Event,
        (w, h): (f32, f32),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bg, bar) = self.cal_colors(e, p);
        let id = e.id.clone();
        let open = self.cal.open.as_deref() == Some(e.id.as_str());
        // outlook puts "Canceled:" in the subject itself already
        let title = e.subject.clone();
        // not answered yet: open like outlook, only a line around it
        let invite = e.response == Response::NotResponded && !e.is_organizer;
        let menu_ev = e.clone();
        let drag_ev = e.clone();
        let this = cx.entity().downgrade();
        // one line cut with ... unless the block is tall and wide, never a letter per line
        let lines = ((h - 4.) / 16.).floor().clamp(1., 6.) as usize;
        let multi = e.end - e.start > 3600 && w >= 90. && lines >= 2;
        let narrow = w < 40.;
        // the icon only when there is still room for some text next to it
        let icon = e.is_recurring && w >= 72.;
        let tip = SharedString::from(format!(
            "{}\n{} - {}",
            e.subject,
            time_label(e.start),
            time_label(e.end)
        ));
        v_flex()
            .id(("cal-ev", i))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    // no stop here: the slot under it gets the press too and tells
                    // where the event was grabbed
                    this.cal_drag_start(&drag_ev, cx);
                }),
            )
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .when(narrow, |d| d.px_0p5())
            .when(!narrow, |d| d.px_1p5())
            // a quarter hour is low: no padding and a tight line, else the text is cut
            .when(h < 20., |d| d.py_0().line_height(px(12.)))
            .when(h >= 20., |d| d.py_0p5())
            .when(invite, |d| d.bg(p.surface).border_1().border_color(bar))
            .when(!invite, |d| d.bg(bg))
            .when(narrow, |d| d.border_l_2())
            .when(!narrow, |d| d.border_l_4())
            .border_color(bar)
            .when(open, |d| d.border_1().border_color(p.text))
            .cursor_pointer()
            .text_xs()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.cal.form = None;
                this.cal.open = Some(id.clone());
                cx.notify();
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(multi, |d| d.line_clamp(lines).text_ellipsis())
                            .when(!multi, |d| d.truncate())
                            .when(e.response == Response::Declined || e.is_cancelled, |d| {
                                d.line_through()
                            })
                            .child(title),
                    )
                    .when(icon, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(p.muted)
                                .child(IconName::RefreshCw),
                        )
                    }),
            )
            .when(!e.location.is_empty() && multi && h >= 40., |d| {
                d.child(
                    div()
                        .text_color(p.muted)
                        .truncate()
                        .child(e.location.clone()),
                )
            })
            .context_menu(move |menu, window, cx| {
                super::super::menu::event_menu(menu, &menu_ev, &this, window, cx)
            })
    }
}
