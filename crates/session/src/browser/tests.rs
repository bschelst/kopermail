// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::events::{OtherRequests, observe_request};
use super::fetching::is_hang;
use super::start::{attach_page, closed_at_start};

#[test]
fn a_closed_pipe_at_the_start_is_tried_again() {
    let closed = anyhow!("browser connection closed during Target.getTargets");
    assert!(closed_at_start(&closed));
    assert!(closed_at_start(&closed.context("cannot open outlook")));
    assert!(!closed_at_start(&anyhow!("the browser has no page")));
}

#[test]
fn only_a_hang_reloads_the_page() {
    let hang = anyhow::anyhow!("Runtime.evaluate timed out").context("mail text");
    assert!(is_hang(&hang));
    assert!(!is_hang(&anyhow::anyhow!(
        "devtools: Inspected target navigated or closed"
    )));
    assert!(!is_hang(&anyhow::anyhow!("http 500")));
}

#[test]
fn a_shared_mailbox_takes_the_me_paths() {
    let mb = "shared@contoso.com";
    assert_eq!(
        mailbox_path("/api/beta/me/mailfolders?$top=5", mb),
        "/api/beta/users/shared@contoso.com/mailfolders?$top=5"
    );
    assert_eq!(
        mailbox_path("/api/beta/me", mb),
        "/api/beta/users/shared@contoso.com"
    );
    // not "me": stays
    assert_eq!(mailbox_path("/api/beta/messages", mb), "/api/beta/messages");
    assert_eq!(mailbox_path("/api/beta/meetings", mb), "/api/beta/meetings");
    let g = "https://graph.microsoft.com/v1.0/me/drive/recent";
    assert_eq!(mailbox_path(g, mb), g);
    assert!(valid_mailbox("info.desk+x@contoso.co.uk"));
    assert!(!valid_mailbox("a/b@contoso.com"));
    assert!(!valid_mailbox("x@y@contoso.com"));
    assert!(!valid_mailbox("nodomain@local"));
    let (h, _rx) = handle();
    assert!(h.mailbox().is_none());
    assert_eq!(
        h.for_mailbox(" Shared@Contoso.com ").unwrap().mailbox(),
        Some("shared@contoso.com")
    );
    assert!(h.for_mailbox("not an address").is_none());
}

#[test]
fn other_requests_are_counted_per_host() {
    let mut o = OtherRequests::default();
    for _ in 0..3 {
        o.count("cdn.example.com");
    }
    o.count("other.example.com");
    assert_eq!(o.hosts.get("cdn.example.com"), Some(&3));
    assert_eq!(o.hosts.len(), 2);
    o.flush();
    assert!(o.hosts.is_empty() && o.since.is_none());
    for i in 0..(OTHERS_MAX_HOSTS + 10) {
        o.count(format!("h{i}.example.com"));
    }
    assert_eq!(o.hosts.len(), OTHERS_MAX_HOSTS);
}

#[test]
fn observes_outlook_requests_only() {
    let req = json!({
        "url": "https://outlook.cloud.microsoft/owa/service.svc?action=FindItem",
        "method": "POST",
        "headers": { "Authorization": "Bearer tok" },
        "someNewField": { "kind": "notInAnyEnum" }
    });
    let (ep, scope, token) = observe_request(&req).unwrap();
    assert_eq!(scope, "owa");
    assert_eq!(ep.host, "outlook.cloud.microsoft");
    assert_eq!(ep.path, "/owa/service.svc");
    assert_eq!(ep.method, "POST");
    assert_eq!(token.as_deref(), Some("tok"));

    assert!(observe_request(&json!({"url": "https://example.com/x"})).is_none());
    assert!(observe_request(&json!({"url": "http://outlook.office.com/x"})).is_none());
    assert!(observe_request(&json!({"nourl": 1})).is_none());
}

#[test]
fn login_detection() {
    assert!(on_login_page(
        "https://login.microsoftonline.com/common/oauth2"
    ));
    assert!(!on_login_page("https://outlook.cloud.microsoft/mail/"));
    assert!(!on_login_page("about:blank"));
}

