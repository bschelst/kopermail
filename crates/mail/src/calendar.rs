// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Calendar through the Outlook REST api: the calendars, the events in a time window,
//! answer an invite, create / change / delete / cancel a meeting.
//! All times are unix seconds utc, the server is asked to answer in utc too.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDateTime};
use serde_json::{Value, json};
use session::Method;

use crate::actions::req;
use crate::api::{MailApi, http_status};
use crate::compose::bare_address;
use crate::parse::{clean, clean_field, clean_list, decode_entities, field};
use crate::sync::{API, encode_segment, pages};

const MAX_TEXT: usize = 500;
const MAX_ID: usize = 2048;
const MAX_PREVIEW: usize = 300;
const MAX_EVENTS: usize = 2000;
const MAX_CALENDARS: usize = 500;
const MAX_ATTENDEES: usize = 500;
const MAX_CATEGORIES: usize = 50;
const MAX_SUBJECT: usize = 255;
const MAX_BODY: usize = 1024 * 1024;
const MAX_COMMENT: usize = 4000;
/// a calendar view over more than this is a mistake, the server would page forever
const MAX_RANGE_SECS: i64 = 400 * 86_400;
const DAY: i64 = 86_400;

/// with Prefer utc the server sends all times in utc, without zone in the string
pub(crate) const PREFER_UTC: &str = "outlook.timezone=\"UTC\"";

/// OnlineMeeting is a beta field, when the server does not know it the whole
/// $select gives 400. Then we ask again without it.
const EVENT_FIELDS: &str = "Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,OnlineMeeting,Categories,BodyPreview,Attendees,SeriesMasterId,ResponseRequested";
const EVENT_FIELDS_SAFE: &str = "Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,Categories,BodyPreview,Attendees,SeriesMasterId,ResponseRequested";

/// The Type of an event: a lone one, one of a series, a changed one of a series or the
/// series itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum EventKind {
    #[default]
    SingleInstance,
    Occurrence,
    Exception,
    SeriesMaster,
}

impl EventKind {
    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "occurrence" => Self::Occurrence,
            "exception" => Self::Exception,
            "seriesmaster" => Self::SeriesMaster,
            _ => Self::SingleInstance,
        }
    }
}

/// On what an answer or a delete works: only this one, or the whole series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    This,
    Series,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Response {
    #[default]
    None,
    Organizer,
    Accepted,
    TentativelyAccepted,
    Declined,
    NotResponded,
}

