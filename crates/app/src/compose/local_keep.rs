// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A save to Drafts that can not happen (no session, offline, the server said no):
//! the mail is kept in the encrypted cache of its account instead, and closing just
//! closes. A later save to the server, a send or Discard removes that copy again.

use gpui::{Context, Window};

use super::{ComposeView, fingerprint};

pub(crate) const LOCAL_STATUS: &str =
    "Saved on this computer (offline). It goes to Drafts when the account is online";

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
                if close {
                    self.close_view(window, cx);
                }
            }
            Err(e) => {
                tracing::warn!("draft not saved to Drafts ({why}) and not kept here: {e}");
                self.status = None;
                self.error = Some(format!("Not saved: {why}"));
                if close {
                    // the x wanted it closed, the failed save may not keep it open
                    self.ask_close_unsaved(format!("Not saved to Drafts: {why}"), window, cx);
                }
            }
        }
        cx.notify();
    }

    /// The text as it is on screen now goes in the local row (a new one the first time).
    pub(super) fn keep_local(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.demo {
            return Err("the demo saves nothing".into());
        }
        let shell = self.shell.upgrade().ok_or("the main window is gone")?;
        // draft() says it when the files of the original are still coming
        let draft = self.draft(cx);
        let print = fingerprint(&draft);
        let (account, row, kind, dref) =
            (self.account.clone(), self.local_row, self.kind.clone(), self.dref.clone());
        let me = cx.entity().downgrade();
        let row = shell
            .update(cx, |s, cx| s.keep_local_draft(&account, row, (kind, draft, dref), me, cx))
            .map_err(|e| format!("{e:#}"))?;
        self.local_row = Some(row);
        self.saved_print = Some(print);
        self.error = None;
        self.status = Some(LOCAL_STATUS.into());
        Ok(())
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
