// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A save to Drafts that can not happen (no session, offline, the server said no):
//! the mail is kept in the encrypted cache of its account instead, and closing just
//! closes. A later save to the server, a send or Discard removes that copy again.

use lang::{tk, tr};
use gpui::{Context, Window};

use super::{ComposeView, fingerprint};

pub(crate) const LOCAL_STATUS: &str =
    tk!("Saved on this computer (offline). It goes to Drafts when the account is online");

/// Encrypt is on: the server may not have the text
pub(crate) const SEALED_STATUS: &str = tk!("Encrypt is on: this draft is only on this computer");
/// the same, but a file or the quoted mail is only in the draft on the server
const SEALED_LEFT: &str = tk!("Encrypt is on: what you type now stays on this computer. The older draft on the \
     server stays till you send, it has files or a quoted mail that are only there");

/// the server did not delete it
const SEALED_FAILED: &str = tk!("The older readable draft is still on the mail server, deleting it is tried again");
/// see `mail::Draft::maybe_sent`: a draft on the server can not hold that mark
const MAYBE_STATUS: &str = tk!("Saved on this computer. An earlier try to send it may have gone out, so it is not put in Drafts");

/// Not to Drafts on the server: Encrypt is on (it could read the text), or the mail may
/// have gone out already and only the copy here knows that.
pub(crate) fn stays_here(d: &mail::Draft) -> bool {
    d.encrypts() || d.sealed_quote || d.maybe_sent.is_some()
}

type Parts = (mail::ComposeKind, mail::Draft, Option<mail::DraftRef>);

impl ComposeView {
    /// its row in the local drafts, the shell does not upload a draft that is open
    pub(crate) fn local_row(&self) -> Option<i64> {
        self.local_row
    }

    /// Opened from the local drafts: the shell learns this compose has the row.
    pub(super) fn register_local_row(&self, cx: &mut Context<Self>) {
        let Some(row) = self.local_row else {
            return;
        };
        let (shell, me, account) = (self.shell.clone(), cx.weak_entity(), self.account.clone());
        // later, the shell may be in a update of its own while this one is made
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, _| s.local_draft_opened(&account, row, me));
        });
    }

    /// The server did not take it: keep it here, else say it and ask on close.
    pub(super) fn save_failed(&mut self, why: String, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.keep_local(cx) {
            Ok(()) => {
                tracing::info!("draft kept on this computer, not saved to Drafts: {why}");
                if close && !self.merge_keeps_open(cx) {
                    self.close_view(window, cx);
                }
            }
            Err(e) => {
                tracing::warn!("draft not saved to Drafts ({why}) and not kept here: {e}");
                self.status = None;
                self.error = Some(tr!("Not saved: {why}", why = why));
                if close {
                    // the x wanted it closed, the failed save may not keep it open
                    self.ask_close_unsaved(tr!("Not saved to Drafts: {why}", why = why), window, cx);
                }
            }
        }
        cx.notify();
    }

    /// The text as it is on screen now goes in the local row (a new one the first time).
    pub(super) fn keep_local(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.demo {
            return Err(tr!("the demo saves nothing").into());
        }
        let shell = self.shell.upgrade().ok_or(tr!("the main window is gone"))?;
        // draft() says it when the files of the original are still coming
        let draft = self.draft(cx);
        let print = fingerprint(&draft);
        let status = if draft.encrypts() {
            lang::text(SEALED_STATUS)
        } else if draft.maybe_sent.is_some() {
            lang::text(MAYBE_STATUS)
        } else {
            lang::text(LOCAL_STATUS)
        };
        let (account, row, kind, dref) =
            (self.account.clone(), self.local_row, self.kind.clone(), self.dref.clone());
        let me = cx.entity().downgrade();
        let row = shell
            .update(cx, |s, cx| s.keep_local_draft(&account, row, (kind, draft, dref), me, cx))
            .map_err(|e| format!("{e:#}"))?;
        self.local_row = Some(row);
        self.saved_print = Some(print);
        self.error = None;
        self.status = Some(status.into());
        Ok(())
    }

    /// Encrypt went on (or a save that was on its way came back with it on): the text is
    /// kept here at once and the readable draft on the server goes.
    pub(super) fn encrypt_changed(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        if self.demo || self.busy || self.sending || !draft.encrypts() || self.nothing_written(&draft, cx) {
            return;
        }
        if let Err(e) = self.keep_here(cx) {
            self.error = Some(tr!("Not saved on this computer: {e}", e = e));
        }
        cx.notify();
    }

    /// A save of a mail that may not go to Drafts: only here. The server draft is let go in
    /// the row first and deleted after that. The other way around, Encrypt off again (or a
    /// close) in between wrote the mail in the draft that was just going away.
    pub(super) fn keep_here(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let before = (self.dref.clone(), self.leaving.clone());
        let mut draft = self.draft(cx);
        if mail::let_go_of_server(&mut draft, &mut self.dref) {
            self.leaving = draft.leaving;
        }
        if let Err(e) = self.keep_local(cx) {
            (self.dref, self.leaving) = before;
            return Err(e);
        }
        if self.dref.is_some() && self.draft(cx).encrypts() {
            self.status = Some(lang::text(SEALED_LEFT).into());
        }
        self.retract(cx);
        Ok(())
    }

    /// Take the readable drafts off the server. No session or it fails: the autosave tries
    /// again, after a close the shell does (they are in the row).
    pub(super) fn retract(&mut self, cx: &mut Context<Self>) {
        if self.retracting || self.leaving.is_empty() || self.demo {
            return;
        }
        self.refresh_handle(cx);
        let Some(h) = self.handle.clone() else {
            return;
        };
        self.retracting = true;
        let ids = self.leaving.clone();
        let asked = ids.clone();
        let task = self.rt.spawn(async move { mail::discard_all(&h, ids).await });
        cx.spawn(async move |this, cx| {
            // a crash says nothing about what is gone, all of them again then
            let left = task.await.unwrap_or_else(|_| asked.clone());
            let _ = this.update(cx, |v, cx| {
                v.retracting = false;
                v.leaving.retain(|id| !asked.contains(id) || left.contains(id));
                // the row forgets them too
                if left.len() < asked.len()
                    && v.local_row.is_some()
                    && !v.sending
                    && let Err(e) = v.keep_local(cx)
                {
                    tracing::warn!("local draft not updated: {e}");
                }
                if !left.is_empty() {
                    v.status = Some(lang::text(SEALED_FAILED).into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What is typed and not saved yet, with its account and local row. None when there
    /// is nothing to keep. A mail that is being sent is kept too: the send stops with the app.
    pub(crate) fn unsaved_parts(&mut self, cx: &mut Context<Self>) -> Option<(String, Option<i64>, Parts)> {
        // thrown away while a save still runs: gone is gone
        if self.demo || self.discard_after_save {
            return None;
        }
        let draft = self.draft(cx);
        if self.nothing_written(&draft, cx) || self.saved_print == Some(fingerprint(&draft)) {
            return None;
        }
        Some((self.account.clone(), self.local_row, (self.kind.clone(), draft, self.dref.clone())))
    }

    pub(crate) fn kept_on_quit(&mut self, row: i64, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        self.local_row = Some(row);
        self.saved_print = Some(fingerprint(&draft));
    }

    /// Saved to the server, sent or discarded: the copy here goes.
    pub(super) fn drop_local_row(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.local_row.take() else {
            return;
        };
        let (account, shell) = (self.account.clone(), self.shell.clone());
        // later: Discard comes from the dialog of the main window, so inside a update
        // of the shell, a update in there again panicked
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.drop_local_draft(&account, row, cx));
        });
    }
}
