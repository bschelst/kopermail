// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar (K): one week as a list, the selected event next to it. c makes an
//! event and e changes one, both in the editor as header lines like a mail; d deletes,
//! y / x / m answer a invitation (accept, decline, maybe).

use chrono::{Datelike, Duration as Days, Local, NaiveDate, NaiveDateTime, TimeZone};
use mail::calendar::{Event, NewEvent, Response};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

use crate::accounts::Feature;
use crate::app::{App, EditJob, Overlay, Then, View};
use crate::jobs::{Out, Reload, shown};
use crate::doc::{self, Piece, Row};
use crate::text;
use crate::ui::{ACCENT, DIM, Hint, SELECTED, STRONG, pane};

const DAY: i64 = 24 * 3600;
const WEEK: i64 = 7 * DAY;

/// How the calendar shows the week: v goes round.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// seven days as columns with the hours down
    #[default]
    Week,
    /// one day as a column
    Day,
    /// the events of the week under each other
    List,
}

#[derive(Default)]
pub struct Cal {
    /// local midnight of the first day shown, 0 before the first visit
    pub start: i64,
    pub events: Vec<Event>,
    /// the selected event, a index in `events`
    pub state: ListState,
    pub loading: bool,
    pub mode: Mode,
    /// the selected day of the week, 0 is monday
    pub day: usize,
}

/// What the editor gives for a event: the id when it is a change.
pub struct EventJob {
    pub id: Option<String>,
    /// the text as the editor started, to see if the text part changed
    pub before: String,
    /// what the editor does not show but the server gets on every change: busy/free and
    /// the categories of the event as it was, else they would be wiped
    pub show_as: mail::calendar::ShowAs,
    pub categories: Vec<String>,
}

/// Local midnight of the monday of the week of `ts`.
fn week_of(ts: i64) -> i64 {
    let day = Local.timestamp_opt(ts, 0).single().map_or_else(|| Local::now().date_naive(), |d| d.date_naive());
    let monday = day - Days::days(i64::from(day.weekday().num_days_from_monday()));
    midnight(monday)
}

pub(crate) fn midnight(d: NaiveDate) -> i64 {
    d.and_hms_opt(0, 0, 0)
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map_or(0, |t| t.timestamp())
}

pub(crate) fn local(ts: i64) -> NaiveDateTime {
    Local.timestamp_opt(ts, 0).single().map_or_else(|| Local::now().naive_local(), |d| d.naive_local())
}

impl App {
    /// K: to the calendar, the week of today the first time.
    pub fn open_calendar(&mut self) {
        if !self.allowed(Feature::Calendar) {
            return;
        }
        self.view = View::Calendar;
        if self.cal.start == 0 {
            self.go_today();
        } else {
            self.load_calendar();
        }
    }

    /// t: the week of today, today selected.
    fn go_today(&mut self) {
        let now = Local::now();
        self.cal.start = week_of(now.timestamp());
        self.cal.day = now.weekday().num_days_from_monday() as usize;
        self.cal.events.clear();
        self.load_calendar();
    }

    fn date_of(&self, day: usize) -> NaiveDate {
        local(self.cal.start).date() + Days::days(day as i64)
    }

    /// The events of the selected day, all day ones first.
    fn day_ids(&self) -> Vec<usize> {
        crate::cal_grid::of_day(&self.cal.events, self.date_of(self.cal.day))
    }

    /// After a load or a other day: the selection stays when it is on the day, else the
    /// first event of the day. The list has no day, there the first of the week.
    fn reselect(&mut self, keep: Option<String>) {
        let ids: Vec<usize> = if self.cal.mode == Mode::List {
            (0..self.cal.events.len()).collect()
        } else {
            self.day_ids()
        };
        let at = keep
            .and_then(|id| ids.iter().copied().find(|&i| self.cal.events[i].id == id))
            .or(ids.first().copied());
        self.cal.state.select(at);
    }

    /// h / l: a day back or further, over the edge of the week too.
    fn move_day(&mut self, by: i64) {
        let day = self.cal.day as i64 + by;
        if (0..7).contains(&day) {
            self.cal.day = day as usize;
            self.reselect(None);
        } else {
            self.cal.day = if day < 0 { 6 } else { 0 };
            self.shift_week(if day < 0 { -1 } else { 1 });
        }
    }

