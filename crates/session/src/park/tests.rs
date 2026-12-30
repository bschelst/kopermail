// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_thaw_goes_at_most_once_per_stretch() {
    let t0 = Instant::now();
    let mut c = ParkClock::new(t0);
    // the first request thaws at once
    assert!(c.thaw_due(t0, THAW_EVERY));
    // the requests right after not, a burst does not freeze the page each time
    assert!(!c.thaw_due(t0 + Duration::from_secs(5), THAW_EVERY));
    assert!(c.thaw_due(t0 + THAW_EVERY, THAW_EVERY));
    // its own clock: a reload or a token renew does not count for it
    assert!(c.unstick_due(t0 + THAW_EVERY, Duration::from_secs(90)));
    assert!(c.thaw_due(t0 + THAW_EVERY * 2, THAW_EVERY));
}

#[test]
fn a_hang_reload_has_its_own_clock() {
    let t0 = Instant::now();
    let mut c = ParkClock::new(t0);
    let every = Duration::from_secs(90);
    // a token reload just now does not stop the reload of a hanging page
    assert!(c.renew_due(t0, every));
    assert!(c.unstick_due(t0, every));
    assert!(!c.unstick_due(t0 + Duration::from_secs(10), every));
    // that reload gave new tokens, no second reload for them right after
    assert!(!c.renew_due(t0 + Duration::from_secs(10), every));
    assert!(c.unstick_due(t0 + Duration::from_secs(91), every));
}

fn quiet_clock() -> (ParkClock, Instant) {
    let start = Instant::now();
    (ParkClock::new(start), start + PARK_DELAY)
}

#[test]
fn pages_are_told_apart() {
    assert_eq!(page_kind("https://outlook.office.com/mail/"), PageKind::App);
    assert_eq!(page_kind("https://outlook.live.com/mail/0/"), PageKind::App);
    assert_eq!(
        page_kind("https://outlook.office.com.mcas.ms/mail/inbox"),
        PageKind::App
    );
    assert_eq!(
        page_kind("https://outlook.cloud.microsoft/mail/"),
        PageKind::App
    );
    assert_eq!(
        page_kind("https://outlook.office.com/owa/favicon.ico"),
        PageKind::Parked
    );
    assert_eq!(
        page_kind("https://outlook.office.com.mcas.ms/owa/favicon.ico"),
        PageKind::Parked
    );
    assert_eq!(
        page_kind("https://login.microsoftonline.com/common/oauth2"),
        PageKind::Login
    );
    assert_eq!(page_kind("https://login.live.com/"), PageKind::Login);
    assert_eq!(page_kind("about:blank"), PageKind::Other);
    assert_eq!(page_kind("https://www.microsoft.com/en/"), PageKind::Other);
    // graph and delve are no app page, plain http neither
    assert_eq!(
        page_kind("https://graph.microsoft.com/v1.0/me"),
        PageKind::Other
    );
    assert_eq!(
        page_kind("http://outlook.office.com/mail/"),
        PageKind::Other
    );
    assert_eq!(
        page_kind("https://outlook.office.com.evil.example/"),
        PageKind::Other
    );
}

#[test]
fn park_and_wake_stay_on_the_same_origin() {
    assert_eq!(
        park_url(
            "https://outlook.office.com/mail/inbox/id/AAx?x=1",
            PARK_PATHS[0]
        )
        .as_deref(),
        Some("https://outlook.office.com/owa/favicon.ico")
    );
    assert_eq!(
        park_url("https://outlook.office.com.mcas.ms/mail/", PARK_PATHS[1]).as_deref(),
        Some("https://outlook.office.com.mcas.ms/mail/olkerror.html")
    );
    assert_eq!(
        park_url("https://login.microsoftonline.com/x", PARK_PATHS[0]),
        None
    );
    assert_eq!(
        park_url("https://outlook.office.com/owa/favicon.ico", PARK_PATHS[0]),
        None
    );
    // the second page counts as parked too, not as the app
    assert_eq!(
        page_kind("https://outlook.office.com.mcas.ms/mail/olkerror.html"),
        PageKind::Parked
    );
    let work = crate::START_URL;
    let personal = crate::PERSONAL_START_URL;
    assert_eq!(
        wake_url("https://outlook.office.com/owa/favicon.ico", work).as_deref(),
        Some(work)
    );
    assert_eq!(
        wake_url("https://outlook.live.com/owa/favicon.ico", personal).as_deref(),
        Some(personal)
    );
    assert_eq!(
        wake_url("https://outlook.office.com.mcas.ms/owa/favicon.ico", work).as_deref(),
        Some("https://outlook.office.com.mcas.ms/mail/")
    );
    assert_eq!(
        wake_url("https://outlook.cloud.microsoft/owa/favicon.ico", work).as_deref(),
        Some("https://outlook.cloud.microsoft/mail/")
    );
    assert_eq!(wake_url("about:blank", work), None);
}

