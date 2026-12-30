// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Mail actions from the ui. The local cache changes first so the screen reacts at once,
//! then the server call runs. When that fails the user sees why, the next sync repairs it.

use std::future::Future;

use gpui::Context;
use mail::MoveTarget;
use store::PendingOp;
use outlook_core::{MessageBody, SessionState};
use session::SessionHandle;

use crate::row_owner::changes_for;
use crate::state::Shell;

/// waking a parked outlook tab takes 2-3 s (log), then the second try of a open
const OPEN_RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
/// the outlook tab sleeps after 90 s without work, so more often is not needed
const WAKE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

impl Shell {
    /// Run a server call on the tokio runtime, report a failure in the status bar.
    pub(crate) fn server<T, Fut>(
        &mut self,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.server_of(self.handle.clone(), what, make, then, cx);
    }

    /// Same as `server`, for the session of some account, None when that is not signed in.
    pub(crate) fn server_of<T, Fut>(
        &mut self,
        handle: Option<SessionHandle>,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if self.demo {
            return;
        }
        let Some(handle) = handle else {
            // these calls are not queued (only mail changes go trough pending.rs), so
            // nothing of this reaches the server later
            self.notice = Some(if self.no_account() {
                format!("{what}: add an account first")
            } else {
                format!("{what} is not done on the server, sign in first")
            });
            cx.notify();
            return;
        };
        self.server_via(handle, what, make, then, cx);
    }

    /// Same as `server`, but `fail` hears it too when it went wrong (a spinner that
    /// must stop). The status bar gets the failure as always.
    pub(crate) fn server_or<T, Fut>(
        &mut self,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        fail: impl FnOnce(&mut Self, String) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        let Some(handle) = self.handle.clone().filter(|_| !self.demo) else {
            fail(self, "not signed in".into());
            return;
        };
        self.server_via_or(handle, what, make, then, fail, cx);
    }

    /// Same as `server`, but trough the session given (like the account of an event).
    pub(crate) fn server_via<T, Fut>(
        &mut self,
        handle: SessionHandle,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        self.server_via_or(handle, what, make, then, |_, _| {}, cx);
    }

