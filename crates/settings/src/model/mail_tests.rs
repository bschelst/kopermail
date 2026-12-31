// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn statistics_are_on_by_default_also_in_an_old_file() {
    assert!(General::default().statistics);
    let old: General = serde_json::from_str(r#"{"headless": false}"#).unwrap();
    assert!(old.statistics);
    assert!(!old.headless);
}

#[test]
fn snippets_are_cleaned() {
    let mail = Mail {
        signatures: vec![
            Signature {
                name: " Work\n".into(),
                text: "Bart".into(),
                accounts: Vec::new(),
            },
            Signature {
                name: "  ".into(),
                text: "x".into(),
                accounts: Vec::new(),
            },
            Signature {
                name: "Big".into(),
                text: "x".repeat(MAX_SNIPPET_BYTES + 1),
                accounts: Vec::new(),
            },
        ],
        signature_new: Some("Work".into()),
        signature_reply: Some("gone".into()),
        undo_send_secs: 999,
        download_dir: Some("relative/dir".into()),
        ..Mail::default()
    }
    .sanitized();
    assert_eq!(mail.signatures.len(), 1);
    assert_eq!(mail.signatures[0].name, "Work");
    assert_eq!(mail.signature_new.as_deref(), Some("Work"));
    assert_eq!(mail.signature_reply, None);
    assert_eq!(mail.undo_send_secs, MAX_UNDO_SECS);
    assert_eq!(mail.download_dir, None);
}

