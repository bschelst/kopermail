// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading events from icalendar text. The parsing, time zones (VTIMEZONE and TZID)
//! and the series (RRULE, RDATE, EXDATE, RECURRENCE-ID) come from the calcard crate;
//! here we turn that into simple occurrences in unix seconds.

use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarParameterName,
    ICalendarProperty, ICalendarStatus, ICalendarTransparency,
};
use chrono::NaiveDate;

/// a daily series of years is still in, an endless one stops here
const MAX_EXPAND: usize = 20_000;
const MAX_TEXT: usize = 10_000;
const MAX_PEOPLE: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Person {
    pub name: String,
    pub email: String,
    /// ACCEPTED, DECLINED, TENTATIVE, NEEDS-ACTION (as the server wrote it)
    pub partstat: String,
    /// REQ-PARTICIPANT, OPT-PARTICIPANT, NON-PARTICIPANT, CHAIR
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventInfo {
    pub uid: String,
    pub summary: String,
    pub location: String,
    pub description: String,
    pub all_day: bool,
    /// part of a series (the master or a changed one of it)
    pub recurring: bool,
    pub cancelled: bool,
    /// TRANSP:TRANSPARENT, shows as free
    pub transparent: bool,
    pub tentative: bool,
    pub organizer: Option<Person>,
    pub attendees: Vec<Person>,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Occurrence {
    /// unix seconds; an all day one has midnight utc of its first day (and the end the
    /// midnight utc after the last day), like the rest of the app
    pub start: i64,
    pub end: i64,
    pub info: EventInfo,
    /// a changed one of a series (has a RECURRENCE-ID)
    pub is_override: bool,
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| *c == '\n' || !c.is_control()).take(MAX_TEXT).collect()
}

fn text(c: &ICalendarComponent, p: ICalendarProperty) -> String {
    c.property(&p)
        .and_then(|e| e.values.first())
        .and_then(|v| v.as_text())
        .map(clip)
        .unwrap_or_default()
}

fn person(e: &calcard::icalendar::ICalendarEntry) -> Person {
    let param = |n: ICalendarParameterName| {
        e.parameter(&n)
            .and_then(|v| v.as_text())
            .map(clip)
            .unwrap_or_default()
    };
    Person {
        name: param(ICalendarParameterName::Cn),
        email: e.calendar_address().map(clip).unwrap_or_default(),
        partstat: param(ICalendarParameterName::Partstat).to_ascii_uppercase(),
        role: param(ICalendarParameterName::Role).to_ascii_uppercase(),
    }
}

fn is_all_day(c: &ICalendarComponent) -> bool {
    c.property(&ICalendarProperty::Dtstart)
        .and_then(|e| e.values.first())
        .and_then(|v| v.as_partial_date_time())
        .is_some_and(|d| d.hour.is_none())
}

fn info(c: &ICalendarComponent) -> EventInfo {
    let categories = c
        .properties(&ICalendarProperty::Categories)
        .flat_map(|e| e.values.iter().filter_map(|v| v.as_text()))
        .flat_map(|t| t.split(','))
        .map(|t| clip(t.trim()))
        .filter(|t| !t.is_empty())
        .take(50)
        .collect();
    EventInfo {
        uid: c.uid().map(clip).unwrap_or_default(),
        summary: text(c, ICalendarProperty::Summary),
        location: text(c, ICalendarProperty::Location),
        description: text(c, ICalendarProperty::Description),
        all_day: is_all_day(c),
        recurring: c.is_recurrent_or_override(),
        cancelled: matches!(c.status(), Some(ICalendarStatus::Cancelled)),
        tentative: matches!(c.status(), Some(ICalendarStatus::Tentative)),
        transparent: matches!(c.transparency(), Some(ICalendarTransparency::Transparent)),
        organizer: c.property(&ICalendarProperty::Organizer).map(person),
        attendees: c
            .properties(&ICalendarProperty::Attendee)
            .take(MAX_PEOPLE)
            .map(person)
            .collect(),
        categories,
    }
}

fn utc_midnight(d: NaiveDate) -> i64 {
    d.and_hms_opt(0, 0, 0).map_or(0, |t| t.and_utc().timestamp())
}

pub fn parse(ics: &str) -> Option<ICalendar> {
    if ics.len() > crate::MAX_ITEM {
        return None;
    }
    ICalendar::parse(ics).ok()
}

/// The occurrences of all events in the object that touch [from, to). Times without a
/// zone (floating, all day) are taken in `local`.
pub fn occurrences(ics: &str, from: i64, to: i64, local: chrono_tz::Tz) -> Vec<Occurrence> {
    let Some(cal) = parse(ics) else { return Vec::new() };
    let expanded = cal.expand_dates(local, MAX_EXPAND);
    let mut out = Vec::new();
    for ev in expanded.events {
        let Some(comp) = cal.components.get(ev.comp_id as usize) else { continue };
        if comp.component_type != ICalendarComponentType::VEvent {
            continue;
        }
        let Some(span) = ev.try_into_date_time() else { continue };
        let all_day = is_all_day(comp);
        let (start, end) = if all_day {
            let s = utc_midnight(span.start.date_naive());
            let e = utc_midnight(span.end.date_naive()).max(s + 86_400);
            (s, e)
        } else {
            let s = span.start.timestamp();
            (s, span.end.timestamp().max(s))
        };
        // an all day one is local midnight to midnight, take a day of slack for the zone
        let slack = if all_day { 86_400 } else { 0 };
        if end + slack <= from || start - slack >= to {
            continue;
        }
        out.push(Occurrence {
            start,
            end,
            info: info(comp),
            is_override: comp.is_recurrence_override(),
        });
    }
    out.sort_by_key(|o| o.start);
    out
}

/// The master event of an object (the one without RECURRENCE-ID), for the form.
pub fn master(ics: &str) -> Option<EventInfo> {
    let cal = parse(ics)?;
    cal.components
        .iter()
        .find(|c| c.component_type == ICalendarComponentType::VEvent && !c.is_recurrence_override())
        .map(info)
}

/// The description of the occurrence that starts at `start`: one of a series can have its own.
pub fn description_at(ics: &str, start: i64, local: chrono_tz::Tz) -> Option<String> {
    occurrences(ics, start, start.saturating_add(1), local)
        .into_iter()
        .find(|o| o.start == start)
        .map(|o| o.info.description)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEEKLY: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t//t//EN\r\n\
BEGIN:VTIMEZONE\r\nTZID:Europe/Brussels\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nUID:weekly-1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART;TZID=Europe/Brussels:20260302T090000\r\nDTEND;TZID=Europe/Brussels:20260302T100000\r\nRRULE:FREQ=WEEKLY;COUNT=6\r\nEXDATE;TZID=Europe/Brussels:20260309T090000\r\nSUMMARY:Stand-up\\, team\r\nLOCATION:Room 1\r\nORGANIZER;CN=Jan:mailto:jan@example.org\r\nATTENDEE;CN=An;PARTSTAT=ACCEPTED:mailto:an@example.org\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:weekly-1\r\nDTSTAMP:20260101T000000Z\r\nRECURRENCE-ID;TZID=Europe/Brussels:20260316T090000\r\nDTSTART;TZID=Europe/Brussels:20260316T140000\r\nDTEND;TZID=Europe/Brussels:20260316T150000\r\nSUMMARY:Stand-up (moved)\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn at(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp()
    }

    #[test]
    fn a_series_with_exdate_override_and_summer_time() {
        let occ = occurrences(WEEKLY, at("2026-03-01T00:00:00Z"), at("2026-05-01T00:00:00Z"), chrono_tz::UTC);
        let starts: Vec<i64> = occ.iter().map(|o| o.start).collect();
        // 2 mar 9:00 CET = 8:00Z, 9 mar is out (EXDATE), 16 mar moved to 14:00 = 13:00Z,
        // 23 mar 8:00Z, 30 mar after the switch to summer time 9:00 CEST = 7:00Z
        assert_eq!(starts[0], at("2026-03-02T08:00:00Z"));
        assert!(!starts.contains(&at("2026-03-09T08:00:00Z")));
        assert!(starts.contains(&at("2026-03-16T13:00:00Z")));
        assert!(starts.contains(&at("2026-03-30T07:00:00Z")));
        assert_eq!(occ.len(), 5, "{starts:?}");
        let moved = occ.iter().find(|o| o.is_override).unwrap();
        assert_eq!(moved.info.summary, "Stand-up (moved)");
        let first = &occ[0];
        assert_eq!(first.info.summary, "Stand-up, team");
        assert_eq!(first.end - first.start, 3600);
        assert!(first.info.recurring);
        assert_eq!(first.info.organizer.as_ref().unwrap().email, "jan@example.org");
        assert_eq!(first.info.attendees[0].partstat, "ACCEPTED");
        assert_eq!(first.info.attendees[0].name, "An");
    }

    #[test]
    fn one_of_a_series_has_its_own_description() {
        let ics = WEEKLY
            .replace("SUMMARY:Stand-up\\, team", "DESCRIPTION:A\r\nSUMMARY:x")
            .replace("SUMMARY:Stand-up (moved)", "DESCRIPTION:B\r\nSUMMARY:y");
        let get = |t: &str| description_at(&ics, at(t), chrono_tz::UTC);
        assert_eq!(get("2026-03-02T08:00:00Z").as_deref(), Some("A"));
        assert_eq!(get("2026-03-16T13:00:00Z").as_deref(), Some("B"));
        assert_eq!(get("2026-03-17T13:00:00Z"), None);
    }

    #[test]
    fn the_range_cuts() {
        let occ = occurrences(WEEKLY, at("2026-03-20T00:00:00Z"), at("2026-03-25T00:00:00Z"), chrono_tz::UTC);
        assert_eq!(occ.len(), 1);
    }

    #[test]
    fn all_day_is_midnight_utc() {
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:d\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261226\r\nSUMMARY:Holiday\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let occ = occurrences(ics, at("2026-12-01T00:00:00Z"), at("2027-01-01T00:00:00Z"), chrono_tz::Europe::Brussels);
        assert_eq!(occ.len(), 1);
        assert!(occ[0].info.all_day && occ[0].info.transparent);
        assert_eq!(occ[0].start, at("2026-12-24T00:00:00Z"));
        assert_eq!(occ[0].end, at("2026-12-26T00:00:00Z"));
    }

    #[test]
    fn junk_gives_nothing() {
        assert!(occurrences("garbage", 0, i64::MAX, chrono_tz::UTC).is_empty());
        assert!(master("BEGIN:VCARD\r\nEND:VCARD").is_none());
        let utc = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART:20260101T100000Z\r\nDURATION:PT30M\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let occ = occurrences(utc, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!(occ[0].end - occ[0].start, 1800);
        assert!(occ[0].info.cancelled);
    }
}
