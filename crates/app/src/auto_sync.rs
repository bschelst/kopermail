// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sync by itself, once a minute: per account its full interval (general or of its
//! group) and the quick inbox check in between. Never two syncs of one account at once.

use std::collections::HashMap;
use std::time::Duration;

use gpui::Context;
use settings::{fast_due, full_due};

use crate::accounts::ALL_INBOXES;
use crate::state::Shell;
use crate::sync::SyncStatus;

/// the newest mails the inbox check asks, one page is one call to the server
const INBOX_CHECK_PAGE: u32 = 25;

/// What the timer remembers between minutes.
#[derive(Default)]
pub(crate) struct Beat {
    /// minutes since the timer started
    minute: u64,
    /// per account: minutes since its last full sync by the timer
    elapsed: HashMap<String, u32>,
}

impl Shell {
    /// One minute passed: full syncs that are due, else the inbox checks that are due.
    pub(crate) fn auto_sync_tick(&mut self, beat: &mut Beat, cx: &mut Context<Self>) {
        beat.minute += 1;
        let ids: Vec<String> = std::iter::once(self.active_id.clone())
            .chain(self.others.iter().map(|o| o.id.clone()))
            .collect();
        // accounts that are gone dont pile up
        beat.elapsed.retain(|k, _| ids.contains(k));
        for id in ids {
            let el = beat.elapsed.entry(id.clone()).or_insert(0);
            *el = el.saturating_add(1);
            let every = self.settings.sync_every_of(&id);
            // a inbox check still on the way: the full sync waits a minute
            if full_due(*el, every) && !self.inbox_checks.contains(&id) {
                *el = 0;
                self.full_sync_of(&id, cx);
                continue;
            }
            if fast_due(beat.minute, self.settings.inbox_check_of(&id)) {
                self.check_inbox(&id, cx);
            }
        }
    }

    fn full_sync_of(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_id {
            if self.handle.is_some() {
                self.start_sync_with(Duration::ZERO, false, cx);
            }
        } else if let Some(i) = self.others.iter().position(|o| o.id == id) {
            self.sync_other(i, cx);
        }
    }

    /// Only the newest page of the inbox of one account, quietly. Skipped while a full
    /// sync or a other check of that account runs.
    pub(crate) fn check_inbox(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.demo || self.inbox_checks.contains(id) {
            return;
        }
        // a session that waits for a sign-in answers nothing, the check only filled the
        // log with a warning every minute (a whole night long once). The banner asks for it
        if self.session_of(id).is_some_and(crate::views::sign_in_banner::wants_sign_in) {
            return;
        }
        let found = if id == self.active_id {
            (self.sync != SyncStatus::Running)
                .then(|| self.handle.clone().zip(self.inbox_id.clone()))
                .flatten()
                .map(|(h, f)| (h, f, self.store.clone()))
        } else {
            self.others
                .iter()
                .find(|o| o.id == id && !o.syncing)
                .and_then(|o| Some((o.handle.clone()?, o.inbox()?, o.store.clone())))
        };
        let Some((h, inbox, store)) = found else {
            return;
        };
        // newest mail before the check: what comes after is new
        let since = store
            .lock()
            .ok()
            .and_then(|s| s.newest(&inbox).ok())
            .unwrap_or(0);
        self.inbox_checks.insert(id.to_owned());
        let task = self.rt.spawn(async move {
            mail::fetch_older(&h, &store, &inbox, 0, INBOX_CHECK_PAGE).await
        });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.inbox_checks.remove(&id);
                match out {
                    Ok(Ok(_)) => shell.after_inbox_check(&id, since, cx),
                    Ok(Err(e)) => tracing::warn!("inbox check: {e:#}"),
                    Err(e) => tracing::warn!("inbox check stopped: {e}"),
                }
                // a push ping that came during this check
                shell.push_followup(&id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Like after a sync: the list again, Focused/Other and local rules, the bell.
    fn after_inbox_check(&mut self, id: &str, since: i64, cx: &mut Context<Self>) {
        if id == self.active_id {
            self.reload_from_store();
            self.after_local_sync(id, cx);
            self.notify_new_mail(since, cx);
            return;
        }
        let Some(o) = self.others.iter_mut().find(|o| o.id == id) else {
            return; // the account was removed meanwhile
        };
        o.unread_count = o.unread();
        self.after_local_sync(id, cx);
        self.announce_other(id, since, cx);
        if self.selected_folder.as_deref() == Some(ALL_INBOXES) {
            self.reload_from_store();
        }
    }
}
