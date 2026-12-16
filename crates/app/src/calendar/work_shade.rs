// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The hours outside work, a bit darker in the day and week grid. Under the slots and
//! the events, so clicking still works the same.

use chrono::{Datelike as _, NaiveDate};
use gpui::{Div, Styled as _, div, px};
use settings::{DAY_MINUTES, General};

use super::view::hour_h;
use crate::state::Shell;
use crate::theme::Palette;

/// The parts of `day` outside working hours, as (from, to) minutes. A free day is all of it.
pub(crate) fn off_hours(g: &General, day: NaiveDate) -> Vec<(u16, u16)> {
    let weekday = u8::try_from(day.weekday().num_days_from_monday()).unwrap_or(0);
    if !g.is_work_day(weekday) {
        return vec![(0, DAY_MINUTES)];
    }
    let (start, end) = settings::clean_work_hours(g.work_start, g.work_end);
    [(0, start), (end, DAY_MINUTES)]
        .into_iter()
        .filter(|(a, b)| a < b)
        .collect()
}

impl Shell {
    pub(super) fn cal_off_hours(&self, day: NaiveDate, p: &Palette) -> Vec<Div> {
        let shade = p.muted.opacity(0.08);
        off_hours(&self.settings.general, day)
            .into_iter()
            .map(|(a, b)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(f32::from(a) / 60. * hour_h()))
                    .h(px(f32::from(b - a) / 60. * hour_h()))
                    .bg(shade)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        // 30 nov 2026 is a monday
        NaiveDate::from_ymd_opt(2026, 11, d).unwrap_or_default()
    }

    #[test]
    fn a_work_day_has_morning_and_evening_shaded() {
        let g = General::default();
        assert_eq!(off_hours(&g, day(30)), vec![(0, 540), (1020, 1440)]);
    }

    #[test]
    fn the_weekend_is_shaded_whole() {
        let g = General::default();
        assert_eq!(off_hours(&g, day(29)), vec![(0, 1440)]);
    }

    #[test]
    fn work_till_midnight_has_no_evening() {
        let g = General {
            work_start: 0,
            work_end: DAY_MINUTES,
            ..General::default()
        };
        assert!(off_hours(&g, day(30)).is_empty());
    }
}
