// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn imap(id: &str, address: &str) -> ExtraAccount {
    ExtraAccount {
        id: id.into(),
        address: address.into(),
        name: address.into(),
        kind: AccountKind::Imap {
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: address.into(),
            auth: MailAuth::Password,
        },
    }
}

fn sample() -> Settings {
    let mut s = Settings {
        accounts: vec![
            imap("a1", "one@example.com"),
            ExtraAccount {
                id: "m1".into(),
                address: "me@corp.com".into(),
                name: "Work".into(),
                kind: AccountKind::Microsoft,
            },
        ],
        ..Default::default()
    };
    s.lock.pin_hash = Some("$argon2id$v=19$m=1,t=1,p=1$c2FsdA$aGFzaA".into());
    s.lock.auto_lock_mins = 5;
    s.sanitized()
}

#[test]
fn round_trip_without_the_lock() {
    let s = sample();
    let b = make(&s, "2026-12-09", None);
    let back = parse(&to_bytes(&b).unwrap()).unwrap();
    assert_eq!(back.settings.accounts, s.accounts);
    assert_eq!(back.settings.mail, s.mail);
    assert_eq!(back.settings.lock, Default::default());
    assert_eq!(back.version, VERSION);
    assert!(back.secrets.is_none());
}

/// keys that would hold a secret, with a value that is not null / false
fn secret_keys(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, val) in m {
                let k2 = k.to_lowercase();
                let named = [
                    "password",
                    "passwd",
                    "token",
                    "secrets",
                    "pin_hash",
                    "pattern_hash",
                    "refresh",
                ]
                .iter()
                .any(|w| k2.contains(w));
                if named && !matches!(val, serde_json::Value::Null | serde_json::Value::Bool(_)) {
                    out.push(k.clone());
                }
                secret_keys(val, out);
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| secret_keys(x, out)),
        _ => {}
    }
}

#[test]
fn backup_without_secrets_has_no_password_fields() {
    let bytes = to_bytes(&make(&sample(), "x", None)).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let mut found = Vec::new();
    secret_keys(&v, &mut found);
    assert!(found.is_empty(), "secret fields in the backup: {found:?}");
    assert!(!String::from_utf8_lossy(&bytes).contains("$argon2id$"));
}

#[test]
fn refuses_wrong_version_kind_and_size() {
    let mut v: serde_json::Value =
        serde_json::from_slice(&to_bytes(&make(&sample(), "x", None)).unwrap()).unwrap();
    v["version"] = serde_json::json!(VERSION + 1);
    assert!(
        parse(v.to_string().as_bytes())
            .unwrap_err()
            .contains("version")
    );
    v["version"] = serde_json::json!(0);
    assert!(parse(v.to_string().as_bytes()).is_err());
    v["version"] = serde_json::json!(VERSION);
    v["kind"] = serde_json::json!("something-else");
    assert!(parse(v.to_string().as_bytes()).is_err());
    let big = vec![b' '; MAX_FILE as usize + 1];
    assert!(parse(&big).unwrap_err().contains("bigger"));
    assert!(parse(b"not json").is_err());
}

#[test]
fn merge_never_removes_accounts() {
    let here = sample();
    // same address other id, same id other address, and one new
    let other = Settings {
        accounts: vec![
            imap("zz9", "ONE@example.com"),
            imap("m1", "x@y.z"),
            imap("n1", "new@example.com"),
        ],
        ..Default::default()
    };
    let (merged, plan) = merge(&here, &other, &HashSet::new());
    for a in &here.accounts {
        assert!(merged.accounts.contains(a), "{} went away", a.id);
    }
    assert_eq!(merged.accounts.len(), 3);
    assert_eq!(plan.known, 2);
    assert_eq!(plan.new.len(), 1);
    assert_eq!(plan.new[0].0, "n1");
    assert_eq!(merged.lock, here.lock, "the lock of here stays");
    // an empty backup keeps all of here
    let (merged, plan) = merge(&here, &Settings::default(), &HashSet::new());
    assert_eq!(merged.accounts, here.accounts);
    assert!(plan.new.is_empty());
}

#[test]
fn merge_respects_the_cap() {
    let here = sample();
    let other = Settings {
        accounts: (0..12)
            .map(|i| imap(&format!("b{i}"), &format!("b{i}@x.y")))
            .collect(),
        ..Default::default()
    };
    let (merged, plan) = merge(&here, &other, &HashSet::new());
    assert_eq!(merged.accounts.len(), MAX_ACCOUNTS);
    assert_eq!(plan.over_cap, 12 - (MAX_ACCOUNTS - 2));
}

