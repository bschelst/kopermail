// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar (K): one week as a list, the selected event next to it. c makes an
//! event and e changes one, both in the editor as header lines like a mail; d deletes,
//! y / x / m answer a invitation (accept, decline, maybe), with shift the whole series.
//! C shows the other calendars of the account too.

use chrono::{Datelike, Duration as Days, Local, NaiveDate, NaiveDateTime, TimeZone};
use mail::calendar::{Event, NewEvent, Response, Scope, ShowAs};
use mail::recurrence::{Recurrence, Repeat};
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
use event_text::*;

mod event_text;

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
    /// also the other calendars of the account, not only the own one
    pub all: bool,
    /// counts the events that were asked for the editor, only the last one may open
    pub opening: u64,
}

/// What d wants to remove, the answer of the question decides how much.
#[derive(Clone)]
pub struct Removal {
    pub id: String,
    /// the id of the whole series when the event repeats
    pub series: Option<String>,
    /// you organize it and there are people on it: they get a message
    pub tell: bool,
}

impl Removal {
    fn of(e: &Event) -> Self {
        Self {
            id: e.id.clone(),
            series: if e.in_series() { e.target_id(Scope::Series).map(str::to_owned) } else { None },
            tell: e.is_organizer && !e.is_cancelled && !e.attendees.is_empty(),
        }
    }

    /// The same removal, but for all of the series.
    pub fn whole(self) -> Self {
        Self { id: self.series.clone().unwrap_or(self.id), ..self }
    }

    fn question(&self, subject: &str) -> String {
        let what = if self.tell { "Cancel the meeting" } else { "Delete" };
        let only = if self.series.is_some() { " It repeats, y is only this one." } else { "" };
        let tell = if self.tell { " The people on it get a message." } else { "" };
        format!("{what} \"{}\"?{only}{tell}", text::one_line(subject))
    }
}

