// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar of the account: day, work week, week and month like outlook web, events
//! from the server, answering invites and a simple new-event form.

mod cache;
mod day_items;
mod drag;
mod fit;
pub(crate) mod form;
mod holidays;
mod ics;
mod layout;
mod menu;
mod people;
mod schedule;
mod ribbon;
mod teams;
mod view;
mod work_shade;
mod zones;

pub use view::hour_h;
pub(crate) use view::check_box;

use chrono::{Datelike as _, Duration as Days, Local, NaiveDate, TimeZone as _};
use gpui::Context;
use mail::calendar::{Calendar, Event, Response, Scope};
use session::SessionHandle;

use crate::state::Shell;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CalMode {
    Day,
    WorkWeek,
    #[default]
    Week,
    Month,
}

impl CalMode {
    /// The name in settings.json.
    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::WorkWeek => "workweek",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    /// From settings.json; anything else is the week.
    pub fn from_name(name: &str) -> Self {
        match name {
            "day" => Self::Day,
            "workweek" => Self::WorkWeek,
            "month" => Self::Month,
            _ => Self::Week,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::WorkWeek => "Work week",
            Self::Week => "Week",
            Self::Month => "Month",
        }
    }
}

/// calendars shown in "My calendars" before "Show all"
pub const CALENDARS_FOLDED: usize = 8;
/// a hard cap on the list, a mailbox with hundreds of shared calendars stays usable
pub const MAX_CALENDARS_SHOWN: usize = 300;
/// only this many calendars are switched on at first, each is a request
pub const CALENDARS_ON_AT_FIRST: usize = 10;

