// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail sync from the ui side: run it on the tokio runtime, show the outcome.

use lang::tr;
use std::time::Duration;

use gpui::Context;
use mail::SyncLimits;

const FULL_TREE_EVERY: Duration = Duration::from_secs(30 * 60);
/// the same when only what is opened gets fetched: a big mailbox is a request per folder
const FULL_TREE_EVERY_LESS: Duration = Duration::from_secs(12 * 60 * 60);

/// Is the whole folder tree read in this sync. `last`: when that was done before.
pub(crate) fn tree_due(last: Option<std::time::Instant>, ahead: bool) -> bool {
    let every = if ahead { FULL_TREE_EVERY } else { FULL_TREE_EVERY_LESS };
    last.is_none_or(|t| t.elapsed() > every)
}

use crate::state::Shell;

/// the web app needs a moment after sign-in before every api got a token
pub const AUTO_SYNC_DELAY: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStatus {
    Idle,
    Running,
    Done(String),
    Failed(String),
}

impl Shell {
    /// A sync asked by the user (no delay) reads the whole folder tree too.
    pub fn start_sync(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.start_sync_with(delay, delay.is_zero(), cx);
    }

    /// `manual`: the user asked it, the folder tree is read again.
    pub fn start_sync_with(&mut self, delay: Duration, manual: bool, cx: &mut Context<Self>) {
        if self.sync == SyncStatus::Running {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            self.sync = SyncStatus::Failed(tr!("Sign in first").into());
            return;
        };
        self.sync = SyncStatus::Running;
        let since = self
            .inbox_id
            .as_ref()
            .and_then(|id| self.store.lock().ok().and_then(|s| s.newest(id).ok()))
            .unwrap_or(0);
        let store = self.store.clone();
        // the account can change before the sync ends
        let synced_id = self.active_id.clone();
        let life = self.first_life;
        let push_id = synced_id.clone();
        let ahead = self.fetches_ahead(&self.active_id);
        // the whole folder tree on the first sync, on the Sync button and every half hour
        let full_tree = manual
            || tree_due(self.last_full_tree, ahead);
        if full_tree {
            self.last_full_tree = Some(std::time::Instant::now());
        }
        // reactions only exist on work accounts (not outlook.com, imap or pop)
        let sent_reactions = self.kind_of(&self.active_id) == settings::AccountKind::Microsoft;
        let mut limits = SyncLimits {
            full_tree,
            sent_reactions,
            ..if ahead { SyncLimits::default() } else { SyncLimits::only_opened() }
        };
        if manual {
            limits.tree_fresh_secs = 0;
        }
        let task = self.rt.spawn(async move {
            tokio::time::sleep(delay).await;
            mail::sync(&handle, &store, limits).await
        });
        cx.spawn(async move |this, cx| {
            let mut outcome = task.await;
            let reacted = match &mut outcome {
                Ok(Ok(r)) => r.sent_reactions.take(),
                _ => None,
            };
            let clean = matches!(&outcome, Ok(Ok(r)) if r.failed_folders == 0);
            let _ = this.update(cx, |shell, cx| {
                // the account of this sync was removed meanwhile
                if shell.first_life != life && synced_id == crate::accounts::PRIMARY {
                    return;
                }
                // an other account was opened meanwhile: this answer is not for the screen,
                // it goes the way of a background sync
                if shell.active_id != synced_id {
                    if let Ok(Err(e)) = &outcome {
                        tracing::warn!("sync of the account that was open: {e:#}");
                    }
                    let done = matches!(&outcome, Ok(Ok(_)));
                    shell.end_background_sync(&synced_id, since, done, clean, cx);
                    return;
                }
                shell.sync = match outcome {
                    Ok(Ok(r)) if r.failed_folders == 0 => {
                        // the newest mails of the busiest folders are checked, a folder that is opened
                        // gets the rest; "messages" read like the whole mailbox
                        SyncStatus::Done(tr!(
                            "{folders} folders, newest {messages} mails checked", folders = r.folders, messages = r.messages))
                    }
                    Ok(Ok(r)) => SyncStatus::Done(tr!(
                        "{folders} folders, {messages} messages, {failed_folders} folders failed", folders = r.folders, messages = r.messages, failed_folders = r.failed_folders)),
                    Ok(Err(e)) => SyncStatus::Failed(format!("{e:#}")),
                    Err(e) => SyncStatus::Failed(tr!("sync crashed: {e}", e = e)),
                };
                shell.reload_from_store();
                if matches!(shell.sync, SyncStatus::Done(_)) {
                    // reply reminders due before now may be judged, only when no folder failed
                    if clean {
                        shell
                            .synced_this_run
                            .insert(synced_id.clone(), chrono::Utc::now().timestamp());
                    }
                    shell.fill_short_list(cx);
                    // imap and pop: Focused/Other and the rules of this app on the new mail
                    let open = shell.active_id.clone();
                    shell.after_local_sync(&open, cx);
                    shell.notify_new_mail(since, cx);
                    if let Some(counts) = reacted {
                        shell.check_sent_reactions(counts, &synced_id, cx);
                    }
                    shell.auto_cleanup(cx);
                    // offline folders: what came new is fetched whole
                    let active = shell.active_id.clone();
                    shell.fill_offline_folders(&active, cx);
                    // the numbers in the mailbox menu stay fresh
                    shell.refresh_storage_stats_async(cx);
                    // the newest mails ready to show at once
                    shell.predraw_recent(cx);
                    if shell.categories.is_empty() {
                        shell.load_categories(cx);
                    }
                }
                // a push ping that came during the sync
                shell.push_followup(&push_id, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
