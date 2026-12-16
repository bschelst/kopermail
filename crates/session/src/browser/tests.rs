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
