// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Demo values for Settings > Account with more kinds of accounts (an imap one and a
//! shared mailbox) and their Edit form, and the quotes of {{KM_Cookie}}.
//! Nothing here connects: the accounts get a cache, no session.

use std::sync::{Arc, Mutex};

use gpui::{Context, Window};
use outlook_core::SessionState;
use session::TokenCache;
use settings::{AccountKind, ExtraAccount};

use crate::accounts::{AccountRt, PRIMARY};
use crate::settings::Section;
use crate::state::Shell;

pub(crate) const IMAP_ID: &str = "a1";
const SHARED_ID: &str = "s1";
const POP_ID: &str = "p1";
const GMAIL_ID: &str = "g1";
/// a made up client id for the screens, it never goes to google
const DEMO_CLIENT_ID: &str = "123456789012-demo0example.apps.googleusercontent.com";

/// the --demo-open values of these pages
pub(crate) const MODES: [&str; 12] = [
    "accounts",
    "account-edit",
    "account-edit-imap",
    "account-edit-shared",
    "quotes",
    "google-client",
    "gmail-add",
    "pop-add",
    "pop-edit",
    "many-smime",
    "many-pgp",
    "many-calendar",
];

/// made up names for the screens with many accounts (the account picker)
const MANY: [(&str, &str); 8] = [
    ("m1", "Work Mail"),
    ("m2", "Family"),
    ("m3", "Sport club"),
    ("m4", "Webshop"),
    ("m5", "Old address"),
    ("m6", "Newsletter box"),
    ("m7", "Volunteer"),
    ("m8", "Side project"),
];

/// Made-up accounts in every state: connected, starting, stopped, not signed in and
/// four that wait for their sign-in (the banner with "and N more", the status panel).
pub(crate) fn waiting_sign_ins(s: &mut Shell) {
    let stopped = "Gateway: the browser did not start: browser C:\\Program Files (x86)\\\
                   Microsoft\\Edge\\Application\\msedge.exe exited (exit code 0)";
    let list = [
        ("w1", "Sales desk", SessionState::Ready { hosts: vec![] }),
        ("w2", "Harbour office", SessionState::Starting),
        ("w3", "Night shift", SessionState::Failed(stopped.into())),
        ("w4", "Customs team", SessionState::NeedsSignIn),
        ("w5", "Archive box", SessionState::NeedsSignIn),
        ("w6", "Planning", SessionState::NeedsSignIn),
        ("w7", "Board room", SessionState::NeedsSignIn),
        ("w8", "Old address", SessionState::Idle),
    ];
    for (id, name, state) in list {
        let address = format!("{}@example.com", name.to_lowercase().replace(' ', "."));
        add(
            s,
            ExtraAccount {
                id: id.into(),
                address,
                name: name.into(),
                kind: AccountKind::Microsoft,
            },
            state,
        );
    }
    s.status_log.accounts_open = true;
}

/// Many imap accounts more, so the picker gets its search field.
fn add_many(s: &mut Shell) {
    for (id, name) in MANY {
        let address = format!("{}@example.org", name.to_lowercase().replace(' ', "."));
        add(
            s,
            ExtraAccount {
                id: id.into(),
                address: address.clone(),
                name: name.into(),
                kind: AccountKind::Imap {
                    imap_host: "imap.example.org".into(),
                    imap_port: 993,
                    smtp_host: "smtp.example.org".into(),
                    smtp_port: 465,
                    username: address,
                    auth: Default::default(),
                },
            },
            SessionState::Idle,
        );
    }
}

fn add(s: &mut Shell, entry: ExtraAccount, session: SessionState) {
    let Ok((store, database, dir)) = s.account_cache(&entry.id) else {
        tracing::warn!("demo account without a cache");
        return;
    };
    s.others.push(AccountRt {
        id: entry.id.clone(),
        name: entry.name.clone(),
        address: entry.address.clone(),
        store: Arc::new(Mutex::new(store)),
        handle: None,
        tokens: TokenCache::default(),
        session,
        profile: dir.join("browser-profile"),
        database,
        task: None,
        pump: None,
        syncing: false,
        last_full_tree: None,
        photo: None,
        unread_count: 0,
        kind: entry.kind.clone(),
        folders: Vec::new(),
        ranks: Default::default(),
    });
    s.settings.accounts.push(entry);
}