#[test]
fn parks_only_after_the_quiet_period() {
    let start = Instant::now();
    let clock = ParkClock::new(start);
    assert!(!clock.due(start + Duration::from_secs(5), PageKind::App, true));
    assert!(clock.due(start + PARK_DELAY, PageKind::App, true));
}

#[test]
fn requests_on_a_cached_token_do_not_keep_the_tab_awake() {
    let start = Instant::now();
    let mut clock = ParkClock::new(start);
    // a inbox check every minute, each on the token of the cache
    for m in 1..=3 {
        let _ = m;
        clock.hold_light();
        // not while it runs: the tab may not navigate under a request
        assert!(!clock.due(start + PARK_DELAY * 2, PageKind::App, true));
        clock.release_light();
    }
    assert!(clock.due(start + PARK_DELAY, PageKind::App, true));
    // a request that needed the app starts the quiet period again
    clock.hold(start + PARK_DELAY);
    clock.release(start + PARK_DELAY);
    assert!(!clock.due(
        start + PARK_DELAY + Duration::from_secs(5),
        PageKind::App,
        true
    ));
}

#[test]
fn a_proxy_that_blocks_the_park_page_stops_the_tries_at_once() {
    let start = Instant::now();
    let mut clock = ParkClock::new(start);
    let later = start + PARK_DELAY;
    assert_eq!(clock.park_path(), PARK_PATHS[0]);
    assert!(clock.start_park(later, PageKind::App, true));
    // the icon refused: the error page of outlook is next, after the quiet period
    assert!(clock.park_refused(later));
    assert_eq!(clock.park_path(), PARK_PATHS[1]);
    assert!(!clock.due(later, PageKind::App, true));
    let next = later + PARK_DELAY;
    assert!(clock.start_park(next, PageKind::App, true));
    // that one refused too: no more pages
    assert!(!clock.park_refused(next));
    let later = next;
    // also hours later: no new try, and the reason says why
    let much_later = later + Duration::from_secs(24 * 3600);
    assert!(!clock.due(much_later, PageKind::App, true));
    let why = clock
        .why_awake(much_later, PageKind::App, true)
        .unwrap_or_default();
    assert!(why.contains("proxy"), "{why}");
    // and no "awake for over 10 min" warning for it, it was said once
    assert_eq!(clock.stuck_awake(much_later, PageKind::App, true), None);
}

#[test]
fn never_parks_a_login_page_or_a_tab_still_signing_in() {
    let (clock, later) = quiet_clock();
    assert!(!clock.due(later, PageKind::Login, true));
    assert!(!clock.due(later, PageKind::Other, true));
    assert!(!clock.due(later, PageKind::App, false));
    assert!(!clock.due(later, PageKind::Parked, true));
}

#[test]
fn never_parks_while_a_request_holds_the_tab() {
    let (mut clock, later) = quiet_clock();
    assert!(!clock.hold(later));
    assert!(!clock.due(later + PARK_DELAY, PageKind::App, true));
    clock.release(later + PARK_DELAY);
    // the release starts the quiet period again
    assert!(!clock.due(later + PARK_DELAY, PageKind::App, true));
    assert!(clock.due(later + PARK_DELAY * 2, PageKind::App, true));
    // more releases than holds do not go below zero
    clock.release(later);
    clock.hold(later);
    assert!(!clock.due(later + PARK_DELAY * 3, PageKind::App, true));
}

#[test]
fn a_request_on_a_parked_tab_wakes_it() {
    let (mut clock, later) = quiet_clock();
    assert!(clock.start_park(later, PageKind::App, true));
    assert!(clock.is_parked());
    // no second park while parked
    assert!(!clock.start_park(later, PageKind::App, true));
    assert!(clock.hold(later), "a hold on a parked tab must wake it");
    clock.woke(later);
    assert!(!clock.is_parked());
    clock.release(later);
    assert!(!clock.due(later + Duration::from_secs(1), PageKind::App, true));
}

