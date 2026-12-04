// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A busy made-up week for --demo-open=calendar-busy: many meetings at once on one
//! day, a long block, a chain of overlaps and some recurring ones. Names are made up.

use chrono::{Datelike as _, Duration, NaiveDate};
use mail::calendar::{Event, Response};

use crate::demo::DEMO_CALENDAR;

/// one made-up event, `from` and `to` in minutes after midnight of `day`
fn ev(n: usize, day: NaiveDate, from: i64, to: i64, subject: &str) -> Event {
    let base = crate::calendar::local_midnight(day);
    Event {
        id: format!("busy-{n}"),
        calendar_id: DEMO_CALENDAR.into(),
        subject: subject.into(),
        start: base + from * 60,
        end: base + to * 60,
        organizer: "Robin Vermeer".into(),
        organizer_address: "robin@example.com".into(),
        response: Response::Accepted,
        ..Event::default()
    }
}

fn hm(h: i64, m: i64) -> i64 {
    h * 60 + m
}

/// The week of `today`, its busy day is today.
pub fn busy_week(today: NaiveDate) -> Vec<Event> {
    let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
    let mut out = Vec::new();
    let mut n = 0;
    let mut add = |day: NaiveDate, from: i64, to: i64, subject: &str, f: &dyn Fn(&mut Event)| {
        let mut e = ev(n, day, from, to, subject);
        f(&mut e);
        out.push(e);
        n += 1;
    };
    let plain = |_: &mut Event| {};
    let recurring = |e: &mut Event| {
        e.is_recurring = true;
        e.series_master_id = "busy-series".into();
    };
    let invite = |e: &mut Event| e.response = Response::NotResponded;
    // the standup every work day
    for d in 0..5 {
        add(monday + Duration::days(d), hm(9, 15), hm(9, 30), "Daily standup", &recurring);
    }
    // the busy day: a long block and lots at once
    add(today, hm(9, 0), hm(18, 0), "Office day Ghent", &plain);
    let crowd = [
        "Release 0130 4842 planning",
        "Fitness 14u",
        "Supplier call Northwind",
        "Design review checkout",
        "1:1 Jamie",
        "Budget 2027 first look",
        "Hiring panel backend",
        "Security patch window",
        "Customer demo Contoso",
        "Data team weekly",
        "Lunch and learn: testing",
        "Facilities walkthrough",
    ];
    for (i, s) in crowd.iter().enumerate() {
        let i = i as i64;
        let from = hm(10, 0) + (i % 4) * 15;
        let f: &dyn Fn(&mut Event) = match i {
            1 | 6 => &recurring,
            3 => &invite,
            _ => &plain,
        };
        add(today, from, from + 60 + (i % 3) * 30, s, f);
    }
    // a chain: each one overlaps the next, the first and last not
    add(today, hm(14, 0), hm(15, 0), "Roadmap sync", &plain);
    add(today, hm(14, 30), hm(15, 30), "Interview Sam Peeters", &invite);
    add(today, hm(15, 15), hm(16, 0), "Ops handover", &recurring);
    add(today, hm(15, 45), hm(16, 30), "Retro sprint 48", &plain);
    // the rest of the week a bit calmer
    let other = if today.weekday().num_days_from_monday() == 1 {
        monday
    } else {
        monday + Duration::days(1)
    };
    add(other, hm(11, 0), hm(12, 0), "Team lunch", &plain);
    add(other, hm(11, 30), hm(12, 30), "Vendor onboarding", &plain);
    add(other, hm(13, 0), hm(14, 0), "Architecture board", &recurring);
    add(monday + Duration::days(3), hm(8, 0), hm(17, 30), "Training day", &plain);
    add(monday + Duration::days(3), hm(10, 0), hm(11, 0), "Coffee with Alex", &plain);
    add(monday + Duration::days(4), hm(16, 0), hm(17, 0), "Friday drinks", &recurring);
    out
}