/// By hand only: starts the real browser as the visible sign-in window on a scratch
/// profile, attaches over devtools and waits till the login page is loaded. No
/// sign-in. KOPERMAIL_CHECK_PROFILE is the profile dir, KOPERMAIL_CHECK_HOLD the
/// seconds the window stays (for a screenshot).
#[tokio::test]
#[ignore = "starts the real browser, needs a display and the network"]
async fn app_window_attaches_and_loads() {
    let Ok(profile) = std::env::var("KOPERMAIL_CHECK_PROFILE") else {
        return;
    };
    let exe = find_browser(None).expect("no browser found");
    let start = "https://login.microsoftonline.com/";
    let mut launched = launch(&exe, std::path::Path::new(&profile), false, start)
        .await
        .unwrap();
    let (cdp, _events) = launched.connect().unwrap();
    let (session, _) = attach_page(&cdp).await.unwrap();
    cdp.call("Page.navigate", json!({ "url": start }), Some(&session))
        .await
        .unwrap();
    let mut state = String::new();
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let v = cdp
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": "document.readyState + ' ' + location.href",
                    "returnByValue": true
                }),
                Some(&session),
            )
            .await;
        state = v
            .ok()
            .and_then(|v| v["result"]["value"].as_str().map(str::to_owned))
            .unwrap_or_default();
        if state.starts_with("complete https://login.") {
            break;
        }
    }
    println!("page: {state}");
    let hold = std::env::var("KOPERMAIL_CHECK_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    tokio::time::sleep(Duration::from_secs(hold)).await;
    let _ = cdp.call("Browser.close", json!({}), None).await;
    launched.wait_exit(Duration::from_secs(3)).await;
    assert!(state.starts_with("complete https://login."), "{state}");
}

#[test]
fn a_browser_that_says_no_is_not_waited_for() {
    assert!(refused(&anyhow!("devtools: 'Browser.close' wasn't found").context("Browser.close failed")));
    assert!(!refused(&anyhow!("Browser.close timed out")));
    assert!(!refused(&anyhow!("browser connection closed during Browser.close")));
}

/// By hand only: a cookie of just now is still there after the browser quit and started
/// again, also with a page that stays busy and nobody that listens to its events. No
/// network, own scratch profile in KOPERMAIL_CHECK_PROFILE.
#[tokio::test]
#[ignore = "starts the real browser"]
async fn a_fresh_cookie_survives_the_restart() {
    let profile = std::env::var("KOPERMAIL_CHECK_PROFILE").expect("set KOPERMAIL_CHECK_PROFILE to a scratch folder");
    let profile = std::path::Path::new(&profile);
    let exe = find_browser(None).expect("no browser found");
    let mut launched = launch(&exe, profile, true, "about:blank").await.unwrap();
    let (cdp, events) = launched.connect().unwrap();
    let (session, _) = attach_page(&cdp).await.unwrap();
    // new requests all the time, like outlook that still loads
    let busy = "setInterval(() => fetch('data:text/plain,x').catch(() => {}), 5)";
    cdp.call("Runtime.evaluate", json!({ "expression": busy }), Some(&session))
        .await
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    // other each run, a old one in the profile does not count
    let value = now.as_nanos().to_string();
    let expires = now.as_secs() + 86_400;
    let cookie = json!({ "name": "fresh", "value": value, "url": "https://example.com/", "expires": expires });
    cdp.call("Storage.setCookies", json!({ "cookies": [cookie] }), None)
        .await
        .unwrap();
    drop(events);
    tokio::time::sleep(Duration::from_millis(200)).await;
    ask_to_quit(&cdp, &session).await;
    let asked = Instant::now();
    assert!(!launched.wait_exit(QUIT_WAIT_SIGNED_IN).await, "the browser had to be killed");
    println!("quit after {} ms", asked.elapsed().as_millis());

    let mut launched = launch(&exe, profile, true, "about:blank").await.unwrap();
    let (cdp, _events) = launched.connect().unwrap();
    attach_page(&cdp).await.unwrap();
    let cookies = cdp.call("Storage.getCookies", json!({}), None).await.unwrap();
    let _ = cdp.call("Browser.close", json!({}), None).await;
    launched.wait_exit(QUIT_WAIT).await;
    let all = cookies["cookies"].as_array().unwrap();
    assert!(all.iter().any(|c| c["name"] == "fresh" && c["value"] == value.as_str()), "the cookie is gone");
}

