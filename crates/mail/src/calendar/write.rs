// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Make, move, change and cancel a event.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewEvent {
    pub subject: String,
    /// unix utc, for all day midnight utc of the first day and of the day after the last
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub location: String,
    pub body_html: String,
    /// on update: the text was not touched, the body on the server stays (with its teams
    /// block), no Body is sent
    pub keep_body: bool,
    /// "Name <addr>" or a bare address
    pub attendees: Vec<String>,
    /// who of them is not required, by address. The form does not show it, a change of the
    /// event may not lose it
    pub kinds: Vec<(String, AttendeeKind)>,
    /// a teams meeting
    pub online_meeting: bool,
    pub reminder_minutes: Option<u32>,
    /// on update: the reminder on the server stays, reminder_minutes is not sent
    pub keep_reminder: bool,
    /// on update: the categories and busy / free on the server stay, for a form that
    /// does not show them
    pub keep_labels: bool,
    pub show_as: ShowAs,
    pub categories: Vec<String>,
    /// only for create, an event does not move calendars on update
    pub calendar_id: Option<String>,
    /// a series: how it repeats (only for create)
    pub recurrence: Option<crate::recurrence::Recurrence>,
}

fn attendee_json(raw: &str, kinds: &[(String, AttendeeKind)]) -> Result<Value> {
    let Some(addr) = bare_address(raw) else {
        bail!("not a valid address: {}", clean(raw, 100));
    };
    let name = match raw.trim().rfind('<') {
        Some(i) => clean(raw.trim()[..i].trim().trim_matches('"').trim(), MAX_TEXT),
        None => String::new(),
    };
    let kind = kinds
        .iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(addr))
        .map_or(AttendeeKind::Required, |(_, k)| *k);
    Ok(json!({
        "EmailAddress": {"Address": addr, "Name": if name.is_empty() { addr } else { name.as_str() }},
        "Type": kind.as_str()
    }))
}

fn check_event(e: &NewEvent) -> Result<()> {
    if e.end <= e.start {
        bail!("the end must be after the start");
    }
    if e.end - e.start > MAX_RANGE_SECS * 5 {
        bail!("the event is too long");
    }
    if e.all_day && (e.start.rem_euclid(DAY) != 0 || e.end.rem_euclid(DAY) != 0) {
        bail!("an all day event must start and end at midnight");
    }
    if e.subject.chars().count() > MAX_SUBJECT {
        bail!("the subject is too long, at most {MAX_SUBJECT} characters");
    }
    if e.location.chars().count() > MAX_TEXT {
        bail!("the location is too long");
    }
    if e.body_html.len() > MAX_BODY {
        bail!("the text is too big");
    }
    if e.attendees.len() > MAX_ATTENDEES {
        bail!("too many attendees, at most {MAX_ATTENDEES}");
    }
    if e.categories.len() > MAX_CATEGORIES {
        bail!("too many categories");
    }
    if e.reminder_minutes.is_some_and(|m| m > 4 * 7 * 24 * 60) {
        bail!("the reminder is too early, at most 4 weeks");
    }
    Ok(())
}

pub(crate) fn event_json(e: &NewEvent) -> Result<Value> {
    event_json_in(e, true)
}