/// how long the calendar of another account may take before the week shows without it
pub(crate) const OTHER_ACCOUNT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The Filter of the calendar ribbon, like outlook.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalFilter {
    pub hide_declined: bool,
    pub hide_canceled: bool,
    pub only: Only,
    /// only events with this category
    pub category: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Only {
    #[default]
    All,
    /// with other people
    Meetings,
    /// only you
    Appointments,
}

impl CalFilter {
    pub fn keeps(&self, e: &Event) -> bool {
        if self.hide_declined && e.response == Response::Declined {
            return false;
        }
        if self.hide_canceled && e.is_cancelled {
            return false;
        }
        let meeting = !e.attendees.is_empty();
        match self.only {
            Only::Meetings if !meeting => return false,
            Only::Appointments if meeting => return false,
            _ => {}
        }
        self.category
            .as_ref()
            .is_none_or(|c| e.categories.iter().any(|x| x == c))
    }

    pub fn is_on(&self) -> bool {
        *self != Self::default()
    }
}

#[derive(Default)]
pub struct CalState {
    pub mode: CalMode,
    /// the day the view is about, the range is computed from it
    pub anchor: Option<NaiveDate>,
    /// what the view shows: `all` with the filter applied
    pub events: Vec<Event>,
    /// every event of the range, as it came from the server
    pub all: Vec<Event>,
    /// the events of the caldav calendars in the range, made from the local copy
    pub dav: Vec<Event>,
    pub filter: CalFilter,
    /// the range the events are for, unix utc
    pub loaded: Option<(i64, i64)>,
    pub loading: bool,
    pub error: Option<String>,
    /// the event opened in the details panel
    pub open: Option<String>,
    pub form: Option<form::EventForm>,
    /// set when the grid must scroll to the morning (first show)
    pub scrolled: bool,
    pub scroll: gpui::ScrollHandle,
    /// the calendars of the account, empty until they came
    pub calendars: Vec<Calendar>,
    /// split view: the shown calendars side by side, one column each, for one day
    pub split: bool,
    /// calendars switched off in "My calendars"
    pub hidden: std::collections::HashSet<String>,
    /// "Show all" in My calendars
    pub all_calendars: bool,
    /// the half hours selected in the time grid, on one day
    pub slot: Option<drag::SlotRange>,
    /// the mouse is held on the grid after a press on an empty slot
    pub slot_press: Option<drag::SlotPress>,
    /// an event being dragged to an other time
    pub drag: Option<drag::Drag>,
    /// the calendar cache of the account, read from the store once, see cache.rs
    pub cache: Option<(String, cache::CalCache)>,
    /// the saved view (work week...) was put back, see open_calendar
    pub mode_restored: bool,
    /// accounts hidden with a click in the legend: an account id, "" for the open one
    pub hidden_accounts: std::collections::HashSet<String>,
    /// "My calendars" and "Accounts" in the left pane folded shut
    pub calendars_folded: bool,
    /// first and last work day (0 monday), from the settings: the span of the work week
    pub work_span: Option<(u8, u8)>,
    pub accounts_folded: bool,
    /// the holidays row in "My calendars" switched off: no holiday chips in the grid
    pub holidays_hidden: bool,
    /// width of the day grid at the last paint, for short day names
    pub grid_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// the list of a "+N" block that is open
    pub more: Option<MoreOpen>,
}

/// An open "+N" list: in which day column, where, and the events that had no room.
#[derive(Debug, Clone, PartialEq)]
pub struct MoreOpen {
    pub day: NaiveDate,
    pub only: Option<String>,
    /// minutes after midnight of the "+N" block
    pub start: f32,
    pub ids: Vec<String>,
}

/// the calendar id of an event from another account: acct:<account id>
pub fn foreign_account(calendar_id: &str) -> Option<&str> {
    calendar_id.strip_prefix("acct:")
}

impl CalState {
    pub fn anchor(&self) -> NaiveDate {
        self.anchor.unwrap_or_else(|| Local::now().date_naive())
    }

    /// First and last day shown (last one included).
    pub fn days(&self) -> (NaiveDate, NaiveDate) {
        // the work week from the first to the last work day in the settings
        if let (CalMode::WorkWeek, Some((a, b))) = (self.mode, self.work_span) {
            let m = monday(self.anchor());
            return (m + Days::days(i64::from(a)), m + Days::days(i64::from(b)));
        }
        range(self.mode, self.anchor())
    }

    pub fn open_event(&self) -> Option<&Event> {
        let id = self.open.as_deref()?;
        self.events.iter().find(|e| e.id == id)
    }
}

/// Monday of the week of `d`, outlook starts the week on monday here.
pub fn monday(d: NaiveDate) -> NaiveDate {
    d - Days::days(i64::from(d.weekday().num_days_from_monday()))
}

pub fn range(mode: CalMode, d: NaiveDate) -> (NaiveDate, NaiveDate) {
    match mode {
        CalMode::Day => (d, d),
        CalMode::WorkWeek => (monday(d), monday(d) + Days::days(4)),
        CalMode::Week => (monday(d), monday(d) + Days::days(6)),
        CalMode::Month => {
            // six full weeks from the monday on or before the first of the month
            let first = d.with_day(1).unwrap_or(d);
            let start = monday(first);
            (start, start + Days::days(41))
        }
    }
}

/// Local midnight of a day as unix seconds. A day without a midnight (a dst gap at
/// 00:00) takes the earliest time there is.
pub fn local_midnight(d: NaiveDate) -> i64 {
    let naive = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map_or_else(|| naive.and_utc().timestamp(), |t| t.timestamp())
}

/// The preview of an invite as plain text: the long ____ lines of teams invites go,
/// runs of spaces become one.
pub fn clean_preview(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut underscores = 0;
    for c in text.chars() {
        if c == '_' {
            underscores += 1;
            continue;
        }
        if underscores > 0 {
            if underscores < 4 {
                out.extend(std::iter::repeat_n('_', underscores));
            } else if !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            underscores = 0;
        }
        out.push(c);
    }
    let lines: Vec<String> = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// Like place_day, only the events of one calendar (split view); ids stay the indexes
/// of `events`.
pub fn place_day_in(
    events: &[Event],
    day_start: i64,
    calendar: Option<&str>,
    width: f32,
) -> layout::DayLayout {
    let keep = |e: &Event| calendar.is_none_or(|c| e.calendar_id == c);
    place_where(events, day_start, width, keep)
}

/// Lay out the timed events of one day column of `width` px. `day_start` is local
/// midnight in unix seconds. The ids in the layout are indexes in `events`.
#[cfg(test)]
pub fn place_day(events: &[Event], day_start: i64, width: f32) -> layout::DayLayout {
    place_where(events, day_start, width, |_| true)
}

fn place_where(
    events: &[Event],
    day_start: i64,
    width: f32,
    keep: impl Fn(&Event) -> bool,
) -> layout::DayLayout {
    let day_end = day_start + 24 * 3600;
    let spans: Vec<layout::Span> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| keep(e) && !e.all_day && e.start < day_end && e.end > day_start)
        .map(|(i, e)| {
            let s = (e.start.max(day_start) - day_start) as f32 / 60.;
            // a zero minute event still gets a line to click
            let end = (e.end.min(day_end) - day_start) as f32 / 60.;
            layout::Span {
                id: i,
                start: s,
                end: end.max(s + 15.),
            }
        })
        .collect();
    layout::lay_out(&spans, width, layout::MIN_BLOCK, layout::LONG_MIN)
}

/// All day events (and the ones longer than a day) that touch this day.
pub fn all_day_on(events: &[Event], day_start: i64) -> Vec<usize> {
    let day_end = day_start + 24 * 3600;
    events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.all_day && e.start < day_end && e.end > day_start)
        .map(|(i, _)| i)
        .collect()
}

