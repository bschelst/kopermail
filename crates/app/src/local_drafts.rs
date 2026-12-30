// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Local drafts: a mail being written that the server could not take (offline, signed
//! out, refused) is kept in the encrypted cache of its account, never in the outbox.
//! When the account is online again it goes to the server Drafts and the row goes.
//! A draft open in a compose is left alone, that compose saves it itself.

use std::time::Duration;

use gpui::{Context, Task, WeakEntity};
use mail::{ComposeKind, Draft, DraftRef};
use outlook_core::clock::unix_now as now;
use serde::{Deserialize, Serialize};

use store::PendingOp;

use crate::compose::{ComposeView, stays_here};
use crate::pending::Change;
use crate::state::Shell;

/// while local drafts wait: try the accounts again this often (a closed compose
/// or a open one that closed since have no Ready to wait for)
const RETRY_EVERY: Duration = Duration::from_secs(2 * 60);
/// start of the notice when the server took none, it goes when no draft waits anymore
const NOT_SAVED: &str = "A local draft could not be saved to Drafts";
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(60);
const ROW_VERSION: u8 = 1;

/// One draft kept on this computer.
#[derive(Clone)]
pub struct LocalDraft {
    pub account: String,
    pub row: i64,
    pub kind: ComposeKind,
    pub draft: Draft,
    pub dref: Option<DraftRef>,
    /// unix seconds of the last save here
    pub updated: i64,
    /// a upload began and was not seen to end: the server may have it already, look
    /// for its mark in Drafts first so a retry makes no second one
    pub tried: bool,
}

/// All of it in one field of the shell.
#[derive(Default)]
pub struct LocalDrafts {
    pub list: Vec<LocalDraft>,
    /// the panel open over the status bar, see local_drafts_panel.rs
    pub panel: bool,
    /// the row a compose that opens now gets (Open in the panel)
    pub opening: Option<i64>,
    /// composes that have a local row open now (account, row, view)
    open: Vec<(String, i64, WeakEntity<ComposeView>)>,
    /// every compose that lives, in a tab or a window, for keep_open_composes
    pub(crate) views: Vec<WeakEntity<ComposeView>>,
    timer: Option<Task<()>>,
    /// old readable drafts of mails that are gone here, see erase_later.rs
    pub(crate) erase: crate::erase_later::EraseLater,
    /// accounts with a upload on the way, a second Ready does not start one more
    uploading: Vec<String>,
    /// the last error said, the timer does not say the same one every 2 minutes
    last_error: Option<String>,
}

#[derive(Serialize)]
struct StoredRef<'a> {
    v: u8,
    kind: &'a ComposeKind,
    draft: &'a Draft,
    dref: Option<&'a DraftRef>,
    tried: bool,
}

#[derive(Deserialize)]
pub(crate) struct Stored {
    v: u8,
    pub kind: ComposeKind,
    pub draft: Draft,
    pub dref: Option<DraftRef>,
    #[serde(default)]
    pub tried: bool,
}

pub(crate) fn encode(d: &LocalDraft) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec(&StoredRef {
        v: ROW_VERSION,
        kind: &d.kind,
        draft: &d.draft,
        dref: d.dref.as_ref(),
        tried: d.tried,
    })?)
}

pub(crate) fn decode(data: &[u8]) -> anyhow::Result<Stored> {
    let s: Stored = serde_json::from_slice(data)?;
    if s.v != ROW_VERSION {
        anyhow::bail!("local draft row of an unknown version {}", s.v);
    }
    Ok(s)
}

/// a mark on the draft, the same one on every try (a odd or missing one gets a new)
fn ensure_mark(draft: &mut Draft, old: Option<&str>) {
    if let Some(m) = old.filter(|m| mail::valid_mark(m)) {
        draft.outbox_id = Some(m.to_owned());
    } else if !draft.outbox_id.as_deref().is_some_and(mail::valid_mark) {
        draft.outbox_id = Some(uuid::Uuid::new_v4().simple().to_string());
    }
}

pub(crate) fn saved_notice(n: usize) -> String {
    match n {
        1 => "1 local draft saved to Drafts".to_owned(),
        n => format!("{n} local drafts saved to Drafts"),
    }
}