impl Response {
    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "organizer" => Self::Organizer,
            "accepted" => Self::Accepted,
            "tentativelyaccepted" => Self::TentativelyAccepted,
            "declined" => Self::Declined,
            "notresponded" => Self::NotResponded,
            _ => Self::None,
        }
    }

    /// the action of the respond call, only the three a user can pick
    fn action(self) -> Option<&'static str> {
        match self {
            Self::Accepted => Some("accept"),
            Self::TentativelyAccepted => Some("tentativelyaccept"),
            Self::Declined => Some("decline"),
            Self::None | Self::Organizer | Self::NotResponded => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ShowAs {
    Free,
    Tentative,
    #[default]
    Busy,
    Oof,
    WorkingElsewhere,
    Unknown,
}

impl ShowAs {
    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "free" => Self::Free,
            "tentative" => Self::Tentative,
            "busy" => Self::Busy,
            "oof" => Self::Oof,
            "workingelsewhere" => Self::WorkingElsewhere,
            _ => Self::Unknown,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Tentative => "Tentative",
            Self::Busy => "Busy",
            Self::Oof => "Oof",
            Self::WorkingElsewhere => "WorkingElsewhere",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum AttendeeKind {
    #[default]
    Required,
    Optional,
    Resource,
}

impl AttendeeKind {
    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "optional" => Self::Optional,
            "resource" => Self::Resource,
            _ => Self::Required,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Attendee {
    pub name: String,
    pub address: String,
    pub kind: AttendeeKind,
    pub response: Response,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Event {
    pub id: String,
    pub subject: String,
    /// unix utc. For an all day event midnight utc of the day, end is the next midnight
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub location: String,
    pub organizer: String,
    pub organizer_address: String,
    pub is_organizer: bool,
    pub response: Response,
    pub show_as: ShowAs,
    pub is_cancelled: bool,
    /// an occurence, exception or series master
    pub is_recurring: bool,
    pub kind: EventKind,
    /// the id of the series for an occurrence or exception, else empty
    pub series_master_id: String,
    /// the organizer wants an answer (the server default is yes)
    pub response_requested: bool,
    /// only https links
    pub online_meeting_url: Option<String>,
    pub categories: Vec<String>,
    /// the calendar asked for, or the server field when it has one
    pub calendar_id: String,
    pub preview: String,
    pub attendees: Vec<Attendee>,
}

impl Event {
    /// part of a series, so there is a choice between this one and all of them
    pub fn in_series(&self) -> bool {
        self.kind == EventKind::SeriesMaster || !self.series_master_id.is_empty()
    }

    /// The id to answer or delete for a scope. On the occurrence id it is only this one,
    /// on the series master id the whole series. None when there is no series.
    pub fn target_id(&self, scope: Scope) -> Option<&str> {
        match (scope, self.kind) {
            (Scope::This, _) | (Scope::Series, EventKind::SeriesMaster) => Some(&self.id),
            (Scope::Series, _) if !self.series_master_id.is_empty() => Some(&self.series_master_id),
            (Scope::Series, _) => None,
        }
    }

    /// You are invited and can answer: not yours and not cancelled. A forwarded invite
    /// can come with IsOrganizer on but with an attendee answer, that counts as invite too.
    pub fn can_answer(&self) -> bool {
        let attendee_answer = matches!(
            self.response,
            Response::NotResponded
                | Response::Accepted
                | Response::TentativelyAccepted
                | Response::Declined
        );
        !self.is_cancelled && (!self.is_organizer || attendee_answer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Calendar {
    pub id: String,
    pub name: String,
    /// outlook name like "LightBlue" or "Auto"
    pub color: String,
    pub can_edit: bool,
    pub is_default: bool,
}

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
fn time_of(v: &Value, key: &str) -> Option<i64> {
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

fn attendees(e: &Value) -> Vec<Attendee> {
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

/// All calendars of the user, the default one first. No $select: IsDefaultCalendar is
/// not sure on this api and a unknown field breaks the whole call.
pub async fn calendars(api: &impl MailApi) -> Result<Vec<Calendar>> {
    let rows = pages(
        api,
        &format!("{API}/calendars?$top=100"),
        None,
        MAX_CALENDARS,
    )
    .await
    .context("cannot list calendars")?;
    let mut list: Vec<Calendar> = rows.iter().filter_map(parse_calendar).collect();
    list.sort_by_key(|c| !c.is_default);
    Ok(list)
}

/// A new calendar of the user, empty. The name is what Outlook shows in My calendars.
pub async fn create_calendar(api: &impl MailApi, name: &str) -> Result<Calendar> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        bail!("a calendar needs a name of at most 100 characters");
    }
    let v = api
        .request(crate::actions::req(
            session::Method::Post,
            format!("{API}/calendars"),
            Some(serde_json::json!({ "Name": name })),
        ))
        .await?
        .context("the new calendar came back empty")?;
    parse_calendar(&v).context("the new calendar could not be read")
}

/// Remove a calendar with all its events. Never the main one: the server refuses that
/// too, but it is asked before here.
pub async fn delete_calendar(api: &impl MailApi, cal: &Calendar) -> Result<()> {
    if cal.is_default {
        bail!("the main calendar can not be removed");
    }
    check_id(&cal.id)?;
    api.request(crate::actions::req(
        session::Method::Delete,
        format!("{API}/calendars/{}", encode_segment(&cal.id)),
        None,
    ))
    .await?;
    Ok(())
}

fn iso_utc(ts: i64) -> Result<String> {
    let d = DateTime::from_timestamp(ts, 0).context("time out of range")?;
    Ok(d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

fn check_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
        bail!("not a valid id");
    }
    Ok(())
}

pub(crate) fn view_path(
    start: i64,
    end: i64,
    calendar_id: Option<&str>,
    fields: &str,
) -> Result<String> {
    if end <= start {
        bail!("the end of the window must be after the start");
    }
    if end - start > MAX_RANGE_SECS {
        bail!("the calendar window is too long, at most 400 days");
    }
    let base = match calendar_id {
        Some(c) => {
            check_id(c)?;
            format!("{API}/calendars/{}/calendarview", encode_segment(c))
        }
        None => format!("{API}/calendarview"),
    };
    Ok(format!(
        "{base}?startDateTime={}&endDateTime={}&$top=500&$orderby=Start/DateTime&$select={fields}",
        iso_utc(start)?,
        iso_utc(end)?
    ))
}

/// The events between start and end (unix utc), recurring ones expanded by the server.
/// Sorted on start, at most 2000.
pub async fn calendar_view(
    api: &impl MailApi,
    start: i64,
    end: i64,
    calendar_id: Option<&str>,
) -> Result<Vec<Event>> {
    let path = view_path(start, end, calendar_id, EVENT_FIELDS)?;
    let rows = match pages(api, &path, Some(PREFER_UTC), MAX_EVENTS).await {
        Ok(r) => r,
        Err(e) if http_status(&e) == Some(400) => {
            tracing::debug!("calendar view with OnlineMeeting failed, again without: {e:#}");
            let safe = view_path(start, end, calendar_id, EVENT_FIELDS_SAFE)?;
            pages(api, &safe, Some(PREFER_UTC), MAX_EVENTS).await?
        }
        Err(e) => return Err(e.context("cannot read the calendar")),
    };
    let mut events: Vec<Event> = rows
        .iter()
        .filter_map(|e| parse_event(e, calendar_id))
        .collect();
    events.sort_by_key(|e| (e.start, e.end));
    Ok(events)
}

fn event_path(id: &str) -> Result<String> {
    check_id(id)?;
    Ok(format!("{API}/events/{}", encode_segment(id)))
}

fn comment_text(c: &str) -> String {
    c.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(MAX_COMMENT)
        .collect()
}

/// Accept, tentative or decline. send_response false answers without a mail to the
/// organizer.
pub async fn respond(
    api: &impl MailApi,
    event_id: &str,
    response: Response,
    comment: &str,
    send_response: bool,
) -> Result<()> {
    let Some(action) = response.action() else {
        bail!("only accept, tentative or decline can be sent");
    };
    let path = format!("{}/{action}", event_path(event_id)?);
    let body = json!({"Comment": comment_text(comment), "SendResponse": send_response});
    api.request(req(Method::Post, path, Some(body))).await?;
    Ok(())
}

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

fn attendee_json(raw: &str) -> Result<Value> {
    let Some(addr) = bare_address(raw) else {
        bail!("not a valid address: {}", clean(raw, 100));
    };
    let name = match raw.trim().rfind('<') {
        Some(i) => clean(raw.trim()[..i].trim().trim_matches('"').trim(), MAX_TEXT),
        None => String::new(),
    };
    Ok(json!({
        "EmailAddress": {"Address": addr, "Name": if name.is_empty() { addr } else { name.as_str() }},
        "Type": "Required"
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
        .map(|a| attendee_json(a))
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

/// A whole series moves `delta` seconds: the master gets a new start and end, the
/// server moves all events of it. The times of the master are asked first, in utc.
pub async fn move_series(api: &impl MailApi, master_id: &str, delta: i64) -> Result<()> {
    if delta == 0 {
        return Ok(());
    }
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
    let (s, e) = (
        start.checked_add(delta).context("time out of range")?,
        end.checked_add(delta).context("time out of range")?,
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::tests::block_on;
    use crate::testkit::Routes;

    #[test]
    fn a_change_does_not_wipe_what_the_form_does_not_show() {
        let e = NewEvent {
            subject: "Plan".into(),
            start: 1_700_000_000,
            end: 1_700_003_600,
            ..NewEvent::default()
        };
        let v = event_json(&e).unwrap();
        assert!(v.get("IsReminderOn").is_some() && v.get("ShowAs").is_some() && v.get("Categories").is_some());
        let v = event_json(&NewEvent { keep_reminder: true, keep_labels: true, reminder_minutes: Some(15), ..e }).unwrap();
        for k in ["IsReminderOn", "ReminderMinutesBeforeStart", "ShowAs", "Categories"] {
            assert!(v.get(k).is_none(), "{k} is sent");
        }
    }

    fn fixture() -> Value {
        json!({
            "Id": "ev/1=",
            "Subject": "Planning\u{7}",
            "Start": {"DateTime": "2026-11-28T14:00:00.0000000", "TimeZone": "UTC"},
            "End": {"DateTime": "2026-11-28T15:30:00.0000000", "TimeZone": "UTC"},
            "IsAllDay": false,
            "Location": {"DisplayName": "Room 1"},
            "Organizer": {"EmailAddress": {"Name": "Ann", "Address": "ann@x.com"}},
            "IsOrganizer": false,
            "ResponseStatus": {"Response": "TentativelyAccepted"},
            "ShowAs": "Tentative",
            "Type": "Occurrence",
            "OnlineMeetingUrl": "http://evil.example/join",
            "OnlineMeeting": {"JoinUrl": "https://teams.microsoft.com/l/meetup-join/abc"},
            "Categories": ["Red", "", 5],
            "BodyPreview": "a &amp; b",
            "Attendees": [
                {"Type": "Optional", "Status": {"Response": "Declined"},
                 "EmailAddress": {"Name": "Bob", "Address": "bob@x.com"}},
                {"Type": "Resource", "EmailAddress": {"Name": "Room 1", "Address": "room@x.com"}},
                {"Type": "Required"}
            ]
        })
    }

    #[test]
    fn event_is_parsed() {
        let e = parse_event(&fixture(), Some("cal")).unwrap();
        assert_eq!(e.id, "ev/1=");
        assert_eq!(e.subject, "Planning");
        assert_eq!(e.start, 1_795_874_400);
        assert_eq!(e.end - e.start, 5400);
        assert_eq!(e.location, "Room 1");
        assert_eq!(
            (e.organizer.as_str(), e.organizer_address.as_str()),
            ("Ann", "ann@x.com")
        );
        assert_eq!(e.response, Response::TentativelyAccepted);
        assert_eq!(e.show_as, ShowAs::Tentative);
        assert!(e.is_recurring);
        // the http link is skipped, the https join url wins
        assert_eq!(
            e.online_meeting_url.as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/abc")
        );
        assert_eq!(e.categories, ["Red"]);
        assert_eq!(e.preview, "a & b");
        assert_eq!(e.calendar_id, "cal");
        assert_eq!(e.attendees.len(), 2);
        assert_eq!(e.attendees[0].kind, AttendeeKind::Optional);
        assert_eq!(e.attendees[0].response, Response::Declined);
        assert_eq!(e.attendees[1].kind, AttendeeKind::Resource);
    }

    #[test]
    fn series_fields_are_parsed() {
        let mut v = fixture();
        v["SeriesMasterId"] = json!("master/1\u{7}");
        v["IsCancelled"] = json!(true);
        v["ResponseRequested"] = json!(false);
        let e = parse_event(&v, None).unwrap();
        assert_eq!(e.kind, EventKind::Occurrence);
        assert_eq!(e.series_master_id, "master/1");
        assert!(e.is_cancelled && !e.response_requested && e.in_series());
        // cancelled: nothing to answer any more
        assert!(!e.can_answer());

        let m = parse_event(
            &json!({"Id": "m", "Type": "SeriesMaster", "Start": {"DateTime": "2026-11-28T10:00:00"}}),
            None,
        )
        .unwrap();
        assert_eq!(m.kind, EventKind::SeriesMaster);
        assert!(m.in_series() && m.response_requested);
        let x = parse_event(
            &json!({"Id": "x", "Type": "exception", "SeriesMasterId": "m",
                    "Start": {"DateTime": "2026-11-28T10:00:00"}}),
            None,
        )
        .unwrap();
        assert_eq!(x.kind, EventKind::Exception);
        let lone = parse_event(
            &json!({"Id": "l", "Type": "Whatever", "Start": {"DateTime": "2026-11-28T10:00:00"}}),
            None,
        )
        .unwrap();
        assert_eq!(lone.kind, EventKind::SingleInstance);
        assert!(!lone.in_series());
    }

    #[test]
    fn this_or_series_picks_the_id() {
        let occ = Event {
            id: "occ".into(),
            kind: EventKind::Occurrence,
            series_master_id: "master".into(),
            ..Event::default()
        };
        assert_eq!(occ.target_id(Scope::This), Some("occ"));
        assert_eq!(occ.target_id(Scope::Series), Some("master"));
        let master = Event {
            id: "master".into(),
            kind: EventKind::SeriesMaster,
            ..Event::default()
        };
        assert_eq!(master.target_id(Scope::Series), Some("master"));
        let lone = Event {
            id: "l".into(),
            ..Event::default()
        };
        assert_eq!(lone.target_id(Scope::This), Some("l"));
        assert_eq!(lone.target_id(Scope::Series), None);
    }

    #[test]
    fn forwarded_invite_can_be_answered() {
        let fw = Event {
            is_organizer: true,
            response: Response::NotResponded,
            ..Event::default()
        };
        assert!(fw.can_answer());
        let own = Event {
            is_organizer: true,
            response: Response::Organizer,
            ..Event::default()
        };
        assert!(!own.can_answer());
        assert!(Event::default().can_answer());
    }

    #[test]
    fn series_requests_go_to_the_master() {
        let api = Routes::new(vec![("/api/beta/me/events/", Ok(Value::Null))]);
        let occ = Event {
            id: "occ/1".into(),
            kind: EventKind::Occurrence,
            series_master_id: "ma ster".into(),
            ..Event::default()
        };
        let series = occ.target_id(Scope::Series).unwrap();
        block_on(respond(
            &api,
            series,
            Response::TentativelyAccepted,
            "",
            true,
        ))
        .unwrap();
        block_on(delete_event(&api, occ.target_id(Scope::This).unwrap())).unwrap();
        block_on(cancel_event(&api, series, "")).unwrap();
        let calls = api.calls.lock().unwrap();
        assert_eq!(
            calls[0].path,
            "/api/beta/me/events/ma%20ster/tentativelyaccept"
        );
        assert_eq!(calls[1].path, "/api/beta/me/events/occ%2F1");
        assert_eq!(calls[1].method, Method::Delete);
        assert_eq!(calls[2].path, "/api/beta/me/events/ma%20ster/cancel");
    }

    #[test]
    fn view_asks_the_series_fields() {
        let path = view_path(0, 100, None, EVENT_FIELDS).unwrap();
        assert!(path.contains("SeriesMasterId") && path.contains("ResponseRequested"));
        assert!(EVENT_FIELDS_SAFE.contains("SeriesMasterId"));
    }

    #[test]
    fn odd_events_do_not_panic() {
        assert!(parse_event(&json!({"Subject": "no id"}), None).is_none());
        assert!(
            parse_event(&json!({"Id": "x", "Start": {"DateTime": "gisteren"}}), None).is_none()
        );
        let e = parse_event(
            &json!({"Id": "x", "Type": "SingleInstance", "IsAllDay": true,
                    "Start": {"DateTime": "2026-11-28T00:00:00"},
                    "End": {"DateTime": "2026-11-27T00:00:00"}}),
            None,
        )
        .unwrap();
        // end before start is pulled up to start
        assert_eq!(e.end, e.start);
        assert!(e.all_day && !e.is_recurring);
        assert_eq!(e.show_as, ShowAs::Unknown);
        assert_eq!(e.online_meeting_url, None);
        let long = "x".repeat(5000);
        let e = parse_event(
            &json!({"Id": "x", "Subject": long, "BodyPreview": long,
            "Start": {"DateTime": "2026-11-28T10:00:00Z"}}),
            None,
        )
        .unwrap();
        assert_eq!(e.subject.len(), MAX_TEXT);
        assert_eq!(e.preview.len(), MAX_PREVIEW);
    }

    #[test]
    fn times() {
        assert_eq!(
            parse_time("2026-11-28T14:00:00.0000000"),
            Some(1_795_874_400)
        );
        assert_eq!(parse_time("2026-11-28T14:00:00"), Some(1_795_874_400));
        assert_eq!(parse_time("2026-11-28T15:00:00+01:00"), Some(1_795_874_400));
        assert_eq!(parse_time("2026-11-28T14:00:00Z"), Some(1_795_874_400));
        assert_eq!(parse_time(""), None);
        assert_eq!(parse_time("2026-13-45T99:00:00"), None);
    }

    #[test]
    fn view_follows_pages_and_asks_utc() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/calendarview?$skip=1",
                Ok(json!({"value": [{"Id": "b", "Start": {"DateTime": "2026-11-28T09:00:00"}}]})),
            ),
            (
                "/api/beta/me/calendarview?",
                Ok(
                    json!({"value": [{"Id": "a", "Start": {"DateTime": "2026-11-28T12:00:00"}}],
                    "@odata.nextLink": "https://outlook.office.com/api/beta/me/calendarview?$skip=1"}),
                ),
            ),
        ]);
        let events = block_on(calendar_view(&api, 1_795_824_000, 1_795_910_400, None)).unwrap();
        // sorted on start
        let ids: Vec<_> = events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
        let calls = api.calls.lock().unwrap();
        assert!(calls[0].path.contains("startDateTime=2026-11-28T00:00:00Z"));
        assert!(calls[0].path.contains("endDateTime=2026-11-29T00:00:00Z"));
        assert!(
            calls
                .iter()
                .all(|c| c.prefer.as_deref() == Some(PREFER_UTC))
        );
    }

    #[test]
    fn view_retries_without_beta_field_and_skips_foreign_links() {
        let api = Routes::new(vec![(
            "/api/beta/me/calendars/c%2F1/calendarview?",
            Ok(json!({"value": [],
                "@odata.nextLink": "https://evil.example/api/beta/me/calendarview?x"})),
        )]);
        let none = block_on(calendar_view(&api, 0, 100, Some("c/1"))).unwrap();
        assert!(none.is_empty());
        assert_eq!(api.paths().len(), 1);

        let api = Routes::new(vec![]);
        // no route gives 404, no retry for that
        assert!(block_on(calendar_view(&api, 0, 100, None)).is_err());
        assert_eq!(api.paths().len(), 1);

        assert!(view_path(10, 10, None, EVENT_FIELDS).is_err());
        assert!(view_path(0, MAX_RANGE_SECS + 1, None, EVENT_FIELDS).is_err());
    }

    #[test]
    fn retry_on_400() {
        let api = Routes::new(vec![
            (
                "/api/beta/me/calendarview?startDateTime=1970-01-01T00:00:00Z&endDateTime=1970-01-01T00:01:40Z&$top=500&$orderby=Start/DateTime&$select=Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,OnlineMeeting,",
                Err(400),
            ),
            ("/api/beta/me/calendarview?", Ok(json!({"value": []}))),
        ]);
        assert!(
            block_on(calendar_view(&api, 0, 100, None))
                .unwrap()
                .is_empty()
        );
        let paths = api.paths();
        assert_eq!(paths.len(), 2);
        assert!(!paths[1].contains("OnlineMeeting,"));
    }

    #[test]
    fn respond_and_cancel_requests() {
        let api = Routes::new(vec![("/api/beta/me/events/", Ok(Value::Null))]);
        block_on(respond(
            &api,
            "e/1",
            Response::Declined,
            "sorry\u{0}",
            false,
        ))
        .unwrap();
        block_on(cancel_event(&api, "e/1", "gaat niet door")).unwrap();
        block_on(delete_event(&api, "e/1")).unwrap();
        assert!(block_on(respond(&api, "e/1", Response::Organizer, "", true)).is_err());
        assert!(block_on(delete_event(&api, "")).is_err());
        let calls = api.calls.lock().unwrap();
        assert_eq!(calls[0].path, "/api/beta/me/events/e%2F1/decline");
        assert_eq!(
            calls[0].body,
            Some(json!({"Comment": "sorry", "SendResponse": false}))
        );
        assert_eq!(calls[1].path, "/api/beta/me/events/e%2F1/cancel");
        assert_eq!(calls[2].method, Method::Delete);
        assert_eq!(calls.len(), 3);
    }

    fn new_event() -> NewEvent {
        NewEvent {
            subject: "Lunch".into(),
            start: 1_795_874_400,
            end: 1_795_878_000,
            location: "Kantine".into(),
            body_html: "<p>hi</p>".into(),
            attendees: vec![
                "Bob Smit <bob@x.com>".into(),
                "ann@x.com".into(),
                " ".into(),
            ],
            online_meeting: true,
            reminder_minutes: Some(15),
            categories: vec!["Blue".into()],
            calendar_id: Some("c/1".into()),
            ..Default::default()
        }
    }

    #[test]
    fn an_untouched_text_keeps_the_body() {
        let v = event_json(&new_event()).unwrap();
        assert_eq!(v["Body"]["Content"], "<p>hi</p>");
        let kept = NewEvent {
            keep_body: true,
            ..new_event()
        };
        assert!(event_json(&kept).unwrap().get("Body").is_none());
    }

    #[test]
    fn create_builds_the_json() {
        let api = Routes::new(vec![(
            "/api/beta/me/calendars/c%2F1/events",
            Ok(json!({"Id": "new"})),
        )]);
        assert_eq!(block_on(create_event(&api, &new_event())).unwrap(), "new");
        let calls = api.calls.lock().unwrap();
        let b = calls[0].body.as_ref().unwrap();
        assert_eq!(
            b["Start"],
            json!({"DateTime": "2026-11-28T14:00:00", "TimeZone": "UTC"})
        );
        assert_eq!(
            b["Attendees"][0]["EmailAddress"],
            json!({"Address": "bob@x.com", "Name": "Bob Smit"})
        );
        assert_eq!(b["Attendees"][1]["EmailAddress"]["Name"], "ann@x.com");
        assert_eq!(b["Attendees"].as_array().unwrap().len(), 2);
        assert_eq!(b["OnlineMeetingProvider"], "TeamsForBusiness");
        assert_eq!(b["ReminderMinutesBeforeStart"], 15);
        assert_eq!(b["ShowAs"], "Busy");
    }

    #[test]
    fn bad_events_are_refused() {
        let bad = |f: fn(&mut NewEvent)| {
            let mut e = new_event();
            f(&mut e);
            event_json(&e).unwrap_err().to_string()
        };
        assert!(bad(|e| e.end = e.start).contains("after the start"));
        assert!(bad(|e| e.subject = "x".repeat(300)).contains("subject"));
        assert!(bad(|e| e.attendees = vec!["geen adres".into()]).contains("not a valid address"));
        assert!(bad(|e| e.attendees = vec!["a@x.com".into(); 501]).contains("too many"));
        assert!(bad(|e| e.all_day = true).contains("midnight"));
        let mut ok = new_event();
        ok.all_day = true;
        ok.start = 1_795_824_000;
        ok.end = ok.start + DAY;
        assert!(event_json(&ok).is_ok());
    }

    #[test]
    fn calendars_default_first() {
        let api = Routes::new(vec![(
            "/api/beta/me/calendars?",
            Ok(json!({"value": [
                {"Id": "b", "Name": "Birthdays", "Color": "LightGreen"},
                {"Name": "no id"},
                {"Id": "a", "Name": "Calendar", "CanEdit": true, "IsDefaultCalendar": true}
            ]})),
        )]);
        let cals = block_on(calendars(&api)).unwrap();
        assert_eq!(cals.len(), 2);
        assert_eq!(cals[0].id, "a");
        assert!(cals[0].can_edit && cals[0].is_default);
        assert_eq!(cals[1].color, "LightGreen");
    }
}