    /// j / k in the grid: the next or previous event of the selected day.
    fn step_event(&mut self, code: KeyCode) {
        let ids = self.day_ids();
        let at = self.cal.state.selected().and_then(|s| ids.iter().position(|&i| i == s));
        if let Some(i) = crate::keys::moved(code, at, ids.len()) {
            self.cal.state.select(Some(ids[i]));
        }
    }

    pub fn load_calendar(&mut self) {
        let (start, end) = (self.cal.start, self.cal.start + WEEK);
        if self.demo {
            self.cal.events = demo_events(start);
            self.reselect(None);
            return;
        }
        self.cal.loading = self.run(move |api| async move {
            let result = shown(mail::calendar::calendar_view(&api, start, end, None).await);
            Out::Events { start, result }
        });
    }

    pub fn got_events(&mut self, start: i64, result: Result<Vec<Event>, String>) {
        if start != self.cal.start {
            return;
        }
        self.cal.loading = false;
        match result {
            Ok(mut list) => {
                list.sort_by_key(|e| (e.start, !e.all_day));
                let keep = self.selected_event().map(|e| e.id.clone());
                self.cal.events = list;
                self.reselect(keep);
            }
            Err(e) => self.status = format!("calendar not loaded: {}", text::one_line(&e)),
        }
    }

    pub(crate) fn selected_event(&self) -> Option<&Event> {
        self.cal.state.selected().and_then(|i| self.cal.events.get(i))
    }

    pub fn calendar_key(&mut self, code: KeyCode) {
        let mode = self.cal.mode;
        if mode == Mode::List {
            if let Some(i) = crate::keys::moved(code, self.cal.state.selected(), self.cal.events.len()) {
                self.cal.state.select(Some(i));
                return;
            }
        } else if crate::keys::moved(code, Some(0), 2).is_some() {
            return self.step_event(code);
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.view = View::Mail,
            KeyCode::Char('v') => {
                let (next, name) = match mode {
                    Mode::Week => (Mode::Day, "one day"),
                    Mode::Day => (Mode::List, "the week as a list"),
                    Mode::List => (Mode::Week, "the week"),
                };
                self.cal.mode = next;
                let keep = self.selected_event().map(|e| e.id.clone());
                self.reselect(keep);
                self.status = format!("{name} (v changes it)");
            }
            KeyCode::Char('h') | KeyCode::Left if mode != Mode::List => self.move_day(-1),
            KeyCode::Char('l') | KeyCode::Right if mode != Mode::List => self.move_day(1),
            KeyCode::Char('n') if mode == Mode::Day => self.move_day(1),
            KeyCode::Char('p') if mode == Mode::Day => self.move_day(-1),
            KeyCode::Char('n') | KeyCode::Right | KeyCode::Char('l') => self.shift_week(1),
            KeyCode::Char('p') | KeyCode::Left | KeyCode::Char('h') => self.shift_week(-1),
            KeyCode::Char('t') => self.go_today(),
            KeyCode::Char('s') => self.load_calendar(),
            KeyCode::Char('c') => self.write_event(None),
            KeyCode::Enter => {
                if self.selected_event().is_some() {
                    self.overlay = Some(Overlay::Event { scroll: 0 });
                }
            }
            KeyCode::Char('e') => {
                let ev = self.selected_event().cloned();
                match ev {
                    Some(ev) if ev.is_organizer || ev.attendees.is_empty() => self.write_event(Some(ev)),
                    Some(_) => self.status = "only the organizer changes a meeting, y x m answer it".into(),
                    None => {}
                }
            }
            KeyCode::Char('d') => {
                if let Some(ev) = self.selected_event() {
                    let question = format!("Delete \"{}\"?", text::one_line(&ev.subject));
                    self.overlay = Some(Overlay::Ask { question, then: Then::DeleteEvent(ev.id.clone()) });
                }
            }
            KeyCode::Char('i') => self.open_ai(),
            KeyCode::Char('y') => self.answer(Response::Accepted),
            KeyCode::Char('x') => self.answer(Response::Declined),
            KeyCode::Char('m') => self.answer(Response::TentativelyAccepted),
            _ => {}
        }
    }