/// What the editor gives for a event: the id when it is a change.
pub struct EventJob {
    pub id: Option<String>,
    /// the text as the editor started, to see if the text part changed
    pub before: String,
    /// the text that was refused and is open again
    pub refused: Option<String>,
    /// who is optional, the text does not say it
    pub kinds: Vec<(String, mail::calendar::AttendeeKind)>,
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
        let all = self.cal.all;
        self.cal.loading = self.run(move |api| async move {
            let result = shown(view(&api, start, end, all).await);
            Out::Events { start, all, result }
        });
    }

    /// `all` as it was asked: the answer of before a C is not for this screen anymore.
    pub fn got_events(&mut self, start: i64, all: bool, result: Result<Vec<Event>, String>) {
        if start != self.cal.start || all != self.cal.all {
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
                    Some(ev) if ev.is_organizer || ev.attendees.is_empty() => self.change_event(ev),
                    Some(_) => self.status = "only the organizer changes a meeting, y x m answer it".into(),
                    None => {}
                }
            }
            KeyCode::Char('d') => {
                if let Some(ev) = self.selected_event() {
                    let r = Removal::of(ev);
                    let question = r.question(&ev.subject);
                    self.overlay = Some(Overlay::Ask { question, then: Then::DeleteEvent(r) });
                }
            }
            KeyCode::Char('i') => self.open_ai(),
            KeyCode::Char('C') => {
                self.cal.all = !self.cal.all;
                self.status = if self.cal.all { "all calendars" } else { "only your own calendar" }.into();
                self.load_calendar();
            }
            KeyCode::Char('y') => self.answer(Response::Accepted, Scope::This),
            KeyCode::Char('x') => self.answer(Response::Declined, Scope::This),
            KeyCode::Char('m') => self.answer(Response::TentativelyAccepted, Scope::This),
            KeyCode::Char('Y') => self.answer(Response::Accepted, Scope::Series),
            KeyCode::Char('X') => self.answer(Response::Declined, Scope::Series),
            KeyCode::Char('M') => self.answer(Response::TentativelyAccepted, Scope::Series),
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

    fn answer(&mut self, response: Response, scope: Scope) {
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
        let target = if scope == Scope::Series && !ev.in_series() { None } else { ev.target_id(scope) };
        let Some(id) = target.map(str::to_owned) else {
            self.status = "this event does not repeat, y x m answer it".into();
            return;
        };
        let what = if scope == Scope::Series { format!("{what}, the whole series") } else { what.to_owned() };
        if self.demo {
            for e in self.cal.events.iter_mut().filter(|e| e.id == id || e.series_master_id == id) {
                e.response = response;
            }
            self.status = format!("demo: {what}, only here");
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::calendar::respond(&api, &id, response, "", true).await);
            Out::Done { what, result, reload: Reload::Calendar }
        });
    }

    pub fn delete_event(&mut self, r: Removal) {
        let Removal { id, tell, .. } = r;
        if self.demo {
            // the whole series goes by the id of its first one
            self.cal.events.retain(|e| e.id != id && e.series_master_id != id);
            self.status = "demo: deleted, only here".into();
            return;
        }
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            // with people on it a cancel, a plain delete would leave them waiting
            let (what, result) = if tell {
                ("meeting cancelled", mail::calendar::cancel_event(&api, &id, "").await)
            } else {
                ("event deleted", mail::calendar::delete_event(&api, &id).await)
            };
            let result = shown(result);
            Out::Done { what: what.into(), result, reload: Reload::Calendar }
        });
    }

    /// The list only has the start of the description, and saving that would cut the rest
    /// off. So the whole text first, then the editor.
    fn change_event(&mut self, ev: Event) {
        if self.demo {
            return self.write_event(Some(ev));
        }
        self.cal.opening += 1;
        let turn = self.cal.opening;
        let Some(e) = self.engine_ready() else { return };
        e.job(move |api| async move {
            let result = shown(mail::calendar::event_body(&api, &ev.id).await);
            Out::EventText { turn, ev: Box::new(ev), result }
        });
        self.status = "reading the event".into();
    }

    pub fn got_event_text(&mut self, turn: u64, ev: Event, result: Result<String, String>) {
        // e was pressed again after this one. Opening both gave the editor a second time,
        // with the event like it was before the change
        if turn != self.cal.opening {
            return;
        }
        let html = match result {
            Ok(html) => html,
            Err(e) => {
                self.status = format!("event not opened: {}", text::one_line(&e));
                return;
            }
        };
        // something else is in the editor, or the user went on
        let moved = self.selected_event().is_none_or(|s| s.id != ev.id);
        if moved || self.writing() || self.edit.is_some() || self.view != View::Calendar {
            self.status = "event not opened, press e on it again".into();
            return;
        }
        self.write_event(Some(with_whole_text(ev, &html)));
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
            Some(e) => EventJob {
                kinds: mail::calendar::kinds_of(&e.attendees),
                id: Some(e.id),
                before: text.clone(),
                refused: None,
            },
            None => EventJob { id: None, before: text.clone(), refused: None, kinds: Vec::new() },
        };
        self.edit = Some(EditJob::Event { job, text });
    }

    /// The editor opens again with what was typed and the reason on top.
    fn event_again(&mut self, job: EventJob, text: &str, why: &str) {
        self.status = format!("not saved: {}", text::one_line(why));
        let job = EventJob { refused: Some(text.to_owned()), ..job };
        self.edit = Some(EditJob::Event { job, text: text::with_problem(text, why) });
    }

    /// The editor closed on a event.
    pub fn event_edited(&mut self, job: EventJob, text: &str) {
        let text = text::without_problem(text);
        if text == job.before {
            self.status = "nothing changed".into();
            return;
        }
        // closed again without a repair: the way out
        if job.refused.as_deref() == Some(text) {
            self.status = "event not saved".into();
            return;
        }
        let mut new = match parse_event(text, &job.before) {
            Ok(n) => n,
            Err(e) => return self.event_again(job, text, &format!("{e:#}")),
        };
        new.kinds.clone_from(&job.kinds);
        // the server makes a series only of a new event
        if job.id.is_some() && new.recurrence.is_some() {
            return self.event_again(job, text, "repeat is only for a new event");
        }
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

/// The html of a description as text that can be saved again. The text for reading is
/// folded at a width and has footnotes and table lines, after a save all that was in the
/// event and a long link was broken.
fn edit_text(html: &str) -> String {
    let doc = richtext::from_html(html);
    let mut number = 0;
    let line = |b: &richtext::Block| {
        number = if b.kind == richtext::Kind::Numbered { number + 1 } else { 0 };
        let mark = match b.kind {
            richtext::Kind::Bullet => "- ".to_owned(),
            richtext::Kind::Numbered => format!("{number}. "),
            _ => String::new(),
        };
        mark + &edit_line(b)
    };
    doc.blocks.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn edit_line(b: &richtext::Block) -> String {
    let mut out = String::new();
    // a link with a bold word in it is more than one run
    for part in b.runs.chunk_by(|a, b| a.style.link == b.style.link) {
        let words: String = part.iter().map(|r| r.text.replace(richtext::IMAGE_CHAR, "")).collect();
        out.push_str(&words);
        if let Some(url) = part[0].style.link.as_deref()
            && url.trim_start_matches("mailto:") != words.trim()
        {
            out.push_str(&format!(" <{url}>"));
        }
    }
    out
}

fn with_whole_text(ev: Event, html: &str) -> Event {
    let preview = text::clean(edit_text(html).trim());
    Event { preview, ..ev }
}

/// The events of the own calendar, with `all` of the other ones too. A other one that
/// fails (a shared one that is gone) does not hide the rest.
async fn view(api: &impl mail::MailApi, start: i64, end: i64, all: bool) -> anyhow::Result<Vec<Event>> {
    let mut out = mail::calendar::calendar_view(api, start, end, None).await?;
    if !all {
        return Ok(out);
    }
    let others = mail::calendar::calendars(api).await.unwrap_or_else(|e| {
        tracing::warn!("list of calendars not loaded: {e:#}");
        Vec::new()
    });
    for c in others.into_iter().filter(|c| !c.is_default) {
        match mail::calendar::calendar_view(api, start, end, Some(&c.id)).await {
            Ok(list) => out.extend(list),
            Err(e) => tracing::warn!("calendar not loaded: {e:#}"),
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|e| seen.insert(e.id.clone()));
    Ok(out)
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
        Event { series_master_id: "s1".into(), ..make("d1", "Team standup", 0, 9, 1, false) },
        Event { series_master_id: "s1".into(), ..make("d8", "Team standup", 2, 9, 1, false) },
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
    if e.in_series() {
        out.push(vec![label("repeats"), Piece::new("yes, Y X M answer the whole series", plain)]);
    }
    if !e.categories.is_empty() {
        out.push(vec![label("categories"), Piece::new(text::one_line(&e.categories.join(", ")), plain)]);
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
            KeyCode::Char('e' | 'd' | 'i' | 'y' | 'x' | 'm' | 'Y' | 'X' | 'M') => {
                self.calendar_key(code);
                // d and i open their own box; an answer keeps the event open
                match self.overlay.take() {
                    Some(o) => Some(o),
                    None if matches!(code, KeyCode::Char('y' | 'x' | 'm' | 'Y' | 'X' | 'M')) => keep(scroll),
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
    ("C", "all calendars", Some(KeyCode::Char('C'))),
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
    fn one_changed_word_keeps_the_rest_of_a_long_description() {
        let words: Vec<String> = (0..300).map(|i| format!("word{i}")).collect();
        let short = Event { preview: "word0 word1".into(), start: 36000, end: 39600, ..Event::default() };
        let t = event_text(&with_whole_text(short, &format!("<p>{}</p>", words.join(" "))));
        assert!(parse_event(&t, &t).unwrap().keep_body);
        let n = parse_event(&t.replace("word7 ", "other "), &t).unwrap();
        assert!(!n.keep_body && n.body_html.contains("other"));
        assert!(words.iter().filter(|w| *w != "word7").all(|w| n.body_html.contains(w.as_str())));
    }

    #[test]
    fn a_description_in_the_editor_has_whole_links_and_no_drawing() {
        let url = format!("https://example.com/join/{}", "a".repeat(300));
        let html = format!(
            "<p>Hi <b>all</b></p><p><a href=\"{url}\">Join <b>now</b></a> or <a href=\"{url}\">{url}</a></p>\
             <ul><li>one</li></ul><ol><li>first</li><li>second</li></ol><table><tr><td>left</td><td>right</td></tr></table><p>{}</p>",
            "long ".repeat(100).trim()
        );
        let t = edit_text(&html);
        assert!(t.starts_with("Hi all\n"), "{t}");
        assert!(t.contains(&format!("Join now <{url}> or {url}\n")), "{t}");
        assert!(t.contains("- one\n1. first\n2. second\n") && t.contains("left") && t.contains("right"), "{t}");
        assert!(t.contains("long ".repeat(100).trim()));
        assert!(!t.contains('─') && !t.contains("**") && !t.contains("[1]"), "{t}");
        assert_eq!(edit_text("<html><body></body></html>").trim(), "");
    }

    #[test]
    fn a_changed_event_keeps_its_reminder_and_labels() {
        let e = Event {
            subject: "Plan".into(),
            start: midnight(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()) + 36000,
            end: midnight(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()) + 39600,
            show_as: ShowAs::Free,
            categories: vec!["Red".into(), "Work".into()],
            ..Event::default()
        };
        let t = event_text(&e);
        let n = parse_event(&t, &t).unwrap();
        assert!(n.keep_reminder && n.keep_body);
        assert_eq!(n.show_as, ShowAs::Free);
        assert_eq!(n.categories, ["Red", "Work"]);
        assert!(n.recurrence.is_none());
        let n = parse_event(&t.replace("Reminder: keep", "Reminder: 5"), &t).unwrap();
        assert_eq!((n.keep_reminder, n.reminder_minutes), (false, Some(5)));
    }

    #[test]
    fn repeat_makes_a_series() {
        let t = |r: &str, u: &str| {
            format!("Start: 2026-12-08 10:00\nEnd: 2026-12-08 11:00\nRepeat: {r}\nUntil: {u}\n\n")
        };
        let r = parse_event(&t("weekly", "2026-12-31"), "").unwrap().recurrence.unwrap();
        assert_eq!(r.repeat, Repeat::Weekly);
        assert_eq!(r.until, NaiveDate::from_ymd_opt(2026, 12, 31));
        assert_eq!(r.local_start.to_string(), "2026-12-08 10:00:00");
        assert!(parse_event(&t("no", ""), "").unwrap().recurrence.is_none());
        assert!(parse_event(&t("no", "2026-12-31"), "").is_err(), "until without repeat");
        assert!(parse_event(&t("weekly", "2026-12-01"), "").is_err(), "ends before it starts");
        assert!(parse_event(&t("sometimes", ""), "").is_err());
    }

    #[test]
    fn a_meeting_with_people_is_cancelled_and_a_series_can_go_whole() {
        let mut e = Event { id: "o1".into(), series_master_id: "s1".into(), is_organizer: true, ..Event::default() };
        assert!(!Removal::of(&e).tell, "nobody to tell");
        e.attendees.push(mail::calendar::Attendee::default());
        let r = Removal::of(&e);
        assert!(r.tell);
        assert!(r.question("Plan").contains("only this one"));
        assert_eq!(r.id, "o1");
        assert_eq!(r.whole().id, "s1");
        e.is_organizer = false;
        assert!(!Removal::of(&e).tell, "a invitation of someone else just goes");
    }

    #[test]
    fn a_week_starts_on_monday_midnight() {
        let wed = midnight(NaiveDate::from_ymd_opt(2026, 12, 9).unwrap()) + 3600 * 15;
        let mon = week_of(wed);
        assert_eq!(local(mon).date(), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(local(mon).time(), chrono::NaiveTime::from_hms_opt(0, 0, 0).unwrap());
    }
}
