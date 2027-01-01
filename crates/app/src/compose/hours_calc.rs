// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The math of "send during most recipients' work hours": the work hours that graph
//! gives per person (days, start, end, a windows time zone), is now inside them for
//! most of them, and when is the next moment it is.

use lang::tr;
use chrono::{DateTime, Datelike as _, Duration, FixedOffset, TimeZone as _, Timelike as _, Utc};
use chrono_tz::Tz;
use serde_json::Value;

/// the bar looks this far ahead for a good moment
const LOOK_AHEAD_DAYS: i64 = 8;
/// the moments it tries, outlook suggests whole and half hours
const STEP_MIN: i64 = 15;

/// Where the hours are counted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Zone {
    Named(Tz),
    /// a custom zone of graph: minutes east of utc, no summer time
    Fixed(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WorkHours {
    /// monday first
    pub days: [bool; 7],
    /// minutes after midnight
    pub start: u32,
    pub end: u32,
    pub zone: Zone,
}

/// The windows names graph uses, to the iana zone. The usual ones, an unknown zone
/// leaves that person out.
fn windows_zone(name: &str) -> Option<Tz> {
    let iana = match name.trim() {
        "UTC" | "Coordinated Universal Time" | "Greenwich Standard Time" => "UTC",
        "GMT Standard Time" => "Europe/London",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Central European Standard Time" => "Europe/Warsaw",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "FLE Standard Time" => "Europe/Kiev",
        "GTB Standard Time" => "Europe/Bucharest",
        "Russian Standard Time" => "Europe/Moscow",
        "Turkey Standard Time" => "Europe/Istanbul",
        "Israel Standard Time" => "Asia/Jerusalem",
        "South Africa Standard Time" => "Africa/Johannesburg",
        "Arabian Standard Time" => "Asia/Dubai",
        "India Standard Time" => "Asia/Kolkata",
        "SE Asia Standard Time" => "Asia/Bangkok",
        "China Standard Time" => "Asia/Shanghai",
        "Singapore Standard Time" => "Asia/Singapore",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "Korea Standard Time" => "Asia/Seoul",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "E. Australia Standard Time" => "Australia/Brisbane",
        "W. Australia Standard Time" => "Australia/Perth",
        "New Zealand Standard Time" => "Pacific/Auckland",
        "Eastern Standard Time" => "America/New_York",
        "Central Standard Time" => "America/Chicago",
        "Mountain Standard Time" => "America/Denver",
        "US Mountain Standard Time" => "America/Phoenix",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Alaskan Standard Time" => "America/Anchorage",
        "Hawaiian Standard Time" => "Pacific/Honolulu",
        "Atlantic Standard Time" => "America/Halifax",
        "E. South America Standard Time" => "America/Sao_Paulo",
        "Argentina Standard Time" => "America/Buenos_Aires",
        "Central Standard Time (Mexico)" => "America/Mexico_City",
        "Canada Central Standard Time" => "America/Regina",
        // an iana name passes as it is
        other => other,
    };
    iana.parse().ok()
}

fn day_no(name: &str) -> Option<usize> {
    let d = match name.to_ascii_lowercase().as_str() {
        "monday" => 0,
        "tuesday" => 1,
        "wednesday" => 2,
        "thursday" => 3,
        "friday" => 4,
        "saturday" => 5,
        "sunday" => 6,
        _ => return None,
    };
    Some(d)
}

/// "08:00:00.0000000" to minutes.
fn minutes(t: &str) -> Option<u32> {
    let mut it = t.split(':');
    let h: u32 = it.next()?.trim().parse().ok()?;
    let m: u32 = it.next()?.trim().get(..2)?.parse().ok()?;
    (h <= 24 && m < 60).then_some(h * 60 + m)
}

/// The workingHours object of one schedule.
pub(crate) fn parse_hours(v: &Value) -> Option<WorkHours> {
    let mut days = [false; 7];
    for d in v.get("daysOfWeek")?.as_array()? {
        if let Some(i) = d.as_str().and_then(day_no) {
            days[i] = true;
        }
    }
    let start = minutes(v.get("startTime")?.as_str()?)?;
    let end = minutes(v.get("endTime")?.as_str()?)?;
    let tz = v.get("timeZone")?;
    let zone = match tz.get("name").and_then(Value::as_str).and_then(windows_zone) {
        Some(z) => Zone::Named(z),
        // custom zone: bias is minutes west of utc, like windows
        None => {
            let bias = tz.get("bias").and_then(Value::as_i64)?;
            Zone::Fixed(i32::try_from(-bias).ok()?)
        }
    };
    (end > start && days.iter().any(|d| *d)).then_some(WorkHours {
        days,
        start,
        end,
        zone,
    })
}

/// The answer of getSchedule: per address its work hours, the ones we can read.
pub(crate) fn parse_schedules(v: &Value) -> Vec<(String, WorkHours)> {
    v.get("value")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(|s| {
                    let id = s.get("scheduleId")?.as_str()?.to_ascii_lowercase();
                    Some((id, parse_hours(s.get("workingHours")?)?))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Weekday (monday 0) and minutes of the day of `at` in that zone.
fn local(zone: Zone, at: DateTime<Utc>) -> Option<(usize, u32)> {
    let (wd, h, m) = match zone {
        Zone::Named(tz) => {
            let l = at.with_timezone(&tz);
            (l.weekday(), l.hour(), l.minute())
        }
        Zone::Fixed(min) => {
            let off = FixedOffset::east_opt(min.checked_mul(60)?)?;
            let l = at.with_timezone(&off);
            (l.weekday(), l.hour(), l.minute())
        }
    };
    Some((wd.num_days_from_monday() as usize, h * 60 + m))
}

pub(crate) fn inside(w: &WorkHours, at: DateTime<Utc>) -> bool {
    local(w.zone, at).is_some_and(|(d, m)| {
        w.days.get(d).copied().unwrap_or(false) && m >= w.start && m < w.end
    })
}

/// More than half of them are at work then.
pub(crate) fn most_inside(list: &[WorkHours], at: DateTime<Utc>) -> bool {
    let n = list.iter().filter(|w| inside(w, at)).count();
    n * 2 > list.len()
}

/// None when now is fine (most are at work, or nobody is known). Else the first whole
/// quarter from now on when most are at work, within a week.
pub(crate) fn suggest(list: &[WorkHours], now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if list.is_empty() || most_inside(list, now) {
        return None;
    }
    let ts = now.timestamp();
    let step = STEP_MIN * 60;
    let first = (ts / step + 1) * step;
    let steps = LOOK_AHEAD_DAYS * 24 * 60 / STEP_MIN;
    (0..steps)
        .filter_map(|k| Utc.timestamp_opt(first + k * step, 0).single())
        .find(|t| most_inside(list, *t))
}

/// "Thu 3 Dec at 08:00" in the local time of this computer, the same way the rest of the app shows dates
pub(crate) fn label(at: DateTime<Utc>) -> String {
    let l = at.with_timezone(&chrono::Local);
    tr!("{day} at {time}", day = l.format_localized(lang::date("%a %-d %b"), lang::locale()), time = l.format("%H:%M"))
}

/// How long a known answer counts.
pub(crate) fn cache_for() -> Duration {
    Duration::hours(24)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn week(zone: Zone) -> WorkHours {
        WorkHours {
            days: [true, true, true, true, true, false, false],
            start: 8 * 60,
            end: 17 * 60,
            zone,
        }
    }

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).single().expect("valid date")
    }

    #[test]
    fn reads_graph_hours() {
        let v = json!({"value": [
            {"scheduleId": "Ann@X.com", "workingHours": {
                "daysOfWeek": ["monday","tuesday","wednesday","thursday","friday"],
                "startTime": "08:00:00.0000000", "endTime": "17:00:00.0000000",
                "timeZone": {"name": "W. Europe Standard Time"}}},
            {"scheduleId": "b@x.com", "workingHours": {
                "daysOfWeek": ["monday"], "startTime": "09:30:00.0000000",
                "endTime": "18:00:00.0000000",
                "timeZone": {"name": "Customized Time Zone", "bias": 480}}},
            {"scheduleId": "c@x.com", "error": {"message": "no access"}}
        ]});
        let l = parse_schedules(&v);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].0, "ann@x.com");
        assert_eq!(l[0].1.zone, Zone::Named(chrono_tz::Europe::Berlin));
        assert_eq!(l[1].1.start, 9 * 60 + 30);
        assert_eq!(l[1].1.zone, Zone::Fixed(-480));
    }

    #[test]
    fn inside_in_its_own_zone() {
        let w = week(Zone::Named(chrono_tz::Europe::Brussels));
        // thursday 3 dec 2026, 07:30 utc is 08:30 in brussels
        assert!(inside(&w, utc(2026, 12, 3, 7, 30)));
        assert!(!inside(&w, utc(2026, 12, 3, 6, 30)));
        // saturday
        assert!(!inside(&w, utc(2026, 12, 5, 10, 0)));
    }

    #[test]
    fn weekend_goes_to_monday_morning() {
        let l = vec![week(Zone::Named(chrono_tz::Europe::Brussels)); 3];
        // friday 4 dec 2026 20:00 utc
        let s = suggest(&l, utc(2026, 12, 4, 20, 0)).expect("a moment");
        // monday 7 dec 08:00 in brussels is 07:00 utc
        assert_eq!(s, utc(2026, 12, 7, 7, 0));
        // during work hours there is no bar
        assert_eq!(suggest(&l, utc(2026, 12, 7, 10, 0)), None);
        assert_eq!(suggest(&[], utc(2026, 12, 7, 10, 0)), None);
    }

    #[test]
    fn mixed_zones_need_most_of_them() {
        let l = vec![
            week(Zone::Named(chrono_tz::Europe::Brussels)),
            week(Zone::Named(chrono_tz::Europe::Brussels)),
            week(Zone::Named(chrono_tz::America::New_York)),
        ];
        // tuesday 1 dec 2026 16:30 utc: brussels 17:30 (out), new york 11:30 (in)
        let now = utc(2026, 12, 1, 16, 30);
        assert!(!most_inside(&l, now));
        // the two in brussels start again wednesday 08:00 = 07:00 utc
        assert_eq!(suggest(&l, now), Some(utc(2026, 12, 2, 7, 0)));
        // two of three in new york: 14:00 utc is 09:00 there
        let l2 = vec![
            week(Zone::Named(chrono_tz::America::New_York)),
            week(Zone::Named(chrono_tz::America::New_York)),
            week(Zone::Fixed(60)),
        ];
        assert!(most_inside(&l2, utc(2026, 12, 1, 14, 0)));
        // a tie is not most
        let l3 = vec![week(Zone::Fixed(0)), week(Zone::Fixed(-300))];
        assert!(!most_inside(&l3, utc(2026, 12, 1, 9, 0)));
    }
}
