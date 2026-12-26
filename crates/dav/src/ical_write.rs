// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Writing events: a new VCALENDAR, or a change of the fields the app edits in an
//! existing one. A change only touches those lines of the master event, so alarms,
//! attendees and fields of other programs stay. Times with a zone get the VTIMEZONE
//! they need (made by calcard from the zone data).

use chrono::{DateTime, Datelike as _, Duration, NaiveDate, NaiveDateTime, TimeZone as _, Utc};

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
    /// on a change: `attendees` is the whole list, who is not in it goes off. False
    /// leaves the people of the event alone (a drag to an other time)
    pub set_people: bool,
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
    out.extend(d.attendees.iter().take(MAX_PEOPLE).map(|a| invite_line(a)));
}

const MAX_PEOPLE: usize = 500;

fn invite_line(address: &str) -> String {
    format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{}", escape(address))
}

/// The address of a ATTENDEE or ORGANIZER value, None when it is no mail address.
fn mailto(value: &str) -> Option<&str> {
    let v = value.trim();
    v.get(..7).filter(|p| p.eq_ignore_ascii_case("mailto:"))?;
    Some(v[7..].trim())
}

/// The people of `kept` (the own lines of the event) become the ones of the draft. Who
/// stays keeps the line as it is, with the answer and optional or not.
fn change_people(d: &EventDraft, kept: Vec<String>) -> Vec<String> {
    let wanted = |a: &str| d.attendees.iter().any(|w| w.eq_ignore_ascii_case(a));
    let mut there: Vec<String> = Vec::new();
    let mut organizer = false;
    let mut depth = 0;
    let mut out: Vec<String> = Vec::new();
    for l in kept {
        let upper = l.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
        }
        let own = depth == 0;
        if upper.starts_with("END:") {
            depth -= 1;
        }
        if own && let Some((name, _, value)) = split_line(&l) {
            if name == "ORGANIZER" {
                organizer = true;
                // nobody invited any more: it is a plain event again
                if d.attendees.is_empty() {
                    continue;
                }
            }
            if name == "ATTENDEE"
                && let Some(a) = mailto(value)
            {
                if !wanted(a) {
                    continue;
                }
                there.push(a.to_ascii_lowercase());
            }
        }
        out.push(l);
    }
    // in front: after the alarms is not a place for a line of the event
    let mut lines: Vec<String> = Vec::new();
    if !organizer && !d.attendees.is_empty() {
        lines.extend(d.organizer.as_ref().map(|o| format!("ORGANIZER:mailto:{}", escape(o))));
    }
    lines.extend(
        d.attendees
            .iter()
            .take(MAX_PEOPLE)
            .filter(|a| !there.contains(&a.to_ascii_lowercase()))
            .map(|a| invite_line(a)),
    );
    lines.extend(out);
    lines
}

const DATE: &str = "%Y%m%d";
const DATE_TIME: &str = "%Y%m%dT%H%M%S";

/// The clock time in a value, a date is its midnight.
fn naive_of(value: &str) -> Option<NaiveDateTime> {
    let v = value.trim().trim_end_matches(['Z', 'z']);
    NaiveDateTime::parse_from_str(v, DATE_TIME)
        .ok()
        .or_else(|| NaiveDate::parse_from_str(v, DATE).ok()?.and_hms_opt(0, 0, 0))
}

/// `unix` moved by `wall` seconds on the clock of `tz`: 9:00 stays 9:00 over a change
/// to summer time.
pub fn add_wall<Z: chrono::TimeZone>(unix: i64, wall: i64, tz: &Z) -> i64 {
    let Some(t) = DateTime::from_timestamp(unix, 0) else { return unix };
    let clock = t.with_timezone(tz).naive_local() + Duration::seconds(wall);
    tz.from_local_datetime(&clock)
        .earliest()
        // a time in the gap does not exist, then by seconds
        .map_or(unix + wall, |d| d.timestamp())
}

/// The seconds between two moments on the clock of `tz`.
pub fn wall_between<Z: chrono::TimeZone>(from: i64, to: i64, tz: &Z) -> i64 {
    let clock = |u: i64| DateTime::from_timestamp(u, 0).map(|t| t.with_timezone(tz).naive_local());
    match (clock(from), clock(to)) {
        (Some(a), Some(b)) => (b - a).num_seconds(),
        _ => to - from,
    }
}

/// One value (or a list with commas) of a time line, moved on the clock. A utc value in
/// a series with a zone goes by the clock of that zone.
fn shift_values(value: &str, wall: i64, zone: Option<chrono_tz::Tz>) -> Option<String> {
    let by = Duration::seconds(wall);
    let mut out = Vec::new();
    for v in value.split(',').map(str::trim) {
        let t = naive_of(v)?;
        out.push(if !v.contains(['T', 't']) {
            (t + by).format(DATE).to_string()
        } else if v.ends_with(['Z', 'z']) {
            let unix = t.and_utc().timestamp();
            stamp(zone.map_or(unix + wall, |z| add_wall(unix, wall, &z)))
        } else {
            (t + by).format(DATE_TIME).to_string()
        });
    }
    Some(out.join(","))
}