impl Shell {
    pub fn open_calendar(&mut self, cx: &mut Context<Self>) {
        self.view = crate::state::View::Calendar;
        // the view of last time, once per run (and after a switch of account)
        if !self.cal.mode_restored {
            self.cal.mode_restored = true;
            self.cal.mode = CalMode::from_name(&self.settings.general.calendar_view);
        }
        // imap and pop have no calendars on the server, asking gave a "not available" error
        if self.cal.calendars.is_empty()
            && self.handle.is_some()
            && !self.kind_of(&self.active_id).is_mail_server()
        {
            self.server(
                "Loading the calendars",
                |h| async move { mail::calendar::calendars(&h).await },
                |shell, list, cx| {
                    // a long list: the first ones on, the rest off until picked
                    shell.cal.hidden = list
                        .iter()
                        .skip(CALENDARS_ON_AT_FIRST)
                        .map(|c| c.id.clone())
                        .collect();
                    shell.cal.calendars = list;
                    shell.load_calendar(true, cx);
                },
                cx,
            );
        }
        self.load_calendar(false, cx);
        cx.notify();
    }

    /// Switch one calendar on or off in "My calendars".
    /// A new calendar of your own: its name, then made on the server.
    pub fn ask_new_calendar(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.ask_text(
            "New calendar",
            "It shows under My calendars, also in Outlook on the web.",
            "Name of the calendar",
            "Make calendar",
            |s, name, cx| {
                s.server(
                    "Making the calendar",
                    move |h| async move { mail::calendar::create_calendar(&h, &name).await },
                    |shell, c: mail::calendar::Calendar, cx| {
                        shell.notice = Some(format!("Calendar \"{}\" made", c.name));
                        shell.load_calendar(true, cx);
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    /// Remove an own calendar, after a question: its events go with it.
    pub fn ask_remove_calendar(&mut self, c: mail::calendar::Calendar, cx: &mut Context<Self>) {
        let name = c.name.clone();
        self.ask(
            format!("Remove the calendar \"{name}\"?"),
            "All its events go too, also in Outlook on the web.",
            "Remove",
            true,
            move |s, cx| {
                s.server(
                    "Removing the calendar",
                    move |h| async move { mail::calendar::delete_calendar(&h, &c).await },
                    |shell, _, cx| {
                        shell.notice = Some("Calendar removed".into());
                        shell.load_calendar(true, cx);
                    },
                    cx,
                );
            },
            cx,
        );
        cx.notify();
    }

    pub fn toggle_calendar(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.cal.hidden.remove(&id) {
            self.cal.hidden.insert(id);
        }
        self.load_calendar(true, cx);
        cx.notify();
    }

    /// Load the events of the range on screen, unless they are there already.
    pub fn load_calendar(&mut self, force: bool, cx: &mut Context<Self>) {
        // the work days can have changed in the settings
        let wd = &self.settings.general.work_days;
        self.cal.work_span = wd.iter().min().zip(wd.iter().max()).map(|(a, b)| (*a, *b));
        let (first, last) = self.cal.days();
        let start = local_midnight(first);
        let end = local_midnight(last + Days::days(1));
        if !force && self.cal.loaded == Some((start, end)) {
            return;
        }
        // the caldav calendars come from the local copy, right away
        self.dav_fill_calendar(start, end);
        // the calendars that are on, or the default one while the list is not there
        let ids: Vec<Option<String>> = if self.cal.calendars.is_empty() {
            vec![None]
        } else {
            self.cal
                .calendars
                .iter()
                .filter(|c| !self.cal.hidden.contains(&c.id))
                .map(|c| Some(c.id.clone()))
                .collect()
        };
        // the other accounts too, unless only this one is asked
        let other_accounts: Vec<(String, session::SessionHandle)> =
            if !self.settings.general.combined_calendar {
                Vec::new()
            } else {
                self.others
                    .iter()
                    // only the signed in ones, the rest would only wait for a token
                    .filter(|o| matches!(o.session, outlook_core::SessionState::Ready { .. }))
                    // an imap account has no calendar: asking it only gave a warning
                    // line on the terminal every time the week was drawn
                    .filter(|o| !o.kind.is_mail_server())
                    // with groups: only the group the calendar is set to (or the switcher)
                    .filter(|o| self.in_calendar_group(&o.id))
                    .filter_map(|o| o.handle.clone().map(|h| (o.id.clone(), h)))
                    .collect()
            };
        if self.demo {
            // made-up events the first time, after that the list stays: the events
            // saved in the demo live only there
            if self.cal.all.is_empty() && self.cal.loaded.is_none() {
                self.cal.all = crate::demo::calendar_events(chrono::Utc::now().timestamp());
            }
            // "My calendars" and the split view were empty in the demo, its one calendar
            if self.cal.calendars.is_empty() {
                self.cal.calendars = crate::demo::calendars();
            }
            self.cal.loaded = Some((start, end));
            self.cal.error = None;
            self.cal.apply_filter();
            // a calendar switched off in My calendars: its events go from the grid too
            let hidden = self.cal.hidden.clone();
            self.cal.events.retain(|e| !hidden.contains(&e.calendar_id));
            return;
        }
        // the cached week right away; a forced reload (after a change) keeps what is on
        // screen, that is newer than the cache
        let cached = (!force || self.cal.all.is_empty()) && self.show_cached_range(start, end);
        if self.handle.is_none() && !self.dav_calendars().is_empty() {
            // only caldav calendars (an imap account): those are all there is
            self.cal.loaded = Some((start, end));
            self.cal.error = None;
            return;
        }
        // an imap or pop account: no calendar of its own, only caldav and the other
        // accounts. Without those it says where a calendar comes from
        let mail_server = self.kind_of(&self.active_id).is_mail_server();
        if mail_server && other_accounts.is_empty() {
            self.cal.loaded = Some((start, end));
            self.cal.error = self.dav_calendars().is_empty().then(|| {
                "IMAP and POP accounts have no calendar. In Settings > Calendar: add one on this computer, or a CalDAV account".into()
            });
            return;
        }
        if self.handle.is_none() {
            self.cal.error = Some(if cached {
                "Not signed in, this is the calendar of the last time".into()
            } else {
                "Sign in to see the calendar".into()
            });
            return;
        }
        // not signed in (yet): its own calendar is skipped, a request would only wait
        // for a token; the other accounts still show
        let own_ready =
            matches!(self.session, outlook_core::SessionState::Ready { .. }) && !mail_server;
        self.cal.loading = true;
        self.cal.error = None;
        self.server(
            "Loading the calendar",
            move |h| async move {
                // the other accounts at the same time, each with a limit: one account that
                // hangs (sign in not done) may not keep the week empty
                let others: Vec<_> = other_accounts
                    .into_iter()
                    .map(|(acct, h2)| {
                        tokio::spawn(async move {
                            let got = tokio::time::timeout(
                                OTHER_ACCOUNT_WAIT,
                                mail::calendar::calendar_view(&h2, start, end, None),
                            )
                            .await;
                            (acct, got)
                        })
                    })
                    .collect();
                let mut all = Vec::new();
                // the other accounts that gave nothing, they keep their cached events
                let mut missing: Vec<String> = Vec::new();
                let mut failed = (!own_ready).then(|| {
                    "This account is not signed in, use Sign in in the status bar".to_owned()
                });
                let ids = if own_ready { ids } else { Vec::new() };
                for id in ids {
                    match mail::calendar::calendar_view(&h, start, end, id.as_deref()).await {
                        Ok(list) => all.extend(list.into_iter().map(|mut e| {
                            if let Some(id) = &id {
                                e.calendar_id = id.clone();
                            }
                            e
                        })),
                        // one calendar that fails (a shared one gone) does not hide the rest
                        Err(e) if id.is_some() => tracing::warn!("calendar not loaded: {e:#}"),
                        Err(e) => {
                            tracing::warn!("calendar: {e:#}");
                            failed = Some(format!("{e:#}").chars().take(200).collect::<String>());
                        }
                    }
                }
                for task in others {
                    match task.await {
                        Ok((acct, Ok(Ok(list)))) => all.extend(list.into_iter().map(|mut e| {
                            e.calendar_id = format!("acct:{acct}");
                            e
                        })),
                        Ok((acct, Ok(Err(e)))) => {
                            tracing::warn!("calendar of another account: {e:#}");
                            missing.push(acct);
                        }
                        Ok((acct, Err(_))) => {
                            tracing::warn!(
                                "calendar of account {acct} took too long, the cached one shows"
                            );
                            missing.push(acct);
                        }
                        Err(e) => tracing::warn!("calendar of another account crashed: {e}"),
                    }
                }
                all.sort_by_key(|e| e.start);
                Ok((all, failed, missing))
            },
            move |shell, (mut events, failed, missing), cx| {
                // a newer range was asked in the mean time, this answer is old
                let (f, l) = shell.cal.days();
                if (local_midnight(f), local_midnight(l + Days::days(1))) != (start, end) {
                    return;
                }
                shell.cal.loading = false;
                if failed.is_none() {
                    shell.keep_cal_range(start, end, &mut events, &missing);
                    shell.cal.all = events;
                    shell.cal.apply_filter();
                } else if !cached {
                    // nothing cached to fall back on: what came, came
                    shell.cal.all = events;
                    shell.cal.apply_filter();
                }
                // a failed load is not "loaded": the next look asks again
                if failed.is_none() {
                    shell.cal.loaded = Some((start, end));
                }
                shell.cal.error = failed;
                cx.notify();
            },
            cx,
        );
    }

    pub fn cal_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let d = self.cal.anchor();
        let n = match self.cal.mode {
            CalMode::Day => 1,
            CalMode::WorkWeek | CalMode::Week => 7,
            CalMode::Month => 0,
        };
        let next = if self.cal.mode == CalMode::Month {
            let first = d.with_day(1).unwrap_or(d);
            if forward {
                (first + Days::days(32)).with_day(1).unwrap_or(first)
            } else {
                (first - Days::days(1)).with_day(1).unwrap_or(first)
            }
        } else if forward {
            d + Days::days(n)
        } else {
            d - Days::days(n)
        };
        self.cal.anchor = Some(next);
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_today(&mut self, cx: &mut Context<Self>) {
        self.cal.anchor = None;
        self.cal.scrolled = false;
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_mode(&mut self, mode: CalMode, cx: &mut Context<Self>) {
        self.cal.mode = mode;
        if self.settings.general.calendar_view != mode.name() {
            self.update_settings(|s| s.general.calendar_view = mode.name().into(), cx);
        }
        // side by side is a day view, the week or month is one calendar again
        if mode != CalMode::Day {
            self.cal.split = false;
        }
        self.load_calendar(false, cx);
        cx.notify();
    }

    pub fn cal_goto(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.cal.anchor = Some(day);
        self.load_calendar(false, cx);
        cx.notify();
    }

    /// The session that owns an event: the other account for an acct: calendar, else the
    /// open one. None when that account is not signed in.
    pub(crate) fn event_handle(&self, calendar_id: &str) -> Option<SessionHandle> {
        match foreign_account(calendar_id) {
            Some(acct) => self.handle_for(acct),
            None => self.handle.clone(),
        }
    }

    /// A server call for an event, trough the session of its own account. Without that
    /// session only a notice, we never fall back on the open account.
    pub(crate) fn cal_server<T, Fut>(
        &mut self,
        calendar_id: &str,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if self.demo {
            return;
        }
        let Some(handle) = self.event_handle(calendar_id) else {
            self.no_event_session(calendar_id, what);
            return;
        };
        self.server_via(handle, what, make, then, cx);
    }

    /// The notice when the account of an event has no session.
    pub(crate) fn no_event_session(&mut self, calendar_id: &str, what: &str) {
        self.notice = Some(match foreign_account(calendar_id) {
            Some(acct) => format!("Sign in to {} first", self.account_name(acct)),
            None => format!("{what}: sign in first, the change is only local"),
        });
    }

    /// Accept, maybe or decline an invite. The organizer gets the answer.
    pub fn cal_respond(
        &mut self,
        id: String,
        calendar_id: &str,
        answer: Response,
        cx: &mut Context<Self>,
    ) {
        self.cal_respond_in(id, calendar_id, answer, Scope::This, cx);
    }

    fn cal_respond_in(
        &mut self,
        id: String,
        calendar_id: &str,
        answer: Response,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            // no server in the demo, change it here so the click does something visible
            let all = self
                .cal
                .all
                .iter()
                .map(|e| {
                    let mut e = e.clone();
                    if demo_hit(&e, &id, scope) {
                        e.response = answer;
                    }
                    e
                })
                .collect();
            self.cal.all = all;
            self.cal.apply_filter();
            self.notice = Some(format!("{} (demo, only on this screen)", answer_notice(answer, scope)));
            cx.notify();
            return;
        }
        self.cal_server(
            calendar_id,
            "Answering the invite",
            move |h| async move { mail::calendar::respond(&h, &id, answer, "", true).await },
            move |shell, _, cx| {
                shell.notice = Some(answer_notice(answer, scope).into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }

    /// Answer from the panel or the menu. A meeting of a series asks first: only this
    /// one or the whole series.
    pub fn cal_answer(&mut self, e: &Event, answer: Response, cx: &mut Context<Self>) {
        let cal = e.calendar_id.clone();
        let this_id = e.id.clone();
        let Some(series_id) = e
            .target_id(Scope::Series)
            .filter(|_| e.in_series())
            .map(str::to_owned)
        else {
            self.cal_respond(this_id, &cal, answer, cx);
            return;
        };
        let verb = match answer {
            Response::Accepted => "Accept",
            Response::TentativelyAccepted => "Tentative",
            _ => "Decline",
        };
        self.ask_choice(
            format!("{verb}: this event or the series?"),
            "This meeting repeats. Answer only this one, or all events in the series?",
            "This event",
            "All events in the series",
            false,
            move |s, series, cx| {
                let (id, scope) = if series {
                    (series_id.clone(), Scope::Series)
                } else {
                    (this_id.clone(), Scope::This)
                };
                s.cal_respond_in(id, &cal, answer, scope, cx)
            },
            cx,
        );
    }

    /// Delete an own meeting (the attendees get a cancel), or remove an invite or a
    /// cancelled meeting from the calendar. Always asked first, for a series with the
    /// choice this one or all.
    pub fn cal_delete(&mut self, e: &Event, cx: &mut Context<Self>) {
        let what = RemoveKind::of(e);
        let cal = e.calendar_id.clone();
        let this_id = e.id.clone();
        let series_id = e
            .target_id(Scope::Series)
            .filter(|_| e.in_series())
            .map(str::to_owned);
        let Some(series_id) = series_id else {
            self.ask(
                what.title(),
                what.text(),
                what.label(),
                true,
                move |s, cx| s.cal_remove_now(this_id, cal, what, Scope::This, cx),
                cx,
            );
            return;
        };
        self.ask_choice(
            what.title(),
            format!("{} This meeting repeats.", what.text()),
            "This event",
            "All events in the series",
            true,
            move |s, series, cx| {
                let (id, scope) = if series {
                    (series_id.clone(), Scope::Series)
                } else {
                    (this_id.clone(), Scope::This)
                };
                s.cal_remove_now(id, cal.clone(), what, scope, cx)
            },
            cx,
        );
    }

    fn cal_remove_now(
        &mut self,
        id: String,
        calendar_id: String,
        what: RemoveKind,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        self.cal.open = None;
        if crate::caldav::is_dav(&calendar_id) {
            self.dav_remove_event(id, scope, cx);
            return;
        }
        if self.demo {
            let all = self
                .cal
                .all
                .iter()
                .filter(|e| !demo_hit(e, &id, scope))
                .cloned()
                .collect();
            self.cal.all = all;
            self.cal.apply_filter();
            self.notice = Some(format!("{} (demo, only on this screen)", what.notice(scope)));
            cx.notify();
            return;
        }
        self.cal_server(
            &calendar_id,
            "Removing the event",
            move |h| async move {
                if what == RemoveKind::Cancel {
                    // cancel tells the attendees, a lone event just goes
                    match mail::calendar::cancel_event(&h, &id, "").await {
                        Ok(()) => Ok(()),
                        Err(_) => mail::calendar::delete_event(&h, &id).await,
                    }
                } else {
                    mail::calendar::delete_event(&h, &id).await
                }
            },
            move |shell, _, cx| {
                shell.notice = Some(what.notice(scope).into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }
}

/// In the demo: is `e` the event (or one of the series) the change is for.
fn demo_hit(e: &Event, id: &str, scope: Scope) -> bool {
    e.id == id || (scope == Scope::Series && e.series_master_id == id)
}

fn answer_notice(answer: Response, scope: Scope) -> &'static str {
    match (answer, scope) {
        (Response::Accepted, Scope::This) => "Accepted",
        (Response::Accepted, Scope::Series) => "Accepted the series",
        (Response::TentativelyAccepted, Scope::This) => "Answered tentative",
        (Response::TentativelyAccepted, Scope::Series) => "Answered tentative for the series",
        (_, Scope::This) => "Declined",
        (_, Scope::Series) => "Declined the series",
    }
}

/// What a delete does with an event, by who you are in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoveKind {
    /// your own meeting, the attendees get a cancellation
    Cancel,
    /// your own event without people, it just goes
    Own,
    /// the organizer cancelled it, only the leftover goes
    Cancelled,
    /// an invite of someone else, the organizer is not told
    Invite,
}

impl RemoveKind {
    pub(crate) fn of(e: &Event) -> Self {
        if e.is_cancelled {
            Self::Cancelled
        } else if e.is_organizer && !e.can_answer() {
            if e.attendees.is_empty() {
                Self::Own
            } else {
                Self::Cancel
            }
        } else {
            Self::Invite
        }
    }

    /// the text on the button in the panel and the menu
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel meeting",
            Self::Own => "Delete",
            Self::Cancelled => "Remove from calendar",
            Self::Invite => "Remove",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel this meeting?",
            Self::Own => "Delete this event?",
            Self::Cancelled => "Remove this cancelled meeting?",
            Self::Invite => "Remove this event?",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Cancel => "The attendees get a cancellation.",
            Self::Own => "It goes from your calendar.",
            Self::Cancelled => "It was cancelled by the organizer, it goes from your calendar.",
            Self::Invite => "It goes from your calendar, the organizer gets no answer.",
        }
    }

    fn notice(self, scope: Scope) -> &'static str {
        match (self, scope) {
            (Self::Cancel, Scope::This) => "Meeting cancelled",
            (Self::Cancel, Scope::Series) => "Cancelled the series",
            (Self::Own, Scope::This) => "Deleted",
            (Self::Own, Scope::Series) => "Deleted the series",
            (_, Scope::This) => "Removed from your calendar",
            (_, Scope::Series) => "Removed the series from your calendar",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_kind_follows_your_role() {
        let own = Event {
            is_organizer: true,
            response: Response::Organizer,
            ..Event::default()
        };
        assert_eq!(RemoveKind::of(&own), RemoveKind::Own);
        let meeting = Event {
            attendees: vec![mail::calendar::Attendee::default()],
            ..own.clone()
        };
        assert_eq!(RemoveKind::of(&meeting), RemoveKind::Cancel);
        let gone = Event {
            is_cancelled: true,
            ..meeting.clone()
        };
        assert_eq!(RemoveKind::of(&gone), RemoveKind::Cancelled);
        assert_eq!(RemoveKind::of(&gone).label(), "Remove from calendar");
        // forwarded invite: organizer flag but an attendee answer
        let fw = Event {
            response: Response::NotResponded,
            ..meeting
        };
        assert_eq!(RemoveKind::of(&fw), RemoveKind::Invite);
        assert_eq!(
            answer_notice(Response::Declined, Scope::Series),
            "Declined the series"
        );
        assert_eq!(
            RemoveKind::Cancelled.notice(Scope::This),
            "Removed from your calendar"
        );
    }

    fn ev(start_min: i64, end_min: i64) -> Event {
        Event {
            start: start_min * 60,
            end: end_min * 60,
            ..Event::default()
        }
    }

    #[test]
    fn teams_preview_is_readable() {
        let raw = "________________________Microsoft Teams   Need help?Join____________ x_y";
        assert_eq!(clean_preview(raw), "Microsoft Teams Need help?Join\nx_y");
    }

    #[test]
    fn week_starts_on_monday() {
        let sat = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        assert_eq!(monday(sat), NaiveDate::from_ymd_opt(2026, 11, 23).unwrap());
        let (a, b) = range(CalMode::WorkWeek, sat);
        assert_eq!((a.day(), b.day()), (23, 27));
        let (a, b) = range(CalMode::Month, sat);
        assert_eq!(a, NaiveDate::from_ymd_opt(2026, 10, 26).unwrap());
        assert_eq!((b - a).num_days(), 41);
    }

    #[test]
    fn overlapping_events_get_columns() {
        // 9:00-10:00 and 9:30-10:30 overlap, 11:00 is alone
        let list = vec![ev(540, 600), ev(570, 630), ev(660, 690)];
        let placed = place_day(&list, 0, 1000.).blocks;
        assert_eq!(placed.len(), 3);
        assert_eq!((placed[0].col, placed[0].cols), (0, 2));
        assert_eq!((placed[1].col, placed[1].cols), (1, 2));
        assert_eq!((placed[2].col, placed[2].cols), (0, 1));
    }

    #[test]
    fn events_are_cut_to_the_day() {
        // 23:00 until 01:00 the next day
        let list = vec![ev(23 * 60, 25 * 60)];
        let today = place_day(&list, 0, 1000.).blocks;
        assert_eq!(today[0].end, 24. * 60.);
        let tomorrow = place_day(&list, 24 * 3600, 1000.).blocks;
        assert_eq!(tomorrow[0].start, 0.);
        assert_eq!(tomorrow[0].end, 60.);
    }

    #[test]
    fn all_day_events_are_apart() {
        let mut e = ev(0, 24 * 60);
        e.all_day = true;
        assert!(place_day(std::slice::from_ref(&e), 0, 1000.).blocks.is_empty());
        assert_eq!(all_day_on(&[e], 0), vec![0]);
    }
}

impl CalState {
    /// The shown events again from all of them, after a filter change.
    pub fn apply_filter(&mut self) {
        self.events = self
            .all
            .iter()
            .chain(self.dav.iter())
            .filter(|e| self.filter.keeps(e))
            .filter(|e| {
                let owner = foreign_account(&e.calendar_id).unwrap_or_default();
                !self.hidden_accounts.contains(owner)
            })
            .cloned()
            .collect();
        // the caldav ones come after the rest, the day view wants them in time order
        self.events.sort_by_key(|e| e.start);
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn split_view_places_per_calendar() {
        let ev = |cal: &str, start: i64| Event {
            calendar_id: cal.into(),
            start,
            end: start + 3600,
            ..Event::default()
        };
        let events = vec![ev("a", 3600), ev("b", 3600), ev("a", 7200)];
        let in_a = place_day_in(&events, 0, Some("a"), 1000.).blocks;
        let idx: Vec<usize> = in_a.iter().map(|p| p.id).collect();
        assert_eq!(idx, [0, 2]);
        // in its own column the event of b has the whole width
        let in_b = place_day_in(&events, 0, Some("b"), 1000.).blocks;
        assert_eq!((in_b[0].id, in_b[0].cols), (1, 1));
        assert_eq!(place_day_in(&events, 0, None, 1000.).blocks.len(), 3);
    }

    #[test]
    fn the_filter_keeps_what_it_should() {
        let meeting = Event {
            attendees: vec![mail::calendar::Attendee::default()],
            categories: vec!["Project".into()],
            ..Event::default()
        };
        let declined = Event {
            response: Response::Declined,
            ..Event::default()
        };
        let mut f = CalFilter::default();
        assert!(f.keeps(&meeting) && f.keeps(&declined) && !f.is_on());
        f.hide_declined = true;
        assert!(!f.keeps(&declined));
        f.only = Only::Appointments;
        assert!(!f.keeps(&meeting));
        f.only = Only::Meetings;
        f.category = Some("Project".into());
        assert!(f.keeps(&meeting));
        f.category = Some("Other".into());
        assert!(!f.keeps(&meeting));
    }
}
