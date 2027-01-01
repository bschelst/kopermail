// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Send one waiting mail and look what came of it.

use lang::tr;
use super::*;

/// Look in Sent Items for the mark of a mail before it goes again. Ok(Some(n)): it went
/// out, n leftover drafts removed. Ok(None): not there, send it. Err: not known.
async fn check_sent(
    h: &session::SessionHandle,
    mark: &str,
    scheduled: bool,
    dref: Option<&DraftRef>,
    encrypted: bool,
) -> anyhow::Result<Option<usize>> {
    let res = mail::find_sent(h, mark, scheduled).await;
    let (done, remove) = match after_check(&res, dref.map(|r| r.id.as_str())) {
        CheckStep::Wait => return Err(res.err().unwrap_or_else(|| anyhow::anyhow!("no answer"))),
        CheckStep::Done { remove } => (true, remove),
        CheckStep::Send { remove } => (false, remove),
    };
    let mut gone = 0;
    for id in &remove {
        match drop_draft(h, id, encrypted).await {
            Ok(()) => gone += 1,
            Err(e) => tracing::debug!("outbox: leftover draft not removed: {e:#}"),
        }
    }
    if !done && gone > 0 {
        tracing::info!("outbox: {gone} draft(s) of the broken try removed before the retry");
    }
    Ok(done.then_some(gone))
}

/// The server draft of a mail that went out. Of an encrypted one no readable copy may
/// stay behind in Deleted Items.
async fn drop_draft(h: &session::SessionHandle, id: &str, encrypted: bool) -> anyhow::Result<()> {
    if encrypted {
        mail::discard_for_good(h, id).await
    } else {
        mail::discard(h, id).await
    }
}

/// A mail that was never in the outbox yet. It gets its mark here, before the first
/// try, so the server draft has it when a send breaks half way.
pub(super) fn fresh(account: String, kind: ComposeKind, mut draft: Draft, dref: Option<DraftRef>) -> Queued {
    // taken back from the outbox after a try that may have worked: the same mark again,
    // and look for that one first
    let before = draft.maybe_sent.clone().filter(|m| mail::valid_mark(m));
    let check = before.is_some();
    if check {
        draft.outbox_id = before;
    }
    ensure_mark(&mut draft);
    Queued {
        account,
        kind,
        draft,
        dref,
        row: None,
        tries: 0,
        check,
        refused: None,
        merge: false,
    }
}

/// A PGP mail: the protected mime as it is, then the server draft (if any) goes.
pub(super) async fn send_pgp(
    h: &session::SessionHandle,
    kind: &ComposeKind,
    mime: Vec<u8>,
    dref: Option<DraftRef>,
    encrypted: bool,
) -> anyhow::Result<()> {
    // an answer gets In-Reply-To and References of the original, else it stands
    // alone in the conversation (the headers are outside the signed part, so ok)
    let mime = match kind {
        ComposeKind::Reply(id) | ComposeKind::ReplyAll(id) => {
            match mail::extras::thread_headers(h, id).await {
                Ok(Some(lines)) => [lines.into_bytes(), mime].concat(),
                Ok(None) => mime,
                Err(e) => {
                    tracing::debug!("no thread headers for the PGP answer: {e:#}");
                    mime
                }
            }
        }
        ComposeKind::New | ComposeKind::Forward(_) => mime,
    };
    mail::send_mime(h, &mime).await?;
    if let Some(r) = dref
        && let Err(e) = drop_draft(h, &r.id, encrypted).await
    {
        tracing::warn!("the draft of a PGP mail stays: {e:#}");
    }
    Ok(())
}

