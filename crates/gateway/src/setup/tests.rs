// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const PW: &str = "correct horse battery";

fn fresh() -> (tempfile::TempDir, Paths, Wizard) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(Some(dir.path().to_path_buf())).unwrap();
    let w = Wizard::new(&paths, None);
    (dir, paths, w)
}

#[test]
fn defaults_are_loopback_and_the_default_port() {
    let (_d, _p, w) = fresh();
    assert!(!w.network && !w.allow_remote);
    assert_eq!(w.port, "9443");
    assert_eq!(w.listen().unwrap(), "127.0.0.1:9443");
}

#[test]
fn the_network_needs_the_explicit_opt_in() {
    let (_d, _p, mut w) = fresh();
    w.step = Step::Address;
    w.network = true;
    w.ip = "192.168.122.10".into();
    assert!(w.check(false).unwrap_err().contains("Tick"));
    w.allow_remote = true;
    w.check(false).unwrap();
    w.ip = "127.0.0.1".into();
    assert!(w.check(false).is_err());
    w.ip = "not an ip".into();
    assert!(w.check(false).is_err());
    w.ip = "[fe80::1]".into();
    w.check(false).unwrap();
    assert_eq!(w.listen().unwrap(), "[fe80::1]:9443");
}

#[test]
fn port_and_user_checks() {
    let (_d, _p, mut w) = fresh();
    w.step = Step::Port;
    for bad in ["0", "70000", "abc", ""] {
        w.port = bad.into();
        assert!(w.check(false).is_err(), "{bad}");
    }
    w.port = " 9555 ".into();
    w.check(false).unwrap();
    w.step = Step::User;
    w.user = "Bart".into();
    assert!(w.check(false).is_err());
    w.user = "bart".into();
    assert!(w.check(false).is_err(), "a new user needs a password");
    w.check(true).unwrap();
    w.password = PW.into();
    w.again = "other".into();
    assert!(w.check(false).unwrap_err().contains("not the same"));
    w.again = PW.into();
    w.check(false).unwrap();
    w.password = "short".into();
    w.again = "short".into();
    assert!(w.check(false).unwrap_err().starts_with("The password"));
}

#[test]
fn the_whole_way_writes_what_the_cli_would() {
    let (_d, paths, mut w) = fresh();
    w.next(&paths).unwrap();
    assert_eq!(w.step, Step::Address);
    w.network = true;
    w.ip = "100.64.1.2".into();
    w.allow_remote = true;
    w.next(&paths).unwrap();
    w.port = "9555".into();
    w.next(&paths).unwrap();
    w.user = "bart".into();
    w.password = PW.into();
    w.again = PW.into();
    w.next(&paths).unwrap();
    assert_eq!(w.step, Step::Browser);
    // nothing on disk before the last step
    assert!(!paths.config().exists() && !paths.users().exists());
    w.next(&paths).unwrap();
    assert_eq!(w.step, Step::Summary);
    assert!(w.password.is_empty(), "the password is not kept");
    let done = w.done.clone().unwrap();
    assert_eq!(done.address, "100.64.1.2:9555");
    let cfg = Config::load(&paths.config()).unwrap();
    assert_eq!(cfg.allow_remote, Some(true));
    cfg.check_bind(&paths.config()).unwrap();
    assert!(
        crate::users::Users::load(&paths.users())
            .unwrap()
            .verify("bart", PW)
    );
    assert_eq!(done.fingerprint, crate::tls::fingerprint(&paths).unwrap());
    let text = summary(&done);
    assert!(text.contains("100.64.1.2:9555") && text.contains(&done.fingerprint));
    assert!(copy_text(&done).contains("User: bart"));

    // again, from the tray of the running gateway: prefilled, the password kept
    let mut again = Wizard::new(&paths, Some("100.64.1.2:9555".into()));
    assert!(again.network && again.allow_remote);
    assert_eq!(
        (again.ip.as_str(), again.port.as_str(), again.user.as_str()),
        ("100.64.1.2", "9555", "bart")
    );
    for _ in 0..5 {
        again.next(&paths).unwrap();
    }
    let done = again.done.unwrap();
    assert!(!done.password_changed && !done.restart_needed);
    assert!(
        crate::users::Users::load(&paths.users())
            .unwrap()
            .verify("bart", PW)
    );
}

#[test]
fn back_stops_at_the_start_and_after_the_end() {
    let (_d, _p, mut w) = fresh();
    w.back();
    assert_eq!(w.step, Step::Welcome);
    w.step = Step::Summary;
    w.back();
    assert_eq!(w.step, Step::Summary);
}
