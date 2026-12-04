// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing events: a new VCALENDAR, or a change of the fields the app edits in an
//! existing one. A change only touches those lines of the master event, so alarms,
//! attendees and fields of other programs stay. Times with a zone get the VTIMEZONE
//! they need (made by calcard from the zone data).

use chrono::{DateTime, NaiveDate, TimeZone as _, Utc};

use crate::text::{escape, fold_all, param, split_line, unfold};

/// What the app edits of an event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventDraft {
    pub uid: String,
    pub summary: String,
    pub location: String,
    pub description: String,
    /// unix utc; all day: midnight utc of the first day, end the midnight after the last
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    /// the zone to write local times in ("Europe/Brussels"), None: utc
    pub tz: Option<String>,
    /// a whole RRULE value, only for a new event ("FREQ=WEEKLY;UNTIL=...")
    pub rrule: Option<String>,
    /// email addresses of the people invited (the server may mail them)
    pub attendees: Vec<String>,
    pub organizer: Option<String>,
    pub transparent: bool,
}

fn stamp(now: i64) -> String {
    DateTime::from_timestamp(now, 0)
        .unwrap_or_default()
        .format("%Y%m%dT%H%M%SZ")
        .to_string()
}

fn date_of(unix: i64) -> NaiveDate {
    DateTime::from_timestamp(unix, 0).unwrap_or_default().date_naive()
}

/// "DTSTART;TZID=Europe/Brussels:20260302T090000", or utc, or a date.
fn time_line(name: &str, unix: i64, all_day: bool, tz: Option<&str>) -> String {
    if all_day {
        return format!("{name};VALUE=DATE:{}", date_of(unix).format("%Y%m%d"));
    }
    let utc = DateTime::from_timestamp(unix, 0).unwrap_or_default();
    match tz.and_then(|t| t.parse::<chrono_tz::Tz>().ok().map(|z| (t, z))) {
        Some((name_tz, zone)) => format!(
            "{name};TZID={name_tz}:{}",
            utc.with_timezone(&zone).format("%Y%m%dT%H%M%S")
        ),
        None => format!("{name}:{}", utc.format("%Y%m%dT%H%M%SZ")),
    }
}

/// An RRULE value as the app makes it: only the letters, digits and signs it has.
fn clean_rrule(r: &str) -> Option<&str> {
    let ok = !r.is_empty()
        && r.len() <= 500
        && r.chars().all(|c| c.is_ascii_alphanumeric() || ";=,-+:".contains(c));
    ok.then_some(r)
}

fn people_lines(d: &EventDraft, out: &mut Vec<String>) {
    if d.attendees.is_empty() {
        return;
    }
    if let Some(o) = &d.organizer {
        out.push(format!("ORGANIZER:mailto:{}", escape(o)));
    }
    for a in d.attendees.iter().take(500) {
        out.push(format!(
            "ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{}",
            escape(a)
        ));
    }
}

/// The text lines of the fields, the same for new and changed events.
fn field_lines(d: &EventDraft, tz: Option<&str>) -> Vec<String> {
    let mut l = vec![
        format!("SUMMARY:{}", escape(&d.summary)),
        time_line("DTSTART", d.start, d.all_day, tz),
        time_line("DTEND", d.end.max(d.start), d.all_day, tz),
    ];
    if !d.location.is_empty() {
        l.push(format!("LOCATION:{}", escape(&d.location)));
    }
    if !d.description.is_empty() {
        l.push(format!("DESCRIPTION:{}", escape(&d.description)));
    }
    if d.transparent {
        l.push("TRANSP:TRANSPARENT".into());
    }
    l
}

/// Add the VTIMEZONE blocks a TZID needs; the text as it was when none was missing.
fn with_zones(text: String) -> String {
    let Ok(mut cal) = calcard::icalendar::ICalendar::parse(&text) else {
        return text;
    };
    if cal.add_missing_timezones() > 0 {
        cal.to_string()
    } else {
        text
    }
}

/// A new event as a whole VCALENDAR object.
pub fn new_event(d: &EventDraft, now: i64) -> String {
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//Kopermail//Calendar//EN".to_owned(),
        "BEGIN:VEVENT".to_owned(),
        format!("UID:{}", escape(&d.uid)),
        format!("DTSTAMP:{}", stamp(now)),
        format!("CREATED:{}", stamp(now)),
        "SEQUENCE:0".to_owned(),
    ];
    lines.extend(field_lines(d, d.tz.as_deref()));
    if let Some(r) = d.rrule.as_deref().and_then(clean_rrule) {
        lines.push(format!("RRULE:{r}"));
    }
    people_lines(d, &mut lines);
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    with_zones(fold_all(&lines))
}

