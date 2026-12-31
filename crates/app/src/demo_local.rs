// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Demo of an imap account with Focused and Other decided here and two local rules:
//! --demo-open=imap-focus, imap-other, imap-rules and imap-rule-edit.
//! The mails go through the real classification and rule pass, nothing connects.

use gpui::{Context, Window};
use outlook_core::{Folder, MessageSummary};
use settings::{LocalRule, RuleMe};
use store::Store;

use crate::settings::Section;
use crate::state::Shell;

pub(crate) const MODES: [&str; 6] =
    ["imap-focus", "imap-junk", "imap-new", "imap-other", "imap-rules", "imap-rule-edit"];

const ACCOUNT: &str = crate::demo_accounts::IMAP_ID;
const INBOX: &str = "i-inbox";
const SENT: &str = "i-sent";
const SHOPPING: &str = "i-shopping";

/// (name, address, subject, preview, hours ago, headers, thread)
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    i64,
    &'static [(&'static str, &'static str)],
    &'static str,
);

const INBOX_ROWS: [Row; 10] = [
    (
        "Sam Peeters",
        "sam@peeters.example",
        "Saturday bbq?",
        "We fire it up around six, bring the kids. Can you take the salad?",
        1,
        &[],
        "",
    ),
    (
        "Lena Smit",
        "lena@studio.example",
        "Re: Kitchen drawings",
        "Here is the new version with the window moved 40 cm to the left.",
        2,
        &[],
        "kitchen",
    ),
    (
        "Jan Claes",
        "jan@claes.example",
        "[cycling] Route for Sunday",
        "I put the route on the list, 85 km with a coffee stop in Lier.",
        3,
        &[("List-Id", "<cycling.lists.example.org>")],
        "",
    ),
    (
        "Shop Deals",
        "deals@news.shop.example",
        "Up to 50% off this weekend",
        "Only until Sunday: the whole garden collection at half price.",
        4,
        &[("List-Unsubscribe", "<https://news.shop.example/u?id=1>")],
        "",
    ),
    (
        "Dental Practice",
        "frontdesk@dental.example",
        "Your appointment on Tuesday",
        "This is to confirm your appointment on Tuesday at 9:30.",
        5,
        &[],
        "",
    ),
    (
        "The Weekly Paper",
        "newsletter@paper.example",
        "This week: the new bridge",
        "Read about the bridge, the elections and the weather of the summer.",
        7,
        &[],
        "",
    ),
    (
        "Bank",
        "donotreply@bank.example",
        "Your statement is ready",
        "Your monthly statement can be found in the app.",
        9,
        &[],
        "",
    ),
    (
        "Travel Club",
        "info@travelclub.example",
        "Members trip to Porto",
        "Sign up before the end of the month, places are limited.",
        12,
        &[("Precedence", "bulk")],
        "",
    ),
    (
        "Build server",
        "noreply@builds.example",
        "Build 1842 passed",
        "All 312 tests passed on main.",
        20,
        &[("Auto-Submitted", "auto-generated")],
        "",
    ),
    (
        "Mail Delivery System",
        "mailer-daemon@mx.fastmail.example",
        "Undelivered mail returned to sender",
        "The mail to old@example.org could not be delivered.",
        26,
        &[],
        "",
    ),
];

/// mail that comes in after the first pass: the rules handle these
const NEW_ROWS: [Row; 2] = [
    (
        "Green Energy",
        "billing@energy.example",
        "Invoice 2026-118",
        "Your invoice for November is attached, the amount is taken on the 15th.",
        0,
        &[],
        "",
    ),
    (
        "Shop Deals",
        "deals@news.shop.example",
        "Flash sale: 3 hours only",
        "Everything in the garden collection with an extra 20% off.",
        0,
        &[("List-Unsubscribe", "<https://news.shop.example/u?id=2>")],
        "",
    ),
];

fn header(list: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    move |n| {
        list.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(n))
            .map(|(_, v)| (*v).to_owned())
    }
}

/// A row like the imap list would give it: Other when the headers say bulk.
fn summary(i: usize, r: &Row, folder: &str, now: i64) -> MessageSummary {
    let (name, addr, subject, preview, hours, headers, thread) = *r;
    let bulk = outlook_core::focus::bulk_signal(header(headers), addr).is_some();
    MessageSummary {
        id: format!("{folder}-{i}"),
        folder_id: folder.into(),
        subject: subject.into(),
        from: name.into(),
        preview: preview.into(),
        received: now - hours * 3600 - i as i64 * 60,
        is_read: hours > 6,
        from_address: addr.into(),
        conversation_id: thread.into(),
        focused: !bulk,
        to: "Alex Morgan <alex@fastmail.com>".into(),
        size: 4_000,
        ..MessageSummary::default()
    }
}

