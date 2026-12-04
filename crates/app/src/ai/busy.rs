// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Find a free slot": what the assistant gets, the working hours, now and the busy
//! times of the coming week. Only times, no titles or people.

use std::collections::BTreeSet;

use chrono::{DateTime, Local};
use mail::calendar::{Event, Response, ShowAs};

use crate::state::Shell;

/// how far ahead the assistant looks
const DAYS_AHEAD: i64 = 7;
const DAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn hhmm(min: u16) -> String {
    format!("{:02}:{:02}", min / 60, min % 60)
}

fn local(unix: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(unix, 0).map(|t| t.with_timezone(&Local))
}

fn status(s: ShowAs) -> &'static str {
    match s {
        ShowAs::Tentative => "tentative",
        ShowAs::Oof => "out of office",
        ShowAs::WorkingElsewhere => "working elsewhere",
        ShowAs::Free | ShowAs::Busy | ShowAs::Unknown => "busy",
    }
}

/// One line per busy time, sorted on start and every time only once. Cancelled,
/// declined and free ones do not count.
pub(crate) fn busy_lines<'a>(
    events: impl Iterator<Item = &'a Event>,
    from: i64,
    to: i64,
) -> Vec<String> {
    let busy: BTreeSet<(i64, i64, String)> = events
        .filter(|e| !e.is_cancelled && e.response != Response::Declined)
        .filter(|e| e.show_as != ShowAs::Free)
        .filter(|e| e.end > from && e.start < to && e.end > e.start)
        .filter_map(|e| Some((e.start, e.end, line(e)?)))
        .collect();
    // the same time from the list and the cache, or two calendars: one line
    let mut seen = BTreeSet::new();
    busy.into_iter()
        .filter(|(_, _, l)| seen.insert(l.clone()))
        .map(|(_, _, l)| l)
        .collect()
}

fn line(e: &Event) -> Option<String> {
    let what = status(e.show_as);
    if e.all_day {
        // all day is midnight utc of the day, not local
        let first = DateTime::from_timestamp(e.start, 0)?.date_naive();
        let last = DateTime::from_timestamp(e.end - 1, 0)?.date_naive();
        let day = |d: chrono::NaiveDate| d.format("%a %-d %b").to_string();
        return Some(if first == last {
            format!("{} all day ({what})", day(first))
        } else {
            format!("{} to {} all day ({what})", day(first), day(last))
        });
    }
    let (a, b) = (local(e.start)?, local(e.end)?);
    Some(if a.date_naive() == b.date_naive() {
        format!(
            "{} {}-{} ({what})",
            a.format("%a %-d %b"),
            a.format("%H:%M"),
            b.format("%H:%M")
        )
    } else {
        format!(
            "{} to {} ({what})",
            a.format("%a %-d %b %H:%M"),
            b.format("%a %-d %b %H:%M")
        )
    })
}

impl Shell {
    /// The text for AiTask::FreeSlot.
    pub(super) fn free_slot_prompt(&self) -> String {
        let g = &self.settings.general;
        let (start, end) = settings::clean_work_hours(g.work_start, g.work_end);
        let days: Vec<&str> = (0u8..)
            .zip(DAY_NAMES)
            .filter(|(i, _)| g.is_work_day(*i))
            .map(|(_, n)| n)
            .collect();
        let now = Local::now();
        let from = now.timestamp();
        let to = from + DAYS_AHEAD * 24 * 3600;
        let cached = self
            .cal
            .cache
            .iter()
            .flat_map(|(_, c)| c.ranges.iter())
            .flat_map(|(_, _, list)| list.iter());
        let busy = busy_lines(self.cal.events.iter().chain(cached), from, to);
        let days = if days.is_empty() {
            "no days set".to_owned()
        } else {
            days.join(", ")
        };
        let busy = if busy.is_empty() {
            "nothing in the calendar".to_owned()
        } else {
            busy.join("\n")
        };
        format!(
            "Working hours: {} to {} on {days}\nNow: {} (local time, UTC{})\n\nBusy in the \
             next {DAYS_AHEAD} days (local time):\n{busy}",
            hhmm(start),
            hhmm(end),
            now.format("%a %-d %b %Y %H:%M"),
            now.format("%:z"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(start: i64, end: i64) -> Event {
        Event {
            start,
            end,
            ..Event::default()
        }
    }

    #[test]
    fn skips_cancelled_declined_and_free_and_dedups() {
        let base = 1_800_000_000;
        let a = ev(base, base + 1800);
        let twin = Event {
            id: "other".into(),
            ..a.clone()
        };
        let cancelled = Event {
            is_cancelled: true,
            ..ev(base + 3600, base + 7200)
        };
        let declined = Event {
            response: Response::Declined,
            ..ev(base + 3600, base + 7200)
        };
        let free = Event {
            show_as: ShowAs::Free,
            ..ev(base + 3600, base + 7200)
        };
        let later = ev(base + 4 * 3600, base + 5 * 3600);
        let far = ev(base + 30 * 86400, base + 30 * 86400 + 60);
        let all = [later.clone(), a, twin, cancelled, declined, free, far];
        let lines = busy_lines(all.iter(), base - 60, base + 7 * 86400);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.ends_with("(busy)")));
    }

    #[test]
    fn all_day_is_one_line_per_day() {
        // 30 nov 2026 00:00 utc, one day
        let start = 1_795_996_800;
        let e = Event {
            all_day: true,
            show_as: ShowAs::Oof,
            ..ev(start, start + 86400)
        };
        let lines = busy_lines(std::iter::once(&e), start - 10, start + 86400 * 7);
        assert_eq!(lines, vec!["Mon 30 Nov all day (out of office)".to_owned()]);
    }
}
