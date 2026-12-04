// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Repeating events: the choices of the outlook form (every day, every workday, every
//! week, month or year) and the json the outlook api wants for them.
//!
//! The series is send in the local time and zone of the user, not in utc: a weekly
//! meeting at 09:00 stays at 09:00 on the clock after a summer time change.

use chrono::{Datelike as _, NaiveDate, NaiveDateTime, Weekday};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    /// monday to friday
    Workdays,
    /// on the weekday of the start
    Weekly,
    /// on the day of the month of the start
    Monthly,
    /// on the day and month of the start
    Yearly,
}

impl Repeat {
    pub const ALL: [Repeat; 6] = [
        Self::Never,
        Self::Daily,
        Self::Workdays,
        Self::Weekly,
        Self::Monthly,
        Self::Yearly,
    ];

    /// What the form shows, with the day of the start in it like outlook does.
    pub fn label(self, start: NaiveDate) -> String {
        match self {
            Self::Never => "Does not repeat".into(),
            Self::Daily => "Every day".into(),
            Self::Workdays => "Every workday".into(),
            Self::Weekly => format!("Every week on {}", day_name(start.weekday())),
            Self::Monthly => format!("Every month on day {}", start.day()),
            Self::Yearly => format!("Every year on {}", start.format("%-d %B")),
        }
    }
}

/// A series to make: how it repeats, till when, and the local time and zone of the
/// first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recurrence {
    pub repeat: Repeat,
    /// the last day it may happen, None: no end
    pub until: Option<NaiveDate>,
    pub local_start: NaiveDateTime,
    pub local_end: NaiveDateTime,
    /// IANA name like "Europe/Brussels"
    pub time_zone: String,
}

fn day_name(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

/// The "Recurrence" of the outlook api, None for Never.
pub fn pattern_json(r: &Recurrence, all_day: bool) -> Option<Value> {
    let first = r.local_start.date();
    let pattern = match r.repeat {
        Repeat::Never => return None,
        Repeat::Daily => json!({"Type": "Daily", "Interval": 1}),
        Repeat::Workdays => json!({
            "Type": "Weekly",
            "Interval": 1,
            "DaysOfWeek": ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"],
            "FirstDayOfWeek": "Monday",
        }),
        Repeat::Weekly => json!({
            "Type": "Weekly",
            "Interval": 1,
            "DaysOfWeek": [day_name(first.weekday())],
            "FirstDayOfWeek": "Monday",
        }),
        Repeat::Monthly => {
            json!({"Type": "AbsoluteMonthly", "Interval": 1, "DayOfMonth": first.day()})
        }
        Repeat::Yearly => json!({
            "Type": "AbsoluteYearly",
            "Interval": 1,
            "DayOfMonth": first.day(),
            "Month": first.month(),
        }),
    };
    let start = first.format("%Y-%m-%d").to_string();
    let range = match r.until.filter(|u| *u >= first) {
        Some(u) => {
            json!({"Type": "EndDate", "StartDate": start, "EndDate": u.format("%Y-%m-%d").to_string()})
        }
        None => json!({"Type": "NoEnd", "StartDate": start}),
    };
    let mut range = range;
    if !all_day {
        range["RecurrenceTimeZone"] = json!(r.time_zone);
    }
    Some(json!({"Pattern": pattern, "Range": range}))
}

/// Start and End of the first one in local time with its zone.
pub fn local_times(r: &Recurrence) -> (Value, Value) {
    let t = |d: NaiveDateTime| json!({"DateTime": d.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": r.time_zone});
    (t(r.local_start), t(r.local_end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(repeat: Repeat, until: Option<NaiveDate>) -> Recurrence {
        let d = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap_or_default();
        Recurrence {
            repeat,
            until,
            local_start: d.and_hms_opt(9, 0, 0).unwrap_or_default(),
            local_end: d.and_hms_opt(9, 30, 0).unwrap_or_default(),
            time_zone: "Europe/Brussels".into(),
        }
    }

    #[test]
    fn the_patterns_follow_the_first_day() {
        assert_eq!(pattern_json(&rec(Repeat::Never, None), false), None);
        let w = pattern_json(&rec(Repeat::Weekly, None), false).unwrap_or_default();
        assert_eq!(w["Pattern"]["DaysOfWeek"][0], "Wednesday");
        assert_eq!(w["Range"]["Type"], "NoEnd");
        assert_eq!(w["Range"]["StartDate"], "2026-12-02");
        assert_eq!(w["Range"]["RecurrenceTimeZone"], "Europe/Brussels");
        let m = pattern_json(&rec(Repeat::Monthly, None), false).unwrap_or_default();
        assert_eq!(m["Pattern"]["DayOfMonth"], 2);
        let y = pattern_json(&rec(Repeat::Yearly, None), false).unwrap_or_default();
        assert_eq!(y["Pattern"]["Month"], 12);
    }

    #[test]
    fn an_end_before_the_start_is_no_end() {
        let until = NaiveDate::from_ymd_opt(2027, 1, 31);
        let r = pattern_json(&rec(Repeat::Daily, until), false).unwrap_or_default();
        assert_eq!(r["Range"]["Type"], "EndDate");
        assert_eq!(r["Range"]["EndDate"], "2027-01-31");
        let early = NaiveDate::from_ymd_opt(2026, 1, 1);
        let r = pattern_json(&rec(Repeat::Daily, early), false).unwrap_or_default();
        assert_eq!(r["Range"]["Type"], "NoEnd");
    }

    #[test]
    fn labels_say_the_day() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap_or_default();
        assert_eq!(Repeat::Weekly.label(d), "Every week on Wednesday");
        assert_eq!(Repeat::Yearly.label(d), "Every year on 2 December");
    }
}