fn seed(st: &mut Store, now: i64) -> store::Result<()> {
    st.clear()?;
    let folders = [
        (INBOX, "Inbox"),
        ("i-drafts", "Drafts"),
        (SENT, "Sent"),
        ("i-trash", "Trash"),
        ("i-junk", "Junk"),
        ("i-archive", "Archive"),
        (SHOPPING, "Shopping"),
    ];
    let list: Vec<Folder> = folders
        .iter()
        .map(|(id, name)| Folder {
            id: (*id).into(),
            name: (*name).into(),
            unread: 0,
            parent_id: None,
            total: 0,
        })
        .collect();
    st.upsert_folders(&list)?;
    let ranks: Vec<(String, u32)> = folders[..6]
        .iter()
        .zip(0u32..)
        .map(|((id, _), r)| ((*id).into(), r))
        .collect();
    st.set_folder_ranks(&ranks)?;
    let rows: Vec<MessageSummary> = INBOX_ROWS
        .iter()
        .enumerate()
        .map(|(i, r)| summary(i, r, INBOX, now))
        .collect();
    st.upsert_messages(&rows)?;
    // what I sent: Sam and Jan I wrote to, Lena's thread I am in
    let sent = [
        ("Sam Peeters <sam@peeters.example>", "Re: Saturday", ""),
        ("Jan Claes <jan@claes.example>", "Sunday ride", ""),
        (
            "Lena Smit <lena@studio.example>",
            "Kitchen drawings",
            "kitchen",
        ),
    ];
    let sent: Vec<MessageSummary> = sent
        .iter()
        .enumerate()
        .map(|(i, (to, subject, thread))| MessageSummary {
            id: format!("{SENT}-{i}"),
            folder_id: SENT.into(),
            subject: (*subject).into(),
            from: "Alex Morgan".into(),
            received: now - 86_400 * (i as i64 + 2),
            is_read: true,
            from_address: "alex@fastmail.com".into(),
            conversation_id: (*thread).into(),
            to: (*to).into(),
            ..MessageSummary::default()
        })
        .collect();
    st.upsert_messages(&sent)
}

fn rules() -> Vec<LocalRule> {
    vec![
        LocalRule {
            id: "demo-bills".into(),
            name: "Bills".into(),
            enabled: true,
            subject_contains: vec!["invoice".into(), "statement".into()],
            flag: true,
            categories: vec!["Bills".into()],
            focus: Some(true),
            ..LocalRule::default()
        },
        LocalRule {
            id: "demo-shops".into(),
            name: "Shops".into(),
            enabled: true,
            sender_contains: vec!["shop.example".into()],
            me: RuleMe::Any,
            move_to: Some(SHOPPING.into()),
            mark_read: true,
            stop: true,
            ..LocalRule::default()
        },
    ]
}

/// Mail the junk filter learned from, and one new mail that looks like the junk.
fn junk_rows(now: i64) -> Vec<MessageSummary> {
    let row = |folder: &str, i: i64, name: &str, subject: &str, preview: &str| MessageSummary {
        id: format!("{folder}-learn-{i}"),
        folder_id: folder.into(),
        from: name.into(),
        from_address: format!("mail{i}@{}.example", name.to_lowercase().replace(' ', "")),
        subject: subject.into(),
        preview: preview.into(),
        received: now - 86_400 * (i + 1),
        is_read: true,
        ..MessageSummary::default()
    };
    let prize = "Claim your free prize money today, click here before midnight.";
    let mut out: Vec<MessageSummary> = (0..25)
        .flat_map(|i| {
            [
                row("i-junk", i, "Lucky Winner", "You won a prize", prize),
                row("i-archive", i, "Project Team", "Meeting notes", "The notes of our project meeting this week."),
            ]
        })
        .collect();
    out.push(MessageSummary {
        id: format!("{INBOX}-prize"),
        folder_id: INBOX.into(),
        received: now,
        is_read: false,
        ..row("i-junk", 99, "Lucky Winner", "You won a prize", prize)
    });
    out
}

/// The imap demo account open, its inbox sorted, then two new mails for the rules.
pub(crate) fn setup(s: &mut Shell, open: &str, cx: &mut Context<Shell>) {
    crate::demo_accounts::setup(s, "accounts");
    let now = chrono::Utc::now().timestamp();
    let Some(store) = s.store_for(ACCOUNT) else {
        tracing::warn!("demo imap account without a cache");
        return;
    };
    if let Ok(mut st) = store.lock()
        && let Err(e) = seed(&mut st, now)
    {
        tracing::warn!("demo imap cache: {e}");
    }
    s.settings.local_mail.rules.insert(ACCOUNT.into(), rules());
    // the build mails are wanted: this sender is always Focused
    s.settings
        .local_mail
        .focus_senders
        .entry(ACCOUNT.into())
        .or_default()
        .insert("noreply@builds.example".into(), true);
    s.switch_account(ACCOUNT, cx);
    // the first pass: Focused or Other for what is there, the rules leave old mail alone
    s.after_local_sync(ACCOUNT, cx);
    if let Ok(mut st) = store.lock() {
        let rows: Vec<MessageSummary> = NEW_ROWS
            .iter()
            .enumerate()
            .map(|(i, r)| summary(i, r, &format!("{INBOX}-new"), now))
            .map(|m| MessageSummary {
                folder_id: INBOX.into(),
                ..m
            })
            .collect();
        let _ = st.upsert_messages(&rows);
        if open == "imap-junk" {
            s.settings.mail.junk_filter = true;
            let _ = st.upsert_messages(&junk_rows(now));
        }
    }
    // the next sync: the new ones get their focus and the rules run on them
    s.after_local_sync(ACCOUNT, cx);
    if open == "imap-new" {
        s.settings.mail.hold_new_senders = true;
        s.settings.mail.hold_since = now - 2 * 86_400;
    }
    if open == "imap-other" {
        s.focus_tab = store::Focus::Other;
    }
    s.reload_from_store();
}

pub(crate) fn with_window(shell: &gpui::Entity<Shell>, open: &str, cx: &mut gpui::App) {
    if !matches!(open, "imap-rules" | "imap-rule-edit") {
        return;
    }
    let handle = shell.read(cx).main_window;
    let shell = shell.clone();
    let open = open.to_owned();
    let _ = handle.update(cx, |_, window, cx| {
        shell.update(cx, |s, cx| rules_page(s, &open, window, cx));
    });
}

fn rules_page(s: &mut Shell, open: &str, window: &mut Window, cx: &mut Context<Shell>) {
    s.open_section(Section::Rules, window, cx);
    if open == "imap-rule-edit" {
        let first = s.forms.rules.as_ref().and_then(|f| f.list.first().cloned());
        s.edit_rule(first, window, cx);
    }
}