#[test]
fn todo_settings_are_on_when_missing() {
    let s: Settings = serde_json::from_str("{}").unwrap();
    assert!(s.todo.confirm_delete && s.todo.new_on_top && s.todo.show_planned);
    let s: Settings = serde_json::from_str(r#"{"todo": {"confirm_delete": false}}"#).unwrap();
    assert!(!s.todo.confirm_delete);
    assert!(s.todo.starred_on_top, "the rest keeps its default");
}

#[test]
fn teams_meetings_open_in_the_browser_by_default() {
    assert_eq!(TeamsOpen::default(), TeamsOpen::Browser);
    // a saved choice stays as it was
    let g: TeamsOpen = serde_json::from_str("\"rusty-teams\"").unwrap();
    assert_eq!(g, TeamsOpen::RustyTeams);
}

#[test]
fn a_relative_teams_program_is_dropped() {
    let with = |p: PathBuf| {
        let mut s = Settings::default();
        s.general.teams_program = Some(p);
        s.sanitized().general.teams_program
    };
    assert_eq!(with("teams".into()), None);
    let full = std::env::temp_dir().join("teams");
    assert_eq!(with(full.clone()), Some(full));
}

#[test]
fn shared_mailbox_kind_checks_owner_and_address() {
    let ok = AccountKind::Shared {
        owner: "primary".into(),
        address: "desk@contoso.com".into(),
    };
    assert!(ok.is_valid());
    let bad = AccountKind::Shared {
        owner: "primary".into(),
        address: "desk/x@contoso.com".into(),
    };
    assert!(!bad.is_valid());
    let json = serde_json::to_string(&ok).unwrap();
    assert!(json.contains(r#""type":"shared""#), "{json}");
}

#[test]
fn signatures_per_account() {
    let sig = |name: &str, accounts: &[&str]| Signature {
        name: name.into(),
        text: "x".into(),
        accounts: accounts.iter().map(|a| a.to_string()).collect(),
    };
    let m = Mail {
        signatures: vec![
            sig("Work", &["primary"]),
            sig("Home", &["a1"]),
            sig("All", &[]),
        ],
        signature_new: Some("All".into()),
        signature_defaults: vec![SignatureDefault {
            account: "primary".into(),
            new: Some("Work".into()),
            reply: None,
        }],
        ..Mail::default()
    };
    let names = |l: Vec<Signature>| l.into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names(m.signatures_for("primary")), ["Work", "All"]);
    assert_eq!(names(m.signatures_for("a1")), ["Home", "All"]);
    // own default first, else the general one
    assert_eq!(m.default_signature("primary", false).unwrap().name, "Work");
    assert_eq!(m.default_signature("a1", false).unwrap().name, "All");
    assert!(m.default_signature("a1", true).is_none());
    // a default that is not for the account is not used
    let m2 = Mail {
        signature_new: Some("Home".into()),
        ..m.clone()
    };
    assert!(m2.default_signature("a2", false).is_none());
    // old settings without accounts: for all
    let old: Signature = serde_json::from_str(r#"{"name":"S","text":"t"}"#).unwrap();
    assert!(snippet_for(&old.accounts, "anything"));
    // bad ids and defaults of unknown signatures go
    let dirty = Mail {
        signatures: vec![sig("Work", &["primary", "../x", "primary"])],
        signature_defaults: vec![SignatureDefault {
            account: "primary".into(),
            new: Some("Gone".into()),
            reply: Some("Work".into()),
        }],
        ..Mail::default()
    }
    .sanitized();
    assert_eq!(dirty.signatures[0].accounts, ["primary"]);
    assert_eq!(dirty.signature_defaults[0].new, None);
    assert_eq!(dirty.signature_defaults[0].reply.as_deref(), Some("Work"));
}

#[test]
fn two_account_signatures_can_both_be_on() {
    let sig = |name: &str, accounts: &[&str]| Signature {
        name: name.into(),
        text: "x".into(),
        accounts: accounts.iter().map(|a| a.to_string()).collect(),
    };
    let mut m = Mail {
        signatures: vec![sig("Rack", &["a1"]), sig("Bt", &["primary"]), sig("All", &[])],
        signature_new: Some("Rack".into()),
        ..Mail::default()
    };
    // the old general choice still counts for its own account
    assert!(m.signature_is_default("Rack", false));
    m.set_signature_default("Bt", false, true);
    m.set_signature_default("Rack", false, true);
    assert!(m.signature_is_default("Bt", false));
    assert!(m.signature_is_default("Rack", false));
    assert_eq!(m.default_signature("primary", false).unwrap().name, "Bt");
    assert_eq!(m.default_signature("a1", false).unwrap().name, "Rack");
    // replies stay apart
    assert!(!m.signature_is_default("Bt", true));
    // off clears only that account, also the old general choice
    m.set_signature_default("Rack", false, false);
    assert!(!m.signature_is_default("Rack", false));
    assert!(m.signature_new.is_none());
    assert!(m.signature_is_default("Bt", false));
    // one for all accounts still is the general one
    m.set_signature_default("All", true, true);
    assert_eq!(m.signature_reply.as_deref(), Some("All"));
    m.set_signature_default("All", true, false);
    assert!(m.signature_reply.is_none());
    // unknown names do nothing
    m.set_signature_default("Nope", false, true);
    assert!(!m.signature_is_default("Nope", false));
}

#[test]
fn account_label_is_one_short_line() {
    assert_eq!(clean_account_label("  Work\n mail  "), "Work mail");
    assert_eq!(
        clean_account_label(&"x".repeat(100)).chars().count(),
        MAX_ACCOUNT_LABEL
    );
    assert_eq!(clean_account_label("   "), "");
}

#[test]
fn client_name_is_one_short_line() {
    assert_eq!(clean_client_name("  Bart\n laptop "), "Bart laptop");
    assert_eq!(clean_client_name(&"x".repeat(100)).chars().count(), MAX_CLIENT_NAME);
    let g = General {
        client_name: " Home pc ".into(),
        ..General::default()
    };
    assert_eq!(g.computer_name(), "Home pc");
}

#[test]
fn lock_settings_are_kept_sane() {
    let s: Settings = serde_json::from_str("{}").unwrap();
    assert!(!s.lock.has_pin());
    let raw = r#"{"lock": {"pin_hash": "bad hash\n", "auto_lock_mins": 9999, "lock_on_start": true}}"#;
    let s: Settings = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
    assert!(
        !s.lock.has_pin(),
        "a hash with control signs or spaces is dropped"
    );
    assert_eq!(s.lock.auto_lock_mins, MAX_AUTO_LOCK_MINS);
    // a pattern without a pin does not stay
    let raw = r#"{"lock": {"pattern_hash": "$argon2id$v=19$x"}}"#;
    let s: Settings = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
    assert!(!s.lock.has_pattern());
}

#[test]
fn senders_that_were_let_in_stay_after_a_reset() {
    let raw = r#"{"mail": {"hold_new_senders": true, "let_in": ["Ann@X.example", "root@localhost", "ann@x.example"]}}"#;
    let s: Settings = serde_json::from_str::<Settings>(raw).unwrap().sanitized();
    assert_eq!(s.mail.let_in, ["ann@x.example"]);
    let r = s.reset_keeping_accounts();
    assert_eq!(r.mail.let_in, ["ann@x.example"]);
    assert!(!r.mail.hold_new_senders);
    // an old file has none of it
    assert!(!serde_json::from_str::<Settings>("{}").unwrap().mail.hold_new_senders);
}