/// An imap account and a shared mailbox next to the demo account.
pub(crate) fn setup(s: &mut Shell, open: &str) {
    if open == "quotes" {
        s.settings.mail.cookies =
            "Less is more.\nFirst make it work, then make it nice.\nCarpe diem.".into();
        return;
    }
    if s.account.is_none() {
        s.account = Some(("Alex Morgan".into(), "you@example.com".into()));
    }
    add(
        s,
        ExtraAccount {
            id: IMAP_ID.into(),
            address: "alex@fastmail.com".into(),
            name: "Alex Morgan".into(),
            kind: AccountKind::Imap {
                imap_host: "imap.fastmail.com".into(),
                imap_port: 993,
                smtp_host: "smtp.fastmail.com".into(),
                smtp_port: 465,
                username: "alex@fastmail.com".into(),
                auth: Default::default(),
            },
        },
        SessionState::Idle,
    );
    if matches!(open, "google-client" | "gmail-add" | "pop-edit") {
        s.settings.google.client_id = DEMO_CLIENT_ID.into();
    }
    add(
        s,
        ExtraAccount {
            id: GMAIL_ID.into(),
            address: "alex.morgan@gmail.com".into(),
            name: "Alex Morgan".into(),
            kind: AccountKind::Imap {
                imap_host: "imap.gmail.com".into(),
                imap_port: 993,
                smtp_host: "smtp.gmail.com".into(),
                smtp_port: 465,
                username: "alex.morgan@gmail.com".into(),
                auth: settings::MailAuth::Google,
            },
        },
        SessionState::Idle,
    );
    add(
        s,
        ExtraAccount {
            id: POP_ID.into(),
            address: "alex@example.net".into(),
            name: "Alex Morgan".into(),
            kind: AccountKind::Pop {
                pop_host: "pop.example.net".into(),
                pop_port: 995,
                smtp_host: "smtp.example.net".into(),
                smtp_port: 587,
                username: "alex@example.net".into(),
                leave: settings::PopLeave {
                    keep: true,
                    remove_after_days: 14,
                    remove_when_deleted: true,
                },
            },
        },
        SessionState::Idle,
    );
    add(
        s,
        ExtraAccount {
            id: SHARED_ID.into(),
            address: "support@example.com".into(),
            name: "support@example.com".into(),
            kind: AccountKind::Shared {
                owner: PRIMARY.into(),
                address: "support@example.com".into(),
            },
        },
        SessionState::Starting,
    );
    if open.starts_with("many-") {
        add_many(s);
    }
}

/// The page, and the form for `account-edit-*`.
pub(crate) fn with_window(s: &mut Shell, open: &str, window: &mut Window, cx: &mut Context<Shell>) {
    let section = match open {
        "quotes" => Section::Signatures,
        "many-smime" => Section::Encryption,
        "many-pgp" => Section::Encryption,
        _ => Section::Account,
    };
    if open == "many-calendar" {
        s.open_calendar(cx);
        return;
    }
    s.open_section(section, window, cx);
    let edit = match open {
        "account-edit-imap" => Some(IMAP_ID),
        "account-edit-shared" => Some(SHARED_ID),
        "account-edit" => Some(PRIMARY),
        "pop-edit" => Some(POP_ID),
        _ => None,
    };
    if let Some(id) = edit {
        s.open_account_edit(id.into(), window, cx);
    }
    match open {
        "google-client" => s.open_google_form(window, cx),
        "gmail-add" => s.open_gmail_form(window, cx),
        "pop-add" => {
            s.open_mail_form(true, window, cx);
            if let Some(f) = s.imap_form.as_mut() {
                f.leave.keep = true;
            }
        }
        _ => {}
    }
}