    pub(crate) fn server_via_or<T, Fut>(
        &mut self,
        handle: SessionHandle,
        what: &'static str,
        make: impl FnOnce(SessionHandle) -> Fut,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        fail: impl FnOnce(&mut Self, String) + 'static,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if self.demo {
            return;
        }
        let task = self.rt.spawn(make(handle));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                match outcome {
                    Ok(Ok(v)) => then(shell, v, cx),
                    Ok(Err(e)) => {
                        // the answer of the server can hold addresses or subjects: in the
                        // normal log only up to the status, the rest in debug
                        let full = format!("{e:#}");
                        tracing::warn!("{what} failed: {}", log_safe(&full));
                        tracing::debug!("{what} failed: {full}");
                        // plain words in the bar, the server text under it in the list
                        shell.status_log.detail(full.clone());
                        shell.notice = Some(format!("{what} did not work. Click here for details"));
                        fail(shell, full);
                    }
                    Err(e) => {
                        tracing::error!("{what} crashed: {e}");
                        shell.status_log.detail(e.to_string());
                        shell.notice = Some(format!(
                            "{what} stopped on an error in the app. Click here for details"
                        ));
                        fail(shell, e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask this before a server search, `still_there` of the store wants it back.
    pub(crate) fn removals_so_far(&self) -> u64 {
        self.store.lock().map_or(u64::MAX, |s| s.removals_so_far())
    }

    pub(crate) fn with_store(&mut self, f: impl FnOnce(&mut store::Store) -> store::Result<()>) {
        let result = match self.store.lock() {
            Ok(mut s) => f(&mut s),
            Err(_) => {
                // a other thread panicked with the lock, the change is not made
                tracing::error!("the cache lock is poisoned, a change was not saved");
                self.notice =
                    Some("Could not save the change in the local cache. Restart the app".into());
                return;
            }
        };
        if let Err(e) = result {
            tracing::warn!("cache: {e}");
            self.status_log.detail(e.to_string());
            self.notice =
                Some("Could not save the change in the local cache. Click here for details".into());
        }
    }

    pub fn open_message(&mut self, id: String, cx: &mut Context<Self>) {
        // a row of the Outbox or Local drafts: back in a mail window, it has no body here
        if self.open_local_box_row(&id, cx) {
            return;
        }
        // a mail of an other account (All inboxes, search in all): that account first. Only
        // a click did that, the arrow keys and the next mail after a delete asked it from
        // the wrong mailbox and got a 404
        let opened = if self.search_results.is_some() {
            self.open_hit_of_other(&id, cx)
        } else {
            self.combined_open() && self.open_from_all(&id, cx)
        };
        if !opened {
            // the mail is not in the cache of the open account but in an other one: ask
            // that account, the open one answers 404 "not found in the store"
            if let Some(owner) = self.owner_elsewhere(&id) {
                tracing::warn!("mail of an other account opened, switching to that one first");
                self.switch_account(&owner, cx);
            }
            self.open_message_here(id, cx);
        }
    }

    /// The account that has this mail when the open one does not have it. A .pst or
    /// archive mail is in no account cache, and the open cache goes first: a remembered
    /// owner of a new mail can be old and ids can repeat over accounts
    fn owner_elsewhere(&self, id: &str) -> Option<String> {
        if id.starts_with(pstmail::FOLDER_PREFIX) || self.in_archive() {
            return None;
        }
        let here = self.store.lock().ok().and_then(|s| s.message(id).ok().flatten());
        if here.is_some() {
            return None;
        }
        self.owner_of(id).filter(|o| *o != self.active_id)
    }

    /// Open a mail of the open account. It never goes to an other account, so the two
    /// above can not call each other around.
    pub(crate) fn open_message_here(&mut self, id: String, cx: &mut Context<Self>) {
        // opened from somewhere else: the arrows are not of the conversation anymore, a
        // open from there sets it again
        self.keys_on_thread = false;
        // a other mail starts at its top: the reading pane kept the place where the mail
        // before was scrolled to
        if self.selected_message.as_deref() != Some(id.as_str()) {
            self.find.scroll.set_offset(gpui::Point::default());
        }
        // a mail of an opened .pst: read from the file, nothing else
        if id.starts_with(pstmail::FOLDER_PREFIX) {
            self.open_pst_message(id, cx);
            return;
        }
        // a mail of the in-place archive: read from there, nothing else
        if self.in_archive() {
            self.open_archive_message(id, cx);
            return;
        }
        // with mail tabs the open tab shows this mail now
        self.tabs_follow(&id);
        // a mail of the conversation that is not in the list stays known while it is open
        let in_list = self.visible_messages().iter().any(|m| m.id == id);
        self.outside = if in_list {
            None
        } else {
            self.thread
                .iter()
                .find(|m| m.id == id)
                .cloned()
                .or_else(|| {
                    self.store
                        .lock()
                        .ok()
                        .and_then(|s| s.message(&id).ok().flatten())
                })
        };
        self.selected_message = Some(id.clone());
        self.notice = None;
        // the next mails of the list drawn ahead, the arrow keys go there
        self.predraw_around(&id, cx);
        // the browser starts while the mail text is fetched
        self.warm_renderer();
        let cached = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.body(&id).ok().flatten());
        self.body_loading = cached.is_none();
        self.body = cached;
        self.drop_rich();
        // a other mail of the same conversation: its rows stay while the mail loads, else
        // they were gone for a moment and the next arrow key had nowhere to go
        if !self.thread.iter().any(|m| m.id == id) {
            self.thread.clear();
        }
        self.attachments.clear();
        // the drawing of the mail before must not show while this one loads
        self.mail_view.forget_current();
        self.mail_view.opened = Some(std::time::Instant::now());
        self.header_expanded = false;
        self.attachments_all = false;
        if self.body.is_some() {
            self.after_open(&id, cx);
        } else {
            if self.demo {
                self.body = self.selected().map(crate::demo::body_for);
                self.body_loading = false;
                self.after_open(&id, cx);
            } else if self.handle.is_none() {
                // offline and not kept: say so, no endless "drawing"
                self.body_loading = false;
                self.notice = Some(
                    "This mail is not on this computer. Sign in to read it, or make its \
                     folder available offline."
                        .into(),
                );
            } else {
                let mid = id.clone();
                // an other account can be open when the answer comes: the text goes in the
                // cache it belongs to, and on the screen only when nothing changed
                let store = self.store.clone();
                let generation = self.account_gen;
                let failed_id = id.clone();
                self.server_or(
                    "Opening the message",
                    move |h| async move {
                        let t = std::time::Instant::now();
                        let h = h.click();
                        let mut body = mail::fetch_body(&h, &mid).await;
                        if body.as_ref().is_err_and(crate::session_lost::session_reloading) {
                            // the parked tab woke up (or outlook loaded again) right on the
                            // click, the call got lost in the navigate: once more when it is back
                            tracing::info!("mail text lost in a page load, trying again");
                            tokio::time::sleep(OPEN_RETRY_AFTER).await;
                            body = mail::fetch_body(&h, &mid).await;
                        }
                        if let Err(e) = &body
                            && format!("{e:#}").contains("gave http 404")
                        {
                            // the answer is a long id and a server name, nobody can do a thing with it
                            tracing::debug!("mail text: {e:#}");
                            anyhow::bail!("it was moved or deleted in the mean time. Press Sync to refresh the list");
                        }
                        tracing::info!("mail text fetched in {} ms", t.elapsed().as_millis());
                        body
                    },
                    move |shell, body: MessageBody, cx| {
                        let kept = store.lock().map(|mut s| s.put_body(&body));
                        if let Ok(Err(e)) = kept {
                            shell.notice = Some(format!("Cache: {e}"));
                        }
                        if shell.account_gen == generation
                            && shell.selected_message.as_deref() == Some(body.id.as_str())
                        {
                            let id = body.id.clone();
                            shell.body = Some(body);
                            shell.body_loading = false;
                            shell.after_open(&id, cx);
                        }
                    },
                    // the status bar says what went wrong, the pane shows the preview in
                    // stead of a spinner that never stops
                    move |shell, _| {
                        if shell.account_gen == generation
                            && shell.selected_message.as_deref() == Some(failed_id.as_str())
                        {
                            shell.body_loading = false;
                        }
                    },
                    cx,
                );
            }
        }
        let unread = self.selected().is_some_and(|m| !m.is_read);
        let wait = self.settings.mail.mark_read_after_secs;
        if unread && wait == 0 {
            self.set_read(&id, true, cx);
        } else if unread {
            // only when it is still open after the wait, like the reading pane in outlook
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(u64::from(wait)))
                    .await;
                let _ = this.update(cx, |shell, cx| {
                    if shell.selected_message.as_deref() == Some(id.as_str()) {
                        shell.set_read(&id, true, cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The window is in front again: one small request, so a sleeping outlook tab is awake
    /// (with a new token when it needs one) before the first click on a mail. At most
    /// once a minute.
    pub(crate) fn wake_session(&mut self) {
        let now = std::time::Instant::now();
        // only a session that works: at a sign-in it would fail and block the next try
        if self.demo
            || !matches!(self.session, SessionState::Ready { .. })
            || self.is_local_account(&self.active_id)
            || self.session_woken.is_some_and(|t| now.duration_since(t) < WAKE_EVERY)
        {
            return;
        }
        let Some(h) = self.handle.clone() else {
            return;
        };
        self.session_woken = Some(now);
        self.rt.spawn(async move {
            let path = "/api/beta/me/mailfolders/inbox?$select=Id";
            // not as a click: other reads wait for those, and nobody looks at this one. The
            // bulk lane is nearly always free, so it goes out at once
            if let Err(e) = h.bulk().get_json(path).await {
                // nothing on screen waits for it, the click itself tells what is wrong
                tracing::debug!("waking the session: {e:#}");
            }
        });
    }

    pub fn set_read(&mut self, id: &str, read: bool, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        self.set_read_now(id, read, cx);
    }

    /// Read or unread without the look at what the main window shows: for a mail
    /// window, that knows it self its mail can change.
    pub(crate) fn set_read_now(&mut self, id: &str, read: bool, cx: &mut Context<Self>) {
        let on = [self.target_of(id)];
        let click = self.read_clicks.click(&on[0]);
        self.local_each(&on, |s, id| s.set_read(id, read));
        self.refresh_lists(cx);
        let changes = changes_for(&on, &PendingOp::Read(read));
        self.send_changes(
            "Marking read",
            changes,
            move |shell, sent, cx| {
                // clicked again meanwhile: the answer of that one decides
                if !on.iter().all(|t| shell.read_clicks.answered(t, click)) {
                    return;
                }
                // refused by the server: the cache says what the server has again, else the
                // list and the count of the folder do not agree. Not the ones that did go
                let no: Vec<_> =
                    on.into_iter().filter(|t| sent.refused.iter().any(|(id, _)| *id == t.id)).collect();
                if !no.is_empty() {
                    shell.local_each(&no, |s, id| read_refused(s, id, read));
                    shell.refresh_lists(cx);
                }
            },
            cx,
        );
    }

    pub fn toggle_read(&mut self, cx: &mut Context<Self>) {
        if let Some((id, read)) = self.selected().map(|m| (m.id.clone(), m.is_read)) {
            self.set_read(&id, !read, cx);
        }
    }

    pub fn toggle_flag(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected().map(|m| m.id.clone()) {
            self.toggle_flag_of(id, cx);
        }
    }

    /// Flag or unflag one mail of the list, open or not (the buttons on a row).
    pub fn toggle_flag_of(&mut self, id: String, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let Some(flagged) = self
            .visible_messages()
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.flagged)
        else {
            return;
        };
        self.set_flagged_now(&id, !flagged, cx);
    }

    /// Flag on or off for one mail, also one that is not in the list (a mail window).
    /// No look at what the main window shows, the caller knows the mail can change.
    pub(crate) fn set_flagged_now(&mut self, id: &str, on_off: bool, cx: &mut Context<Self>) {
        let on = [self.target_of(id)];
        self.local_each(&on, |s, id| s.set_flagged(id, on_off));
        self.refresh_lists(cx);
        self.send_changes(
            "Flagging",
            changes_for(&on, &PendingOp::Flag(on_off)),
            |_, _, _| {},
            cx,
        );
    }

    /// Move or delete the selected message, then select the next one like outlook does.
    pub fn move_selected(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        let op = PendingOp::Move(crate::pending::place_of(&target));
        self.remove_selected("Moving", op, cx, |_, _, _| {});
    }

    pub fn delete_selected(&mut self, permanent: bool, cx: &mut Context<Self>) {
        self.remove_selected("Deleting", PendingOp::Delete { permanent }, cx, |_, _, _| {});
    }

    /// `after` gets the new ids of the moved mail, once the server is done (none when
    /// it did not tell, or the change waits for the connection).
    pub(crate) fn remove_selected(
        &mut self,
        what: &'static str,
        op: PendingOp,
        cx: &mut Context<Self>,
        after: impl FnOnce(&mut Self, Vec<String>, &mut Context<Self>) + 'static,
    ) {
        if self.archive_read_only() {
            return;
        }
        let Some(id) = self.selected_message.clone() else {
            return;
        };
        let list = self.visible_messages();
        let pos = list.iter().position(|m| m.id == id);
        let next = pos.and_then(|i| {
            list.get(i + 1)
                .or_else(|| i.checked_sub(1).and_then(|j| list.get(j)))
        });
        let next = next.map(|m| m.id.clone());
        // with tabs the tab of this mail closes, the tab next to it opens
        let next = self.tab_after_remove(&id).or(next);
        // a dragged row can be of an other account
        let on = [self.target_of(&id)];
        self.local_each(&on, |s, id| s.remove_message(id));
        self.refresh_lists(cx);
        self.body = None;
        self.drop_rich();
        self.selected_message = None;
        self.notice = None;
        let folder = self.selected_folder.clone();
        let account = self.active_id.clone();
        self.send_changes(
            what,
            changes_for(&on, &op),
            move |shell, sent, cx| {
                // the next mail can have opened an other account, its server does not
                // know this folder
                if sent.queued == 0
                    && shell.active_id == account
                    && let Some(f) = folder
                {
                    shell.recount(f, cx);
                }
                // refused: the mail is back, nothing to tell or to undo
                if sent.refused.is_empty() {
                    after(shell, sent.moved, cx);
                }
            },
            cx,
        );
        // after the change is on its way: the next one can be of an other account, and
        // that becomes the open one then
        let note = self.notice.take();
        if let Some(next) = next {
            self.open_message(next, cx);
        }
        self.notice = note.or(self.notice.take());
    }

    /// The same a few seconds later, when many single requests are still on the way.
    pub fn recount_later(&mut self, folder: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let _ = this.update(cx, |shell, cx| shell.recount(folder, cx));
        })
        .detach();
    }

    /// Ask the server the unread count of a folder, after mails left it. The cache only
    /// has part of a big folder, its own count can not be right.
    /// Work the user did not ask for (a count, a refresh): a failure goes to the log, not
    /// to the status bar. The next sync puts it right anyway.
    pub fn recount(&mut self, folder: String, cx: &mut Context<Self>) {
        // a search folder, the combined inbox or the archive is no folder of the server:
        // asking its count gave "http 400: Id is malformed" in the status bar
        if !is_server_folder(&folder) {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        if self.demo {
            return;
        }
        let id = folder.clone();
        let task = self
            .rt
            .spawn(async move { mail::folders::unread_count(&handle, &id).await });
        cx.spawn(async move |this, cx| {
            let n = match task.await {
                Ok(Ok(n)) => n,
                Ok(Err(e)) => {
                    tracing::warn!("unread count of a folder not updated: {e:#}");
                    return;
                }
                Err(e) => {
                    tracing::warn!("unread count task: {e}");
                    return;
                }
            };
            let _ = this.update(cx, |shell, cx| {
                shell.with_store(|s| s.set_unread(&folder, n));
                shell.refresh_lists(cx);
                // all cached mail of the folder is gone: the steps of "Load older" start
                // again at one day, and the next ones come from the server
                shell.older_presses.remove(&folder);
                if shell.selected_folder.as_deref() == Some(folder.as_str())
                    && shell.messages.is_empty()
                    && !shell.older_on_its_way()
                {
                    shell.fetch_older(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reload folder list and messages, and the search results when a search is active.
    pub(crate) fn refresh_lists(&mut self, cx: &mut gpui::Context<Self>) {
        self.reload_from_store();
        if self.search_results.is_some() {
            // on a worker, a big cache made the window hang after each sync
            self.search_again(cx);
            self.hits_in_cache_again(cx);
        }
    }
}

/// The last read or unread click per mail, with a number. Read, unread and read again: when
/// only the first one is refused that says nothing about the last one, with the same state.
#[derive(Default)]
pub(crate) struct ReadClicks {
    count: u64,
    last: std::collections::HashMap<crate::row_owner::Target, u64>,
}

impl ReadClicks {
    fn click(&mut self, on: &crate::row_owner::Target) -> u64 {
        self.count += 1;
        self.last.insert(on.clone(), self.count);
        self.count
    }

    /// The answer of this click is there. False when a newer one came after it.
    fn answered(&mut self, on: &crate::row_owner::Target, click: u64) -> bool {
        let newest = self.last.get(on) == Some(&click);
        if newest {
            self.last.remove(on);
        }
        newest
    }
}

/// The server refused this read mark. Only back when the mail still has it: the user can have
/// changed it again while the server was busy.
fn read_refused(s: &mut store::Store, id: &str, read: bool) -> store::Result<()> {
    match s.message(id)? {
        Some(m) if m.is_read == read => s.set_read(id, !read),
        _ => Ok(()),
    }
}

/// A folder of the server, not one the app makes itself (combined inbox, search folder,
/// in-place archive): those have their own prefix.
fn is_server_folder(id: &str) -> bool {
    !(id.is_empty()
        || id.starts_with("::")
        || id.starts_with(crate::search_folders::PREFIX)
        || id.starts_with(mail::archive::FOLDER_PREFIX)
        || id.starts_with(pstmail::FOLDER_PREFIX))
}

#[cfg(test)]
mod server_folder_tests {
    use super::is_server_folder;

    #[test]
    fn own_folders_are_not_asked_at_the_server() {
        assert!(!is_server_folder(crate::accounts::ALL_INBOXES));
        assert!(!is_server_folder("search:big-mails"));
        assert!(!is_server_folder(&format!("{}x", mail::archive::FOLDER_PREFIX)));
        assert!(!is_server_folder(""));
        assert!(is_server_folder("AAMkAGI2TG93AAA="));
    }
}

/// An error up to its http status ("/x gave http 400"), the server text after it cut.
pub(crate) fn log_safe(err: &str) -> &str {
    const MARK: &str = "gave http ";
    match err.find(MARK) {
        Some(i) => {
            let end = i + MARK.len();
            let digits = err[end..].bytes().take_while(u8::is_ascii_digit).count();
            &err[..end + digits]
        }
        // no server answer in it (a timeout, no network): all of it
        None => err,
    }
}

#[cfg(test)]
mod log_safe_tests {
    #[test]
    fn the_server_text_stays_out_of_the_log() {
        assert_eq!(super::log_safe("POST /contacts gave http 400: {\"error\":\"a@b.com\"}"), "POST /contacts gave http 400");
        assert_eq!(super::log_safe("timeout: the page did not answer"), "timeout: the page did not answer");
    }
}

#[cfg(test)]
mod read_tests {
    use super::read_refused;

    #[test]
    fn only_the_last_click_of_a_mail_decides() {
        let on = |account: &str| crate::row_owner::Target { account: account.into(), id: "1".into() };
        let mut c = super::ReadClicks::default();
        let (first, second, other) = (c.click(&on("a")), c.click(&on("a")), c.click(&on("b")));
        assert!(!c.answered(&on("a"), first));
        assert!(c.answered(&on("a"), second));
        // the same id of an other account is an other mail
        assert!(c.answered(&on("b"), other));
        assert!(c.last.is_empty(), "nothing stays behind");
    }

    #[test]
    fn a_refused_read_mark_does_not_undo_a_newer_one() {
        let mut s = store::Store::open_in_memory().unwrap();
        s.upsert_messages(&[outlook_core::MessageSummary { id: "a".into(), ..Default::default() }]).unwrap();
        let is_read = |s: &store::Store| s.message("a").unwrap().unwrap().is_read;
        s.set_read("a", true).unwrap();
        read_refused(&mut s, "a", true).unwrap();
        assert!(!is_read(&s));
        // read, then unread: the no for the first one changes nothing anymore
        s.set_read("a", true).unwrap();
        s.set_read("a", false).unwrap();
        read_refused(&mut s, "a", true).unwrap();
        assert!(!is_read(&s));
        // unread, then read
        s.set_read("a", true).unwrap();
        read_refused(&mut s, "a", false).unwrap();
        assert!(is_read(&s));
        read_refused(&mut s, "unknown", true).unwrap();
    }
}
