// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar of the account: day, work week, week and month like outlook web, events
//! from the server, answering invites and a simple new-event form.

mod load;
mod change;
mod days;
mod desc_scroll;
mod description;
mod event_text;

use lang::tr;
pub(crate) use change::RemoveKind;
pub use days::{all_day_on, clean_preview, local_midnight, monday, place_day_in, range};
#[cfg(test)]
pub use days::place_day;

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
            Self::Day => tr!("Day"),
            Self::WorkWeek => tr!("Work week"),
            Self::Week => tr!("Week"),
            Self::Month => tr!("Month"),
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
    /// the whole text of that event
    pub text: Option<event_text::EventText>,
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

/// In the demo: is `e` the event (or one of the series) the change is for.
fn demo_hit(e: &Event, id: &str, scope: Scope) -> bool {
    e.id == id || (scope == Scope::Series && e.series_master_id == id)
}

#[cfg(test)]
mod tests {
    use super::change::answer_notice;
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
        let day = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        assert_eq!(all_day_on(&[e], day), vec![0]);
    }

    #[test]
    fn an_all_day_event_is_on_its_own_days_only() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 7, d).unwrap();
        let utc = |d| day(d).and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
        let mut e = ev(0, 0);
        e.all_day = true;
        (e.start, e.end) = (utc(14), utc(15));
        // two hours earlier: the midnight of brussels, that some servers give
        for shift in [0, -2 * 3600] {
            let mut e = e.clone();
            e.start += shift;
            e.end += shift;
            let on: Vec<u32> = (12..18).filter(|d| days::on_day(&e, day(*d))).collect();
            assert_eq!(on, [14]);
        }
        e.end = utc(17);
        let on: Vec<u32> = (12..19).filter(|d| days::on_day(&e, day(*d))).collect();
        assert_eq!(on, [14, 15, 16]);
        assert_eq!(days::all_day_dates(&e), (day(14), day(16)));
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