    fn shift_week(&mut self, by: i64) {
        // via the date, a week over a clock change is not 7 * 24 hours
        let d = local(self.cal.start).date() + Days::days(7 * by);
        self.cal.start = midnight(d);
        self.cal.events.clear();
        self.load_calendar();
    }

    fn answer(&mut self, response: Response) {
        let Some(ev) = self.selected_event().cloned() else { return };
        if !ev.can_answer() || ev.is_organizer {
            self.status = "this is no invitation to answer".into();
            return;
        }
        let what = match response {
            Response::Accepted => "accepted",
            Response::Declined => "declined",
            _ => "answered maybe",
        };
        if self.demo {
            if let Some(i) = self.cal.state.selected().filter(|&i| i < self.cal.events.len()) {
                self.cal.events[i].response = response;
            }
            self.status = format!("demo: {what}, only here");
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::calendar::respond(&api, &ev.id, response, "", true).await);
            Out::Done { what: what.into(), result, reload: Reload::Calendar }
        });
    }

    pub fn delete_event(&mut self, id: String) {
        if self.demo {
            self.cal.events.retain(|e| e.id != id);
            self.status = "demo: deleted, only here".into();
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::calendar::delete_event(&api, &id).await);
            Out::Done { what: "event deleted".into(), result, reload: Reload::Calendar }
        });
    }

    fn write_event(&mut self, ev: Option<Event>) {
        let text = match &ev {
            Some(e) => event_text(e),
            None => {
                // on the selected day: the next whole hour today, else 09:00
                let d = self.date_of(self.cal.day);
                let start = if d == Local::now().date_naive() {
                    (Local::now().timestamp() / 3600 + 1) * 3600
                } else {
                    midnight(d) + 9 * 3600
                };
                new_event_text(start)
            }
        };
        self.status = "event in the editor".into();
        let job = match ev {
            Some(e) => EventJob { id: Some(e.id), before: text.clone(), show_as: e.show_as, categories: e.categories },
            None => EventJob { id: None, before: text.clone(), show_as: Default::default(), categories: Vec::new() },
        };
        self.edit = Some(EditJob::Event { job, text });
    }

    /// The editor closed on a event.
    pub fn event_edited(&mut self, job: EventJob, text: &str) {
        if text == job.before {
            self.status = "nothing changed".into();
            return;
        }
        let new = match parse_event(text, &job.before) {
            Ok(n) => NewEvent { show_as: job.show_as, categories: job.categories.clone(), ..n },
            Err(e) => {
                self.status = format!("not saved: {}", text::one_line(&format!("{e:#}")));
                return;
            }
        };
        if self.demo {
            self.status = "demo: saved, only here".into();
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let (what, result) = match &job.id {
                Some(id) => ("event changed", mail::calendar::update_event(&api, id, &new).await),
                None => ("event made", mail::calendar::create_event(&api, &new).await.map(|_| ())),
            };
            Out::Done { what: what.into(), result: shown(result), reload: Reload::Calendar }
        });
    }
}

/// The time as the editor shows it: "2026-12-08 10:00", or only the date all day.
fn when(ts: i64, all_day: bool) -> String {
    if all_day {
        // all day is midnight utc on the server
        chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
    } else {
        local(ts).format("%Y-%m-%d %H:%M").to_string()
    }
}

/// under this line the text of the event (the first part of it for a change)
const TEXT_LINE: &str = "";

fn new_event_text(start: i64) -> String {
    format!(
        "Subject: \nStart: {}\nEnd: {}\nAll day: no\nLocation: \nAttendees: \nOnline meeting: no\nReminder: 15\n{TEXT_LINE}\n",
        when(start, false),
        when(start + 3600, false)
    )
}

fn event_text(e: &Event) -> String {
    // the end of a all day event is the day after, the editor shows the last day
    let end = if e.all_day { e.end - DAY } else { e.end };
    let people: Vec<String> = e.attendees.iter().map(|a| a.address.clone()).collect();
    format!(
        "Subject: {}\nStart: {}\nEnd: {}\nAll day: {}\nLocation: {}\nAttendees: {}\nOnline meeting: {}\nReminder: 15\n{TEXT_LINE}\n{}\n",
        text::one_line(&e.subject),
        when(e.start, e.all_day),
        when(end, e.all_day),
        if e.all_day { "yes" } else { "no" },
        text::one_line(&e.location),
        people.join(", "),
        if e.online_meeting_url.is_some() { "yes" } else { "no" },
        e.preview
    )
}