/// The series moved: its deleted days (EXDATE), extra days and the events that were
/// changed on their own go along, else a deleted day comes back.
fn shift_line(line: &str, names: &[&str], wall: i64, zone: Option<chrono_tz::Tz>) -> String {
    let moved = split_line(line)
        .filter(|(n, _, _)| names.contains(&n.as_str()))
        .and_then(|(_, _, v)| Some(format!("{}{}", &line[..line.len() - v.len()], shift_values(v, wall, zone)?)));
    moved.unwrap_or_else(|| line.to_owned())
}

/// The rule of a series that starts on an other moment: its end goes along, and the days
/// it names when the start is on an other day. Else a weekly tuesday that is dragged to
/// wednesday still came on tuesdays, and the last one was cut off.
fn shift_rule(line: &str, from: NaiveDateTime, to: NaiveDateTime, zone: Option<chrono_tz::Tz>) -> String {
    let Some((name, _, value)) = split_line(line) else { return line.to_owned() };
    if name != "RRULE" && name != "EXRULE" {
        return line.to_owned();
    }
    let head = &line[..line.len() - value.len()];
    let parts: Vec<(String, &str)> = value
        .split(';')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim()))
        .collect();
    let get = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
    let days = (to.date() - from.date()).num_days();
    let weekly = get("FREQ").is_some_and(|f| f.eq_ignore_ascii_case("WEEKLY"));
    let by_date = get("FREQ").is_some_and(|f| f.eq_ignore_ascii_case("MONTHLY") || f.eq_ignore_ascii_case("YEARLY"));
    let mut out: Vec<String> = parts
        .iter()
        .map(|(k, v)| {
            let new = match k.as_str() {
                "UNTIL" => shift_values(v, (to - from).num_seconds(), zone),
                "BYDAY" | "WKST" if weekly && days != 0 => turn_days(v, days),
                "BYDAY" if by_date && days != 0 => nth_day(v, from.date(), to.date()),
                "BYMONTHDAY" if by_date && *v == from.day().to_string() => Some(to.day().to_string()),
                "BYMONTH" if by_date && *v == from.month().to_string() => Some(to.month().to_string()),
                _ => None,
            };
            format!("{k}={}", new.unwrap_or_else(|| (*v).to_owned()))
        })
        .collect();
    // every 2 weeks counts weeks from monday: that day turns too, else a pair of days that
    // goes over the weekend is split over two weeks
    if weekly && days % 7 != 0 && get("BYDAY").is_some() && get("INTERVAL").is_some_and(|i| i != "1") && get("WKST").is_none() {
        out.extend(turn_days("MO", days).map(|d| format!("WKST={d}")));
    }
    format!("{head}{}", out.join(";"))
}

/// The "every workday" rule. Turned a day later it was tuesday till saturday.
fn is_workdays(line: &str) -> bool {
    let Some((_, _, value)) = split_line(line).filter(|(n, _, _)| n == "RRULE") else { return false };
    let days = value.split(';').find_map(|p| p.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("BYDAY")));
    let Some((_, days)) = days else { return false };
    let days: Vec<String> = days.split(',').map(|d| d.trim().to_ascii_uppercase()).collect();
    days.len() == 5 && WEEK[..5].iter().all(|w| days.iter().any(|d| d == w))
}

const WEEK: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// "TU,TH" a number of days later.
fn turn_days(value: &str, days: i64) -> Option<String> {
    let turned: Option<Vec<&str>> = value
        .split(',')
        .map(|d| {
            let i = WEEK.iter().position(|w| w.eq_ignore_ascii_case(d.trim()))?;
            let to = (i64::try_from(i).ok()? + days).rem_euclid(7);
            WEEK.get(usize::try_from(to).ok()?).copied()
        })
        .collect();
    Some(turned?.join(","))
}

/// "2TU" (the second tuesday) or "-1FR" (the last friday) for the new start. Only when the
/// rule named the old start like that, a rule with more days stays as it is.
fn nth_day(value: &str, from: NaiveDate, to: NaiveDate) -> Option<String> {
    let weekday = |d: NaiveDate| WEEK[d.weekday().num_days_from_monday() as usize];
    let nth = |d: NaiveDate| (d.day() - 1) / 7 + 1;
    let last = |d: NaiveDate| (d + Duration::days(7)).month() != d.month();
    if value.eq_ignore_ascii_case(&format!("-1{}", weekday(from))) && last(from) {
        return Some(if last(to) { format!("-1{}", weekday(to)) } else { format!("{}{}", nth(to), weekday(to)) });
    }
    if value.trim_start_matches('+').eq_ignore_ascii_case(&format!("{}{}", nth(from), weekday(from))) {
        // a fifth one is not there every month, the last is what is meant
        return Some(if nth(to) == 5 { format!("-1{}", weekday(to)) } else { format!("{}{}", nth(to), weekday(to)) });
    }
    None
}

