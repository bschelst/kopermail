// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ribbon of the calendar, the same tabs and big ribbon as the other pages: the
//! views as big buttons, the rest in groups.

use lang::tr;
use gpui::{Context, IntoElement as _, prelude::FluentBuilder as _};
use gpui_kit::assets::IconName;

use super::CalMode;
use crate::ribbon::{self, PageGroup};
use crate::state::Shell;
use crate::theme::Palette;

impl Shell {
    /// Day, work week, week, month and split view as big buttons, the open one marked.
    fn cal_view_buttons(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let modes = [
            ("calr-day", IconName::Calendar, CalMode::Day),
            ("calr-workweek", IconName::CalendarDays, CalMode::WorkWeek),
            ("calr-week", IconName::CalendarDays, CalMode::Week),
            ("calr-month", IconName::LayoutGrid, CalMode::Month),
        ];
        let mut out: Vec<gpui::AnyElement> = modes
            .into_iter()
            .map(|(id, icon, m)| {
                ribbon::sized(id, icon, m.label(), true)
                    .when(self.cal.mode == m, |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| this.cal_mode(m, cx)))
                    .into_any_element()
            })
            .collect();
        let split = self.cal.split;
        out.push(
            ribbon::sized("calr-split", IconName::Columns2, tr!("Split view"), true)
                .when(split, |b| b.outline())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cal.split = !this.cal.split;
                    // side by side is a day view
                    if this.cal.split {
                        this.cal_mode(CalMode::Day, cx);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
        out
    }

    pub(super) fn cal_home_tab(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let mut groups: Vec<PageGroup> = vec![
            (
                tr!("New"),
                vec![self.cal_new_button(cx).into_any_element()],
                Vec::new(),
            ),
            (tr!("Arrange"), self.cal_view_buttons(cx), Vec::new()),
        ];
        if self.has_more_accounts() {
            let on = self.settings.general.combined_calendar;
            let all = ribbon::sized("calr-all", IconName::Users, tr!("All accounts"), true)
                .when(on, |b| b.outline())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(
                        |s| s.general.combined_calendar = !s.general.combined_calendar,
                        cx,
                    );
                    this.load_calendar(true, cx);
                }))
                .into_any_element();
            // the account button is in the tab line, like on the other pages
            // with groups: which group the combined calendar shows
            let small: Vec<_> = self.cal_group_pick(cx).into_iter().collect();
            groups.push((tr!("Accounts"), vec![all], small));
        }
        groups.push((
            tr!("Show"),
            Vec::new(),
            vec![
                self.cal_filter_button(cx).into_any_element(),
                self.cal_zone_button(cx).into_any_element(),
            ],
        ));
        let refresh = ribbon::sized("calr-refresh", IconName::RefreshCw, tr!("Refresh"), true)
            .on_click(cx.listener(|this, _, _, cx| {
                this.load_calendar(true, cx);
                // the caldav ones too, they have no session of their own
                this.dav_sync_all(cx);
            }))
            .into_any_element();
        groups.push((tr!("Refresh"), vec![refresh], Vec::new()));
        // the AI switch off: no Assistant group at all
        if self.ai_on() {
            let ai = ribbon::sized("calr-ai", IconName::Sparkles, tr!("AI"), true)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_ai(window, cx)))
                .into_any_element();
            groups.push((tr!("Assistant"), vec![ai], Vec::new()));
        }
        groups
    }

    pub(super) fn cal_view_tab(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        vec![
            (tr!("Arrange"), self.cal_view_buttons(cx), Vec::new()),
            (
                tr!("Time zone"),
                Vec::new(),
                vec![self.cal_zone_button(cx).into_any_element()],
            ),
        ]
    }
}
