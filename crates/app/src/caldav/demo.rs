// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Made-up CalDAV / CardDAV data for --demo: an account with two calendars and an
//! address book, and what "Find" gives in the setup form. Never on disk.

use chrono::{Datelike as _, Duration, Local, NaiveTime, TimeZone as _};
use dav::ical_write::{EventDraft, new_event};
use dav::vcard::{Card, Phone, new_card};
use dav::{CollState, Item};
use settings::{DavAccount, DavCollection};

use crate::state::Shell;

const FAMILY: &str = "https://dav.example.org/calendars/me/family/";
const SPORT: &str = "https://dav.example.org/calendars/me/sport/";
const FRIENDS: &str = "https://dav.example.org/addressbooks/me/friends/";

/// What the demo server has.
pub(crate) fn found() -> Vec<dav::Collection> {
    let c = |url: &str, kind, name: &str, color: Option<&str>, can_write| dav::Collection {
        url: url.into(),
        kind,
        name: name.into(),
        color: color.map(str::to_owned),
        can_write,
        ..dav::Collection::default()
    };
    vec![
        c(FAMILY, dav::Kind::Cal, "Family", Some("#e66100"), true),
        c(SPORT, dav::Kind::Cal, "Sport club (shared)", Some("#2e7d32"), false),
        c("https://dav.example.org/calendars/me/work/", dav::Kind::Cal, "Work", Some("#1c71d8"), true),
        c(FRIENDS, dav::Kind::Card, "Friends", None, true),
        c("https://dav.example.org/addressbooks/me/club/", dav::Kind::Card, "Club members", None, false),
    ]
}

/// local time today + days at h:m, as unix
fn at(days: i64, h: u32, m: u32) -> i64 {
    let d = Local::now().date_naive() + Duration::days(days);
    let t = d.and_time(NaiveTime::from_hms_opt(h, m, 0).unwrap_or_default());
    Local.from_local_datetime(&t).earliest().map_or(0, |x| x.timestamp())
}

fn event(uid: &str, summary: &str, start: i64, end: i64, rrule: Option<&str>, location: &str) -> (String, Item) {
    let d = EventDraft {
        uid: uid.into(),
        summary: summary.into(),
        location: location.into(),
        start,
        end,
        tz: iana_time_zone::get_timezone().ok(),
        rrule: rrule.map(str::to_owned),
        ..EventDraft::default()
    };
    (format!("{}{uid}.ics", if uid.starts_with("sport") { SPORT } else { FAMILY }), Item { etag: "\"1\"".into(), data: new_event(&d, 0) })
}

fn card(uid: &str, name: &str, email: &str, phone: &str, org: &str) -> (String, Item) {
    let c = Card {
        uid: uid.into(),
        full_name: name.into(),
        emails: vec![email.into()],
        phones: vec![Phone { kind: "cell".into(), number: phone.into() }],
        org: org.into(),
        ..Card::default()
    };
    (format!("{FRIENDS}{uid}.vcf"), Item { etag: "\"1\"".into(), data: new_card(&c) })
}

/// The demo account in the settings (in memory) and its copy.
pub(crate) fn fill(s: &mut Shell) {
    if s.settings.dav.is_empty() {
        let on = |c: &dav::Collection| c.url == FAMILY || c.url == SPORT || c.url == FRIENDS;
        s.settings.dav.push(DavAccount {
            id: "demodav".into(),
            name: "dav.example.org".into(),
            server: "https://dav.example.org/".into(),
            email: "me@example.org".into(),
            username: "me".into(),
            collections: found()
                .iter()
                .map(|c| DavCollection { enabled: on(c), ..super::setup::pref_of(c, on(c)) })
                .collect(),
            refresh_mins: 15,
            ..DavAccount::default()
        });
    }
    // monday of this week, the events fall in the week on screen
    let wd = i64::from(Local::now().weekday().num_days_from_monday());
    let mut family = CollState::default();
    for (href, item) in [
        event("school", "Swimming lessons", at(1 - wd, 17, 0), at(1 - wd, 18, 0), Some("FREQ=WEEKLY;COUNT=10"), "Pool"),
        event("dinner", "Dinner at grandma", at(4 - wd, 18, 30), at(4 - wd, 21, 0), None, "Gent"),
        event("dentist", "Dentist", at(2 - wd, 8, 0), at(2 - wd, 8, 30), None, ""),
    ] {
        family.items.insert(href, item);
    }
    let mut sport = CollState::default();
    let (href, item) = event("sport-match", "Match day", at(5 - wd, 10, 0), at(5 - wd, 12, 0), Some("FREQ=WEEKLY;INTERVAL=2;COUNT=6"), "Club field");
    sport.items.insert(href, item);
    let mut friends = CollState::default();
    for (href, item) in [
        card("c1", "Lotte Peeters", "lotte@example.org", "+32 470 11 22 33", "Atelier Lotte"),
        card("c2", "Pieter Janssens", "pieter@example.net", "+32 485 44 55 66", ""),
        card("c3", "Sofie Maes", "sofie@example.com", "+31 6 1234 5678", "Maes & Co"),
    ] {
        friends.items.insert(href, item);
    }
    s.dav.colls.insert(FAMILY.into(), family);
    s.dav.colls.insert(SPORT.into(), sport);
    s.dav.colls.insert(FRIENDS.into(), friends);
    s.dav.last.insert("demodav".into(), super::now() - 240);
}

/// --demo-open values of this module
pub(crate) fn run(s: &mut Shell, open: &str, cx: &mut gpui::Context<Shell>) -> bool {
    match open {
        "dav-calendar" | "dav-event" => {
            s.dav_load();
            s.settings.agents.panel = "button".into();
            s.open_calendar(cx);
            if open == "dav-event" {
                s.cal.open = s
                    .cal
                    .events
                    .iter()
                    .find(|e| super::is_dav(&e.calendar_id) && e.is_recurring)
                    .map(|e| e.id.clone());
            }
            cx.notify();
            true
        }
        // the calendar page with a calendar on this computer next to the dav one
        "calendar-local" => {
            s.settings.dav.push(DavAccount::new_local("demolocal"));
            cx.notify();
            true
        }
        // these need the window, see with_window
        "dav-setup" | "dav-people" | "people" => true,
        _ => false,
    }
}

/// The demo screens that need the window: the setup form with what it found, People
/// with the dav address book open.
pub(crate) fn with_window(shell: &gpui::Entity<Shell>, open: &str, cx: &mut gpui::App) {
    if !matches!(open, "dav-setup" | "dav-people" | "people") {
        return;
    }
    let handle = shell.read(cx).main_window;
    let shell = shell.clone();
    let open = open.to_owned();
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| {
            s.dav_load();
            if open == "people" {
                // all contacts: the made-up stress set and the dav book
                s.open_people(window, cx);
            } else if open == "dav-setup" {
                s.open_section(crate::settings::Section::DavAccounts, window, cx);
                s.open_dav_form(None, window, cx);
                if let Some(f) = s.dav.form.as_ref() {
                    let (server, email) = (f.server.clone(), f.email.clone());
                    server.update(cx, |st, cx| st.set_value("https://dav.example.org/", window, cx));
                    email.update(cx, |st, cx| st.set_value("me@example.org", window, cx));
                }
                s.dav_discover(cx);
            } else {
                s.open_people(window, cx);
                s.dav_fill_people();
                s.people_pick(crate::people::PeopleFilter::Folder(super::coll_id(FRIENDS)), cx);
                s.people.open = s.people.dav.first().map(|c| c.id.clone());
            }
            cx.notify();
        });
    });
}