fn yes(v: &str) -> anyhow::Result<bool> {
    match v.trim().to_lowercase().as_str() {
        "yes" | "y" | "ja" | "true" => Ok(true),
        "no" | "n" | "nee" | "false" | "" => Ok(false),
        other => anyhow::bail!("yes or no, not {other:?}"),
    }
}

fn time_of(v: &str, all_day: bool, end: bool) -> anyhow::Result<i64> {
    let v = v.trim();
    if all_day {
        let d = NaiveDate::parse_from_str(v, "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("a date like 2026-12-08, not {v:?}"))?;
        // the last day is shown, the server wants the midnight after it
        let d = if end { d + Days::days(1) } else { d };
        return Ok(d.and_hms_opt(0, 0, 0).map_or(0, |t| t.and_utc().timestamp()));
    }
    let t = NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M")
        .map_err(|_| anyhow::anyhow!("a time like 2026-12-08 10:00, not {v:?}"))?;
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
        .ok_or_else(|| anyhow::anyhow!("{v} does not exist here (clock change)"))
}

/// The text of the editor to a event. `before` is how it started: the text part goes
/// only along when it changed (else the server keeps its own, with its layout).
fn parse_event(text: &str, before: &str) -> anyhow::Result<NewEvent> {
    let mut fields = std::collections::HashMap::new();
    let mut lines = text.lines();
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').ok_or_else(|| anyhow::anyhow!("no colon in {line:?}"))?;
        fields.insert(k.trim().to_lowercase(), v.trim().to_owned());
    }
    let body: Vec<&str> = lines.collect();
    let body = body.join("\n").trim().to_owned();
    let before_body = before.split_once("\n\n").map_or("", |(_, b)| b).trim();
    let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
    let all_day = yes(get("all day"))?;
    let attendees: Vec<String> = mail::split_addresses(get("attendees"));
    for a in &attendees {
        if mail::bare_address(a).is_none() {
            anyhow::bail!("not a mail address: {a}");
        }
    }
    let reminder = match get("reminder").trim() {
        "" | "no" | "none" => None,
        m => Some(m.parse::<u32>().map_err(|_| anyhow::anyhow!("reminder in minutes, not {m:?}"))?),
    };
    Ok(NewEvent {
        subject: get("subject").to_owned(),
        start: time_of(get("start"), all_day, false)?,
        end: time_of(get("end"), all_day, true)?,
        all_day,
        location: get("location").to_owned(),
        body_html: html_of(&body),
        keep_body: body == before_body,
        attendees,
        online_meeting: yes(get("online meeting"))?,
        reminder_minutes: reminder,
        ..NewEvent::default()
    })
}

/// Plain text as html: escaped, a new line stays a new line.
fn html_of(t: &str) -> String {
    let esc = t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    esc.lines().collect::<Vec<_>>().join("<br>")
}

/// utc midnight of day `n` of the week that starts at `start`
fn utc_day(start: i64, n: i64) -> i64 {
    let d = local(start).date() + Days::days(n);
    d.and_hms_opt(0, 0, 0).map_or(0, |t| t.and_utc().timestamp())
}

fn demo_events(start: i64) -> Vec<Event> {
    let make = |id: &str, subject: &str, day: i64, hour: i64, len: i64, invite: bool| Event {
        id: id.into(),
        subject: subject.into(),
        start: start + day * DAY + hour * 3600,
        end: start + day * DAY + (hour + len) * 3600,
        location: "Room 2".into(),
        organizer: if invite { "Lena Vos".into() } else { "Anna".into() },
        is_organizer: !invite,
        response: if invite { Response::NotResponded } else { Response::Organizer },
        ..Event::default()
    };
    vec![
        make("d1", "Team standup", 0, 9, 1, false),
        make("d2", "Budget Q1 review", 1, 14, 1, true),
        make("d3", "Lunch with Tom", 3, 12, 1, false),
        make("d4", "Call with the supplier", 1, 14, 2, false),
        Event {
            online_meeting_url: Some("https://teams.example.com/meet/sprint".into()),
            preview: "Agenda: the board, the open bugs and the demo.\nBoard: https://example.com/board".into(),
            ..make("d5", "Sprint planning", 2, 10, 2, false)
        },
        make("d6", "Dentist", 4, 16, 1, false),
        Event {
            id: "d7".into(),
            subject: "Office closed".into(),
            all_day: true,
            // all day is utc midnight, the day after as end
            start: utc_day(start, 4),
            end: utc_day(start, 5),
            is_organizer: true,
            ..Event::default()
        },
    ]
}