/// The lines of the master VEVENT (begin, end) in the unfolded list.
fn master_span(lines: &[String]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < lines.len() {
        if lines[i].eq_ignore_ascii_case("BEGIN:VEVENT") {
            let end = (i..lines.len()).find(|&j| lines[j].eq_ignore_ascii_case("END:VEVENT"))?;
            let mut depth = 0;
            let is_override = lines[i + 1..end].iter().any(|l| {
                // only own lines, not of a VALARM in it
                if l.to_ascii_uppercase().starts_with("BEGIN:") {
                    depth += 1;
                } else if l.to_ascii_uppercase().starts_with("END:") {
                    depth -= 1;
                }
                depth == 0 && split_line(l).is_some_and(|(n, _, _)| n == "RECURRENCE-ID")
            });
            if !is_override {
                return Some((i, end));
            }
            i = end;
        }
        i += 1;
    }
    None
}

/// TZID of the DTSTART of the master, to keep a series in its own zone.
fn start_tz(lines: &[String], (b, e): (usize, usize)) -> Option<String> {
    lines[b..e].iter().find_map(|l| {
        let (n, p, _) = split_line(l)?;
        (n == "DTSTART").then(|| param(p, "TZID").map(str::to_owned)).flatten()
    })
}

const EDITED: [&str; 9] = [
    "SUMMARY", "DTSTART", "DTEND", "DURATION", "LOCATION", "DESCRIPTION", "DTSTAMP", "SEQUENCE", "TRANSP",
];

/// Change the edited fields in an existing object. `shift`: for a series the form
/// edits one occurrence, so the start and end of the master move by that much instead
/// of being set (the series stays on its days). None when it has no event.
pub fn update_event(ics: &str, d: &EventDraft, master_start: Option<(i64, i64)>, now: i64) -> Option<String> {
    let lines = unfold(ics);
    let span @ (b, e) = master_span(&lines)?;
    let seq = lines[b..e]
        .iter()
        .find_map(|l| {
            let (n, _, v) = split_line(l)?;
            (n == "SEQUENCE").then(|| v.trim().parse::<u32>().ok()).flatten()
        })
        .unwrap_or(0);
    let tz = start_tz(&lines, span).or_else(|| d.tz.clone());
    let draft = match master_start {
        Some((s, en)) => EventDraft {
            start: s,
            end: en,
            ..d.clone()
        },
        None => d.clone(),
    };
    let mut depth = 0;
    let mut kept: Vec<String> = Vec::new();
    for l in &lines[b + 1..e] {
        let upper = l.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
        }
        let own = depth == 0;
        if upper.starts_with("END:") {
            depth -= 1;
        }
        let edited = own && split_line(l).is_some_and(|(n, _, _)| EDITED.contains(&n.as_str()));
        if !edited {
            kept.push(l.clone());
        }
    }
    let mut out: Vec<String> = lines[..=b].to_vec();
    out.push(format!("DTSTAMP:{}", stamp(now)));
    out.push(format!("SEQUENCE:{}", seq + 1));
    out.extend(field_lines(&draft, tz.as_deref()));
    out.extend(kept);
    out.extend(lines[e..].iter().cloned());
    Some(with_zones(fold_all(&out)))
}

/// Leave one occurrence of a series out (EXDATE in the zone of the series).
pub fn add_exdate(ics: &str, occurrence_start: i64, all_day: bool) -> Option<String> {
    let lines = unfold(ics);
    let span @ (b, _) = master_span(&lines)?;
    let tz = start_tz(&lines, span);
    let line = time_line("EXDATE", occurrence_start, all_day, tz.as_deref());
    let mut out = lines.clone();
    out.insert(b + 1, line);
    Some(fold_all(&out))
}

/// Start and end of the master itself (its DTSTART and DTEND), not of an occurrence:
/// the object without its other events and series rules has just that one.
pub fn master_times(ics: &str, local: chrono_tz::Tz) -> Option<(i64, i64)> {
    let lines = unfold(ics);
    let (b, e) = master_span(&lines)?;
    let mut other_event = false;
    let mut alone: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let upper = l.to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" && i != b {
            other_event = true;
        }
        let rule = (b..e).contains(&i)
            && split_line(l).is_some_and(|(n, _, _)| matches!(n.as_str(), "RRULE" | "RDATE" | "EXDATE" | "EXRULE"));
        if !other_event && !rule {
            alone.push(l.clone());
        }
        if upper == "END:VEVENT" && other_event && i != e {
            other_event = false;
        }
    }
    let occ = crate::ical::occurrences(&fold_all(&alone), i64::MIN / 4, i64::MAX / 4, local);
    occ.first().map(|o| (o.start, o.end))
}

