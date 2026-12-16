// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Calendar through the Outlook REST api: the calendars, the events in a time window,
//! answer an invite, create / change / delete / cancel a meeting.
//! All times are unix seconds utc, the server is asked to answer in utc too.

mod read;
mod write;

pub(crate) use read::{event_of_mail, parse_calendar, parse_event};
use read::time_of;
pub use write::{NewEvent, cancel_event, create_event, delete_event, move_event, move_series, update_event};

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

#[cfg(test)]
mod tests;
