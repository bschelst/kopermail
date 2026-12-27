// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::read::parse_time;
use super::write::event_json;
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
    // with the proposals field, without it, then without OnlineMeeting too
    assert_eq!(paths.len(), 3);
    assert!(paths[0].contains("AllowNewTimeProposals"));
    assert!(!paths[1].contains("AllowNewTimeProposals") && paths[1].contains("OnlineMeeting,"));
    assert!(!paths[2].contains("OnlineMeeting,"));
    // the refusal is kept, the next load asks the small set right away
    assert!(block_on(calendar_view(&api, 0, 100, None)).is_ok());
    assert_eq!(api.paths().len(), 4);
}

#[test]
fn only_the_proposals_field_refused_keeps_the_meeting_link() {
    let api = Routes::new(vec![
        ("/api/beta/me/calendarview?startDateTime=1970-01-01T00:00:00Z&endDateTime=1970-01-01T00:01:40Z&$top=500&$orderby=Start/DateTime&$select=Subject,Start,End,IsAllDay,Location,Organizer,IsOrganizer,ResponseStatus,ShowAs,IsCancelled,Type,OnlineMeetingUrl,OnlineMeeting,Categories,BodyPreview,Attendees,SeriesMasterId,ResponseRequested,AllowNewTimeProposals", Err(400)),
        ("/api/beta/me/calendarview?", Ok(json!({"value": []}))),
    ]);
    assert!(block_on(calendar_view(&api, 0, 100, None)).is_ok());
    let paths = api.paths();
    assert_eq!(paths.len(), 2);
    assert!(paths[1].contains("OnlineMeeting,"));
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

#[test]
fn a_new_time_goes_with_tentative_to_the_organizer() {
    let api = Routes::new(vec![("/api/beta/me/events/", Ok(Value::Null))]);
    // 2026-12-23 11:00 - 11:30 utc
    let (start, end) = (1_798_023_600, 1_798_025_400);
    block_on(propose_new_time(&api, "e1", Response::TentativelyAccepted, start, end, "later?")).unwrap();
    let calls = api.calls.lock().unwrap();
    assert_eq!(calls[0].path, "/api/beta/me/events/e1/tentativelyaccept");
    let b = calls[0].body.as_ref().unwrap();
    assert_eq!(b["SendResponse"], true);
    assert_eq!(b["Comment"], "later?");
    assert_eq!(b["ProposedNewTime"]["Start"]["DateTime"], "2026-12-23T11:00:00");
    assert_eq!(b["ProposedNewTime"]["End"]["DateTime"], "2026-12-23T11:30:00");
    assert_eq!(b["ProposedNewTime"]["End"]["TimeZone"], "UTC");
}

#[test]
fn a_new_time_needs_a_real_slot_and_tentative_or_decline() {
    let api = Routes::new(vec![("/api/beta/me/events/", Ok(Value::Null))]);
    let t = 1_798_023_600;
    assert!(block_on(propose_new_time(&api, "e1", Response::Accepted, t, t + 60, "")).is_err());
    assert!(block_on(propose_new_time(&api, "e1", Response::Declined, t, t, "")).is_err());
    assert!(block_on(propose_new_time(&api, "e1", Response::Declined, t, t + 30 * 86400, "")).is_err());
    assert!(api.calls.lock().unwrap().is_empty());
}

#[test]
fn a_decline_with_a_new_time_goes_to_decline() {
    let api = Routes::new(vec![("/api/beta/me/events/", Ok(Value::Null))]);
    let t = 1_798_023_600;
    block_on(propose_new_time(&api, "e1", Response::Declined, t, t + 1800, "")).unwrap();
    assert_eq!(api.paths(), ["/api/beta/me/events/e1/decline"]);
}

#[test]
fn a_server_error_is_not_called_a_refusal() {
    let api = Routes::new(vec![("/api/beta/me/events/", Err(503))]);
    let t = 1_798_023_600;
    let e = block_on(propose_new_time(&api, "e1", Response::Declined, t, t + 1800, "")).unwrap_err();
    assert!(!format!("{e:#}").contains("does not take new times"), "{e:#}");
}

/// A server that answers every request with this status and body.
struct Refuses(u16, &'static str);

impl MailApi for Refuses {
    async fn get_json(&self, path: &str) -> Result<Value> {
        bail!("{path} gave http {}: {}", self.0, self.1)
    }

    async fn request(&self, req: session::FetchRequest) -> Result<Option<Value>> {
        bail!("{} gave http {}: {}", req.path, self.0, self.1)
    }
}

#[test]
fn a_refused_new_time_says_why() {
    let t = 1_798_023_600;
    let propose = |api: &Refuses| {
        let e = block_on(propose_new_time(api, "e1", Response::Declined, t, t + 1800, "")).unwrap_err();
        format!("{e:#}").contains("does not take new times")
    };
    let off = r#"{"error":{"code":"ErrorInvalidRequest","message":"The meeting organizer doesn't allow new time proposals for this meeting."}}"#;
    assert!(propose(&Refuses(400, off)));
    let coded = r#"{"error":{"code":"ErrorProposeNewTimeNotAllowed","message":"x"}}"#;
    assert!(propose(&Refuses(400, coded)));
    // a other 400 is no refusal of the organizer
    assert!(!propose(&Refuses(400, "{}")));
    let bad = r#"{"error":{"code":"ErrorInvalidRequest","message":"The end date occurs before the start date."}}"#;
    assert!(!propose(&Refuses(400, bad)));
    // the right words but a server fault
    assert!(!propose(&Refuses(500, off)));
}

#[test]
fn every_set_refused_lowers_nothing() {
    let api = Routes::new(vec![("/api/beta/me/calendarview?", Err(400))]);
    assert!(block_on(calendar_view(&api, 0, 100, None)).is_err());
    assert!(block_on(calendar_view(&api, 0, 100, None)).is_err());
    let paths = api.paths();
    // the 400 had a other cause, the next load starts with all fields again
    assert_eq!(paths.len(), 6);
    assert!(paths[3].contains("AllowNewTimeProposals"));
}

#[test]
fn the_proposal_is_read_out_of_the_answer_mail() {
    let v = json!({"ProposedNewTime": {
        "Start": {"DateTime": "2026-12-23T11:00:00.0000000", "TimeZone": "UTC"},
        "End": {"DateTime": "2026-12-23T11:30:00.0000000", "TimeZone": "UTC"}}});
    let p = proposal_of_mail(&v).unwrap();
    assert_eq!((p.start, p.end), (1_798_023_600, 1_798_025_400));
    // end before start, missing end, or no proposal at all
    let back = json!({"ProposedNewTime": {
        "Start": {"DateTime": "2026-12-23T11:00:00"}, "End": {"DateTime": "2026-12-23T10:00:00"}}});
    assert!(proposal_of_mail(&back).is_none());
    assert!(proposal_of_mail(&json!({"ProposedNewTime": {"Start": {"DateTime": "2026-12-23T11:00:00"}}})).is_none());
    assert!(proposal_of_mail(&json!({"Subject": "Accepted: x"})).is_none());
    // longer then two weeks, or in a other zone (would move the meeting by the offset)
    let long = json!({"ProposedNewTime": {
        "Start": {"DateTime": "2026-12-01T11:00:00"}, "End": {"DateTime": "2026-12-23T11:00:00"}}});
    assert!(proposal_of_mail(&long).is_none());
    let zoned = json!({"ProposedNewTime": {
        "Start": {"DateTime": "2026-12-23T11:00:00", "TimeZone": "Romance Standard Time"},
        "End": {"DateTime": "2026-12-23T11:30:00", "TimeZone": "Romance Standard Time"}}});
    assert!(proposal_of_mail(&zoned).is_none());
}

#[test]
fn a_new_time_only_for_one_coming_meeting_with_a_time() {
    let base = parse_event(&json!({"Id": "x", "Start": {"DateTime": "2026-11-28T10:00:00"},
        "End": {"DateTime": "2026-11-28T11:00:00"}}), None).unwrap();
    let before = base.start - 60;
    assert!(base.can_propose(before));
    assert!(!base.can_propose(base.end + 1));
    assert!(!Event { all_day: true, ..base.clone() }.can_propose(before));
    assert!(!Event { kind: EventKind::SeriesMaster, ..base.clone() }.can_propose(before));
    assert!(!Event { id: String::new(), ..base }.can_propose(before));
}

#[test]
fn proposals_off_is_read_from_the_event() {
    let base = json!({"Id": "x", "Start": {"DateTime": "2026-11-28T10:00:00"}});
    assert!(!parse_event(&base, None).unwrap().new_times_off);
    let mut off = base.clone();
    off["AllowNewTimeProposals"] = json!(false);
    assert!(parse_event(&off, None).unwrap().new_times_off);
}

#[test]
fn optional_people_stay_optional_on_a_change() {
    let people = [
        Attendee { address: "ann@x.org".into(), ..Attendee::default() },
        Attendee { address: "Bob@x.org".into(), kind: AttendeeKind::Optional, ..Attendee::default() },
    ];
    let e = NewEvent {
        attendees: vec!["ann@x.org".into(), "bob@x.org".into()],
        kinds: kinds_of(&people),
        ..new_event()
    };
    let v = event_json(&e).unwrap();
    assert_eq!(v["Attendees"][0]["Type"], "Required");
    assert_eq!(v["Attendees"][1]["Type"], "Optional");
}

#[test]
fn the_whole_description_comes_from_the_event_itself() {
    let long = format!("<p>{}</p>", "word ".repeat(400));
    let body = |kind: &str, text: &str| json!({"Id": "e1", "Body": {"ContentType": kind, "Content": text}});
    let api = Routes::new(vec![("/api/beta/me/events/", Ok(body("HTML", &long)))]);
    assert_eq!(block_on(event_body(&api, "e/1")).unwrap(), long);
    assert_eq!(api.paths(), ["/api/beta/me/events/e%2F1?$select=Body"]);
    let api = Routes::new(vec![("/api/beta/me/events/", Ok(body("Text", "a < b\nc")))]);
    assert_eq!(block_on(event_body(&api, "e1")).unwrap(), "<p>a &lt; b</p><p>c</p>");
    // not known is not the same as empty
    for answer in [Ok(json!({"Id": "e1"})), Ok(json!({"Body": {"ContentType": "HTML"}})), Err(503)] {
        let api = Routes::new(vec![("/api/beta/me/events/", answer)]);
        assert!(block_on(event_body(&api, "e1")).is_err());
    }
}