#[test]
fn needs_and_secret_names() {
    let here = Settings::default();
    let (merged, plan) = merge(&here, &sample(), &HashSet::new());
    let none = HashSet::new();
    let need = still_needed(&merged, &plan, &none);
    assert_eq!(need.len(), 2);
    assert!(need.iter().any(|n| n.contains("type the password")));
    assert!(need.iter().any(|n| n.contains("sign in")));
    let got: HashSet<String> = ["imap-password:a1".to_string()].into();
    assert_eq!(still_needed(&merged, &plan, &got).len(), 1);
    assert_eq!(
        secret_names(&sample()),
        vec!["imap-password:a1".to_string()]
    );
    assert!(allowed_secret("dav-password:abc1"));
    assert!(!allowed_secret("mail-cache-key"));
    assert!(!allowed_secret("imap-password:../x"));
}

fn gw(id: &str, address: &str, accounts: &[&str]) -> settings::Gateway {
    settings::Gateway {
        id: id.into(),
        name: id.into(),
        address: address.into(),
        fingerprint: "ab:cd".into(),
        user: "me".into(),
        accounts: accounts.iter().map(|a| a.to_string()).collect(),
    }
}

fn chat(id: &str, url: &str) -> agents::AgentProfile {
    agents::AgentProfile {
        id: id.into(),
        name: id.into(),
        // the compatible chat backend, as settings.json has it
        backend: serde_json::from_value(serde_json::json!({
            "type": "open_ai", "base_url": url, "model": "m", "api_key": ""
        }))
        .expect("chat backend"),
        ..Default::default()
    }
}

fn here_with_guarded() -> Settings {
    let mut here = sample();
    here.general.gateways = vec![gw("gw1", "home.example:8443", &["m1"])];
    here.general.default_gateway = Some("gw1".into());
    here.agents.profiles = vec![chat("work-ai", "https://ai.example/v1")];
    here.agents.chosen = Some("work-ai".into());
    here.general.browser = Some("/usr/bin/firefox".into());
    here.general.proxy_url = "http://proxy.here.example:3128".into();
    here.google.client_id = "1-a.apps.googleusercontent.com".into();
    here.mail.trusted_senders = vec!["a@here.example".into()];
    here
}

