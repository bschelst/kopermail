// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use super::start::session_switches;
use super::start::browser_args;
use super::start::gone_at_once;

#[test]
fn a_browser_that_quits_every_time_says_what_to_do() {
    let p = Path::new("/d/profile");
    // administrator goes first, closing browsers does not help there
    assert!(gone_at_once(true, 2, p).contains("as administrator"));
    assert!(gone_at_once(false, 1, p).contains("can not be closed"));
    assert!(gone_at_once(false, 0, p).contains("/d/profile"));
}

#[tokio::test]
async fn a_new_start_waits_for_the_clean_up_of_the_old_browser() {
    let p = PathBuf::from("/nonexistent/kopermail-test-reap-profile");
    assert!(!reap_pending(&p));
    reap_mark(&p, true);
    reap_mark(&p, true);
    assert!(reap_pending(&p));
    reap_mark(&p, false);
    assert!(reap_pending(&p), "one clean up still runs");
    let q = p.clone();
    let done = tokio::spawn(async move { wait_for_reap(&q).await });
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!done.is_finished(), "waits while the clean up runs");
    reap_mark(&p, false);
    tokio::time::timeout(Duration::from_secs(1), done)
        .await
        .unwrap()
        .unwrap();
    assert!(!reap_pending(&p));
    // a extra end never goes below zero
    reap_mark(&p, false);
    assert!(!reap_pending(&p));
    // the guard unmarks also when a panic unwinds trough it
    let q = p.clone();
    let _ = std::thread::spawn(move || {
        let _m = ReapMark::new(&q);
        panic!("reap failed");
    })
    .join();
    assert!(!reap_pending(&p));
}

#[test]
fn detects_snap_wrapper_script() {
    let dir = tempfile::tempdir().unwrap();
    let wrapper = dir.path().join("chromium-browser");
    std::fs::write(&wrapper, "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n").unwrap();
    assert!(is_snap(&wrapper));
    let plain = dir.path().join("chrome");
    std::fs::write(&plain, "#!/bin/sh\nexec /opt/google/chrome/chrome \"$@\"\n").unwrap();
    assert!(!is_snap(&plain));
    assert!(is_snap(Path::new("/snap/bin/chromium")));
}

#[test]
fn headless_flag_only_when_asked() {
    let p = Path::new("/tmp/profile");
    let start = "https://outlook.office.com/mail/";
    assert!(
        browser_args(p, true, start)
            .iter()
            .any(|a| a == "--headless=new")
    );
    assert!(
        !browser_args(p, false, start)
            .iter()
            .any(|a| a == "--headless=new")
    );
    assert!(
        browser_args(p, false, start)
            .iter()
            .any(|a| a == "--user-data-dir=/tmp/profile")
    );
    // no restore bubble, hidden or not
    for headless in [true, false] {
        assert!(
            browser_args(p, headless, start)
                .iter()
                .any(|a| a == "--hide-crash-restore-bubble")
        );
    }
    // a pipe, never a port
    let args = browser_args(p, true, start);
    assert!(args.iter().any(|a| a == "--remote-debugging-pipe"));
    assert!(
        !args
            .iter()
            .any(|a| a.to_string_lossy().contains("debugging-port"))
    );
}

#[test]
fn hidden_session_is_lighter_and_the_window_keeps_its_processes() {
    let hidden = session_switches(true);
    let window = session_switches(false);
    assert!(hidden.contains(&"--renderer-process-limit=1"));
    assert!(hidden.contains(&"--in-process-gpu"));
    assert!(
        !window
            .iter()
            .any(|a| a.starts_with("--renderer-process-limit"))
    );
    assert!(!window.contains(&"--in-process-gpu"));
    for args in [hidden, window] {
        assert!(args.contains(&"--disable-sync"));
        assert!(!args.contains(&"--disable-extensions"));
        // one --enable-features at most, a second one would win over the first
        assert!(
            args.iter()
                .filter(|a| a.starts_with("--enable-features"))
                .count()
                <= 1
        );
        // it crashed edge on start with a used profile
        assert!(!args.iter().any(|a| a.contains("NetworkServiceInProcess")));
    }
}

#[test]
fn visible_window_is_an_app_window_on_the_start_page() {
    let p = Path::new("/tmp/profile");
    let args = browser_args(p, false, "https://outlook.office.com/mail/");
    assert_eq!(
        args.last().map(|a| a.to_string_lossy().into_owned()),
        Some("--app=https://outlook.office.com/mail/".to_owned())
    );
    assert!(!args.iter().any(|a| a == "about:blank"));
    // the hidden one starts blank, the page comes over devtools
    let hidden = browser_args(p, true, "https://outlook.office.com/mail/");
    assert_eq!(
        hidden.last().map(|a| a.as_os_str()),
        Some("about:blank".as_ref())
    );
    // nothing odd goes in the switch
    assert_eq!(app_page("javascript:alert(1)"), "about:blank");
    assert_eq!(app_page("https://a b"), "about:blank");
    assert_eq!(
        app_page(" https://login.live.com/ "),
        "https://login.live.com/"
    );
}