/// By hand only: a request in the page still gets its answer when the page loads again
/// for new tokens, also a long one, and the next one runs in the new page. A frozen
/// page loads again too. No network, own scratch profile in KOPERMAIL_CHECK_PROFILE.
#[tokio::test]
#[ignore = "starts the real browser"]
async fn a_reload_leaves_the_running_requests() {
    let profile = std::env::var("KOPERMAIL_CHECK_PROFILE").expect("set KOPERMAIL_CHECK_PROFILE to a scratch folder");
    let exe = find_browser(None).expect("no browser found");
    let page = "data:text/html,hi";
    let mut launched = launch(&exe, std::path::Path::new(&profile), true, page).await.unwrap();
    let (cdp, mut events) = launched.connect().unwrap();
    let (session, _) = attach_page(&cdp).await.unwrap();
    let (url_tx, url_rx) = watch::channel(String::new());
    let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = loads.clone();
    tokio::spawn(async move {
        while let Some(ev) = events.recv().await {
            if ev.method == "Page.frameNavigated" {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                url_tx.send_replace(ev.params["frame"]["url"].as_str().unwrap_or_default().to_owned());
            }
        }
    });
    cdp.call("Page.navigate", json!({ "url": page }), Some(&session)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let parker = Parker::new("https://outlook.office.com/mail/");
    let ask = |js: String| {
        let (cdp, session, parker) = (cdp.clone(), session.clone(), parker.clone());
        async move {
            let _in_page = parker.in_page().await;
            let how = json!({ "expression": js, "awaitPromise": true, "returnByValue": true });
            cdp.call("Runtime.evaluate", how, Some(&session)).await.map(|v| v["result"]["value"].clone())
        }
    };
    // the second one takes longer than new requests are held back
    for ms in [1500, 14_000] {
        let slow = tokio::spawn(ask(format!("window.old = 1; new Promise(r => setTimeout(() => r('answer'), {ms}))")));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (reloaded, next) = tokio::join!(parker.reload_for_tokens(&cdp, &session, &url_rx), async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            ask("String(window.old)".to_owned()).await
        });
        reloaded.unwrap();
        assert_eq!(slow.await.unwrap().expect("the answer got lost"), "answer");
        // behind the short one it waits for the new page, next to the long one it goes on
        let want = if ms < 10_000 { "undefined" } else { "1" };
        assert_eq!(next.expect("ran in the page that went away"), want);
        assert_eq!(ask("String(window.old)".to_owned()).await.unwrap(), "undefined");
    }
    // two that want to load it at the same time: once is enough
    let slow = tokio::spawn(ask("new Promise(r => setTimeout(() => r('answer'), 1500))".to_owned()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = loads.load(std::sync::atomic::Ordering::SeqCst);
    let (reloaded, ()) = tokio::join!(
        parker.reload_for_tokens(&cdp, &session, &url_rx),
        parker.reload_hung(&cdp, &session, &url_rx, Duration::ZERO, Instant::now()),
    );
    reloaded.unwrap();
    assert_eq!(slow.await.unwrap().expect("the answer got lost"), "answer");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst) - before, 1);
    cdp.call("Page.setWebLifecycleState", json!({ "state": "frozen" }), Some(&session)).await.unwrap();
    let hangs = tokio::spawn(ask("window.old = 1; new Promise(r => setTimeout(() => r('late'), 100))".to_owned()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent = Instant::now();
    let after = tokio::spawn(ask("String(window.old)".to_owned()));
    parker.reload_hung(&cdp, &session, &url_rx, Duration::ZERO, sent).await;
    println!("hung page: back after {} ms", sent.elapsed().as_millis());
    let fresh = ask("String(window.old)".to_owned()).await;
    // before the browser closes, else its answer is lost sometimes
    let after = after.await.unwrap();
    let _ = cdp.call("Browser.close", json!({}), None).await;
    launched.wait_exit(QUIT_WAIT).await;
    assert!(hangs.await.unwrap().is_err());
    assert_eq!(after.expect("let in the dead page"), "undefined");
    assert_eq!(fresh.expect("the hung page did not load again"), "undefined");
}

/// Answers every request, but the ones with `held` in the path stay open.
async fn serve(mut rx: CommandReceiver, held: &'static str) {
    let mut open = Vec::new();
    while let Some((req, reply)) = rx.next().await {
        if req.path.contains(held) {
            open.push(reply);
        } else {
            reply.send(Ok(FetchResponse { status: 200, body: "{}".into() }));
        }
    }
}

const SOON: Duration = Duration::from_secs(2);

#[tokio::test]
async fn a_click_does_not_wait_behind_a_full_fast_lane() {
    let (h, rx) = handle();
    tokio::spawn(serve(rx, "photo"));
    for _ in 0..FAST_SLOTS {
        let h = h.clone();
        tokio::spawn(async move { h.get_json("/api/beta/me/photo").await });
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mail = "/api/beta/me/messages/a";
    // the fast lane is full, the click goes out
    assert!(tokio::time::timeout(SOON, h.get_json(mail)).await.is_err());
    let click = h.click();
    assert!(tokio::time::timeout(SOON, click.get_json(mail)).await.unwrap().is_ok());
}

#[tokio::test]
async fn a_read_in_the_background_waits_for_a_click_but_not_for_ever() {
    let (h, rx) = handle();
    tokio::spawn(serve(rx, "held"));
    let click = h.click();
    let open = tokio::spawn(async move { click.get_json("/api/beta/me/messages/held").await });
    tokio::time::sleep(Duration::from_millis(10)).await;
    let t = tokio::time::Instant::now();
    // a change goes out at once
    let send = FetchRequest { method: crate::page::Method::Post, ..FetchRequest::get("/api/beta/me/sendmail") };
    assert!(h.request(send).await.is_ok());
    assert!(t.elapsed() < Duration::from_secs(1));
    // a read waits, and goes when the click hangs
    assert!(h.get_json("/api/beta/me/photo").await.is_ok());
    assert!(t.elapsed() >= CLICK_HOLD && t.elapsed() < CLICK_HOLD * 2);
    // the click is gone (an other mail was opened): no wait anymore
    open.abort();
    let _ = open.await;
    let t = tokio::time::Instant::now();
    assert!(h.get_json("/api/beta/me/photo").await.is_ok());
    assert!(t.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn graph_that_waits_for_a_token_leaves_the_fast_lane_free() {
    let (h, rx) = handle();
    tokio::spawn(serve(rx, "graph.microsoft.com"));
    for _ in 0..FAST_SLOTS + 2 {
        let h = h.clone();
        tokio::spawn(async move { h.get_json("https://graph.microsoft.com/v1.0/me/manager").await });
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let got = tokio::time::timeout(SOON, h.get_json("/api/beta/me/messages/a")).await;
    assert!(got.unwrap().is_ok());
}

#[tokio::test]
async fn all_lanes_together_stay_under_the_mailbox_limit() {
    let (h, rx) = handle();
    tokio::spawn(serve(rx, "photo"));
    for lane in [h.clone(), h.bulk(), h.click()] {
        for _ in 0..FAST_SLOTS {
            let h = lane.clone();
            tokio::spawn(async move { h.get_json("/api/beta/me/photo").await });
        }
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.throttle.mailbox.available_permits(), 0);
    // more wanted to go then may, the rest of the lanes still holds its own slot
    const { assert!(FAST_SLOTS + BULK_SLOTS + CLICK_SLOTS > MAILBOX_SLOTS) };
}

#[test]
fn a_page_for_a_person_gets_its_window_soon() {
    let login = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?x=1";
    for step in ["password", "code", "approve in app", "user name", "pick an account (more than one)"] {
        assert!(needs_person(step, login), "{step}");
    }
    // these go on by themselves, or we do not know
    for step in ["unknown", "pick an account (clicked)", "stay signed in (yes clicked)"] {
        assert!(!needs_person(step, login), "{step}");
    }
    assert!(needs_person("unknown", "https://login.microsoft.com/common/bridge/fido?x=1"));
    assert!(!needs_person("unknown", "https://login.microsoft.com/common/login?next=/fido"));
    assert!(!needs_person("unknown", "https://example.com/fido"));
}

#[test]
fn a_sign_in_that_took_too_long_is_known_by_its_error() {
    // the text the session ends with, made the same way
    let ended = format!("{SIGN_IN_TIMED_OUT} {} minutes", SIGN_IN_TIMEOUT.as_secs() / 60);
    assert!(sign_in_timed_out(&ended));
    assert!(!sign_in_timed_out("the session is not running"));
    assert!(!sign_in_timed_out("browser crashed: sign-in not finished within 1 minutes"));
}

fn cfg_with(headless: bool, sign_in_window: bool) -> SessionConfig {
    SessionConfig {
        browser: None,
        profile_dir: PathBuf::from("/nonexistent"),
        headless,
        account_hint: None,
        account_name: None,
        start_url: None,
        sign_in_window,
        label: "primary".into(),
        gateway: None,
    }
}

#[test]
fn a_window_from_sign_in_button_is_only_for_the_sign_in() {
    // hidden setting, window from the Sign in button: headless is off for that run
    assert!(sign_in_only_window(&cfg_with(false, true)));
    assert!(sign_in_only_window(&cfg_with(true, false)));
    // the user wants a window all the time: closing it is the end, not a sign-in
    assert!(!sign_in_only_window(&cfg_with(false, false)));
}

/// A request whose asker stopped waiting may not run later: a send went out twice.
#[tokio::test]
async fn a_request_nobody_waits_for_is_skipped() {
    let (h, mut rx) = handle();
    let command = |path: &str| {
        let (reply, answer) = oneshot::channel();
        let req = FetchRequest::get(path);
        (Command { req, reply, personal: Arc::default() }, answer)
    };
    let (late, gone) = command("late");
    let (good, _waits) = command("good");
    drop(gone);
    h.tx.send(late).await.unwrap();
    h.tx.send(good).await.unwrap();
    let (req, _) = rx.next().await.unwrap();
    assert_eq!(req.path, "good");
}