/// The calendar screen over `area`.
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let first = local(app.cal.start).date();
    let loading = if app.cal.loading { " (loading)" } else { "" };
    let title = format!("week of {}{loading}", first.format("%a %-d %b %Y"));
    let mode = app.cal.mode;
    if mode == Mode::List {
        return draw_list(f, app, area, &title);
    }
    // the details next to the grid when there is room for both
    let detail_w = match mode {
        Mode::Week if area.width >= 140 => 36,
        Mode::Day if area.width >= 90 => 44,
        _ => 0,
    };
    let [grid, right] = Layout::horizontal([Constraint::Min(20), Constraint::Length(detail_w)]).areas(area);
    // seven columns need room, a small terminal gets the selected day
    let week = mode == Mode::Week && grid.width >= 2 + 6 + 7 * 8;
    let (days, title): (Vec<usize>, String) = if week {
        ((0..7).collect(), title)
    } else {
        (vec![app.cal.day], format!("day{loading}"))
    };
    app.areas.events = crate::cal_grid::draw(f, &app.cal, grid, &days, &title);
    if detail_w > 0 {
        side_pane(f, app, right);
    }
}

/// The selected event next to the grid or the list, its links can be clicked.
fn side_pane(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = app.selected_event().map(detail_rows).unwrap_or_default();
    let mut scroll = 0;
    app.areas.links = crate::doc::draw(f, area, pane("event (enter opens)", false), &rows, &mut scroll);
}

/// The week as a list, the selected event next to it.
fn draw_list(f: &mut Frame, app: &mut App, area: Rect, title: &str) {
    let [left, right] = Layout::horizontal([Constraint::Percentage(55), Constraint::Min(20)]).areas(area);
    let title = title.to_owned();
    let mut last_day = None;
    let items: Vec<ListItem> = app
        .cal
        .events
        .iter()
        .map(|e| {
            let day = if e.all_day {
                chrono::DateTime::from_timestamp(e.start, 0).map(|d| d.date_naive())
            } else {
                Some(local(e.start).date())
            };
            let day_text = if day == last_day {
                " ".repeat(11)
            } else {
                day.map_or(String::new(), |d| format!("{:<11}", d.format("%a %-d %b")))
            };
            last_day = day;
            let time = if e.all_day {
                "all day    ".to_owned()
            } else {
                format!("{}-{} ", local(e.start).format("%H:%M"), local(e.end).format("%H:%M"))
            };
            let mark = if e.is_cancelled {
                "✕ "
            } else if e.response == Response::NotResponded && !e.is_organizer {
                "? "
            } else {
                "  "
            };
            ListItem::new(Line::from(vec![
                Span::styled(day_text, Style::default().fg(ACCENT)),
                Span::styled(time, Style::default().fg(DIM)),
                Span::styled(mark, Style::default().fg(ACCENT)),
                Span::styled(text::one_line(&e.subject), Style::default().fg(STRONG)),
            ]))
        })
        .collect();
    if items.is_empty() {
        let hint = if app.cal.loading { "loading…" } else { "nothing this week (n next, p back, c new)" };
        f.render_widget(Paragraph::new(Line::styled(hint, Style::default().fg(DIM))).block(pane(&title, true)), left);
    } else {
        let list = List::new(items)
            .block(pane(&title, true))
            .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
        f.render_stateful_widget(list, left, &mut app.cal.state);
        // where each event is, for the mouse
        let offset = app.cal.state.offset();
        let shown = usize::from(left.height.saturating_sub(2));
        app.areas.events = (offset..app.cal.events.len().min(offset + shown))
            .map(|i| (Rect::new(left.x + 1, left.y + 1 + (i - offset) as u16, left.width.saturating_sub(2), 1), i))
            .collect();
    }
    side_pane(f, app, right);
}