/// Would the save to the server drop a recipient that is no address (yet)?
/// may go to server Drafts. Not with a half typed recipient (the upload drops it), not
/// while the files of the original are still to get (a server draft can not hold
/// that, they were gone for good). Both stay here, a open from the panel fixes it.
/// Never one that stays here (Encrypt, or it may have gone out). And first the old drafts
/// of it go off the server, the row that knows them is gone after the upload
fn may_upload(draft: &Draft) -> bool {
    !stays_here(draft) && draft.leaving.is_empty() && !loses_recipients(draft) && draft.originals.is_none()
}

fn loses_recipients(draft: &Draft) -> bool {
    let kept = draft.clone().for_saving();
    let n = |d: &Draft| d.to.len() + d.cc.len() + d.bcc.len() + d.reply_to.len();
    n(&kept) != n(draft)
}

/// The upload of one draft: look for the mark after a broken try, then save.
async fn upload_one(
    h: &session::SessionHandle,
    d: &LocalDraft,
) -> anyhow::Result<DraftRef> {
    let mut dref = d.dref.clone();
    if dref.is_none()
        && d.tried
        && let Some(mark) = d.draft.outbox_id.as_deref()
    {
        match mail::find_sent(h, mark, false).await {
            // the last try made it after all: update that one, no second draft
            Ok(found) => {
                dref = found.drafts.into_iter().next().map(|id| DraftRef {
                    id,
                    ..Default::default()
                })
            }
            Err(e) => tracing::debug!("local draft: mark not looked for: {e:#}"),
        }
    }
    let draft = d.draft.clone().for_saving();
    match tokio::time::timeout(UPLOAD_TIMEOUT, mail::save(h, &d.kind, &draft, dref)).await {
        Ok(r) => r,
        Err(_) => Err(anyhow::anyhow!("the server did not answer in time")),
    }
}