/// utc midnight of a local date, for callers that build all day drafts
pub fn utc_midnight(d: NaiveDate) -> i64 {
    Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default()).timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical::{master, occurrences};

    fn at(s: &str) -> i64 {
        DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    fn draft() -> EventDraft {
        EventDraft {
            uid: "u-1@kopermail".into(),
            summary: "Lunch; with, Jan".into(),
            location: "Café".into(),
            description: "line one\nline two".into(),
            start: at("2026-07-01T10:00:00Z"),
            end: at("2026-07-01T11:30:00Z"),
            tz: Some("Europe/Brussels".into()),
            ..EventDraft::default()
        }
    }

    #[test]
    fn new_event_round_trips() {
        let ics = new_event(&draft(), 0);
        assert!(ics.contains("DTSTART;TZID=Europe/Brussels:20260701T120000"));
        assert!(ics.contains("BEGIN:VTIMEZONE"), "{ics}");
        let m = master(&ics).unwrap();
        assert_eq!(m.summary, "Lunch; with, Jan");
        assert_eq!(m.location, "Café");
        assert_eq!(m.description, "line one\nline two");
        let occ = occurrences(&ics, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!((occ[0].start, occ[0].end), (at("2026-07-01T10:00:00Z"), at("2026-07-01T11:30:00Z")));
    }

    #[test]
    fn a_new_series_repeats() {
        let d = EventDraft {
            rrule: Some("FREQ=DAILY;COUNT=3".into()),
            ..draft()
        };
        let ics = new_event(&d, 0);
        let occ = occurrences(&ics, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!(occ.len(), 3);
        let bad = EventDraft {
            rrule: Some("FREQ=DAILY\r\nX-EVIL:1".into()),
            ..draft()
        };
        assert!(!new_event(&bad, 0).contains("X-EVIL"));
    }

    #[test]
    fn update_keeps_alarms_and_other_fields() {
        let old = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:x\r\nSEQUENCE:4\r\nDTSTART:20260701T100000Z\r\nDURATION:PT1H\r\nSUMMARY:Old\r\nX-OTHER-APP:keep me\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Alarm text\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let d = EventDraft {
            uid: "x".into(),
            summary: "New".into(),
            start: at("2026-07-02T08:00:00Z"),
            end: at("2026-07-02T09:00:00Z"),
            ..EventDraft::default()
        };
        let new = update_event(old, &d, None, 0).unwrap();
        assert!(new.contains("SUMMARY:New") && !new.contains("SUMMARY:Old"));
        assert!(new.contains("X-OTHER-APP:keep me"));
        assert!(new.contains("DESCRIPTION:Alarm text"), "the alarm text stays");
        assert!(new.contains("SEQUENCE:5"));
        assert!(!new.contains("DURATION"));
        let occ = occurrences(&new, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!(occ[0].start, at("2026-07-02T08:00:00Z"));
    }

    #[test]
    fn a_series_keeps_its_zone_and_skips_an_exdate() {
        let d = EventDraft {
            rrule: Some("FREQ=WEEKLY;COUNT=4".into()),
            ..draft()
        };
        let ics = new_event(&d, 0);
        let second = at("2026-07-08T10:00:00Z");
        let cut = add_exdate(&ics, second, false).unwrap();
        let occ = occurrences(&cut, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!(occ.len(), 3);
        assert!(occ.iter().all(|o| o.start != second));
        assert_eq!(master_times(&cut, chrono_tz::UTC), Some((d.start, d.end)));
        // the form moved the master an hour later: still in Brussels time
        let moved = update_event(&cut, &d, Some((d.start + 3600, d.end + 3600)), 0).unwrap();
        assert!(moved.contains("DTSTART;TZID=Europe/Brussels:20260701T130000"), "{moved}");
        assert!(moved.contains("RRULE:FREQ=WEEKLY;COUNT=4"));
    }

    #[test]
    fn all_day_writes_dates() {
        let d = EventDraft {
            all_day: true,
            start: at("2026-12-24T00:00:00Z"),
            end: at("2026-12-26T00:00:00Z"),
            ..draft()
        };
        let ics = new_event(&d, 0);
        assert!(ics.contains("DTSTART;VALUE=DATE:20261224"));
        assert!(ics.contains("DTEND;VALUE=DATE:20261226"));
    }
}