/// The event as text with its links: the meeting link, addresses in the place and the
/// text of the invitation.
pub(crate) fn detail_rows(e: &Event) -> Vec<Row> {
    let label = |k: &str| Piece::new(format!("{k:<11}"), Style::default().fg(DIM));
    let plain = Style::default();
    let mut out: Vec<Row> = vec![vec![Piece::new(
        text::one_line(&e.subject),
        Style::default().fg(STRONG).add_modifier(Modifier::BOLD),
    )]];
    let when = if e.all_day {
        "all day".to_owned()
    } else {
        format!("{} - {}", local(e.start).format("%a %-d %b %H:%M"), local(e.end).format("%H:%M"))
    };
    out.push(vec![label("when"), Piece::new(when, plain)]);
    if !e.location.trim().is_empty() {
        let mut row = vec![label("where")];
        row.extend(doc::linkify(&text::one_line(&e.location), plain));
        out.push(row);
    }
    if !e.organizer.trim().is_empty() {
        let mut who = text::one_line(&e.organizer);
        if !e.organizer_address.is_empty() {
            who = format!("{who} <{}>", text::one_line(&e.organizer_address));
        }
        out.push(vec![label("organizer"), Piece::new(who, plain)]);
    }
    let answer = match e.response {
        Response::Accepted => "accepted",
        Response::Declined => "declined",
        Response::TentativelyAccepted => "maybe",
        Response::NotResponded => "not answered yet (y x m)",
        Response::Organizer => "you organize it",
        Response::None => "",
    };
    if !answer.is_empty() {
        out.push(vec![label("you"), Piece::new(answer, plain)]);
    }
    if e.is_cancelled {
        out.push(vec![label("status"), Piece::new("cancelled", Style::default().fg(ACCENT))]);
    }
    if !e.attendees.is_empty() {
        let who: Vec<String> =
            e.attendees.iter().map(|a| if a.name.is_empty() { a.address.clone() } else { a.name.clone() }).collect();
        out.push(vec![label("people"), Piece::new(text::one_line(&who.join(", ")), plain)]);
    }
    if let Some(url) = &e.online_meeting_url {
        out.push(vec![
            label("online"),
            Piece { text: url.clone(), style: doc::link_style(), link: Some(url.clone()) },
        ]);
    }
    if !e.preview.trim().is_empty() {
        out.push(Vec::new());
        out.extend(text::clean(&e.preview).lines().map(|l| doc::linkify(l, plain)));
    }
    out
}

impl App {
    /// The open event: j/k scroll, the event keys work, esc closes.
    pub(crate) fn event_key(&mut self, code: KeyCode, scroll: u16) -> Option<Overlay> {
        let keep = |scroll| Some(Overlay::Event { scroll });
        match code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => None,
            KeyCode::Char('j') | KeyCode::Down => keep(scroll.saturating_add(1)),
            KeyCode::Char('k') | KeyCode::Up => keep(scroll.saturating_sub(1)),
            KeyCode::PageDown | KeyCode::Char(' ') => keep(scroll.saturating_add(10)),
            KeyCode::PageUp => keep(scroll.saturating_sub(10)),
            KeyCode::Char('e' | 'd' | 'i' | 'y' | 'x' | 'm') => {
                self.calendar_key(code);
                // d and i open their own box; an answer keeps the event open
                match self.overlay.take() {
                    Some(o) => Some(o),
                    None if matches!(code, KeyCode::Char('y' | 'x' | 'm')) => keep(scroll),
                    None => None,
                }
            }
            _ => keep(scroll),
        }
    }

    /// A click in the calendar: a event gets selected, a click on the selected one opens it.
    pub(crate) fn calendar_click(&mut self, col: u16, row: u16) {
        let Some(&(_, i)) = self.areas.events.iter().find(|(r, _)| crate::keys::inside(*r, col, row)) else {
            return;
        };
        if self.cal.state.selected() == Some(i) {
            self.overlay = Some(Overlay::Event { scroll: 0 });
            return;
        }
        self.cal.state.select(Some(i));
        // the day of that event is the selected day now, for h/l and j/k
        if let Some(d) = (0..7).find(|&d| crate::cal_grid::on_day(&self.cal.events[i], self.date_of(d)).is_some()) {
            self.cal.day = d;
        }
    }
}

