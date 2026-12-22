// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A event and a calendar out of the answer of the server.

use super::*;

fn flag(v: &Value, key: &str) -> bool {
    field(v, key).and_then(Value::as_bool).unwrap_or(false)
}

/// "2026-11-28T14:00:00.0000000" without zone is utc (we asked for it). With a Z or an
/// offset that one counts. Anything else is None.
pub(crate) fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() > 40 {
        return None;
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp());
    }
    // chrono %.f takes up to 9 digits, outlook sends 7
    [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ]
    .iter()
    .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
    .map(|n| n.and_utc().timestamp())
}

/// Start or End: {"DateTime": "...", "TimeZone": "UTC"}
pub(super) fn time_of(v: &Value, key: &str) -> Option<i64> {
    let t = field(v, key)?;
    let zone = clean_field(t, "TimeZone", 64);
    if !zone.is_empty()
        && !zone.eq_ignore_ascii_case("utc")
        && !zone.eq_ignore_ascii_case("etc/utc")
    {
        // prefer header not honored, we have no zone database so it stays as it is
        tracing::debug!("event time in zone {zone}, read as utc");
    }
    parse_time(field(t, "DateTime")?.as_str()?)
}

/// name and address of an {"EmailAddress": {"Name", "Address"}} thing
fn email_of(v: &Value) -> (String, String) {
    let Some(e) = field(v, "EmailAddress") else {
        return Default::default();
    };
    (
        clean_field(e, "Name", MAX_TEXT),
        clean_field(e, "Address", MAX_TEXT),
    )
}

fn https_only(s: &str) -> Option<String> {
    let s = s.trim();
    let ok = s.len() <= MAX_ID
        && s.get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        && s.len() > 8
        && !s.chars().any(|c| c.is_control() || c.is_whitespace());
    ok.then(|| s.to_owned())
}

fn meeting_url(e: &Value) -> Option<String> {
    let direct = field(e, "OnlineMeetingUrl").and_then(Value::as_str);
    let join = field(e, "OnlineMeeting")
        .and_then(|m| field(m, "JoinUrl"))
        .and_then(Value::as_str);
    [direct, join].into_iter().flatten().find_map(https_only)
}

pub(super) fn attendees(e: &Value) -> Vec<Attendee> {
    field(e, "Attendees")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .take(MAX_ATTENDEES)
                .map(|a| {
                    let (name, address) = email_of(a);
                    let response = field(a, "Status")
                        .and_then(|s| field(s, "Response"))
                        .and_then(Value::as_str)
                        .map(Response::parse)
                        .unwrap_or_default();
                    Attendee {
                        name,
                        address,
                        kind: AttendeeKind::parse(&clean_field(a, "Type", 32)),
                        response,
                    }
                })
                .filter(|a| !a.address.is_empty() || !a.name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The meeting as the invite mail itself tells it, for when the server gives no calendar
/// item with it. It has no id, so there is nothing to answer on. Times only when they are
/// utc, a wrong hour is worse than no hour.
pub(crate) fn event_of_mail(m: &Value) -> Option<Event> {
    let utc = |key: &str| {
        let t = field(m, key)?;
        let zone = clean_field(t, "TimeZone", 64);
        let known = ["", "utc", "etc/utc", "tzone://microsoft/utc"];
        if !known.contains(&zone.to_ascii_lowercase().as_str()) {
            tracing::info!("invite time in an other zone than asked, not shown");
            return None;
        }
        parse_time(field(t, "DateTime")?.as_str()?)
    };
    let start = utc("StartDateTime")?;
    let (organizer, organizer_address) = field(m, "From").map(email_of).unwrap_or_default();
    let kind = clean_field(m, "MeetingMessageType", 64).to_ascii_lowercase();
    Some(Event {
        subject: clean_field(m, "Subject", MAX_TEXT),
        start,
        end: utc("EndDateTime").unwrap_or(start).max(start),
        all_day: flag(m, "IsAllDay"),
        location: field(m, "Location")
            .map(|l| clean_field(l, "DisplayName", MAX_TEXT))
            .unwrap_or_default(),
        organizer,
        organizer_address,
        // canceled and cancelled, both are seen
        is_cancelled: kind.contains("cancel"),
        ..Event::default()
    })
}

/// One event, None without id or without readable times.
pub(crate) fn parse_event(e: &Value, calendar_id: Option<&str>) -> Option<Event> {
    let id = clean_field(e, "Id", MAX_ID);
    if id.is_empty() {
        return None;
    }
    let start = time_of(e, "Start")?;
    let end = time_of(e, "End").unwrap_or(start).max(start);
    let (organizer, organizer_address) = field(e, "Organizer").map(email_of).unwrap_or_default();
    let response = field(e, "ResponseStatus")
        .and_then(|r| field(r, "Response"))
        .and_then(Value::as_str)
        .map(Response::parse)
        .unwrap_or_default();
    let kind = clean_field(e, "Type", 32);
    let preview = decode_entities(&clean_field(e, "BodyPreview", MAX_PREVIEW * 2));
    let calendar_id = match calendar_id {
        Some(c) => c.to_owned(),
        None => clean_field(e, "CalendarId", MAX_ID),
    };
    Some(Event {
        id,
        subject: clean_field(e, "Subject", MAX_TEXT),
        start,
        end,
        all_day: flag(e, "IsAllDay"),
        location: field(e, "Location")
            .map(|l| clean_field(l, "DisplayName", MAX_TEXT))
            .unwrap_or_default(),
        organizer,
        organizer_address,
        is_organizer: flag(e, "IsOrganizer"),
        response,
        show_as: ShowAs::parse(&clean_field(e, "ShowAs", 32)),
        is_cancelled: flag(e, "IsCancelled"),
        is_recurring: !kind.is_empty() && !kind.eq_ignore_ascii_case("SingleInstance"),
        kind: EventKind::parse(&kind),
        series_master_id: clean_field(e, "SeriesMasterId", MAX_ID),
        response_requested: field(e, "ResponseRequested")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        online_meeting_url: meeting_url(e),
        categories: clean_list(e, "Categories", MAX_TEXT, MAX_CATEGORIES),
        calendar_id,
        preview: clean(&preview, MAX_PREVIEW),
        attendees: attendees(e),
        new_times_off: field(e, "AllowNewTimeProposals").and_then(Value::as_bool) == Some(false),
    })
}

pub(crate) fn parse_calendar(c: &Value) -> Option<Calendar> {
    let id = clean_field(c, "Id", MAX_ID);
    if id.is_empty() {
        return None;
    }
    Some(Calendar {
        id,
        name: clean_field(c, "Name", MAX_TEXT),
        color: clean_field(c, "Color", 32),
        can_edit: flag(c, "CanEdit"),
        is_default: flag(c, "IsDefaultCalendar"),
    })
}
