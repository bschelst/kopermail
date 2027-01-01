// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Get more or newer mail of a folder.

use lang::{tk, tr};
use super::*;

/// the page of the session loaded again in the middle of it, twice
const OLDER_LOST: &str = tk!("Older mail not loaded: the connection was starting again. Try it once more");

impl Shell {
    /// More rows: first what the cache has, then older mail from the server.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let before = self.messages.len();
        self.list_limit = (self.list_limit + PAGE).min(store::MAX_LIST);
        self.reload_from_store();
        if self.messages.len() > before {
            return;
        }
        if self.oldest_on_top() {
            if !self.folder_is_whole() {
                self.fetch_oldest(cx);
            }
        } else {
            self.fetch_older(cx);
        }
    }

    /// Older mail of the list on screen is on its way.
    pub(crate) fn older_on_its_way(&self) -> bool {
        if self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES) {
            self.fetching_older_all
        } else {
            self.fetching_older
        }
    }

    /// How many days the next "Load older mail" of this folder asks.
    pub(crate) fn older_days(&self, folder: &str) -> u32 {
        mail::older_days(self.older_presses.get(folder).copied().unwrap_or(0))
    }

    /// The mail before the oldest one in the cache, for the shown folder: a time of
    /// days, longer each time.
    pub fn fetch_older(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        // all inboxes is no folder on a server, every account fetches its own inbox
        if folder == crate::accounts::ALL_INBOXES {
            self.fetch_older_all(cx);
            return;
        }
        if self.handle.is_none()
            || self.fetching_older
            || self.in_archive()
            || self.in_search_folder()
        {
            return;
        }
        let oldest = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.oldest(&folder).ok())
            .unwrap_or(0);
        let store = self.store.clone();
        let Some(h) = self.handle.clone() else {
            return;
        };
        self.fetching_older = true;
        // a new try: the same message shows again when this one is lost too
        if self.notice.as_deref() == Some(lang::text(OLDER_LOST)) {
            self.notice = None;
        }
        let account = self.account_gen;
        let asked = folder.clone();
        let days = self.older_days(&folder);
        // the first fill of a empty folder is no time window, it does not count as a step
        let windowed = oldest > 0;
        let task = self.rt.spawn(async move {
            // it only reads: lost in a page load it can go once more
            crate::search_run::retry_once(crate::search_run::SEARCH_RETRY_AFTER, || {
                mail::fetch_older_days(&h, &store, &folder, oldest, days, OLDER_CAP)
            })
            .await
        });
        // not through server(): that one only calls back on success, and then a failure
        // (no token yet) left the button on "Loading older mail..." for good
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                // the mails are in the cache of their own account. The rest is about a list
                // that is not open anymore, see forget_open_parts
                if shell.account_gen != account {
                    return;
                }
                shell.fetching_older = false;
                match out {
                    Ok(Ok(0)) => {
                        shell.no_older.insert(asked);
                    }
                    Ok(Ok(n)) => {
                        if windowed {
                            *shell.older_presses.entry(asked).or_default() += 1;
                        }
                        let n = u32::try_from(n).unwrap_or(u32::MAX);
                        shell.list_limit = shell.list_limit.saturating_add(n).min(store::MAX_LIST);
                        shell.reload_from_store();
                    }
                    // plain words in the bar, the error itself is in the list of messages
                    Ok(Err(e)) if crate::session_lost::search_lost(&e) => {
                        shell.status_log.detail(format!("{e:#}"));
                        shell.notice = Some(lang::text(OLDER_LOST).into());
                    }
                    Ok(Err(e)) => shell.notice = Some(tr!("Older mail not loaded: {e}", e = format!("{:#}", e))),
                    Err(e) => shell.notice = Some(tr!("Older mail not loaded: {e}", e = e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Sync now" on one folder: only its newest page from the server, not the whole
    /// mailbox. The status bar says how it went.
    pub(crate) fn sync_one_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        if self.demo {
            self.notice = Some(tr!("Demo mode, nothing to sync").into());
            return;
        }
        let Some(h) = self.handle.clone() else {
            self.notice = Some(tr!("Sign in first").into());
            return;
        };
        let name = self
            .folders
            .iter()
            .find(|f| f.id == folder)
            .map_or_else(|| tr!("the folder").to_owned(), |f| f.name.clone());
        self.notice = Some(tr!("Syncing {name}...", name = name));
        let store = self.store.clone();
        let asked = folder.clone();
        let task = self
            .rt
            .spawn(async move { mail::fetch_older(&h, &store, &folder, 0, store::MAX_PAGE).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.notice = Some(match out {
                    Ok(Ok(n)) => tr!("{name} synced, newest {n} mails checked", name = name, n = n),
                    Ok(Err(e)) => tr!("{name} not synced: {e}", name = name, e = format!("{:#}", e)),
                    Err(e) => tr!("{name} not synced: {e}", name = name, e = e),
                });
                shell.reload_from_store();
                // imap and pop: Focused/Other and the local rules on what came new
                if shell.inbox_id.as_deref() == Some(asked.as_str()) {
                    let open = shell.active_id.clone();
                    shell.after_local_sync(&open, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The caches of every account, for the names of bare addresses in a mail window.
    pub(crate) fn name_stores(&self) -> Vec<Arc<Mutex<Store>>> {
        std::iter::once(self.store.clone())
            .chain(self.others.iter().map(|o| o.store.clone()))
            .collect()
    }

    /// The newest page of one folder of the open account, no status line: for after a
    /// export or a open, the status bar has the result of that one.
    pub(crate) fn refresh_folder_quietly(&mut self, folder: String, top: u32, cx: &mut Context<Self>) {
        let Some(h) = self.handle.clone() else { return };
        let store = self.store.clone();
        let task = self
            .rt
            .spawn(async move { mail::fetch_older(&h, &store, &folder, 0, top).await });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                match out {
                    Ok(Ok(_)) => shell.reload_from_store(),
                    Ok(Err(e)) => tracing::warn!("folder not refreshed: {e:#}"),
                    Err(e) => tracing::warn!("folder refresh crashed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// After a send: Sent Items of that account fetched again, quietly, so the mail is
    /// there when you look. The server puts its copy there a moment later, so it waits a
    /// bit first and looks once more after that. Only the open account has its cache here.
    pub(crate) fn refresh_sent_items(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo || account != self.active_id {
            return;
        }
        let Some(h) = self.handle.clone() else { return };
        // rank 2 is Sent Items, see the well known folders of the sync
        let Some(sent) = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.folder_by_rank(2).ok().flatten())
        else {
            return;
        };
        let store = self.store.clone();
        let task = self.rt.spawn(async move {
            let mut got = Ok(0);
            for wait in [3u64, 10] {
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                got = mail::fetch_older(&h, &store, &sent, 0, 25).await;
            }
            got
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                match out {
                    Ok(Ok(_)) => shell.reload_from_store(),
                    Ok(Err(e)) => tracing::warn!("sent items after send: {e:#}"),
                    Err(e) => tracing::warn!("sent items after send crashed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A folder of a account where the sync only does the inbox: its newest page when it
    /// is opened, and again with each sync while it stays open.
    fn refresh_opened(&mut self, folder: &str, cx: &mut Context<Self>) {
        const AGAIN: std::time::Duration = std::time::Duration::from_secs(60);
        let listed = self.folders.iter().any(|f| f.id == folder);
        if self.demo
            || self.handle.is_none()
            || self.fetches_ahead(&self.active_id)
            || self.inbox_id.as_deref() == Some(folder)
            || !listed
            || self.refreshed.get(folder).is_some_and(|t| t.elapsed() < AGAIN)
        {
            return;
        }
        self.refreshed.insert(folder.to_owned(), std::time::Instant::now());
        self.refresh_folder_quietly(folder.to_owned(), 50, cx);
    }

    /// A folder that shows only a few mails (focused inbox, long threads) gets older
    /// mail once, so the list is not near empty.
    pub(crate) fn fill_short_list(&mut self, cx: &mut Context<Self>) {
        const ENOUGH: usize = 25;
        // a folder was opened: its newest mails get drawn ahead
        self.predraw_recent(cx);
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        self.refresh_opened(&folder, cx);
        if self.oldest_on_top() {
            self.want_oldest(cx);
            return;
        }
        if self.search_results.is_some() || self.messages.len() >= ENOUGH || self.older_on_its_way() {
            return;
        }
        // an empty folder always asks the server, also when an earlier try failed
        // (the session was not ready yet); a short list only once per session
        let first_time = self.filled.insert(folder);
        if self.messages.is_empty() || first_time {
            self.fetch_older(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_lost_load_of_older_mail_shows_as_a_problem() {
        assert!(crate::views::shell::is_problem(super::OLDER_LOST));
    }
}
