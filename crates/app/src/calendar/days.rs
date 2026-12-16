// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which days are shown and where a event lands on them.

use super::*;

/// Monday of the week of `d`, outlook starts the week on monday here.
pub fn monday(d: NaiveDate) -> NaiveDate {
    d - Days::days(i64::from(d.weekday().num_days_from_monday()))
}

pub fn range(mode: CalMode, d: NaiveDate) -> (NaiveDate, NaiveDate) {
    match mode {
        CalMode::Day => (d, d),
        CalMode::WorkWeek => (monday(d), monday(d) + Days::days(4)),
        CalMode::Week => (monday(d), monday(d) + Days::days(6)),
        CalMode::Month => {
            // six full weeks from the monday on or before the first of the month
            let first = d.with_day(1).unwrap_or(d);
            let start = monday(first);
            (start, start + Days::days(41))
        }
    }
}

/// Local midnight of a day as unix seconds. A day without a midnight (a dst gap at
/// 00:00) takes the earliest time there is.
pub fn local_midnight(d: NaiveDate) -> i64 {
    let naive = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map_or_else(|| naive.and_utc().timestamp(), |t| t.timestamp())
}

/// The preview of an invite as plain text: the long ____ lines of teams invites go,
/// runs of spaces become one.
pub fn clean_preview(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut underscores = 0;
    for c in text.chars() {
        if c == '_' {
            underscores += 1;
            continue;
        }
        if underscores > 0 {
            if underscores < 4 {
                out.extend(std::iter::repeat_n('_', underscores));
            } else if !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            underscores = 0;
        }
        out.push(c);
    }
    let lines: Vec<String> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// Like place_day, only the events of one calendar (split view); ids stay the indexes
/// of `events`.
pub fn place_day_in(
    events: &[Event],
    day_start: i64,
    calendar: Option<&str>,
    width: f32,
) -> layout::DayLayout {
    let keep = |e: &Event| calendar.is_none_or(|c| e.calendar_id == c);
    place_where(events, day_start, width, keep)
}

/// Lay out the timed events of one day column of `width` px. `day_start` is local
/// midnight in unix seconds. The ids in the layout are indexes in `events`.
#[cfg(test)]
pub fn place_day(events: &[Event], day_start: i64, width: f32) -> layout::DayLayout {
    place_where(events, day_start, width, |_| true)
}

fn place_where(
    events: &[Event],
    day_start: i64,
    width: f32,
    keep: impl Fn(&Event) -> bool,
) -> layout::DayLayout {
    let day_end = day_start + 24 * 3600;
    let spans: Vec<layout::Span> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| keep(e) && !e.all_day && e.start < day_end && e.end > day_start)
        .map(|(i, e)| {
            let s = (e.start.max(day_start) - day_start) as f32 / 60.;
            // a zero minute event still gets a line to click
            let end = (e.end.min(day_end) - day_start) as f32 / 60.;
            layout::Span {
                id: i,
                start: s,
                end: end.max(s + 15.),
            }
        })
        .collect();
    layout::lay_out(&spans, width, layout::MIN_BLOCK, layout::LONG_MIN)
}

/// All day events (and the ones longer than a day) that touch this day.
pub fn all_day_on(events: &[Event], day_start: i64) -> Vec<usize> {
    let day_end = day_start + 24 * 3600;
    events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.all_day && e.start < day_end && e.end > day_start)
        .map(|(i, _)| i)
        .collect()
}
