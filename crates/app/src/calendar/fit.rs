// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Day columns that stay readable: a minimum width (the grid scrolls sideways when
//! there is no room) and short day names when a column gets narrow.

use chrono::NaiveDate;
use gpui::{Context, IntoElement, Styled as _};

use crate::state::Shell;

/// a day column never gets smaller than this, events keep a few words. A whole week fits
/// next to the calendar list in a window of 1024 wide, also with a second time zone
pub(super) const MIN_DAY_COL: f32 = 86.;

/// below this a day column shows "Wed" and not "Wednesday"
const SHORT_NAMES_BELOW: f32 = 130.;

/// The day name for a column of `col_width` px (0 = not measured yet: the long name).
pub(super) fn day_name(day: NaiveDate, col_width: f32) -> String {
    if col_width > 0. && col_width < SHORT_NAMES_BELOW {
        day.format_localized(lang::date("%a"), lang::locale()).to_string()
    } else {
        day.format_localized(lang::date("%A"), lang::locale()).to_string()
    }
}

/// Width of one day column when `total` px holds the hour gutter and `days` columns.
pub(super) fn col_width(total: f32, gutter: f32, days: usize) -> f32 {
    if days == 0 || total <= 0. {
        return 0.;
    }
    ((total - gutter) / days as f32).max(0.)
}

impl Shell {
    /// Measures the grid each paint, a new width draws it again (one frame late, fine).
    pub(super) fn cal_measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.cal.grid_width.clone();
        let this = cx.entity().downgrade();
        gpui::canvas(
            move |b, _, cx| {
                let w = f32::from(b.size.width);
                if (width.get() - w).abs() > 0.5 {
                    width.set(w);
                    let this = this.clone();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_day_names_when_narrow() {
        let wed = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        assert_eq!(day_name(wed, 0.), "Wednesday");
        assert_eq!(day_name(wed, 200.), "Wednesday");
        assert_eq!(day_name(wed, 110.), "Wed");
    }

    #[test]
    fn a_week_with_two_time_zones_fits_at_1024() {
        // what the rail and the calendar list leave, minus two hour columns
        assert!(col_width(716., 112., 7) >= MIN_DAY_COL);
    }

    #[test]
    fn column_width() {
        assert_eq!(col_width(760., 60., 7), 100.);
        assert_eq!(col_width(0., 60., 7), 0.);
        assert_eq!(col_width(500., 60., 0), 0.);
        assert_eq!(col_width(40., 60., 5), 0.);
    }
}