/// The open event over the calendar, big, with clickable links.
pub(crate) fn draw_event(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(Overlay::Event { scroll }) = app.overlay else { return };
    let rows = app.selected_event().map(detail_rows).unwrap_or_default();
    let r = crate::ui::centered(area, area.width.saturating_sub(4).min(100), area.height.saturating_sub(2));
    f.render_widget(ratatui::widgets::Clear, r);
    let mut scroll = scroll;
    app.areas.links = doc::draw(f, r, pane("event", true), &rows, &mut scroll);
    app.overlay = Some(Overlay::Event { scroll });
}

/// keys at the bottom of a open event
pub const EVENT_KEYS: &[Hint] = &[
    ("j/k", "scroll", None),
    ("e", "change", Some(KeyCode::Char('e'))),
    ("y", "accept", Some(KeyCode::Char('y'))),
    ("x", "decline", Some(KeyCode::Char('x'))),
    ("m", "maybe", Some(KeyCode::Char('m'))),
    ("d", "delete", Some(KeyCode::Char('d'))),
    ("i", "AI", Some(KeyCode::Char('i'))),
    ("esc", "close", Some(KeyCode::Esc)),
];

/// keys at the bottom of the calendar
pub const KEYS: &[Hint] = &[
    ("j/k", "event", None),
    ("h/l", "day", None),
    ("n/p", "next, back", None),
    ("enter", "open", Some(KeyCode::Enter)),
    ("v", "week/day/list", Some(KeyCode::Char('v'))),
    ("t", "today", Some(KeyCode::Char('t'))),
    ("c", "new", Some(KeyCode::Char('c'))),
    ("e", "change", Some(KeyCode::Char('e'))),
    ("d", "delete", Some(KeyCode::Char('d'))),
    ("i", "AI", Some(KeyCode::Char('i'))),
    ("y", "accept", Some(KeyCode::Char('y'))),
    ("x", "decline", Some(KeyCode::Char('x'))),
    ("m", "maybe", Some(KeyCode::Char('m'))),
    ("esc", "mail", Some(KeyCode::Esc)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_event_text_goes_to_a_event_and_back() {
        let t = "Subject: Plan\nStart: 2026-12-08 10:00\nEnd: 2026-12-08 11:30\nAll day: no\nLocation: Room 2\nAttendees: a@b.com\nOnline meeting: yes\nReminder: 10\n\nbring <notes> & coffee\n";
        let e = parse_event(t, "").unwrap();
        assert_eq!(e.subject, "Plan");
        assert_eq!(e.end - e.start, 5400);
        assert_eq!(e.attendees, ["a@b.com"]);
        assert!(e.online_meeting);
        assert_eq!(e.reminder_minutes, Some(10));
        assert_eq!(e.body_html, "bring &lt;notes&gt; &amp; coffee");
        assert!(!e.keep_body);
    }

    #[test]
    fn all_day_ends_the_midnight_after_the_last_day() {
        let t = "Subject: Off\nStart: 2026-12-24\nEnd: 2026-12-26\nAll day: yes\n\n";
        let e = parse_event(t, t).unwrap();
        assert!(e.all_day);
        assert_eq!(e.end - e.start, 3 * DAY);
        assert_eq!(e.start.rem_euclid(DAY), 0);
        assert!(e.keep_body, "the text did not change");
    }

    #[test]
    fn wrong_fields_are_refused() {
        assert!(parse_event("Start: tomorrow\n\n", "").is_err());
        assert!(parse_event("Start: 2026-12-08 10:00\nEnd: 2026-12-08 11:00\nAttendees: jan\n\n", "").is_err());
        assert!(parse_event("Start: 2026-12-08 10:00\nEnd: 2026-12-08 11:00\nAll day: maybe\n\n", "").is_err());
    }

    #[test]
    fn a_week_starts_on_monday_midnight() {
        let wed = midnight(NaiveDate::from_ymd_opt(2026, 12, 9).unwrap()) + 3600 * 15;
        let mon = week_of(wed);
        assert_eq!(local(mon).date(), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(local(mon).time(), chrono::NaiveTime::from_hms_opt(0, 0, 0).unwrap());
    }
}
