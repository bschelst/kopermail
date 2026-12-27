// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Calendar through the Outlook REST api: the calendars, the events in a time window,
//! answer an invite, create / change / delete / cancel a meeting.
//! All times are unix seconds utc, the server is asked to answer in utc too.

mod fields;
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

/// OnlineMeeting and AllowNewTimeProposals are beta fields, when the server does not know
/// one the whole $select gives 400. Then we ask again with less, see `FIELD_SETS`.
const EVENT_FIELDS: &str = "Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,OnlineMeeting,Categories,BodyPreview,Attendees,SeriesMasterId,ResponseRequested,AllowNewTimeProposals";
const EVENT_FIELDS_NO_PROPOSALS: &str = "Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,OnlineMeeting,Categories,BodyPreview,Attendees,SeriesMasterId,ResponseRequested";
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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Required => "Required",
            Self::Optional => "Optional",
            Self::Resource => "Resource",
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

/// The people that are not just required, for [`NewEvent::kinds`].
pub fn kinds_of(people: &[Attendee]) -> Vec<(String, AttendeeKind)> {
    people
        .iter()
        .filter(|a| a.kind != AttendeeKind::Required && !a.address.is_empty())
        .map(|a| (a.address.clone(), a.kind))
        .collect()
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
    /// the organizer turned "allow new time proposals" off (default is on)
    pub new_times_off: bool,
}

/// A new time a attendee proposed, out of the answer mail the organizer got. Unix utc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proposal {
    pub start: i64,
    pub end: i64,
}

/// a proposal longer then this is no meeting time, its a broken mail
const MAX_PROPOSAL_SECS: i64 = 14 * 24 * 3600;

/// The new time in a meeting answer mail (asked whole, with the utc prefer header).
/// None when it has none or a broken one.
pub(crate) fn proposal_of_mail(v: &Value) -> Option<Proposal> {
    let p = field(v, "ProposedNewTime")?;
    // a time in a other zone would move the meeting by the offset, we have no zone
    // database to convert it, so then there is no proposal button
    if !(is_utc(p, "Start") && is_utc(p, "End")) {
        tracing::info!("proposed time not in utc, not offered to accept");
        return None;
    }
    let (start, end) = (time_of(p, "Start")?, time_of(p, "End")?);
    (start > 0 && end > start && end - start <= MAX_PROPOSAL_SECS).then_some(Proposal { start, end })
}

/// The TimeZone of a {"DateTime","TimeZone"} is utc or missing (prefer header honored).
fn is_utc(v: &Value, key: &str) -> bool {
    let zone = field(v, key)
        .and_then(|t| field(t, "TimeZone"))
        .and_then(Value::as_str)
        .unwrap_or("");
    zone.is_empty() || zone.eq_ignore_ascii_case("utc") || zone.eq_ignore_ascii_case("etc/utc")
}

fn utc_slot(ts: i64) -> Result<Value> {
    let d = DateTime::from_timestamp(ts, 0).context("time out of range")?;
    Ok(json!({"DateTime": d.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": "UTC"}))
}

/// Tentative or decline with a other time for the organizer, like "Propose new time" in
/// outlook. The answer always goes to the organizer, the server wants that.
pub async fn propose_new_time(
    api: &impl MailApi,
    event_id: &str,
    response: Response,
    start: i64,
    end: i64,
    comment: &str,
) -> Result<()> {
    if !matches!(response, Response::TentativelyAccepted | Response::Declined) {
        bail!("a new time goes with tentative or decline");
    }
    if end <= start {
        bail!("the end is before the start");
    }
    if end - start > MAX_PROPOSAL_SECS {
        bail!("the proposed time is longer than two weeks");
    }
    let action = response.action().context("no answer to send")?;
    let path = format!("{}/{action}", event_path(event_id)?);
    let body = json!({
        "Comment": comment_text(comment),
        "SendResponse": true,
        "ProposedNewTime": {"Start": utc_slot(start)?, "End": utc_slot(end)?},
    });
    match api.request(req(Method::Post, path, Some(body))).await {
        Err(e) if refuses_new_times(&e) => {
            Err(e.context("the organizer does not take new times for this meeting"))
        }
        r => r.map(|_| ()),
    }
}

/// The server said no because the organizer turned new times off. Not every 400: a bad
/// time or a unknown field is a other fault and gets the plain error.
fn refuses_new_times(e: &anyhow::Error) -> bool {
    if !matches!(http_status(e), Some(400 | 403)) {
        return false;
    }
    let text = format!("{e:#}").to_ascii_lowercase();
    let about = ["allownewtimeproposals", "proposenewtime", "proposednewtime", "new time"]
        .iter()
        .any(|k| text.contains(k));
    let refused = ["not allow", "n't allow", "notallowed", "disallow", "not permitted"]
        .iter()
        .any(|k| text.contains(k));
    about && refused
}

impl Event {
    /// A new time can be proposed: one meeting with a time, not over yet. Not on the whole
    /// series, outlook does not offer that either.
    pub fn can_propose(&self, now: i64) -> bool {
        // the form has one day with a start and end time, a longer meeting does not fit
        !self.all_day
            && !self.id.is_empty()
            && self.kind != EventKind::SeriesMaster
            && self.end > now
            && self.end - self.start < 86_400
    }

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
    let rows = view_rows(api, start, end, calendar_id).await?;
    let mut events: Vec<Event> = rows
        .iter()
        .filter_map(|e| parse_event(e, calendar_id))
        .collect();
    events.sort_by_key(|e| (e.start, e.end));
    Ok(events)
}

/// The field sets from much to little. A set the server refused is skipped a while per
/// host, see fields.rs, else every calendar load costs a extra 400.
const FIELD_SETS: [&str; 3] = [EVENT_FIELDS, EVENT_FIELDS_NO_PROPOSALS, EVENT_FIELDS_SAFE];

async fn view_rows(api: &impl MailApi, start: i64, end: i64, calendar_id: Option<&str>) -> Result<Vec<Value>> {
    let personal = api.personal();
    let first = fields::start_at(personal, FIELD_SETS.len() - 1);
    let mut at = first;
    loop {
        let path = view_path(start, end, calendar_id, FIELD_SETS[at])?;
        match pages(api, &path, Some(PREFER_UTC), MAX_EVENTS).await {
            Ok(r) => {
                // only remembered now, a 400 with a other cause fails with less fields too
                fields::worked(personal, first, at);
                return Ok(r);
            }
            Err(e) if http_status(&e) == Some(400) && at + 1 < FIELD_SETS.len() => {
                tracing::debug!("calendar view fields {at} refused, again with less: {e:#}");
                at += 1;
            }
            Err(e) => return Err(e.context("cannot read the calendar")),
        }
    }
}

fn event_path(id: &str) -> Result<String> {
    check_id(id)?;
    Ok(format!("{API}/events/{}", encode_segment(id)))
}

/// The whole description of an event as html. The calendar view only has the first few
/// hundred characters. No text in the answer is an error and not an empty description:
/// who edits it would wipe what is there.
pub async fn event_body(api: &impl MailApi, id: &str) -> Result<String> {
    let v = api
        .get_json(&format!("{}?$select=Body", event_path(id)?))
        .await
        .context("the description could not be read")?;
    let body = field(&v, "Body").context("the event came back without its description")?;
    let text = field(body, "Content")
        .and_then(Value::as_str)
        .context("the event came back without its description")?;
    let plain = field(body, "ContentType")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("text"));
    if !plain {
        return Ok(text.to_owned());
    }
    let esc = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Ok(esc.lines().map(|l| format!("<p>{l}</p>")).collect())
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