/// The DTSTART of the series before and after on its own clock, None when they can not be
/// compared (it became an all day event or the other way around).
fn series_starts(old: &[String], new: &[String]) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let start = |lines: &[String]| {
        lines.iter().find_map(|l| {
            let (n, p, v) = split_line(l)?;
            (n == "DTSTART").then(|| (naive_of(v), v.contains(['T', 't']), param(p, "TZID").map(str::to_owned)))
        })
    };
    match (start(old), start(new)) {
        (Some((Some(a), at, az)), Some((Some(b), bt, bz))) if at == bt && az == bz => Some((a, b)),
        _ => None,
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
    let fields = field_lines(&draft, tz.as_deref());
    // only a series has other days that hang on its start
    let starts = master_start.and_then(|_| series_starts(&lines[b..e], &fields)).map(|(from, to)| {
        // every workday stays every workday, only the hour moves
        let same_days = kept.iter().any(|l| is_workdays(l));
        (from, if same_days { from.date().and_time(to.time()) } else { to })
    });
    let wall = starts.map_or(0, |(a, b)| (b - a).num_seconds());
    let zone = tz.as_deref().and_then(|t| t.parse::<chrono_tz::Tz>().ok());
    if d.set_people {
        kept = change_people(d, kept);
    }
    if wall != 0 {
        kept = kept.iter().map(|l| shift_line(l, &["EXDATE", "RDATE"], wall, zone)).collect();
        if let Some((from, to)) = starts {
            kept = kept.iter().map(|l| shift_rule(l, from, to, zone)).collect();
        }
    }
    let others = |part: &[String]| -> Vec<String> {
        let mut event = false;
        part.iter()
            .map(|l| {
                match l.to_ascii_uppercase().as_str() {
                    "BEGIN:VEVENT" => event = true,
                    "END:VEVENT" => event = false,
                    _ => {}
                }
                if event && wall != 0 {
                    shift_line(l, &["RECURRENCE-ID", "DTSTART", "DTEND"], wall, zone)
                } else {
                    l.clone()
                }
            })
            .collect()
    };
    let mut out: Vec<String> = others(&lines[..b]);
    out.push(lines[b].clone());
    out.push(format!("DTSTAMP:{}", stamp(now)));
    out.push(format!("SEQUENCE:{}", seq + 1));
    out.extend(fields);
    out.extend(kept);
    out.extend(others(&lines[e..]));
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
    fn changed_people_are_written_and_answers_stay() {
        let old = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:x\r\nDTSTART:20260701T100000Z\r\nDTEND:20260701T110000Z\r\nSUMMARY:Old\r\nORGANIZER:mailto:me@x.org\r\nATTENDEE;ROLE=OPT-PARTICIPANT;PARTSTAT=ACCEPTED:mailto:Ann@x.org\r\nATTENDEE;PARTSTAT=DECLINED:mailto:bob@x.org\r\nBEGIN:VALARM\r\nACTION:EMAIL\r\nATTENDEE:mailto:alarm@x.org\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let d = EventDraft {
            attendees: vec!["ann@x.org".into(), "new@x.org".into()],
            organizer: Some("me@x.org".into()),
            set_people: true,
            ..draft()
        };
        let new = unfold(&update_event(old, &d, None, 0).unwrap()).join("\n");
        assert!(new.contains("ATTENDEE;ROLE=OPT-PARTICIPANT;PARTSTAT=ACCEPTED:mailto:Ann@x.org"), "{new}");
        assert!(new.contains("mailto:new@x.org") && !new.contains("bob@x.org"));
        assert!(new.contains("alarm@x.org"), "the people of the alarm stay");
        assert_eq!(new.matches("ORGANIZER").count(), 1);
        // a drag says nothing about people
        let moved = update_event(old, &draft(), None, 0).unwrap();
        assert!(moved.contains("bob@x.org") && moved.contains("Ann@x.org"));
        // all gone: no meeting any more
        let none = EventDraft { set_people: true, ..draft() };
        let none = update_event(old, &none, None, 0).unwrap();
        assert!(!none.contains("bob@x.org") && !none.contains("ORGANIZER"));
    }

    #[test]
    fn a_moved_series_keeps_its_deleted_days() {
        let d = EventDraft { rrule: Some("FREQ=WEEKLY;COUNT=4".into()), ..draft() };
        let cut = add_exdate(&new_event(&d, 0), at("2026-07-08T10:00:00Z"), false).unwrap();
        let by = 24 * 3600 + 3600;
        let moved = update_event(&cut, &d, Some((d.start + by, d.end + by)), 0).unwrap();
        let occ = occurrences(&moved, 0, i64::MAX / 2, chrono_tz::UTC);
        assert_eq!(occ.len(), 3, "{moved}");
        assert!(occ.iter().all(|o| o.start != at("2026-07-09T11:00:00Z")));
        // also when an other program wrote the deleted day in utc
        let utc = cut.replace("EXDATE;TZID=Europe/Brussels:20260708T120000", "EXDATE:20260708T100000Z");
        assert_ne!(utc, cut);
        let moved = update_event(&utc, &d, Some((d.start + by, d.end + by)), 0).unwrap();
        assert_eq!(occurrences(&moved, 0, i64::MAX / 2, chrono_tz::UTC).len(), 3, "{moved}");
    }

    #[test]
    fn a_moved_series_moves_its_rule() {
        let brussels = Some(chrono_tz::Europe::Brussels);
        let day = |d: u32, h: u32| NaiveDate::from_ymd_opt(2026, 7, d).unwrap().and_hms_opt(h, 0, 0).unwrap();
        let go = |rule: &str, from, to| shift_rule(&format!("RRULE:{rule}"), from, to, brussels);
        // 1 july 2026 is a wednesday
        assert_eq!(go("FREQ=WEEKLY;BYDAY=WE,SU", day(1, 12), day(2, 12)), "RRULE:FREQ=WEEKLY;BYDAY=TH,MO");
        assert_eq!(
            go("FREQ=WEEKLY;INTERVAL=2;BYDAY=WE,SU", day(1, 12), day(2, 12)),
            "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TH,MO;WKST=TU"
        );
        // only the hour: the days stay, the end goes along (it is in utc)
        assert_eq!(
            go("FREQ=WEEKLY;UNTIL=20260722T100000Z;BYDAY=WE", day(1, 12), day(1, 15)),
            "RRULE:FREQ=WEEKLY;UNTIL=20260722T130000Z;BYDAY=WE"
        );
        assert_eq!(go("FREQ=MONTHLY;BYDAY=1WE", day(1, 12), day(9, 12)), "RRULE:FREQ=MONTHLY;BYDAY=2TH");
        assert_eq!(go("FREQ=MONTHLY;BYDAY=-1FR", day(31, 12), day(30, 12)), "RRULE:FREQ=MONTHLY;BYDAY=-1TH");
        assert_eq!(go("FREQ=MONTHLY;BYMONTHDAY=1", day(1, 12), day(3, 12)), "RRULE:FREQ=MONTHLY;BYMONTHDAY=3");
        // more days then the start, nobody can say what it has to be
        assert_eq!(go("FREQ=MONTHLY;BYMONTHDAY=1,15", day(1, 12), day(3, 12)), "RRULE:FREQ=MONTHLY;BYMONTHDAY=1,15");
    }

    #[test]
    fn workdays_stay_workdays() {
        let rule = "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20260710T235959Z";
        let d = EventDraft { rrule: Some(rule.into()), ..draft() };
        let ics = add_exdate(&new_event(&d, 0), at("2026-07-06T10:00:00Z"), false).unwrap();
        let by = 24 * 3600 + 3600;
        let moved = update_event(&ics, &d, Some((d.start + by, d.end + by)), 0).unwrap();
        assert!(moved.contains("BYDAY=MO,TU,WE,TH,FR"), "{moved}");
        // the deleted monday is still the monday, on the new hour
        assert!(moved.contains("20260706T130000"), "{moved}");
    }

    #[test]
    fn the_last_day_of_a_moved_series_stays() {
        let d = EventDraft { rrule: Some("FREQ=WEEKLY;BYDAY=WE;UNTIL=20260722T215959Z".into()), ..draft() };
        let ics = new_event(&d, 0);
        let count = |ics: &str| occurrences(ics, 0, i64::MAX / 2, chrono_tz::UTC).len();
        assert_eq!(count(&ics), 4);
        let by = 24 * 3600 + 3600;
        let moved = update_event(&ics, &d, Some((d.start + by, d.end + by)), 0).unwrap();
        assert_eq!(count(&moved), 4, "{moved}");
    }

    #[test]
    fn a_change_of_the_clock_keeps_the_hour() {
        let tz = chrono_tz::Europe::Brussels;
        // 9:00 on saturday to 9:00 on monday, the clock goes forward in between
        let (sat, mon) = (at("2026-03-28T08:00:00Z"), at("2026-03-30T07:00:00Z"));
        assert_eq!(wall_between(sat, mon, &tz), 2 * 24 * 3600);
        assert_eq!(add_wall(sat, 2 * 24 * 3600, &tz), mon);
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
