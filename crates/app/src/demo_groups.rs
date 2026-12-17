// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Demo of account groups: the demo accounts in "Work" and "Home", the pop one in no
//! group. --demo-open=groups, groups-folded, groups-work (only Work, All inboxes) and
//! groups-settings. Each account gets a small cache so the pane has something to show.

use gpui::{Context, Window};
use outlook_core::{Folder, MessageSummary};

use crate::settings::Section;
use crate::state::Shell;

pub(crate) const MODES: [&str; 9] = [
    "groups",
    "groups-folded",
    "groups-work",
    "groups-settings",
    // Home picked as after a restart, the open account is in Work: it stays in the pane
    "groups-restart",
    // the group of the open account folded: its tree stays
    "groups-folded-active",
    // a picked group without accounts: a line and the way back
    "groups-empty",
    // Settings > Mail with a sync interval per group and the inbox check
    "groups-sync",
    // Home in All inboxes with the club mail that is in two accounts, opened
    "groups-twins",
];

/// (account, mails in its inbox: (from, address, subject, preview, hours ago))
type Mail = (&'static str, &'static str, &'static str, &'static str, i64);

const MAILS: [(&str, &[Mail]); 4] = [
    (
        "s1",
        &[
            ("Nora Visser", "nora@customer.example", "Login problem", "Since this morning the portal says my password is wrong.", 1),
            ("Ben Hart", "ben@shop.example", "Invoice 2291", "Can you send the invoice again, the first one bounced.", 5),
        ],
    ),
    (
        "a1",
        &[
            // the same club mail in a1 and g1: All inboxes marks the two as one mail
            ("Swim club", "info@swim.example", "Training moves to Thursday", "The pool is closed on Tuesday, we swim on Thursday at 19:00.", 1),
            ("Sam Peeters", "sam@peeters.example", "Saturday bbq?", "We fire it up around six, bring the kids.", 2),
            ("Lena Smit", "lena@studio.example", "Kitchen drawings", "Here is the new version with the window moved.", 7),
        ],
    ),
    (
        "g1",
        &[
            ("Swim club", "info@swim.example", "Training moves to Thursday", "The pool is closed on Tuesday, we swim on Thursday at 19:00.", 1),
            ("Mum", "mum@family.example", "Sunday lunch", "Are you coming at twelve? Dad makes soup.", 3),
            ("Cycling club", "info@cycling.example", "Route for Sunday", "85 km with a coffee stop in Lier.", 9),
            ("Jan Claes", "jan@claes.example", "Photos", "The photos of the trip are on the shared drive.", 30),
        ],
    ),
    (
        "p1",
        &[("Old Bank", "noreply@bank.example", "Statement ready", "Your monthly statement is ready.", 20)],
    ),
];

/// Its folders and inbox mails in the cache of an account, the counts on the account.
fn seed_account(s: &mut Shell, id: &str, mails: &[Mail], now: i64) {
    let Some(store) = s.store_for(id) else {
        return;
    };
    let inbox = format!("{id}-inbox");
    let unread = mails.iter().filter(|m| m.4 < 6).count() as u32;
    let folders: Vec<Folder> = [("inbox", "Inbox"), ("sent", "Sent"), ("trash", "Trash")]
        .iter()
        .map(|(k, name)| Folder {
            id: format!("{id}-{k}"),
            name: (*name).into(),
            unread: if *k == "inbox" { unread } else { 0 },
            parent_id: None,
            total: if *k == "inbox" { mails.len() as u32 } else { 0 },
        })
        .collect();
    let rows: Vec<MessageSummary> = mails
        .iter()
        .enumerate()
        .map(|(i, (from, addr, subject, preview, hours))| MessageSummary {
            id: format!("{inbox}-{i}"),
            folder_id: inbox.clone(),
            subject: (*subject).into(),
            from: (*from).into(),
            from_address: (*addr).into(),
            preview: (*preview).into(),
            received: now - hours * 3600 - i as i64 * 60,
            is_read: *hours >= 6,
            focused: true,
            size: 3_000,
            ..MessageSummary::default()
        })
        .collect();
    if let Ok(mut st) = store.lock() {
        let res = st
            .upsert_folders(&folders)
            .and_then(|()| st.set_folder_ranks(&[(inbox.clone(), 0)]))
            .and_then(|()| st.upsert_messages(&rows));
        if let Err(e) = res {
            tracing::warn!("demo groups cache: {e}");
        }
    }
    let (labels, mut real) = (
        s.settings.general.folder_labels.clone(),
        std::mem::take(&mut s.folder_real),
    );
    if let Some(o) = s.others.iter_mut().find(|o| o.id == id) {
        o.refresh_folders(&labels, &mut real);
        o.unread_count = o.unread();
    }
    s.folder_real = real;
}

pub(crate) fn setup(s: &mut Shell, open: &str, cx: &mut Context<Shell>) {
    crate::demo_accounts::setup(s, "accounts");
    let now = chrono::Utc::now().timestamp();
    for (id, mails) in MAILS {
        seed_account(s, id, mails, now);
    }
    let (g, work) = settings::AccountGroups::default().with_new_group("Work");
    let (g, home) = g.with_new_group("Home");
    let mut g = g
        .with_member(crate::accounts::PRIMARY, work.as_deref())
        .with_member("s1", work.as_deref())
        .with_member("a1", home.as_deref())
        .with_member("g1", home.as_deref());
    // Home is quiet in the demo: its heading shows the bell
    if let Some(h) = home.as_deref() {
        g = g.toggled_notify(h);
        if open == "groups-folded" {
            g = g.toggled_fold(Some(h));
        }
    }
    if open == "groups-folded-active" {
        g = g.toggled_fold(work.as_deref());
    }
    if open == "groups-restart" {
        g = g.choose(home.as_deref());
    }
    if open == "groups-empty" {
        let (with_travel, travel) = g.with_new_group("Travel");
        g = with_travel.choose(travel.as_deref());
    }
    // Home syncs less often, the inbox is looked at every 2 minutes
    if let Some(h) = home.as_deref() {
        g = g.with_sync_every(h, Some(30));
    }
    s.update_settings(
        move |st| {
            st.account_groups = g;
            st.mail.inbox_check_mins = 2;
        },
        cx,
    );
    if open == "groups-work" {
        s.choose_group(work, cx);
        s.selected_folder = Some(crate::accounts::ALL_INBOXES.to_owned());
        s.reload_from_store();
    }
    if open == "groups-twins" {
        s.choose_group(home, cx);
        s.selected_folder = Some(crate::accounts::ALL_INBOXES.to_owned());
        s.reload_from_store();
        let twin = s.messages.iter().find(|m| m.from_address == "info@swim.example");
        if let Some(id) = twin.map(|m| m.id.clone()) {
            s.open_message_here(id, cx);
        }
    }
}

pub(crate) fn with_window(s: &mut Shell, open: &str, window: &mut Window, cx: &mut Context<Shell>) {
    if open == "groups-settings" {
        s.open_section(Section::Account, window, cx);
    }
    if open == "groups-sync" {
        s.open_section(Section::Sync, window, cx);
    }
}
