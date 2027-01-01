// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Changes of mails made without a connection (or when the connection broke on the way).
//! The cache has them at once, the change itself waits in the `pending_ops` table of the
//! cache of its account. When the account is online again they go to the server, oldest
//! first. A broken connection stops that and keeps the rest, a "no" of the server is tried
//! once more and then dropped (the server wins, a sync shows its state again).
//! Sending mail is not here, the outbox does that.

use lang::tr;
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Mutex;

use gpui::Context;
use mail::{FlagState, MoveTarget};
use session::SessionHandle;
use store::{Added, PendingOp, Place, Store};

use crate::outbox::{Failure, classify};
use crate::state::Shell;

/// try again every few minutes while changes wait
const RETRY_EVERY: std::time::Duration = std::time::Duration::from_secs(120);

/// One change of one mail, for the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub id: String,
    pub op: PendingOp,
}

impl Change {
    pub fn new(id: impl Into<String>, op: PendingOp) -> Self {
        Self { id: id.into(), op }
    }
}

/// What came of a batch of changes.
#[derive(Debug, Default)]
pub(crate) struct Sent {
    /// the new ids of moved mails, when the server told them
    pub moved: Vec<String>,
    /// the server said no: (mail id, why). A moved or deleted mail is back in the cache
    /// then, an other change is still in it
    pub refused: Vec<(String, String)>,
    /// kept for later, no connection
    pub queued: usize,
}

/// The answers of more accounts as one, `then` waits for the last.
struct Together<F> {
    left: usize,
    sent: Sent,
    then: Option<F>,
}

impl<F> Together<F> {
    fn new(accounts: usize, then: F) -> Self {
        Self { left: accounts, sent: Sent::default(), then: Some(then) }
    }

    /// One account answered. Gives `then` and everything together after the last one.
    /// Not the new ids: the caller uses those on the open account, these mails are not there.
    fn answer(&mut self, one: Sent) -> Option<(F, Sent)> {
        self.left = self.left.saturating_sub(1);
        self.sent.refused.extend(one.refused);
        self.sent.queued += one.queued;
        if self.left > 0 {
            return None;
        }
        Some((self.then.take()?, std::mem::take(&mut self.sent)))
    }
}

pub(crate) fn place_of(t: &MoveTarget) -> Place {
    match t {
        MoveTarget::Folder(id) => Place::Folder(id.clone()),
        MoveTarget::Inbox => Place::Inbox,
        MoveTarget::Archive => Place::Archive,
        MoveTarget::Junk => Place::Junk,
        MoveTarget::DeletedItems => Place::DeletedItems,
    }
}

fn target_of(p: &Place) -> MoveTarget {
    match p {
        Place::Folder(id) => MoveTarget::Folder(id.clone()),
        Place::Inbox => MoveTarget::Inbox,
        Place::Archive => MoveTarget::Archive,
        Place::Junk => MoveTarget::Junk,
        Place::DeletedItems => MoveTarget::DeletedItems,
    }
}