#[test]
fn a_failed_park_waits_and_gives_up_after_a_few() {
    let (mut clock, mut now) = quiet_clock();
    for n in 1..=MAX_PARK_FAILS + 1 {
        assert!(clock.start_park(now, PageKind::App, true), "try {n}");
        clock.park_failed(now);
        assert!(!clock.is_parked());
        assert!(!clock.due(now + PARK_DELAY, PageKind::App, true));
        now += PARK_RETRY * n;
    }
    assert!(!clock.due(now + PARK_RETRY * 10, PageKind::App, true));
}

#[test]
fn a_good_park_clears_the_failures() {
    let (mut clock, now) = quiet_clock();
    assert!(clock.start_park(now, PageKind::App, true));
    clock.park_failed(now);
    let later = now + PARK_RETRY;
    assert!(clock.start_park(later, PageKind::App, true));
    clock.park_done();
    let awake = later + SHORT_SLEEP;
    clock.woke(awake);
    assert!(clock.due(awake + PARK_DELAY, PageKind::App, true));
}

#[test]
fn a_mail_check_every_two_minutes_does_not_load_outlook_each_time() {
    let check = Duration::from_secs(120);
    let (mut clock, mut now) = quiet_clock();
    assert!(clock.start_park(now, PageKind::App, true));
    now += Duration::from_secs(20);
    assert!(clock.hold(now));
    clock.woke(now);
    clock.release(now);
    for _ in 0..5 {
        assert!(!clock.due(now + check, PageKind::App, true));
        now += check;
        assert!(!clock.hold(now), "still awake");
        clock.release(now);
    }
    // the checks stop: it sleeps, and after a long sleep the short wait is back
    now += PARK_DELAY_BUSY;
    assert!(clock.start_park(now, PageKind::App, true));
    now += Duration::from_secs(600);
    clock.woke(now);
    assert!(clock.due(now + PARK_DELAY, PageKind::App, true));
}

#[test]
fn renew_counts_per_clock() {
    let now = Instant::now();
    let every = Duration::from_secs(90);
    let (mut a, mut b) = (ParkClock::new(now), ParkClock::new(now));
    assert!(a.renew_due(now, every));
    assert!(!a.renew_due(now + Duration::from_secs(10), every));
    // an other account is not held up by the renew of the first
    assert!(b.renew_due(now + Duration::from_secs(10), every));
    assert!(a.renew_due(now + every, every));
}

#[test]
fn no_reload_for_new_tokens_right_after_a_wake() {
    let (mut c, later) = quiet_clock();
    let every = Duration::from_secs(90);
    assert!(c.start_park(later, PageKind::App, true));
    c.woke(later);
    // two requests got a 401 together: the wake of the first is good for both
    assert!(!c.renew_due(later + Duration::from_secs(1), every));
    // no graph token came with the wake: its reload may go when that wait is over
    let graph = later + crate::browser::GRAPH_AFTER_LOAD;
    assert!(!c.loaded_within(graph, crate::browser::GRAPH_AFTER_LOAD));
    assert!(c.renew_due(graph, every));
}

#[test]
fn a_wake_or_reload_counts_as_a_fresh_load() {
    let t0 = Instant::now();
    let win = Duration::from_secs(45);
    let mut c = ParkClock::new(t0);
    // the start is a load too
    assert!(c.loaded_within(t0 + Duration::from_secs(10), win));
    let later = t0 + Duration::from_secs(600);
    assert!(!c.loaded_within(later, win));
    c.woke(later);
    assert!(c.loaded_within(later + Duration::from_secs(30), win));
    let again = later + Duration::from_secs(600);
    assert!(!c.loaded_within(again, win));
    assert!(c.renew_due(again, Duration::from_secs(90)));
    assert!(c.loaded_within(again + Duration::from_secs(1), win));
    // a renew that is not due yet loads nothing, so the wait ends
    let soon = again + Duration::from_secs(60);
    assert!(!c.renew_due(soon, Duration::from_secs(90)));
    assert!(!c.loaded_within(soon, win));
    // a hung page that loads again is a load too
    assert!(c.unstick_due(soon, Duration::from_secs(90)));
    assert!(c.loaded_within(soon, win));
}

