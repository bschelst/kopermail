// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

#[test]
fn a_reset_keeps_accounts_and_the_lock() {
    let mut s = Settings::default();
    s.accounts.push(ExtraAccount {
        id: "a1".into(),
        address: String::new(),
        name: String::new(),
        kind: AccountKind::default(),
    });
    s.general.account_order = vec!["a1".into()];
    s.lock.pin_hash = Some("hash".into());
    s.mail.load_remote_images = !Settings::default().mail.load_remote_images;
    s.mail.trusted_senders = vec!["x@example.com".into()];
    let r = s.reset_keeping_accounts();
    assert_eq!(r.accounts.len(), 1);
    assert_eq!(r.general.account_order, vec!["a1".to_owned()]);
    assert_eq!(r.lock.pin_hash.as_deref(), Some("hash"));
    assert_eq!(r.mail.trusted_senders.len(), 1);
    assert_eq!(
        r.mail.load_remote_images,
        Settings::default().mail.load_remote_images,
        "a choice goes back"
    );
}

use super::*;

#[test]
fn trusted_senders_are_cleaned() {
    let list = vec![
        " Bob@Example.com ".into(),
        "bob@example.com".into(),
        "no-at-sign".into(),
        "x@localhost".into(),
        "a b@c.de".into(),
    ];
    assert_eq!(super::trusted(list), vec!["bob@example.com".to_string()]);
}

#[test]
fn imap_accounts_need_real_servers() {
    use super::AccountKind;
    let ok = AccountKind::Imap {
        imap_host: "imap.gmail.com".into(),
        imap_port: 993,
        smtp_host: "smtp.gmail.com".into(),
        smtp_port: 465,
        username: "me@gmail.com".into(),
        auth: Default::default(),
    };
    assert!(ok.is_valid());
    // an older file has no auth: a password
    let old: AccountKind = serde_json::from_str(
        r#"{"type":"imap","imap_host":"imap.x.org","imap_port":993,"smtp_host":"smtp.x.org","smtp_port":465,"username":"me"}"#,
    )
    .unwrap();
    assert!(matches!(old, AccountKind::Imap { auth: super::MailAuth::Password, .. }));
    let pop = AccountKind::Pop {
        pop_host: "pop.x.org".into(),
        pop_port: 995,
        smtp_host: "smtp.x.org".into(),
        smtp_port: 465,
        username: "me".into(),
        leave: super::PopLeave { remove_after_days: 99_999, ..Default::default() },
    };
    assert!(!pop.is_valid());
    assert_eq!(super::clean_client_id(" 12-ab.apps.googleusercontent.com "), "12-ab.apps.googleusercontent.com");
    assert_eq!(super::clean_client_id("evil<script>.apps.googleusercontent.com"), "");
    let bad = AccountKind::Imap {
        imap_host: "http://evil".into(),
        imap_port: 993,
        smtp_host: "smtp.gmail.com".into(),
        smtp_port: 465,
        username: "me".into(),
        auth: Default::default(),
    };
    assert!(!bad.is_valid());
    // an old settings file has no kind: microsoft
    let old: super::ExtraAccount = serde_json::from_str(r#"{"id":"a1"}"#).unwrap();
    assert_eq!(old.kind, AccountKind::Microsoft);
}

#[test]
fn account_ids_are_safe_folder_names() {
    assert!(ExtraAccount::valid_id("a1764350000000"));
    for bad in ["", "../x", "a/b", "a b", "..", "x".repeat(40).as_str()] {
        assert!(!ExtraAccount::valid_id(bad), "{bad}");
    }
    let s = Settings {
        accounts: vec![
            ExtraAccount {
                id: "../../etc".into(),
                address: String::new(),
                name: String::new(),
                kind: Default::default(),
            },
            ExtraAccount {
                id: "abc".into(),
                address: String::new(),
                name: String::new(),
                kind: Default::default(),
            },
            ExtraAccount {
                id: "abc".into(),
                address: String::new(),
                name: String::new(),
                kind: Default::default(),
            },
        ],
        ..Settings::default()
    }
    .sanitized();
    // the bad one and the double one are gone
    assert_eq!(s.accounts.len(), 1);
    assert_eq!(s.accounts[0].id, "abc");
}