/// Does one change at the server. The session in the app, a fake in the tests.
pub(crate) trait Runner: Sync {
    fn run(
        &self,
        id: &str,
        op: &PendingOp,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send;
}

impl Runner for SessionHandle {
    // same shape as the trait, an async fn would hide the Send bound
    #[allow(clippy::manual_async_fn)]
    fn run(
        &self,
        id: &str,
        op: &PendingOp,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send {
        let (id, op) = (id.to_owned(), op.clone());
        async move {
            match op {
                PendingOp::Read(read) => mail::set_read(self, &id, read).await.map(|_| None),
                PendingOp::Flag(on) => {
                    let state = if on {
                        FlagState::Flagged
                    } else {
                        FlagState::NotFlagged
                    };
                    mail::set_flag(self, &id, state).await.map(|_| None)
                }
                PendingOp::Categories(list) => {
                    mail::set_categories(self, &id, &list).await.map(|_| None)
                }
                PendingOp::Focused(on) => mail::set_focused(self, &id, on).await.map(|_| None),
                PendingOp::Move(place) => mail::move_to(self, &id, &target_of(&place)).await,
                PendingOp::Delete { permanent } => {
                    mail::delete(self, &id, permanent).await.map(|_| None)
                }
            }
        }
    }
}

/// How one failure goes on: wait for the connection, or the server said no.
fn waits(e: &anyhow::Error) -> bool {
    matches!(classify(e), Failure::NotSent | Failure::Transient)
}

/// A move or delete of a mail the server has not anymore: done already (a replay that
/// stopped half way, or it was deleted in an other app).
fn gone_already(op: &PendingOp, e: &anyhow::Error) -> bool {
    match op {
        PendingOp::Delete { .. } => mail::delete_found_nothing(e),
        // Inbox, Archive and the like are always there, so it is the mail that is gone. For a
        // own folder it is only sure when the answer says so
        PendingOp::Move(to) if !matches!(to, Place::Folder(_)) => mail::delete_found_nothing(e),
        _ => op.removes() && mail_is_gone(op, e),
    }
}

/// The server says the mail itself is not there: deleted on the phone, or moved since
/// the last sync. The user wanted it gone, so no red line for that. A missing target
/// folder is also a 404 but has an other text, that one stays an error.
fn mail_is_gone(op: &PendingOp, e: &anyhow::Error) -> bool {
    if matches!(op, PendingOp::Delete { .. }) {
        return mail::delete_found_nothing(e);
    }
    let why = format!("{e:#}");
    mail::owa_mail_gone(e) || (why.contains("http 404") && why.contains("Item '"))
}

/// how many changes one round leaves behind before it stops
const MAX_SKIPPED: usize = 5;

/// A 500 or 502 is about this one change mostly, the server did answer. The others can go
/// on then. A timeout, a busy server or no session is for all of them.
fn only_this_one(e: &anyhow::Error) -> bool {
    let why = format!("{e:#}");
    ["http 500", "http 502"].iter().any(|s| why.contains(s))
}

/// What one replay did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Replayed {
    pub done: usize,
    /// refused twice, dropped: (what, why)
    pub dropped: Vec<(String, String)>,
    /// the mails of a move or delete in `dropped`
    pub back: Vec<String>,
    /// read marks, flags and the like that the server took, oldest first
    pub marked: Vec<Change>,
    /// stopped on a connection or sign-in error, or some changes did not work now: those
    /// wait for the next round
    pub stopped: Option<String>,
}

/// Send the waiting changes of `account`, oldest first, one at a time. A row only
/// leaves the cache after the server took it, so a crash half way sends it again at
/// most (read, flag and categories are the same twice, a moved mail gives 404).
pub(crate) async fn replay(runner: &impl Runner, store: &Mutex<Store>, account: &str) -> Replayed {
    let mut out = Replayed::default();
    let lock = || store.lock().map_err(|_| "the cache is locked".to_owned());
    // changes that broke in this round. What waits for the same mail waits too, the order
    // of one mail counts (a flag after a move)
    let mut skipped: Vec<String> = Vec::new();
    let mut after = 0;
    for _ in 0..store::MAX_PENDING {
        let row = match lock().and_then(|s| s.pending_after(account, after).map_err(|e| e.to_string())) {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(e) => {
                out.stopped = Some(e);
                break;
            }
        };
        if skipped.contains(&row.target) {
            after = row.id;
            continue;
        }
        let Ok(op) = row.op() else {
            // from an other version of the app, this one can not send it
            tracing::warn!("waiting change {} of kind {} dropped", row.id, row.kind);
            let _ = lock().map(|mut s| s.pending_remove(row.id));
            out.dropped
                .push((row.kind.clone(), "this version does not know it".into()));
            continue;
        };
        let result = runner.run(&row.target, &op).await;
        let mut s = match lock() {
            Ok(s) => s,
            Err(e) => {
                out.stopped = Some(e);
                break;
            }
        };
        let saved = match result {
            Ok(_) => {
                out.done += 1;
                if op.removes() {
                    server_took(&mut s, &row.target);
                } else {
                    out.marked.push(Change::new(&row.target, op.clone()));
                }
                s.pending_sent(&row).map(|_| ())
            }
            Err(e) if gone_already(&op, &e) => {
                out.done += 1;
                if op.removes() {
                    server_took(&mut s, &row.target);
                }
                s.pending_sent(&row).map(|_| ())
            }
            Err(e) if waits(&e) => {
                let why = format!("{e:#}");
                let _ = s.pending_failed(&row, &why, false);
                // the first reason, that is the oldest change
                out.stopped.get_or_insert_with(|| why.clone());
                if !only_this_one(&e) || skipped.len() + 1 >= MAX_SKIPPED {
                    break;
                }
                tracing::info!("waiting change {} left behind, the others go on: {why}", row.id);
                skipped.push(row.target.clone());
                after = row.id;
                Ok(())
            }
            Err(e) => {
                let why = format!("{e:#}");
                match s.pending_failed(&row, &why, true) {
                    // the second no: the server wins
                    Ok(n) if n >= 2 => {
                        tracing::warn!("waiting change {} refused twice: {why}", row.id);
                        out.dropped.push((op.label().to_owned(), why));
                        if op.removes() {
                            out.back.push(row.target.clone());
                        }
                        // out of the queue first, else it is taken away again
                        s.pending_sent(&row).and_then(|_| {
                            if op.removes() { s.put_back(&row.target).map(|_| ()) } else { Ok(()) }
                        })
                    }
                    // the first no: once more, it is the oldest still
                    other => other.map(|_| ()),
                }
            }
        };
        if let Err(e) = saved {
            out.stopped = Some(format!("cache: {e}"));
            break;
        }
    }
    out
}

/// The server moved or deleted this mail. True when the list has to be read again, a sync
/// had put it back meanwhile.
fn server_took(s: &mut Store, id: &str) -> bool {
    s.removal_done(id).unwrap_or_else(|e| {
        tracing::warn!("a mail that is gone can stay in the list till the next sync: {e}");
        false
    })
}

/// The server refused to move or delete these: back in the list. False when one is not
/// known in the cache anymore, the caller asks the server then.
fn bring_back(store: &Mutex<Store>, ids: &[String]) -> bool {
    let Ok(mut s) = store.lock() else { return false };
    let mut all = true;
    for id in ids {
        match s.put_back(id) {
            Ok(known) => all &= known,
            Err(e) => {
                tracing::warn!("a refused mail did not come back in the cache: {e}");
                all = false;
            }
        }
    }
    all
}

/// Changes in the queue: how many rows wait for them, and what could not be kept with why.
fn keep_all(store: Option<&Mutex<Store>>, account: &str, changes: Vec<Change>) -> (usize, Vec<(Change, String)>) {
    let mut s = match store.map(|s| s.lock()) {
        Some(Ok(s)) => s,
        _ => {
            let why = "the mail cache is unavailable";
            return (0, changes.into_iter().map(|c| (c, why.to_owned())).collect());
        }
    };
    let mut kept = 0;
    let mut lost = Vec::new();
    for c in changes {
        match s.pending_add(account, &c.id, &c.op) {
            Ok(Added::Row(_) | Added::Merged(_)) => kept += 1,
            Ok(Added::Cancelled) => {}
            Err(e) => lost.push((c, e.to_string())),
        }
    }
    (kept, lost)
}

/// Run a batch now, in pairs on the bulk lane for more than one: (change, result).
async fn run_all(
    h: SessionHandle,
    changes: Vec<Change>,
) -> Vec<(Change, anyhow::Result<Option<String>>)> {
    let h = if changes.len() > 1 { h.bulk() } else { h };
    let mut out = Vec::with_capacity(changes.len());
    for pair in changes.chunks(2) {
        match pair {
            [a, b] => {
                let (ra, rb) = tokio::join!(h.run(&a.id, &a.op), h.run(&b.id, &b.op));
                out.push((a.clone(), ra));
                out.push((b.clone(), rb));
            }
            [a] => {
                let r = h.run(&a.id, &a.op).await;
                out.push((a.clone(), r));
            }
            _ => {}
        }
    }
    out
}

impl Shell {
    /// The cache has the changes already. They go to the server now, or wait in the
    /// cache when the account is offline (or other changes wait before them). `then`
    /// gets the new ids of moved mails and what the server refused. Each change has the
    /// account it is for, made before the cache changed (row_owner::Target): looked up here
    /// it was too late, the row was gone and the change went to the open account.
    pub(crate) fn send_changes(
        &mut self,
        what: &'static str,
        changes: Vec<(String, Change)>,
        then: impl FnOnce(&mut Self, Sent, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        // All inboxes: a mail of an other account goes through the session of that
        // account, with the open one it gave "404 item not found"
        let mut mine = Vec::new();
        let mut others: Vec<(String, Vec<Change>)> = Vec::new();
        for (account, c) in changes {
            match Some(account).filter(|a| *a != self.active_id) {
                // removed meanwhile: there is no server to ask anymore
                Some(o) if !self.others.iter().any(|x| x.id == o) => {
                    tracing::info!("{what}: the account of a mail is gone, nothing sent");
                }
                Some(o) => match others.iter_mut().find(|(a, _)| *a == o) {
                    Some((_, list)) => list.push(c),
                    None => others.push((o, vec![c])),
                },
                None => mine.push(c),
            }
        }
        // all for other accounts: the caller gets its call back when those have answered
        if mine.is_empty() && !others.is_empty() && !self.demo {
            let all = Rc::new(RefCell::new(Together::new(others.len(), then)));
            for (owner, list) in others {
                let all = all.clone();
                self.send_changes_for(
                    owner,
                    what,
                    list,
                    move |s, sent, cx| {
                        let last = all.borrow_mut().answer(sent);
                        if let Some((then, sent)) = last {
                            then(s, sent, cx);
                        }
                    },
                    cx,
                );
            }
            return;
        }
        let had_others = !others.is_empty();
        for (owner, list) in others {
            self.send_changes_for(owner, what, list, |_, _, _| {}, cx);
        }
        // the demo has no server that answers
        if mine.is_empty() && had_others {
            then(self, Sent::default(), cx);
            return;
        }
        let account = self.active_id.clone();
        self.send_changes_for(account, what, mine, then, cx);
    }

    /// Same as send_changes, for the mails of any account (local rules of a background one).
    pub(crate) fn send_changes_for(
        &mut self,
        account: String,
        what: &'static str,
        changes: Vec<Change>,
        then: impl FnOnce(&mut Self, Sent, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        // a deleted or moved mail has no tab anymore, also in the demo
        let gone: Vec<String> = changes
            .iter()
            .filter(|c| matches!(c.op, PendingOp::Move(_) | PendingOp::Delete { .. }))
            .map(|c| c.id.clone())
            .collect();
        if !gone.is_empty() {
            self.tabs_forget(&account, &gone, cx);
            self.hits_leave(&account, &gone);
        }
        // the filter does not learn from what it moved itself
        if what != crate::local_rules::RUNNING_RULES {
            self.learn_from_moves(&account, &changes);
        }
        let what = lang::text(what);
        if self.demo || changes.is_empty() {
            return;
        }
        let waiting = self.pending_count_of(&account) > 0;
        let handle = self.ready_handle(&account);
        let Some(h) = handle.filter(|_| !waiting) else {
            let mut sent = Sent::default();
            let back = self.keep_changes(&account, changes, &mut sent, cx);
            if sent.queued > 0 {
                self.notice = Some(tr!("{what}: offline, the change is kept and goes to the server when you are online", what = what));
            }
            self.back_in_list(&account, &back, cx);
            self.say_refused(what, &sent);
            self.replay_pending(&account, cx);
            then(
                self,
                sent,
                cx,
            );
            return;
        };
        let written = self.changes_leave(&account, &changes);
        let task = self.rt.spawn(run_all(h, changes));
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |shell, cx| {
                let results = match results {
                    Ok(r) => r,
                    Err(e) => {
                        // not again at the next start, it would crash there too
                        shell.changes_answered(&account, &written);
                        tracing::error!("{what} crashed: {e}");
                        shell.notice = Some(tr!("{what} stopped on an error in the app", what = what));
                        return;
                    }
                };
                let sent = shell.sort_results(&account, what, results, &written, cx);
                then(shell, sent, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Done, kept for later or refused, per change.
    fn sort_results(
        &mut self,
        account: &str,
        what: &str,
        results: Vec<(Change, anyhow::Result<Option<String>>)>,
        written: &[i64],
        cx: &mut Context<Self>,
    ) -> Sent {
        let mut sent = Sent::default();
        let mut later = Vec::new();
        let mut back = Vec::new();
        let mut done = Vec::new();
        let mut marked = Vec::new();
        for (change, r) in results {
            match r {
                Ok(new_id) => {
                    if change.op.removes() {
                        done.push(change.id);
                    } else {
                        marked.push(change);
                    }
                    sent.moved.extend(new_id);
                }
                Err(e) if waits(&e) => {
                    tracing::info!("{what}: no connection, kept for later: {e:#}");
                    later.push(change);
                }
                Err(e) if mail_is_gone(&change.op, &e) => {
                    // only in the log, the next sync puts the list right
                    tracing::info!("{what}: the mail was not on the server anymore");
                    if change.op.removes() {
                        done.push(change.id);
                    }
                }
                Err(e) => {
                    if change.op.removes() {
                        back.push(change.id.clone());
                    }
                    sent.refused.push((change.id, format!("{e:#}")));
                }
            }
        }
        if !later.is_empty() {
            back.extend(self.keep_changes(account, later, &mut sent, cx));
            if sent.queued > 0 {
                self.notice = Some(format!(
                    "{what}: the connection broke, the change is kept and goes later"
                ));
            }
        }
        // after what goes later, that waits in the queue first. Before the list is read again:
        // a refused mail that is still on its way is not shown
        self.changes_answered(account, written);
        let mut again = false;
        if !done.is_empty()
            && let Some(store) = self.store_for(account)
            && let Ok(mut s) = store.lock()
        {
            again = done.iter().filter(|id| server_took(&mut s, id)).count() > 0;
        }
        self.hits_done(account, &done);
        self.hits_follow(account, &marked);
        if again {
            self.refresh_lists(cx);
        }
        self.back_in_list(account, &back, cx);
        self.say_refused(what, &sent);
        sent
    }

    /// Moved or deleted mails that did not go through, in their folder again.
    fn back_in_list(&mut self, account: &str, back: &[String], cx: &mut Context<Self>) {
        if back.is_empty() {
            return;
        }
        self.hits_back(account, back, cx);
        if self.store_for(account).is_some_and(|s| bring_back(&s, back)) {
            self.lists_changed(account, cx);
        } else {
            self.recount_other(account);
            self.resync_account(account, cx);
        }
    }

    /// The cache of an account changed: its counts and the list on screen.
    fn lists_changed(&mut self, account: &str, cx: &mut Context<Self>) {
        self.recount_other(account);
        self.refresh_lists(cx);
    }

    /// The heading of an account that is not open has its own count.
    pub(crate) fn recount_other(&mut self, account: &str) {
        if let Some(o) = self.others.iter_mut().find(|o| o.id == account) {
            o.unread_count = o.unread();
            o.refresh_folders(&self.settings.general.folder_labels, &mut self.folder_real);
        }
    }

    fn say_refused(&mut self, what: &str, sent: &Sent) {
        if let Some((_, why)) = sent.refused.first() {
            self.notice = Some(if sent.refused.len() == 1 {
                tr!("{what} failed: {why}", what = what, why = why)
            } else {
                tr!("{what}: {n} mails failed: {why}", what = what, n = sent.refused.len(), why = why)
            });
        }
    }

    /// Into the queue of the account, `sent` gets how many rows wait now for these. What can
    /// not be kept (disk full) never goes: that is in `refused`, and the moved and deleted
    /// mails of it come back, they have to be in the list again.
    fn keep_changes(
        &mut self,
        account: &str,
        changes: Vec<Change>,
        sent: &mut Sent,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        let store = self.store_for(account);
        let (kept, lost) = keep_all(store.as_deref(), account, changes);
        sent.queued += kept;
        let mut back = Vec::new();
        for (c, why) in lost {
            tracing::warn!("change not kept: {why}");
            if c.op.removes() {
                back.push(c.id.clone());
            }
            sent.refused.push((c.id, format!("no connection, and it can not wait on this computer: {why}")));
        }
        self.refresh_pending();
        self.ensure_pending_timer(cx);
        back
    }

    pub(crate) fn pending_count_of(&self, account: &str) -> usize {
        self.store_for(account)
            .and_then(|s| s.lock().ok().and_then(|s| s.pending_count(account).ok()))
            .unwrap_or(0)
    }

    /// Every account with its store, the open one first.
    fn account_stores(&self) -> Vec<(String, std::sync::Arc<Mutex<Store>>)> {
        std::iter::once((self.active_id.clone(), self.store.clone()))
            .chain(self.others.iter().map(|o| (o.id.clone(), o.store.clone())))
            .collect()
    }

    /// The status bar line: what waits, read again from the caches.
    pub(crate) fn refresh_pending(&mut self) {
        let mut all = Vec::new();
        for (account, store) in self.account_stores() {
            if let Ok(s) = store.lock()
                && let Ok(rows) = s.pending(&account)
            {
                all.extend(rows);
            }
        }
        self.pending_ops = all;
    }

    /// The account is online (Ready, switched to, or the timer): what waited goes now.
    pub(crate) fn replay_pending(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo || self.pending_replaying.contains(account) {
            return;
        }
        let (Some(h), Some(store)) = (self.ready_handle(account), self.store_for(account)) else {
            return;
        };
        if self.pending_count_of(account) == 0 {
            return;
        }
        self.pending_replaying.insert(account.to_owned());
        let acc = account.to_owned();
        let task = self.rt.spawn(async move {
            let h = h.bulk();
            replay(&h, &store, &acc).await
        });
        let account = account.to_owned();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                shell.pending_replaying.remove(&account);
                match outcome {
                    Ok(r) => shell.replayed(&account, r, cx),
                    Err(e) => {
                        tracing::error!("sending the waiting changes crashed: {e}");
                        shell.notice = Some(tr!("Sending the waiting changes stopped on an error in the app").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn replayed(&mut self, account: &str, r: Replayed, cx: &mut Context<Self>) {
        tracing::info!(
            "waiting changes of {account}: {} done, {} dropped, stopped: {:?}",
            r.done,
            r.dropped.len(),
            r.stopped
        );
        self.refresh_pending();
        if let Some((what, why)) = r.dropped.first() {
            let n = r.dropped.len();
            self.notice = Some(if n == 1 {
                tr!("The server refused a waiting change ({what}): {why}. It shows its own state again.", what = crate::pending_panel::what_text(what), why = why)
            } else {
                tr!("The server refused {n} waiting changes ({what}: {why}). It shows its own state again.", n = n, what = crate::pending_panel::what_text(what), why = why)
            });
        }
        if r.dropped.is_empty() && r.done > 0 && let Some(why) = &r.stopped {
            self.notice = Some(tr!("Some changes could not be sent yet and wait: {why}", why = why));
        }
        self.hits_follow(account, &r.marked);
        // also a found mail that was never in the cache
        self.hits_back(account, &r.back, cx);
        if !r.dropped.is_empty() {
            // the refused ones are in the cache already, the sync of an other account does not
            // look at the found mails
            self.hits_in_cache_again(cx);
        }
        if r.done > 0 || !r.dropped.is_empty() {
            // the server has them now: counts and new places of moved mails from there
            self.resync_account(account, cx);
        }
        // changes made while this ran: those go too
        if r.stopped.is_none() && self.pending_count_of(account) > 0 {
            self.replay_pending(account, cx);
        }
    }

    pub(crate) fn resync_account(&mut self, account: &str, cx: &mut Context<Self>) {
        if account == self.active_id {
            self.refresh_lists(cx);
            self.start_sync_with(std::time::Duration::ZERO, false, cx);
        } else if let Some(i) = self.others.iter().position(|o| o.id == account) {
            self.sync_other(i, cx);
        }
    }

    /// The "Send now" of the status bar.
    pub(crate) fn retry_pending(&mut self, cx: &mut Context<Self>) {
        let accounts: Vec<String> = self.account_stores().into_iter().map(|a| a.0).collect();
        let mut offline = 0;
        for account in accounts {
            if self.pending_count_of(&account) == 0 {
                continue;
            }
            if self.ready_handle(&account).is_none() {
                offline += 1;
            }
            self.replay_pending(&account, cx);
        }
        if offline > 0 {
            self.notice = Some(tr!("Not online: sign in first, the changes keep waiting").into());
        }
    }

    /// The "Discard" of the status bar: the server keeps what it has, a sync shows it.
    pub(crate) fn discard_pending(&mut self, cx: &mut Context<Self>) {
        let mut gone = 0;
        let mut touched = Vec::new();
        for (account, store) in self.account_stores() {
            if self.pending_replaying.contains(&account) {
                continue;
            }
            if let Ok(mut s) = store.lock() {
                let mails = crate::search_gone::waiting_removals(&s, &account, None);
                let Ok(n) = s.pending_clear(&account) else { continue };
                if n == 0 {
                    continue;
                }
                gone += n;
                touched.push((account, mails));
            }
        }
        self.refresh_pending();
        self.notice = Some(tr!(
            "{gone} waiting change(s) thrown away, the next sync shows the server again", gone = gone));
        for (account, mails) in touched {
            self.hits_back(&account, &mails, cx);
            if self.ready_handle(&account).is_some() {
                self.resync_account(&account, cx);
            }
        }
    }

    /// At start, or a new account: what waited in its cache from before.
    pub(crate) fn load_pending(&mut self, account: &str, cx: &mut Context<Self>) {
        // a sync can have put such a mail back before the app stopped, the list was read with it
        if !self.demo && self.recover_cut_off(account) {
            self.lists_changed(account, cx);
        }
        self.refresh_pending();
        if self.demo {
            return;
        }
        if self.pending_count_of(account) > 0 {
            self.ensure_pending_timer(cx);
            self.replay_pending(account, cx);
        }
    }

    /// Every few minutes while changes wait: each account tries again.
    pub(crate) fn ensure_pending_timer(&mut self, cx: &mut Context<Self>) {
        if self.pending_timer.is_some() || self.demo {
            return;
        }
        self.pending_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RETRY_EVERY).await;
                let go_on = this.update(cx, |shell, cx| {
                    shell.refresh_pending();
                    if shell.pending_ops.is_empty() {
                        shell.pending_timer = None;
                        return false;
                    }
                    let accounts: Vec<String> =
                        shell.account_stores().into_iter().map(|a| a.0).collect();
                    for account in accounts {
                        shell.replay_pending(&account, cx);
                    }
                    cx.notify();
                    true
                });
                if !matches!(go_on, Ok(true)) {
                    return;
                }
            }
        }));
    }
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod tests;