impl Shell {
    pub(super) fn send_now(&mut self, mut q: Queued, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        // before the offline check: a held mail needs no session yet
        if self.waits_here(&mut q) {
            self.hold(q, cx);
            return;
        }
        // offline (no session, or still signing in): in the outbox, not lost
        let Some(h) = self.ready_handle(&q.account) else {
            tracing::info!("outbox: account {} is offline, the mail waits", q.account);
            self.park(q, None, cx);
            return;
        };
        let scheduled = q.draft.send_at.is_some();
        // only counts and domains for the sent log, the subject when that is on
        let dev = &self.settings.developer;
        let sent_log = dev.sent_log.then(|| {
            let d = &q.draft;
            let who: Vec<String> = d.to.iter().chain(&d.cc).chain(&d.bcc).cloned().collect();
            let subject = dev.sent_log_subjects.then(|| d.subject.clone());
            (who, d.attachments.len() + d.links.len(), subject)
        });
        let mime = self.protected_mime(&q.account, &q.draft, q.dref.as_ref());
        let mime = match mime {
            Some(Err(e)) => {
                self.refused(q, e, cx);
                return;
            }
            Some(Ok(m)) => Some(m),
            None => None,
        };
        // in the outbox before it goes. Kept only in memory, a restart or a send that
        // never ended (a frozen page on the phone gateway) lost the mail for ever.
        // Saved with the check on: after a restart it looks in Sent Items first, this
        // try may have gone out already
        let check_now = std::mem::replace(&mut q.check, true);
        let saved = self.save_row(&mut q);
        q.check = check_now;
        if let Err(e) = saved {
            tracing::warn!("outbox: mail not saved before the send, a restart now loses it: {e:#}");
            // its row says it did not go yet, after a restart it would go a second time
            if q.merge {
                self.park(q, Some(tr!("The Local outbox can not be saved, the mail merge waits").into()), cx);
                return;
            }
        }
        if let Some(r) = q.row {
            self.sending_rows.insert((q.account.clone(), r));
        }
        let Queued {
            account,
            kind,
            mut draft,
            dref,
            row,
            tries,
            check,
            refused: _,
            merge,
        } = q;
        // after a unclear failure: first look if it went out anyway
        let mark = check.then(|| draft.outbox_id.clone()).flatten();
        // Send was pressed before the files of the original were in: get them here
        let store = draft.originals.as_ref().and_then(|_| self.store_for(&account));
        // files of the original that never go along (too big, a item): told after the send
        let left = Arc::new(Mutex::new(Vec::<String>::new()));
        let left_here = left.clone();
        // the copy in Sent is made by the app there, after the send. Not in Sent says
        // nothing then: it can be out already
        let sent_can_tell = !self.is_local_account(&account);
        let encrypted = draft.encrypts();
        let task = self.rt.spawn(async move {
            let step = match mark {
                Some(m) => match check_sent(&h, &m, scheduled, dref.as_ref(), encrypted).await {
                    Ok(Some(gone)) => Some(Step::WentBefore(gone)),
                    Ok(None) if sent_can_tell => None,
                    Ok(None) => Some(Step::NotKnown),
                    Err(e) => Some(Step::CheckFailed(e)),
                },
                None => None,
            };
            let step = match step {
                Some(s) => s,
                None => Step::Sent(match mime {
                    Some(m) => send_pgp(&h, &kind, m, dref.clone(), encrypted).await,
                    None => match with_originals(store.as_deref(), &h, &draft, &left).await {
                        // the draft in the outbox stays without them, a retry gets them again
                        Ok(d) => mail::send(&h, &kind, &d, dref.clone()).await,
                        Err(e) => Err(e),
                    },
                }),
            };
            if matches!(step, Step::Sent(Ok(())) | Step::WentBefore(_)) {
                // readable drafts of before Encrypt went on, the row that knows them goes now
                draft.leaving = mail::discard_all(&h, std::mem::take(&mut draft.leaving)).await;
            }
            (step, kind, draft, dref)
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(r) = row {
                    shell.sending_rows.remove(&(account.clone(), r));
                }
                match outcome {
                    // it was changed after that try, so this is not the mail that went:
                    // never drop it, the user says if it has to go too
                    Ok((Step::WentBefore(_), kind, mut draft, dref)) if draft.maybe_sent.is_some() => {
                        // files that were only on the server draft went with it
                        let whole = dref.is_none_or(|r| mail::can_leave_server(&draft, &r));
                        let why = if whole { WENT_BEFORE } else { WENT_BEFORE_FILES };
                        draft.maybe_sent = None;
                        draft.outbox_id = None;
                        // the server draft of the first try is gone, a new one is made
                        let q = Queued { row, merge, ..fresh(account, kind, draft, None) };
                        shell.refused(q, why.to_owned(), cx);
                    }
                    Ok((Step::NotKnown, kind, mut draft, dref)) => {
                        draft.maybe_sent = None;
                        draft.outbox_id = None;
                        let q = Queued { row, tries, merge, ..fresh(account, kind, draft, dref) };
                        shell.refused(q, imapmail::MAYBE_SENT.to_owned(), cx);
                    }
                    Ok((Step::WentBefore(gone), kind, draft, _)) => {
                        shell.add_reply_reminder(&account, &kind, &draft);
                        // before the row goes, that is the last one that knows them
                        let late = shell.keep_after_send(&account, &draft.leaving, cx);
                        tracing::info!(
                            "outbox: a mail of {account} was in Sent Items already, not sent again ({gone} leftover draft(s) removed)"
                        );
                        shell.forget_row(&account, row);
                        if merge {
                            shell.merge_sent(&account, row, &late, cx);
                        } else {
                            shell.notice = Some(tr!("Sent (it went out before the retry){late}", late = late));
                        }
                    }
                    Ok((Step::CheckFailed(e), kind, draft, dref)) => {
                        let q = Queued {
                            account,
                            kind,
                            draft,
                            dref,
                            row,
                            tries,
                            check: true,
                            refused: None,
                            merge,
                        };
                        shell.check_failed(q, e, cx);
                    }
                    Ok((Step::Sent(Ok(())), kind, draft, _)) => {
                        let late = shell.keep_after_send(&account, &draft.leaving, cx);
                        shell.forget_row(&account, row);
                        shell.add_reply_reminder(&account, &kind, &draft);
                        if let Some((who, files, subject)) = &sent_log {
                            let line = crate::devlog::sent_line(
                                chrono::Utc::now().timestamp(),
                                who,
                                *files,
                                subject.as_deref(),
                                if scheduled { "scheduled" } else { "sent" },
                            );
                            crate::devlog::append_sent(&shell.log_dir(), &line);
                        }
                        if merge {
                            shell.merge_sent(&account, row, &late, cx);
                            cx.notify();
                            return;
                        }
                        let left = left_here.lock().map(|l| l.clone()).unwrap_or_default();
                        let said: String = match (scheduled, left.is_empty()) {
                            (true, true) => tr!("Scheduled, the server sends it at the chosen time").into(),
                            (false, true) => tr!("Sent").into(),
                            (_, false) => tr!(
                                "{scheduled} without these files of the original (too big or not a file): {left}", scheduled = if scheduled { tr!("Scheduled") } else { tr!("Sent") }, left = left.join(", ")),
                        };
                        shell.notice = Some(format!("{said}{late}"));
                        // people look in Sent Items next, it must be there already
                        if !scheduled {
                            shell.refresh_sent_items(&account, cx);
                        }
                    }
                    Ok((Step::Sent(Err(e)), kind, draft, dref)) => {
                        let q = Queued {
                            account,
                            kind,
                            draft,
                            dref,
                            row,
                            tries,
                            check,
                            refused: None,
                            merge,
                        };
                        shell.send_failed(q, e, cx);
                    }
                    // the mail is gone from memory, a saved row comes back at the next start
                    Err(e) => {
                        tracing::error!("sending crashed: {e}");
                        shell.notice = Some(
                            tr!("Sending stopped on an error in the app, the mail comes back in the Outbox at the next start").into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The look in Sent Items broke. Offline: keep waiting, never send blind. A account
    /// that can not answer it at all (a refused list, or it keeps failing while the
    /// session is there) goes without the check, like before, with a warning.
    fn check_failed(&mut self, mut q: Queued, e: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(why) = self.merge_stopped_why(&q) {
            q.check = true;
            self.refused(q, why, cx);
            return;
        }
        let blind = match check_failure(&e, q.tries) {
            CheckFailure::Wait => {
                tracing::info!("outbox: Sent Items not checked, the mail keeps waiting: {e:#}");
                false
            }
            CheckFailure::CountAndWait => {
                q.tries += 1;
                tracing::info!(
                    "outbox: Sent Items not checked (try {}), the mail keeps waiting: {e:#}",
                    q.tries
                );
                false
            }
            // one of a mail merge neither, nobody looks at each of those
            CheckFailure::GoBlind if q.merge || self.is_local_account(&q.account) => {
                self.refused(q, imapmail::MAYBE_SENT.to_owned(), cx);
                return;
            }
            CheckFailure::GoBlind => true,
        };
        if blind {
            tracing::warn!(
                "outbox: Sent Items of {} can not be checked ({e:#}), the mail goes without the check and may go twice",
                q.account
            );
            q.check = false;
        }
        self.park(q, Some(tr!("Not sent yet").into()), cx);
    }

    fn send_failed(&mut self, mut q: Queued, e: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(why) = self.merge_stopped_why(&q) {
            tracing::warn!("mail merge: the mail on its way at Stop broke: {e:#}");
            q.check = true;
            self.refused(q, why, cx);
            return;
        }
        let failure = match classify(&e) {
            Failure::Transient if q.tries + 1 >= MAX_TRIES => {
                tracing::warn!("outbox: {MAX_TRIES} tries for one mail, it stops here");
                // the last try can be the one that went out, Retry has to know
                q.check = q.check || ambiguous(&e);
                Failure::Rejected
            }
            f => f,
        };
        match failure {
            Failure::NotSent => {
                tracing::info!("outbox: not sent, the session was not there: {e:#}");
                self.park(q, Some(tr!("Not sent yet").into()), cx);
            }
            Failure::Transient => {
                q.tries += 1;
                tracing::warn!("outbox: send broke (try {}): {e:#}", q.tries);
                // a check that was due stays due, this try may have gone out too
                q.check = q.check || ambiguous(&e);
                if ambiguous(&e) {
                    tracing::warn!(
                        "outbox: the server may have taken it anyway, Sent Items is checked before the retry"
                    );
                }
                self.park(q, Some(tr!("Sending failed ({why})", why = said(&format!("{e:#}")))), cx);
            }
            Failure::Rejected if unconfirmed(&e) => {
                q.check = true;
                self.refused(q, imapmail::MAYBE_SENT.to_owned(), cx);
            }
            Failure::Rejected => self.refused(q, format!("{e:#}"), cx),
        }
    }

    /// The server (or the PGP check) said no. Of the open account: the row goes, the
    /// mail opens again to fix. Of a background account it stays marked refused and the
    /// bell tells it, no window pops up for a account the user is not looking at.
    pub(super) fn refused(&mut self, mut q: Queued, why: String, cx: &mut Context<Self>) {
        tracing::warn!("outbox: mail of {} refused: {why}", q.account);
        if self.sender_removed(&q, cx) {
            return;
        }
        // also of the open account it stays in the Outbox: no compose pops up by itself,
        // the notice has Open again and Retry
        q.refused = Some(why.clone());
        // opened to change it, the next send has to know about this try
        q.keep_mark();
        q.check = false;
        if let Err(e) = self.save_row(&mut q) {
            tracing::warn!("outbox: refused mail kept in memory only: {e:#}");
        }
        let card = !q.merge || self.merge_refused();
        let account = q.account.clone();
        self.outbox.push(q);
        if card {
            self.bell_refused(&account, &why, cx);
        }
        let from = self.notice_address(&account);
        self.notice = Some(tr!("{what} (from {from})", what = refused_title(&why), from = from));
        cx.notify();
    }

    /// A refused mail of a background account into the bell (and a card in the window).
    pub(super) fn bell_refused(&mut self, account: &str, why: &str, cx: &mut Context<Self>) {
        let from = self.notice_address(account);
        let item = crate::bell::BellItem {
            when: chrono::Utc::now().timestamp(),
            title: refused_title(why),
            text: refused_text(&from, why),
            target: crate::bell::BellTarget::Outbox(account.to_owned()),
            mention: false,
            from_address: None,
        };
        self.bell.push(item.clone());
        self.toast(item, None, None, cx);
    }

    /// The refused mails of `account` open again in a compose each, their rows go. Those of a
    /// mail merge show in the list of the Local outbox.
    pub(crate) fn open_refused_for(&mut self, account: &str, cx: &mut Context<Self>) {
        let (mine, rest) = take_refused(std::mem::take(&mut self.outbox), account);
        self.outbox = rest;
        if self.outbox.iter().any(|q| q.account == account && q.merge && q.refused.is_some()) {
            self.outbox_panel = true;
            self.local.panel = false;
            cx.notify();
        }
        let mut last = None;
        for q in mine {
            last = q.refused.clone();
            let q = q.taken_back();
            self.reopen_from_outbox(q.account, q.row, (q.kind, q.draft, q.dref), cx);
        }
        if let Some(why) = last {
            self.notice = Some(tr!("Not sent: {why}. The mail is open again to fix it", why = said(&why)));
            cx.notify();
        }
    }

    /// Mails that wait for the user (refused), for the status bar.
    pub(crate) fn outbox_refused(&self) -> usize {
        self.outbox.iter().filter(|q| q.refused.is_some()).count()
    }
}
