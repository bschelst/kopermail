// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The month page.

use super::*;

impl Shell {
    /// An all day event, or one in the month view.
    pub(super) fn cal_chip(
        &self,
        i: usize,
        e: &Event,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (bg, bar) = self.cal_colors(e, p);
        let id = e.id.clone();
        let menu_ev = e.clone();
        let this = cx.entity().downgrade();
        let label = if e.all_day {
            e.subject.clone()
        } else {
            format!("{} {}", time_label(e.start), e.subject)
        };
        div()
            .id(("cal-chip", i))
            .px_1p5()
            .bg(bg)
            .border_l_2()
            .border_color(bar)
            .rounded_sm()
            .text_xs()
            .truncate()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.cal.form = None;
                this.cal.open = Some(id.clone());
                cx.notify();
            }))
            .child(label)
            // the same menu as in the time grid: answer, edit, cancel...
            .context_menu(move |menu, window, cx| {
                super::super::menu::event_menu(menu, &menu_ev, &this, window, cx)
            })
    }

    pub(super) fn cal_month(&self, first: NaiveDate, p: &Palette, cx: &mut Context<Self>) -> Div {
        let today = Local::now().date_naive();
        let month = (first + Days::days(15)).month();
        let mut weeks = v_flex().flex_1().min_h_0().child(
            h_flex().children(
                [
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                    "Sunday",
                ]
                .map(|d| {
                    // 5 px: in line with the day numbers under it (padding plus border)
                    div()
                        .flex_1()
                        .px(px(5.))
                        .py_1()
                        .text_xs()
                        .text_color(p.muted)
                        .child(d)
                }),
            ),
        );
        for w in 0..6 {
            let mut row = h_flex()
                .flex_1()
                .items_start()
                .border_t_1()
                .border_color(p.border);
            for d in 0..7 {
                let day = first + Days::days(w * 7 + d);
                let start = local_midnight(day);
                let end = start + 24 * 3600;
                let mut cell = v_flex()
                    .id(SharedString::from(format!("month-{day}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_1()
                    .gap_0p5()
                    .border_l_1()
                    .border_color(p.border)
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        if ev.click_count() >= 2 {
                            this.new_event(Some(day), window, cx);
                        }
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if day == today {
                                p.accent
                            } else if day.month() == month {
                                p.text
                            } else {
                                p.muted
                            })
                            .when(day == today, |d| d.font_weight(FontWeight::BOLD))
                            .child(day.day().to_string()),
                    );
                cell = cell.children(self.holiday_chips(day, p));
                let mut shown = 0;
                let mut more = 0;
                for (i, e) in self.cal.events.iter().enumerate() {
                    if e.start < end && e.end > start {
                        if shown < 3 {
                            cell = cell.child(self.cal_chip(i, e, p, cx));
                            shown += 1;
                        } else {
                            more += 1;
                        }
                    }
                }
                if more > 0 {
                    // a click shows that day, like outlook, it was plain text before
                    let accent = p.accent;
                    cell = cell.child(
                        div()
                            .id(SharedString::from(format!("month-more-{day}")))
                            .px_2()
                            .rounded_sm()
                            .text_xs()
                            .text_color(p.muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(accent).underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.cal.anchor = Some(day);
                                this.cal_mode(CalMode::Day, cx);
                            }))
                            .child(format!("+{more} more")),
                    );
                }
                row = row.child(cell);
            }
            weeks = weeks.child(row);
        }
        weeks
    }
}