#[test]
fn graph_reloads_only_now_and_then() {
    let t0 = Instant::now();
    let every = Duration::from_secs(600);
    let mut c = ParkClock::new(t0);
    assert!(c.graph_renew_due(t0, every));
    assert!(!c.graph_renew_due(t0 + Duration::from_secs(90), every));
    assert!(c.graph_renew_due(t0 + every, every));
}

#[test]
fn a_missing_graph_token_is_remembered_for_a_while() {
    let t0 = Instant::now();
    let keep = Duration::from_secs(300);
    let mut c = ParkClock::new(t0);
    assert!(!c.graph_missed_within(t0, keep));
    c.graph_missed = Some(t0);
    assert!(c.graph_missed_within(t0 + Duration::from_secs(299), keep));
    assert!(!c.graph_missed_within(t0 + keep, keep));
}

#[test]
fn a_long_awake_tab_says_why_once() {
    let now = Instant::now();
    let mut clock = ParkClock::new(now);
    let _ = clock.hold(now);
    assert_eq!(
        clock.stuck_awake(now + PARK_DELAY, PageKind::App, true),
        None
    );
    let late = now + STUCK_AWAKE;
    let why = clock.stuck_awake(late, PageKind::App, true);
    assert!(why.is_some_and(|w| w.contains("hold")));
    assert_eq!(
        clock.stuck_awake(late, PageKind::App, true),
        None,
        "only once"
    );
    // a wake starts a new stretch
    clock.release(late);
    clock.woke(late);
    let later = late + STUCK_AWAKE;
    let why = clock.stuck_awake(later, PageKind::App, false);
    assert!(why.is_some_and(|w| w.contains("token")));
    // a tab that may park has no reason to tell
    let mut quiet = ParkClock::new(now);
    assert_eq!(
        quiet.stuck_awake(now + STUCK_AWAKE, PageKind::App, true),
        None
    );
}

/// A browser that has the new page `loads_in` after Page.reload. It does not tell when
/// its page was born when `tells` is false.
fn fake_browser(loads_in: Duration, tells: bool) -> Cdp {
    use std::io::{BufRead as _, Write as _};
    let (ours, mut to_app) = std::io::pipe().unwrap();
    let (from_app, theirs) = std::io::pipe().unwrap();
    let (cdp, _) = Cdp::over_pipe(ours, theirs);
    std::thread::spawn(move || {
        let mut reloaded: Option<Instant> = None;
        for msg in std::io::BufReader::new(from_app).split(0) {
            let Ok(msg) = msg else { break };
            let msg: serde_json::Value = serde_json::from_slice(&msg).unwrap();
            let result = match msg["method"].as_str().unwrap() {
                "Runtime.evaluate" if msg["params"]["expression"] == "performance.timeOrigin" => {
                    if !tells {
                        continue;
                    }
                    let new = reloaded.is_some_and(|t| t.elapsed() >= loads_in);
                    json!({ "result": { "value": if new { 1767000001000.5 } else { 1767000000000.5 } } })
                }
                "Page.reload" => {
                    reloaded = Some(Instant::now());
                    json!({})
                }
                _ => json!({ "result": { "value": "complete" } }),
            };
            let answer = json!({ "id": msg["id"], "result": result }).to_string() + "\0";
            if to_app.write_all(answer.as_bytes()).is_err() {
                break;
            }
        }
    });
    cdp
}

#[tokio::test]
async fn a_late_word_about_the_old_page_is_not_the_new_one() {
    let loads_in = Duration::from_millis(800);
    let page = "https://outlook.office.com/mail/";
    for (tells, limit, back) in [
        (true, Duration::from_secs(10), true),
        // the new page never comes: the late word alone is no page
        (true, Duration::from_millis(700), false),
        // no time from this page: the word of the browser counts, like before
        (false, Duration::from_secs(10), true),
    ] {
        let cdp = fake_browser(loads_in, tells);
        let (url_tx, url_rx) = watch::channel(page.to_owned());
        let start = Instant::now();
        let late = async {
            // after the question for the time, that one can take its whole time
            tokio::time::sleep(if tells { Duration::from_millis(400) } else { Duration::from_secs(3) }).await;
            url_tx.send_replace(page.to_owned());
        };
        let (out, ()) = tokio::join!(pages::reload(&cdp, "s", &url_rx, limit), late);
        assert_eq!(out.is_ok(), back, "{out:?}");
        if tells && back {
            assert!(start.elapsed() >= loads_in, "the old page was taken for the new one");
        }
    }
}