impl Shell {
    /// The compose could not save to the server: keep it here. `row` is the row it
    /// has already (autosave updates that one). Gives the row back.
    pub(crate) fn keep_local_draft(
        &mut self,
        account: &str,
        row: Option<i64>,
        parts: (ComposeKind, Draft, Option<DraftRef>),
        view: WeakEntity<ComposeView>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<i64> {
        // its cache is only in memory now, a draft in there would be gone after it
        anyhow::ensure!(
            !(self.removing_first && account == crate::accounts::PRIMARY),
            "the old account is still being removed, try again in a moment"
        );
        let new_row = self.store_local_draft(account, row, parts, cx)?;
        self.local.open.retain(|(a, r, v)| !(a == account && *r == new_row) && v.upgrade().is_some());
        self.local.open.push((account.to_owned(), new_row, view));
        Ok(new_row)
    }

    /// Into the encrypted cache as a local draft, no compose tied to it yet.
    fn store_local_draft(
        &mut self,
        account: &str,
        row: Option<i64>,
        parts: (ComposeKind, Draft, Option<DraftRef>),
        cx: &mut Context<Self>,
    ) -> anyhow::Result<i64> {
        let row = self.write_local_draft(account, row, parts)?;
        self.ensure_local_timer(cx);
        cx.notify();
        Ok(row)
    }

    /// The app stops (Quit, or the main window goes): what was typed since the last
    /// autosave is kept here, the next start brings it to Drafts. No server call, there
    /// is no time for that now.
    pub(crate) fn keep_open_composes(&mut self, cx: &mut gpui::App) {
        for view in std::mem::take(&mut self.local.views) {
            let Some(view) = view.upgrade() else { continue };
            let Some((account, row, parts)) = view.update(cx, |v, cx| v.unsaved_parts(cx)) else {
                continue;
            };
            match self.write_local_draft(&account, row, parts) {
                Ok(row) => {
                    tracing::info!("a mail being written is kept on this computer on quit");
                    view.update(cx, |v, cx| v.kept_on_quit(row, cx));
                }
                Err(e) => tracing::warn!("a mail being written is not kept on quit: {e:#}"),
            }
        }
    }

    fn write_local_draft(
        &mut self,
        account: &str,
        row: Option<i64>,
        (kind, mut draft, dref): (ComposeKind, Draft, Option<DraftRef>),
    ) -> anyhow::Result<i64> {
        anyhow::ensure!(!self.demo, "the demo saves nothing");
        let store = self
            .store_for(account)
            .ok_or_else(|| anyhow::anyhow!("no cache for this account"))?;
        let old = row.and_then(|r| self.local.list.iter().find(|d| d.account == account && d.row == r));
        ensure_mark(&mut draft, old.and_then(|d| d.draft.outbox_id.as_deref()));
        let mut d = LocalDraft {
            account: account.to_owned(),
            row: row.unwrap_or(0),
            kind,
            draft,
            dref,
            updated: now(),
            tried: old.is_some_and(|d| d.tried),
        };
        let data = encode(&d)?;
        {
            let mut s = store.lock().map_err(|_| anyhow::anyhow!("the cache is locked"))?;
            let updated = match row {
                Some(r) => s.local_draft_update(r, &data)?,
                None => false,
            };
            if !updated {
                // new, or the row went meanwhile (uploaded): a fresh one keeps the text
                d.row = s.local_draft_add(account, &data)?;
            }
        }
        let new_row = d.row;
        self.local.list.retain(|x| !(x.account == account && x.row == new_row));
        self.local.list.push(d);
        Ok(new_row)
    }

    /// A mail out of the outbox (or the undo of a send) back in a compose. First it is
    /// a local draft here, only then its outbox row goes: a crash in between keeps one
    /// of the two, the compose saves it later only after 30 s.
    pub(crate) fn reopen_from_outbox(
        &mut self,
        account: String,
        outbox_row: Option<i64>,
        (kind, draft, dref): (ComposeKind, Draft, Option<DraftRef>),
        cx: &mut Context<Self>,
    ) {
        let kept = self.store_local_draft(&account, None, (kind.clone(), draft.clone(), dref.clone()), cx);
        match kept {
            Ok(local) => {
                self.forget_row(&account, outbox_row);
                self.local.opening = Some(local);
            }
            Err(e) => {
                tracing::warn!("outbox: mail not kept as local draft, its outbox row stays: {e:#}");
                self.hold_row(&account, outbox_row, (kind.clone(), draft.clone(), dref.clone()));
            }
        }
        self.open_compose_from(account, kind, Some((draft, dref)), cx);
        // a compose that did not open (one is open already) leaves the local draft in
        // the list, the upload brings it to Drafts
        self.local.opening = None;
    }

    /// The compose opened from the panel says it has the row now.
    pub(crate) fn local_draft_opened(&mut self, account: &str, row: i64, view: WeakEntity<ComposeView>) {
        self.local.open.retain(|(a, r, _)| !(a == account && *r == row));
        self.local.open.push((account.to_owned(), row, view));
    }

    /// Discard of a draft that is on the server: it goes like a normal delete, so out of the
    /// list at once, kept for later without a connection and back when the server says no.
    pub(crate) fn discard_server_draft(&mut self, account: &str, id: String, cx: &mut Context<Self>) {
        let drafts = match self.store_for(account).as_ref().map(|s| s.lock()) {
            Some(Ok(mut s)) => {
                if let Err(e) = s.remove_message(&id) {
                    tracing::warn!("a discarded draft stays in the list till the next sync: {e}");
                }
                s.folder_by_rank(crate::storage::DRAFTS_RANK).ok().flatten()
            }
            _ => None,
        };
        if self.active_id == account {
            if self.selected_message.as_deref() == Some(id.as_str()) {
                self.selected_message = None;
                self.body = None;
                self.drop_rich();
            }
            // the hits of a server search are not read again from the cache
            if let Some(hits) = self.search_results.take() {
                self.show_results(Some(hits.into_iter().filter(|m| m.id != id).collect()));
            }
        }
        self.refresh_lists(cx);
        let of = account.to_owned();
        self.send_changes_for(
            account.to_owned(),
            "Discarding the draft",
            vec![Change::new(&id, PendingOp::Delete { permanent: false })],
            move |shell, sent, cx| {
                // the count next to Drafts was one too high till the whole folder list was read
                if sent.queued == 0
                    && shell.active_id == of
                    && let Some(f) = drafts
                {
                    shell.recount(f, cx);
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Gone: it reached the server Drafts, was sent, discarded or deleted.
    pub(crate) fn drop_local_draft(&mut self, account: &str, row: i64, cx: &mut Context<Self>) {
        self.local.list.retain(|d| !(d.account == account && d.row == row));
        self.local.open.retain(|(a, r, _)| !(a == account && *r == row));
        if self.local.list.is_empty() {
            self.local.panel = false;
            self.local.last_error = None;
            self.status_log.solved(NOT_SAVED);
        }
        if let Some(store) = self.store_for(account) {
            let res = store.lock().map(|mut s| s.local_draft_remove(row));
            if let Ok(Err(e)) = res {
                tracing::warn!("local draft {row} of {account} not removed: {e}");
            }
        }
        cx.notify();
    }

    /// Its compose closed with the text kept here: not open anymore, so it goes to the
    /// server now and not only at the next try (2 min). A recipient that is no address
    /// yet keeps it here, the user hears it, else it stayed here without a word.
    pub(crate) fn local_draft_closed(&mut self, account: &str, row: i64, cx: &mut Context<Self>) {
        self.local.open.retain(|(a, r, _)| !(a == account && *r == row));
        let this = self.local.list.iter().find(|d| d.account == account && d.row == row);
        let why = match this {
            Some(d) if d.draft.encrypts() => Some("Encrypt is on, so the mail server does not get its text. It is under Local drafts"),
            Some(d) if d.draft.maybe_sent.is_some() => Some("an earlier try to send it may have gone out. It is under Local drafts"),
            Some(d) if loses_recipients(&d.draft) => Some("a recipient is not a full address yet. Open it under Local drafts to fix it"),
            Some(d) if d.draft.originals.is_some() => Some("the files of the original are not in yet. Open it under Local drafts to fetch them"),
            _ => None,
        };
        if let Some(why) = why {
            self.notice = Some(format!("Draft kept on this computer only: {why}"));
            cx.notify();
        }
        self.upload_local_drafts_for(account, cx);
    }

    /// Open in a compose now (the compose still lives and has this row).
    pub(crate) fn local_draft_is_open(&self, account: &str, row: i64, cx: &gpui::App) -> bool {
        self.local.open.iter().any(|(a, r, v)| {
            a == account
                && *r == row
                && v.upgrade().is_some_and(|v| v.read(cx).local_row() == Some(row))
        })
    }

    /// At start: what was kept on this computer for `account` comes back.
    pub(crate) fn load_local_drafts(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        let rows = match store.lock().map(|s| s.local_drafts(account)) {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                tracing::warn!("local drafts of {account} not read: {e}");
                return;
            }
            Err(_) => return,
        };
        for (row, data, updated) in rows {
            if self.local.list.iter().any(|d| d.account == account && d.row == row) {
                continue;
            }
            match decode(&data) {
                Ok(st) => self.local.list.push(LocalDraft {
                    account: account.to_owned(),
                    row,
                    kind: st.kind,
                    draft: st.draft,
                    dref: st.dref,
                    updated,
                    tried: st.tried,
                }),
                // left in the cache, a later version may read it
                Err(e) => tracing::warn!("local draft {row} of {account} not readable: {e:#}"),
            }
        }
        self.load_to_erase(account);
        if self.local.erase.accounts.contains(account) || self.local.list.iter().any(|d| d.account == account) {
            self.ensure_local_timer(cx);
            self.upload_local_drafts_for(account, cx);
        }
    }

    /// A upload of the drafts of `account` is on the way now.
    pub(crate) fn local_uploading(&self, account: &str) -> bool {
        self.local.uploading.iter().any(|a| a == account)
    }

    /// A removed account: its local drafts go with its cache.
    pub(crate) fn drop_local_drafts_of(&mut self, account: &str) {
        self.local.list.retain(|d| d.account != account);
        self.local.open.retain(|(a, _, _)| a != account);
        self.local.erase.accounts.remove(account);
    }

    pub(crate) fn ensure_local_timer(&mut self, cx: &mut Context<Self>) {
        if self.local.timer.is_some() || self.demo {
            return;
        }
        self.local.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RETRY_EVERY).await;
                let go_on = this.update(cx, |s, cx| {
                    let mut accounts: Vec<String> =
                        s.local.list.iter().map(|d| d.account.clone()).collect();
                    accounts.extend(s.local.erase.accounts.iter().cloned());
                    accounts.sort();
                    accounts.dedup();
                    for a in &accounts {
                        s.upload_local_drafts_for(a, cx);
                    }
                    let more = !s.local.list.is_empty() || !s.local.erase.accounts.is_empty();
                    if !more {
                        s.local.timer = None;
                    }
                    more
                });
                if !matches!(go_on, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Drafts with Encrypt on that the server still has from before: those go, the text is
    /// here. One that is open is done by its compose.
    fn retract_sealed(&mut self, account: &str, h: &session::SessionHandle, cx: &mut Context<Self>) {
        let rows: Vec<i64> = self
            .local
            .list
            .iter()
            .filter(|d| d.account == account && !self.local_draft_is_open(account, d.row, cx))
            .map(|d| d.row)
            .collect();
        for row in rows {
            let ids = self.let_go(account, row);
            if ids.is_empty() {
                continue;
            }
            let (h, account, asked) = (h.clone(), account.to_owned(), ids.clone());
            let task = self.rt.spawn(async move { mail::discard_all(&h, ids).await });
            cx.spawn(async move |this, cx| {
                let Ok(left) = task.await else { return };
                let _ = this.update(cx, |s, _| {
                    s.change_local_draft(&account, row, |d| {
                        d.draft.leaving.retain(|id| !asked.contains(id) || left.contains(id));
                    })
                });
            })
            .detach();
        }
    }

    /// The server drafts of a row that have to go. The row lets go of them first, only when
    /// that is saved they may be deleted.
    fn let_go(&mut self, account: &str, row: i64) -> Vec<String> {
        let Some(d) = self.local.list.iter().find(|d| d.account == account && d.row == row) else {
            return Vec::new();
        };
        let mut next = d.clone();
        if mail::let_go_of_server(&mut next.draft, &mut next.dref)
            && !self.change_local_draft(account, row, |d| *d = next.clone())
        {
            return Vec::new();
        }
        next.draft.leaving
    }

    /// Change a row in the list and in the cache. From the list, that has the newest text
    /// when the draft was opened meanwhile. False: not saved, the list is as it was.
    fn change_local_draft(&mut self, account: &str, row: i64, f: impl FnOnce(&mut LocalDraft)) -> bool {
        let store = self.store_for(account);
        let Some(d) = self.local.list.iter_mut().find(|d| d.account == account && d.row == row) else {
            return false;
        };
        let mut next = d.clone();
        f(&mut next);
        let saved = encode(&next)
            .ok()
            .and_then(|data| store?.lock().ok()?.local_draft_update(row, &data).ok());
        if saved != Some(true) {
            tracing::warn!("local draft {row} not updated");
            return false;
        }
        *d = next;
        true
    }

    /// The account is online: its local drafts go to the server Drafts.
    pub(crate) fn upload_local_drafts_for(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo || self.local.uploading.iter().any(|a| a == account) {
            return;
        }
        let Some(h) = self.ready_handle(account) else {
            return;
        };
        self.retract_sealed(account, &h, cx);
        self.erase_kept(account, false, cx);
        let todo: Vec<LocalDraft> = self
            .local
            .list
            .iter()
            .filter(|d| d.account == account && !self.local_draft_is_open(account, d.row, cx))
            // a half typed recipient does not fit in a server draft, the upload drops
            // it and then the row. It stays here, the user opens it from the panel
            .filter(|d| may_upload(&d.draft))
            .cloned()
            .collect();
        if todo.is_empty() {
            return;
        }
        // marked as tried in the row before it goes, a crash half way looks first
        let todo: Vec<LocalDraft> = todo.into_iter().map(|d| self.mark_tried(d)).collect();
        self.local.uploading.push(account.to_owned());
        let task = self.rt.spawn(async move {
            let mut out = Vec::with_capacity(todo.len());
            for d in todo {
                let r = upload_one(&h, &d).await.map_err(|e| format!("{e:#}"));
                out.push((d, r));
            }
            out
        });
        let account = account.to_owned();
        cx.spawn(async move |this, cx| {
            let out = task.await.unwrap_or_default();
            let _ = this.update(cx, |s, cx| s.uploaded(&account, out, cx));
        })
        .detach();
    }

    fn mark_tried(&mut self, mut d: LocalDraft) -> LocalDraft {
        if d.dref.is_some() || d.tried {
            return d;
        }
        d.tried = true;
        let saved = self.store_for(&d.account).and_then(|store| {
            let data = encode(&d).ok()?;
            let mut s = store.lock().ok()?;
            s.local_draft_update(d.row, &data).ok()
        });
        if saved != Some(true) {
            tracing::debug!("local draft {}: tried mark not saved", d.row);
        }
        if let Some(x) = self.local.list.iter_mut().find(|x| x.account == d.account && x.row == d.row) {
            x.tried = true;
        }
        d
    }

    fn uploaded(
        &mut self,
        account: &str,
        out: Vec<(LocalDraft, Result<DraftRef, String>)>,
        cx: &mut Context<Self>,
    ) {
        self.local.uploading.retain(|a| a != account);
        let mut done = 0;
        let mut failed = None;
        for (d, r) in out {
            match r {
                Ok(dref) => {
                    done += 1;
                    self.forget_uploaded(d, dref, cx);
                }
                Err(e) => {
                    tracing::warn!("local draft {} of {account} not saved to Drafts: {e}", d.row);
                    failed = Some(e);
                }
            }
        }
        if done > 0 {
            self.notice = Some(saved_notice(done));
            self.local.last_error = None;
        } else if let Some(e) = failed
            && self.local.last_error.as_deref() != Some(e.as_str())
        {
            self.notice = Some(format!("{NOT_SAVED}, it stays on this computer: {e}"));
            self.local.last_error = Some(e);
        }
        cx.notify();
    }

    /// The server has it: the row goes. When removing fails the row learns its server
    /// draft, so the next try updates that one and makes no second.
    fn forget_uploaded(&mut self, mut d: LocalDraft, dref: DraftRef, cx: &mut Context<Self>) {
        let removed = self
            .store_for(&d.account)
            .and_then(|st| st.lock().ok().map(|mut s| s.local_draft_remove(d.row)));
        if !matches!(removed, Some(Ok(_))) {
            d.dref = Some(dref);
            let kept = self.store_for(&d.account).and_then(|st| {
                let data = encode(&d).ok()?;
                st.lock().ok()?.local_draft_update(d.row, &data).ok()
            });
            tracing::warn!("local draft {} uploaded but its row stays (saved: {kept:?})", d.row);
            if let Some(x) = self.local.list.iter_mut().find(|x| x.account == d.account && x.row == d.row) {
                x.dref = d.dref;
            }
            return;
        }
        self.drop_local_draft(&d.account.clone(), d.row, cx);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_half_typed_recipient_keeps_the_draft_here() {
        let mut d = super::Draft { to: vec!["ann@x.com".into()], ..Default::default() };
        assert!(!super::loses_recipients(&d));
        d.cc.push("bob at".into());
        assert!(super::loses_recipients(&d));
    }

    use super::*;

    fn local(subject: &str) -> LocalDraft {
        LocalDraft {
            account: "a".into(),
            row: 3,
            kind: ComposeKind::Reply("m1".into()),
            draft: Draft {
                subject: subject.into(),
                to: vec!["x@example.com".into(), "half typed".into()],
                body: "text".into(),
                ..Default::default()
            },
            dref: Some(DraftRef { id: "srv".into(), ..Default::default() }),
            updated: 0,
            tried: true,
        }
    }

    #[test]
    fn round_trip_keeps_everything() {
        let d = local("Plan");
        let st = decode(&encode(&d).unwrap()).unwrap();
        assert_eq!(st.kind, d.kind);
        assert_eq!(st.draft.subject, "Plan");
        // the half typed one stays here, only the upload drops it
        assert_eq!(st.draft.to.len(), 2);
        assert_eq!(st.dref.unwrap().id, "srv");
        assert!(st.tried);
    }

    #[test]
    fn bad_rows_are_errors() {
        assert!(decode(b"").is_err());
        assert!(decode(b"{\"v\":9}").is_err());
        let mut v: serde_json::Value = serde_json::from_slice(&encode(&local("x")).unwrap()).unwrap();
        v["v"] = 7.into();
        assert!(decode(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    #[test]
    fn the_mark_stays_the_same_over_saves() {
        let mut d = Draft::default();
        ensure_mark(&mut d, None);
        let first = d.outbox_id.clone().unwrap();
        assert!(mail::valid_mark(&first));
        let mut again = Draft::default();
        ensure_mark(&mut again, Some(&first));
        assert_eq!(again.outbox_id.as_deref(), Some(first.as_str()));
        let mut odd = Draft { outbox_id: Some("x'".into()), ..Default::default() };
        ensure_mark(&mut odd, Some("bad mark"));
        assert!(mail::valid_mark(odd.outbox_id.as_deref().unwrap()));
    }

    #[test]
    fn the_notice_counts() {
        assert_eq!(saved_notice(1), "1 local draft saved to Drafts");
        assert_eq!(saved_notice(2), "2 local drafts saved to Drafts");
    }

    #[test]
    fn a_draft_that_waits_on_the_original_stays_here() {
        let mut d = super::Draft { to: vec!["ann@x.com".into()], ..Default::default() };
        assert!(super::may_upload(&d));
        d.originals = Some(mail::OriginalFiles { message_id: "m1".into(), files_too: true });
        assert!(!super::may_upload(&d));
    }

    #[test]
    fn a_mail_with_encrypt_on_stays_here() {
        let mut d = super::Draft { to: vec!["ann@x.com".into()], ..Default::default() };
        d.pgp = Some(mail::PgpMode::Sign);
        assert!(super::may_upload(&d), "only signed, everybody may read it");
        d.pgp = Some(mail::PgpMode::Encrypt);
        assert!(!super::may_upload(&d));
        d.pgp = None;
        d.maybe_sent = Some("mark".into());
        assert!(!super::may_upload(&d), "Drafts can not hold the mark");
        d.maybe_sent = None;
        d.sealed_quote = true;
        assert!(!super::may_upload(&d), "Encrypt is off again, the quote is still of an encrypted mail");
        d.sealed_quote = false;
        d.leaving.push("old".into());
        assert!(!super::may_upload(&d), "the old one goes first");
        d.leaving.clear();
        d.pgp = None;
        d.smime = Some(mail::SmimeMode { sign: false, encrypt: true });
        assert!(!super::may_upload(&d));
    }

    #[test]
    fn a_server_draft_with_the_only_copy_of_something_stays() {
        let d = super::Draft::default();
        let mut r = DraftRef { id: "srv".into(), ..Default::default() };
        assert!(mail::can_leave_server(&d, &r));
        r.quoted_html = "<p>the original</p>".into();
        assert!(!mail::can_leave_server(&d, &r));
        // the quote is in the text here
        assert!(mail::can_leave_server(&super::Draft { own_quote: true, ..d }, &r));
    }

    #[test]
    fn encrypt_lets_go_of_the_server_draft_before_it_is_deleted() {
        let r = || Some(DraftRef { id: "srv".into(), opened_from: Some("m.x".into()), ..Default::default() });
        let mut d = super::Draft::default();
        let mut dref = r();
        assert!(!mail::let_go_of_server(&mut d, &mut dref), "no Encrypt, the draft stays its draft");
        d.pgp = Some(mail::PgpMode::Encrypt);
        assert!(mail::let_go_of_server(&mut d, &mut dref));
        assert_eq!(dref, None);
        assert_eq!(d.leaving, ["srv", "m.x"]);
        // off again: a save makes a new draft, the old ids are still known in the row
        d.pgp = None;
        assert!(!mail::let_go_of_server(&mut d, &mut dref));
        let back: super::Draft = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.leaving, ["srv", "m.x"]);
    }

    #[test]
    fn the_note_about_the_original_survives_the_local_row() {
        // outbox rows and local drafts both keep the draft as json
        let d = super::Draft {
            originals: Some(mail::OriginalFiles { message_id: "m1".into(), files_too: false }),
            ..Default::default()
        };
        let back: super::Draft = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.originals, d.originals);
    }
}
