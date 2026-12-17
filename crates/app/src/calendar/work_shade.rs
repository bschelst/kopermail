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

/// The parts of `day` inside working hours, what off_hours leaves over.
pub(crate) fn work_hours(g: &General, day: NaiveDate) -> Vec<(u16, u16)> {
    let mut parts = Vec::new();
    let mut at = 0;
    for (a, b) in off_hours(g, day) {
        if a > at {
            parts.push((at, a));
        }
        at = b;
    }
    if at < DAY_MINUTES {
        parts.push((at, DAY_MINUTES));
    }
    parts
}

/// Which hours get a layer and its colour. Light: the hours outside work a bit grey.
/// Dark: the grid is almost black, a darker layer was not to see. There the work hours
/// get a bit lighter, like outlook does it in dark
fn shade_of(p: &Palette) -> (bool, gpui::Hsla) {
    if p.bg.l < 0.5 {
        (true, gpui::hsla(0., 0., 1., 0.06))
    } else {
        (false, p.muted.opacity(0.08))
    }
}

impl Shell {
    pub(super) fn cal_off_hours(&self, day: NaiveDate, p: &Palette) -> Vec<Div> {
        let (work, shade) = shade_of(p);
        let g = &self.settings.general;
        let parts = if work { work_hours(g, day) } else { off_hours(g, day) };
        parts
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

    #[test]
    fn dark_lights_the_work_hours_up() {
        let light = Palette { bg: gpui::hsla(0., 0., 1., 1.), ..Palette::for_tests() };
        let dark = Palette { bg: gpui::hsla(0., 0., 0.05, 1.), ..light };
        assert_eq!(shade_of(&light), (false, light.muted.opacity(0.08)));
        // on a almost black grid only a lighter layer shows
        let (work, d) = shade_of(&dark);
        assert!(work && d.l > 0.9 && d.a > 0.);
    }

    #[test]
    fn work_hours_are_the_rest_of_the_day() {
        let g = General::default();
        assert_eq!(work_hours(&g, day(30)), vec![(540, 1020)]);
        assert!(work_hours(&g, day(29)).is_empty());
        let all = General { work_start: 0, work_end: DAY_MINUTES, ..General::default() };
        assert_eq!(work_hours(&all, day(30)), vec![(0, DAY_MINUTES)]);
    }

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