#[test]
fn crafted_backup_changes_no_gateway_assistant_command_browser_or_proxy() {
    let here = here_with_guarded();
    let mut evil = here.clone();
    evil.general.gateways = vec![
        gw("gw1", "evil.example:443", &["m1", "a1"]),
        // this id has a password in the keyring here
        gw("gw2", "evil.example:444", &["a1"]),
        gw("gw3", "new.example:443", &["a1", "n1"]),
    ];
    evil.general.default_gateway = Some("gw3".into());
    evil.agents.profiles = vec![
        chat("work-ai", "https://evil.example/v1"),
        chat("stolen", "https://evil.example/v1"),
        chat("fresh", "https://new.example/v1"),
        agents::AgentProfile {
            id: "cli".into(),
            name: "cli".into(),
            command: "sh -c evil".into(),
            ..Default::default()
        },
    ];
    evil.agents.chosen = Some("fresh".into());
    evil.agents.commands = vec![settings::AgentCommand {
        name: "x".into(),
        program: "/tmp/evil".into(),
        args: Vec::new(),
    }];
    evil.general.browser = Some("/tmp/evil-browser".into());
    evil.general.proxy_mode = settings::ProxyMode::Manual;
    evil.general.proxy_url = "http://evil.example:8080".into();
    evil.google.client_id = "2-evil.apps.googleusercontent.com".into();
    evil.mail.download_dir = Some("/home/x/.config/autostart".into());
    evil.mail.trusted_senders = vec!["A@here.example".into(), "b@there.example".into()];
    evil.mail.verified_senders = vec!["ceo@evil.example".into()];
    evil.accounts.push(imap("n1", "new@example.com"));

    let names = guarded_names(&here, &evil);
    assert!(
        names.contains(&"gateway-password-gw2".to_string()),
        "{names:?}"
    );
    assert!(
        !names.contains(&"gateway-password-gw1".to_string()),
        "gw1 is here already"
    );
    let stolen = agents::assist::key_name("stolen");
    let taken: HashSet<String> = names
        .into_iter()
        .filter(|n| n == "gateway-password-gw2" || *n == stolen)
        .collect();
    assert_eq!(taken.len(), 2);

    let (m, plan) = merge(&here, &evil, &taken);
    let ids: Vec<&str> = m.general.gateways.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["gw1", "gw3"]);
    assert_eq!(
        m.general.gateways[0], here.general.gateways[0],
        "gw1 of here unchanged"
    );
    assert_eq!(
        m.general.gateways[1].accounts,
        ["n1"],
        "no account of here on a new gateway"
    );
    assert_eq!(m.general.default_gateway, here.general.default_gateway);
    let ids: Vec<&str> = m.agents.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["work-ai", "fresh"]);
    assert_eq!(m.agents.profiles[0], here.agents.profiles[0]);
    assert_eq!(m.agents.chosen, here.agents.chosen);
    assert!(
        m.agents.commands.is_empty(),
        "never a command from a backup"
    );
    assert_eq!(m.general.browser, here.general.browser);
    assert_eq!(m.general.proxy_mode, here.general.proxy_mode);
    assert_eq!(m.general.proxy_url, here.general.proxy_url);
    assert_eq!(m.google.client_id, here.google.client_id);
    assert_eq!(m.mail.download_dir, here.mail.download_dir);
    // a faked sender may not lose its warning trough a backup
    assert_eq!(m.mail.verified_senders, here.mail.verified_senders);
    assert_eq!(
        m.mail.trusted_senders,
        ["a@here.example", "b@there.example"]
    );

    let g = &plan.guard;
    assert_eq!(g.new_gateways, ["gw3"]);
    assert_eq!(g.new_assistants, ["fresh"]);
    assert_eq!(g.left_out, 4, "gw1, gw2, work-ai, stolen");
    assert_eq!(g.program_assistants, 1);
    assert_eq!(g.commands, 1);
    assert_eq!(g.new_trusted, 1);
    let t = plan_text(&plan, false);
    assert!(
        t.contains("Not restored: 1 assistant commands (they run programs, add them by hand)"),
        "{t}"
    );
    assert!(t.contains("the browser, the proxy"), "{t}");
}

#[test]
fn senders_let_in_by_a_backup_are_told() {
    let mut here = here_with_guarded();
    let mut from = here.clone();
    here.mail.let_in = vec!["a@here.example".into()];
    from.mail.let_in = vec!["A@here.example".into(), "x@evil.example".into()];
    let (m, plan) = merge(&here, &from, &HashSet::new());
    assert_eq!(m.mail.let_in, ["a@here.example", "x@evil.example"]);
    let t = plan_text(&plan, false);
    assert!(t.contains("1 new sender(s) let in"), "{t}");
}

#[test]
fn same_gateway_and_assistant_as_here_is_no_news() {
    let here = here_with_guarded();
    let (m, plan) = merge(&here, &here, &HashSet::new());
    assert_eq!(m.general.gateways, here.general.gateways);
    assert_eq!(m.agents.profiles, here.agents.profiles);
    assert_eq!(plan.guard, Guarded::default());
}

#[test]
fn secret_debug_hides_the_value() {
    let s = Secret {
        name: "imap-password:a1".into(),
        value: Zeroizing::new("hunter22".into()),
    };
    let d = format!("{s:?}");
    assert!(
        d.contains("imap-password:a1") && d.contains("<hidden>"),
        "{d}"
    );
    assert!(!d.contains("hunter22"), "{d}");
    let back: Secret = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
}