/// `local`: a series goes in the local time and zone of the user (see recurrence.rs);
/// false sends utc, the way back when the server does not know the zone name.
fn event_json_in(e: &NewEvent, local: bool) -> Result<Value> {
    check_event(e)?;
    let attendees = e
        .attendees
        .iter()
        .filter(|a| !a.trim().is_empty())
        .map(|a| attendee_json(a, &e.kinds))
        .collect::<Result<Vec<_>>>()?;
    let categories: Vec<String> = e
        .categories
        .iter()
        .map(|c| clean(c.trim(), MAX_TEXT))
        .filter(|c| !c.is_empty())
        .collect();
    let time = |ts| -> Result<Value> {
        let d = DateTime::from_timestamp(ts, 0).context("time out of range")?;
        Ok(json!({"DateTime": d.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": "UTC"}))
    };
    let mut v = json!({
        "Subject": clean(e.subject.trim(), MAX_SUBJECT),
        "Body": {"ContentType": "HTML", "Content": e.body_html},
        "Start": time(e.start)?,
        "End": time(e.end)?,
        "IsAllDay": e.all_day,
        "Location": {"DisplayName": clean(e.location.trim(), MAX_TEXT)},
        "Attendees": attendees,
        "ShowAs": e.show_as.as_str(),
        "Categories": categories,
        "IsReminderOn": e.reminder_minutes.is_some(),
        "IsOnlineMeeting": e.online_meeting,
    });
    if let Some(m) = e.reminder_minutes {
        v["ReminderMinutesBeforeStart"] = json!(m);
    }
    if e.keep_body
        && let Some(o) = v.as_object_mut()
    {
        o.remove("Body");
    }
    if let Some(o) = v.as_object_mut() {
        if e.keep_reminder {
            o.remove("IsReminderOn");
            o.remove("ReminderMinutesBeforeStart");
        }
        if e.keep_labels {
            o.remove("Categories");
        }
        // unknown is only for reading, the server does not take it
        if e.keep_labels || e.show_as == ShowAs::Unknown {
            o.remove("ShowAs");
        }
    }
    if e.online_meeting {
        v["OnlineMeetingProvider"] = json!("TeamsForBusiness");
    }
    if let Some(rec) = &e.recurrence
        && let Some(mut pattern) = crate::recurrence::pattern_json(rec, e.all_day)
    {
        if local && !e.all_day {
            let (s, en) = crate::recurrence::local_times(rec);
            v["Start"] = s;
            v["End"] = en;
        } else if let Some(range) = pattern.get_mut("Range").and_then(Value::as_object_mut) {
            range.remove("RecurrenceTimeZone");
        }
        v["Recurrence"] = pattern;
    }
    Ok(v)
}

/// A new event or meeting (with attendees the invites go out). Gives the new id.
pub async fn create_event(api: &impl MailApi, e: &NewEvent) -> Result<String> {
    match create_event_in(api, e, true).await {
        // a series with a zone name the server does not take: once more in utc
        Err(err) if e.recurrence.is_some() && !e.all_day => {
            tracing::warn!("series in local time refused ({err:#}), sending it in utc");
            create_event_in(api, e, false).await
        }
        other => other,
    }
}

async fn create_event_in(api: &impl MailApi, e: &NewEvent, local: bool) -> Result<String> {
    let body = event_json_in(e, local)?;
    let path = match &e.calendar_id {
        Some(c) => {
            check_id(c)?;
            format!("{API}/calendars/{}/events", encode_segment(c))
        }
        None => format!("{API}/events"),
    };
    let answer = api.request(req(Method::Post, path, Some(body))).await?;
    let id = answer
        .as_ref()
        .map(|v| clean_field(v, "Id", MAX_ID))
        .unwrap_or_default();
    if id.is_empty() {
        bail!("the server made the event but gave no id back");
    }
    Ok(id)
}

/// Change an event, all fields of NewEvent are sent.
pub async fn update_event(api: &impl MailApi, id: &str, e: &NewEvent) -> Result<()> {
    let body = event_json(e)?;
    api.request(req(Method::Patch, event_path(id)?, Some(body)))
        .await?;
    Ok(())
}

/// Move an event to an other time. Only start and end are send, the rest (body, people)
/// stays like it is on the server.
pub async fn move_event(api: &impl MailApi, id: &str, start: i64, end: i64) -> Result<()> {
    if end <= start {
        bail!("the end is before the start");
    }
    let time = |ts| -> Result<Value> {
        let d = DateTime::from_timestamp(ts, 0).context("time out of range")?;
        Ok(json!({"DateTime": d.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": "UTC"}))
    };
    let body = json!({"Start": time(start)?, "End": time(end)?});
    api.request(req(Method::Patch, event_path(id)?, Some(body)))
        .await?;
    Ok(())
}

/// A whole series moves: the master gets a new start and end, the server moves all
/// events of it. The times of the master are asked first, in utc. `shift` gives the new
/// start for the old one, the caller knows the clock of the user (summer time).
pub async fn move_series(api: &impl MailApi, master_id: &str, shift: impl Fn(i64) -> i64) -> Result<()> {
    let mut get = req(
        Method::Get,
        format!("{}?$select=Start,End", event_path(master_id)?),
        None,
    );
    get.prefer = Some(PREFER_UTC.to_owned());
    let v = api
        .request(get)
        .await?
        .context("the series came back empty")?;
    let start = time_of(&v, "Start").context("the series has no start")?;
    let end = time_of(&v, "End").unwrap_or(start).max(start);
    let s = shift(start);
    if s == start {
        return Ok(());
    }
    let e = s.checked_add(end - start).context("time out of range")?;
    move_event(api, master_id, s, e).await
}

/// Delete without notice. For a meeting you organize, cancel_event tells the attendees.
pub async fn delete_event(api: &impl MailApi, id: &str) -> Result<()> {
    api.request(req(Method::Delete, event_path(id)?, None))
        .await?;
    Ok(())
}

/// Cancel a meeting as organizer, the attendees get the comment.
pub async fn cancel_event(api: &impl MailApi, id: &str, comment: &str) -> Result<()> {
    let path = format!("{}/cancel", event_path(id)?);
    let body = json!({"Comment": comment_text(comment)});
    api.request(req(Method::Post, path, Some(body))).await?;
    Ok(())
}