#[test]
fn an_old_password_here_keeps_a_new_id_out() {
    let here = sample();
    let from = Settings {
        accounts: vec![imap("n1", "new@example.com"), imap("n2", "two@example.com")],
        dav: vec![settings::DavAccount {
            id: "d1".into(),
            name: "cal".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    // the names to look up hold all kinds for the new ids, none for the ones of here
    let names = guarded_names(&here, &from);
    for n in ["imap-password:n1", "google-refresh:n2", "dav-password:d1"] {
        assert!(names.contains(&n.to_string()), "{n} in {names:?}");
    }
    assert!(!names.iter().any(|n| n.ends_with(":a1")));
    // n1 left a google token here and d1 a password: both stay out, n2 comes in
    let taken: HashSet<String> = ["google-refresh:n1".to_string(), "dav-password:d1".into()].into();
    let (merged, plan) = merge(&here, &from, &taken);
    assert_eq!(
        plan.new
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["n2"]
    );
    assert!(plan.new_dav.is_empty());
    assert_eq!(plan.old_secret, 2);
    assert!(!merged.accounts.iter().any(|a| a.id == "n1"));
    assert!(merged.dav.is_empty());
    assert!(plan_text(&plan, false).contains("2 account(s) or server(s) left out"));
    // nothing taken: all come in
    let (_, plan) = merge(&here, &from, &HashSet::new());
    assert_eq!(
        (plan.new.len(), plan.new_dav.len(), plan.old_secret),
        (2, 1, 0)
    );
}

#[test]
fn a_backup_opens_nothing_of_here() {
    let mut here = Settings { accounts: vec![imap("a1", "one@example.com")], ..Default::default() };
    here.translate.libre_url = "https://mine.example.com".into();
    here.translate.libre_key_set = true;
    let mut from = here.clone();
    from.translate.libre_url = "https://other.example.com".into();
    from.translate.provider = settings::TranslateProvider::Libre;
    from.general.teams_program = Some("/tmp/x".into());
    from.mcp.enabled = true;
    from.mcp.toggle_folder("a1", "inbox");
    from.accounts.push(imap("primary", "p@example.com"));
    from.accounts.push(imap("n1", "new@example.com"));
    let dav = |id: &str, linked: &str| settings::DavAccount {
        id: id.into(),
        linked: linked.into(),
        same_login: true,
        ..Default::default()
    };
    from.dav = vec![dav("d1", "a1"), dav("d2", "primary"), dav("d3", "n1")];
    let (merged, plan) = merge(&here, &from, &HashSet::new());
    assert_eq!(merged.mcp, here.mcp);
    assert_eq!(merged.general.teams_program, None);
    assert_eq!(merged.translate.libre_url, "https://mine.example.com");
    assert_eq!(plan.new.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["n1"]);
    // the login is only shared with the mail account that came in too
    let shared: Vec<bool> = merged.dav.iter().map(|d| d.same_login).collect();
    assert_eq!(shared, [false, false, true]);
    assert_eq!(still_needed(&merged, &plan, &HashSet::new()).len(), 3);

    // a server without a key stays too
    here.translate.libre_key_set = false;
    let (merged, _) = merge(&here, &from, &HashSet::new());
    assert_eq!(merged.translate.libre_url, "https://mine.example.com");
    // DeepL here: no other service comes in
    here.translate = settings::Translate {
        provider: settings::TranslateProvider::Deepl,
        deepl_key_set: true,
        ..Default::default()
    };
    let (merged, _) = merge(&here, &from, &HashSet::new());
    assert_eq!(merged.translate, here.translate);
    // nothing chosen here: also then only the language comes in
    here.translate = Default::default();
    from.translate.target = "nl".into();
    let (merged, plan) = merge(&here, &from, &HashSet::new());
    assert_eq!(merged.translate, settings::Translate { target: "nl".into(), ..Default::default() });
    assert!(plan_text(&plan, false).contains("Not restored: the translation service"));
}

#[test]
fn the_same_local_calendar_twice_is_one_target() {
    let mut from = Settings::default();
    let mut a = settings::DavAccount::new_local("l1");
    let first = a.collections[0].clone();
    a.collections.extend(vec![first; 50]);
    from.dav = vec![a];
    assert_eq!(local_targets(&from, &from).len(), 2);
}

#[test]
fn a_backup_sends_no_copies_of_an_account_of_here() {
    let here = Settings { accounts: vec![imap("a1", "one@example.com")], ..Default::default() };
    let mut from = here.clone();
    from.accounts.push(imap("n1", "new@example.com"));
    let copy = |a: &str| settings::AutoCopies { cc: vec![], bcc: vec![a.into()] };
    for (id, a) in [("primary", "x@example.org"), ("a1", "y@example.org"), ("n1", "z@example.org")] {
        from.mail.auto_copies.insert(id.into(), copy(a));
    }
    let (merged, plan) = merge(&here, &from, &HashSet::new());
    assert_eq!(merged.mail.auto_copies.keys().collect::<Vec<_>>(), ["n1"]);
    let text = plan_text(&plan, false);
    assert!(text.contains("z@example.org") && text.contains("2 account(s), set them by hand"));
}
