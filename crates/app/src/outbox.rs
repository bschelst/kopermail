// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Undo send: a sent mail waits a few seconds in the app before it really goes out.
//! Undo opens it again in a compose window, nothing reached the server's outbox then.
//!
//! The offline outbox: a mail whose account has no working session (or the send broke
//! on the way) waits here, per account. Every waiting mail is also a row in the
//! encrypted cache of its account, so a restart keeps it. The row goes only after a
//! send that worked, or when the server refused the mail for good.

mod failure;
pub(crate) mod merge;
mod rows;
mod sending;

pub(crate) use failure::{CheckFailure, CheckStep, Failure, after_check, check_failure, classify, maybe_out, refused_text, refused_title, said};
use lang::tr;
use failure::{WENT_BEFORE, WENT_BEFORE_FILES, ambiguous, unconfirmed};
use rows::ensure_mark;
use sending::{fresh, send_pgp};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Context, Task};
use mail::{ComposeKind, Draft, DraftRef};
use outlook_core::SessionState;
use serde::{Deserialize, Serialize};

use crate::state::Shell;

/// on quit: this long for the old readable drafts, what is left goes at the next start
const QUIT_ERASE: Duration = Duration::from_secs(10);
/// how often waiting mails are tried again while there are any
const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);
/// transport failures one mail gets before it counts as refused (kept in its row, a
/// restart goes on counting)
const MAX_TRIES: u32 = 20;

/// A mail that waits for its account to be online.
pub struct Queued {
    pub account: String,
    pub kind: ComposeKind,
    pub draft: Draft,
    pub dref: Option<DraftRef>,
    /// its row in the cache of the account, None when saving it there failed
    pub row: Option<i64>,
    /// sends that broke on the way (timeouts, 5xx), not counted when nothing went out
    pub tries: u32,
    /// the last send broke in a way the server may have sent it anyway: look in Sent
    /// Items for its mark first, before it goes again
    pub check: bool,
    /// the server said no while its account was not the open one: it waits here until
    /// the user opens it (the bell or a switch to the account), with the reason
    pub refused: Option<String>,
    /// one mail of a mail merge, it goes on the clock of outbox/merge.rs
    pub merge: bool,
}

impl Queued {
    /// Back to a compose. A try that may have gone out stays on the mail, else a change
    /// and a new Send made a second copy without a word.
    pub(crate) fn taken_back(mut self) -> Self {
        self.keep_mark();
        self
    }

    /// The mark of a try that may have gone out. One of an earlier try stays when this one
    /// has none.
    pub(crate) fn keep_mark(&mut self) {
        if self.check && self.draft.outbox_id.is_some() {
            self.draft.maybe_sent = self.draft.outbox_id.clone();
        }
    }
}

pub struct PendingSend {
    /// with its outbox row when that save worked
    pub q: Queued,
    pub due: Instant,
    pub subject: String,
    _timer: Task<()>,
}

impl PendingSend {
    pub fn seconds_left(&self) -> u64 {
        self.due.saturating_duration_since(Instant::now()).as_secs() + 1
    }
}

/// The row in the cache. v:1 had only the mail, v:2 also the tries, the check after an
/// unclear failure and the refused reason (the mark is in the draft itself).
const ROW_VERSION: u8 = 2;

/// What the send task gives back.
enum Step {
    Sent(anyhow::Result<()>),
    /// found in Sent Items, this many leftover drafts removed
    WentBefore(usize),
    CheckFailed(anyhow::Error),
    /// an imap or pop account: not in Sent, but that says nothing there
    NotKnown,
}

/// The text of the remove question of an account, with its waiting mails.
/// Local drafts are only on this computer, they go with it.
pub(crate) fn remove_account_text(waiting: usize, local_drafts: usize) -> String {
    let mut text =
        tr!("Its cache and sign-in on this computer go too. The mailbox itself stays as it is.").to_owned();
    if waiting > 0 {
        text.push_str(&tr!(" {n} mail(s) in its Local outbox are not sent and go too.", n = waiting));
    }
    if local_drafts > 0 {
        text.push_str(&tr!(
            " {n} local draft(s) that never reached the server are deleted too.",
            n = local_drafts
        ));
    }
    text
}

/// The queued mails of `account` (they go now) and the rest (they keep waiting, in
/// their order). A refused one stays, it waits for the user and not for the server,
/// and so does one that `later` says is not due yet.
fn take_for(
    list: Vec<Queued>,
    account: &str,
    later: impl Fn(&Queued) -> bool,
) -> (Vec<Queued>, Vec<Queued>) {
    list.into_iter()
        .partition(|q| q.account == account && q.refused.is_none() && !later(q))
}

/// The refused mails of `account` and the rest. Those of a mail merge stay: a list with
/// thirty wrong addresses would open thirty tabs.
fn take_refused(list: Vec<Queued>, account: &str) -> (Vec<Queued>, Vec<Queued>) {
    list.into_iter()
        .partition(|q| q.account == account && q.refused.is_some() && !q.merge)
}

/// A mail for later that Kopermail keeps itself: only on a `local` account (imap, pop3,
/// gmail), and only till its time. Exchange keeps its own, those go to the server at once.
fn held(send_at: Option<i64>, local: bool, now: i64) -> bool {
    local && send_at.is_some_and(|at| at > now)
}

/// How long the outbox timer sleeps: the retry pace, or till the first held mail is
/// due. At least a second, a time that just passed never makes it spin.
fn wake_after(due: impl Iterator<Item = i64>, now: i64) -> Duration {
    due.map(|at| Duration::from_secs(u64::try_from(at - now).unwrap_or(1).max(1)))
        .fold(RETRY_EVERY, Duration::min)
}

/// Every account with a mail that waits for the server, once, in the order of the list.
fn waiting_accounts(list: &[Queued]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for q in list.iter().filter(|q| q.refused.is_none()) {
        if !out.contains(&q.account) {
            out.push(q.account.clone());
        }
    }
    out
}

/// A session that may take a request: Ready, or Failed (an imap account that failed
/// its first login makes the connection again at the next request). Starting and
/// sign-in do not answer, a send there only waits for its timeout.
fn takes_requests(state: &SessionState) -> bool {
    matches!(state, SessionState::Ready { .. } | SessionState::Failed(_))
}

/// the draft with the files of its original added, when Send went before they were in.
/// A mail without that note goes as it is, no copy made
async fn with_originals<'a>(
    store: Option<&Mutex<store::Store>>,
    h: &session::SessionHandle,
    draft: &'a Draft,
    left: &Mutex<Vec<String>>,
) -> anyhow::Result<std::borrow::Cow<'a, Draft>> {
    if draft.originals.is_none() {
        return Ok(std::borrow::Cow::Borrowed(draft));
    }
    let Some(store) = store else {
        anyhow::bail!("the files of the original are not in yet: no cache for this account");
    };
    let (full, out) = crate::compose::orig_files::add_originals(store, h, draft.clone()).await?;
    if let Ok(mut l) = left.lock() {
        *l = out;
    }
    Ok(std::borrow::Cow::Owned(full))
}

impl Shell {
    /// `account` is the one the mail was written from (the compose knows it).
    pub fn queue_send(
        &mut self,
        account: String,
        kind: ComposeKind,
        draft: Draft,
        dref: Option<DraftRef>,
        cx: &mut Context<Self>,
    ) {
        if self.demo {
            self.notice = Some(tr!("Demo mode: nothing was sent").into());
            return;
        }
        // a PGP mail that can not be protected (no key, a recipient without a key) goes
        // back to the writer, never out unprotected
        // imap, pop3 and gmail: a mail for later goes from here at its time, then without
        // a send time, so signing or encrypting it then works too. Check it like that.
        let now_draft;
        let check = if self.is_local_account(&account) && draft.send_at.is_some() {
            now_draft = Draft { send_at: None, ..draft.clone() };
            &now_draft
        } else {
            &draft
        };
        if let Some(Err(e)) = self.protected_mime(&account, check, dref.as_ref()) {
            self.notice = Some(e);
            self.open_compose_from(account, kind, Some((draft, dref)), cx);
            return;
        }
        // only one waits at a time, an older one goes out now
        self.flush_send(cx);
        let secs = u64::from(self.settings.mail.undo_send_secs);
        if secs == 0 {
            self.send_now(fresh(account, kind, draft, dref), cx);
            return;
        }
        let delay = Duration::from_secs(secs);
        let timer = cx.spawn(async move |this, cx| {
            // tick each second so the countdown in the status bar moves
            let end = Instant::now() + delay;
            while Instant::now() < end {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |shell, cx| {
                shell.flush_send(cx);
                cx.notify();
            });
        });
        let subject = if draft.subject.trim().is_empty() {
            tr!("your mail").to_owned()
        } else {
            format!("\"{}\"", draft.subject.chars().take(60).collect::<String>())
        };
        // on disk already in the undo seconds: a crash, kill or logout then does not
        // lose it, the next start sends it like any outbox mail
        let mut q = fresh(account, kind, draft, dref);
        if let Err(e) = self.persist(&mut q) {
            tracing::warn!("outbox: waiting mail not saved, a crash in the undo time loses it: {e:#}");
        }
        self.pending_send = Some(PendingSend {
            q,
            due: Instant::now() + delay,
            subject,
            _timer: timer,
        });
        cx.notify();
    }

    /// On quit a waiting mail goes out right away, the app waits for it (30 s at most).
    /// The quit hook of gpui only waits 200 ms, so this blocks on purpose. When it can
    /// not go (no session, a failure) it is saved in the outbox for the next start.
    pub(crate) fn send_pending_blocking(&mut self) {
        self.save_unsaved_outbox();
        let Some(p) = self.pending_send.take() else {
            return;
        };
        let mut q = p.q;
        if self.waits_here(&mut q) {
            // a mail for later of imap, pop3 or gmail: saved, the next start sends it
            self.keep_on_quit(&mut q);
            return;
        }
        // the files of the original still to get: no time for that on quit, a send
        // now would go without them. The next start fetches and sends it
        if q.draft.originals.is_some() {
            tracing::info!("outbox: the waiting mail still needs the files of the original, kept for the next start");
            self.keep_on_quit(&mut q);
            return;
        }
        // an earlier try may have gone out: that is looked up first, not blind on quit
        if q.check {
            tracing::info!("outbox: the waiting mail may have gone out before, the next start looks first");
            self.keep_on_quit(&mut q);
            return;
        }
        let Some(h) = self.ready_handle(&q.account) else {
            tracing::info!("outbox: no session on quit, the waiting mail is kept");
            self.keep_on_quit(&mut q);
            return;
        };
        // like send_now: saved with the check on before it goes, a kill during this
        // blocking send then looks in Sent Items first at the next start
        let check_now = std::mem::replace(&mut q.check, true);
        if let Err(e) = self.save_row(&mut q) {
            tracing::warn!("outbox: waiting mail not saved before the send on quit: {e:#}");
        }
        q.check = check_now;
        let rt = self.rt.clone();
        let mime = self.protected_mime(&q.account, &q.draft, q.dref.as_ref());
        let (kind, draft, dref) = (q.kind.clone(), q.draft.clone(), q.dref.clone());
        let after = h.clone();
        let outcome = rt.block_on(async move {
            tokio::time::timeout(Duration::from_secs(30), async move {
                match mime {
                    Some(Ok(m)) => send_pgp(&h, &kind, m, dref, draft.encrypts()).await,
                    Some(Err(e)) => Err(anyhow::anyhow!(e)),
                    None => mail::send(&h, &kind, &draft, dref).await,
                }
            })
            .await
        });
        match outcome {
            Ok(Ok(())) => {
                tracing::info!("waiting mail sent on quit");
                // apart from the send, a slow delete may not make it look like it did not go
                let old = q.draft.leaving.clone();
                if !old.is_empty() {
                    let ids = old.clone();
                    let left = rt
                        .block_on(async move { tokio::time::timeout(QUIT_ERASE, mail::discard_all(&after, ids)).await })
                        .unwrap_or(old);
                    // the next start tries these again
                    self.keep_to_erase(&q.account, &left);
                }
                // gone out: its row away, else the next start sends it again
                self.forget_row(&q.account, q.row);
                self.add_reply_reminder(&q.account, &q.kind, &q.draft);
            }
            Ok(Err(e)) => {
                tracing::warn!("waiting mail not sent on quit, kept in the outbox: {e:#}");
                if unconfirmed(&e) {
                    // no automatic second one, the user decides at the next start
                    q.check = true;
                    q.keep_mark();
                    q.check = false;
                    q.refused = Some(imapmail::MAYBE_SENT.to_owned());
                }
                if ambiguous(&e) {
                    tracing::warn!(
                        "outbox: it may have gone out anyway, a retry can send it twice"
                    );
                    // the next start looks in Sent Items first
                    q.check = true;
                }
                self.keep_on_quit(&mut q);
            }
            Err(_) => {
                tracing::warn!(
                    "waiting mail not sent on quit (timeout), kept in the outbox; it may have gone out anyway, the next start looks in Sent Items first"
                );
                q.check = true;
                self.keep_on_quit(&mut q);
            }
        }
    }

    /// the session state of the open account or a background one
    pub(crate) fn session_of(&self, id: &str) -> Option<&SessionState> {
        if id == self.active_id {
            return Some(&self.session);
        }
        self.others.iter().find(|o| o.id == id).map(|o| &o.session)
    }

    /// The session of the account when it can take a send now.
    pub(crate) fn ready_handle(&self, id: &str) -> Option<session::SessionHandle> {
        self.session_of(id)
            .filter(|s| takes_requests(s))
            .and_then(|_| self.handle_for(id))
    }

    /// Mails of `account` that wait, in memory or only in its cache (a row a later
    /// version reads): the bigger one, for the remove question.
    pub(crate) fn outbox_waiting(&self, account: &str) -> usize {
        let undo = self.pending_send.as_ref().is_some_and(|p| p.q.account == account);
        let in_memory = self.outbox.iter().filter(|q| q.account == account).count() + usize::from(undo);
        let in_cache = self
            .store_for(account)
            .and_then(|s| s.lock().ok().and_then(|s| s.outbox_count(account).ok()))
            .unwrap_or(0);
        in_memory.max(in_cache)
    }

    /// The account can send again (Ready, or the retry timer): what waited for it goes.
    pub(crate) fn flush_outbox_for(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.outbox.is_empty() || self.ready_handle(account).is_none() {
            return;
        }
        // a mail for later of a imap, pop3 or gmail account waits here till its time
        let clock = chrono::Utc::now().timestamp();
        let list = std::mem::take(&mut self.outbox);
        let (now, rest) = take_for(list, account, |q| q.merge || self.held_here(&q.account, &q.draft, clock));
        self.outbox = rest;
        if now.is_empty() {
            return;
        }
        tracing::info!("outbox: {} mail(s) of {account} go out now", now.len());
        for q in now {
            self.send_now(q, cx);
        }
        cx.notify();
    }

    /// Imap, pop3 and gmail have no server that keeps a mail till its send time, so
    /// Kopermail keeps it in the Local outbox and sends it itself (only while it runs).
    fn held_here(&self, account: &str, draft: &Draft, now: i64) -> bool {
        held(draft.send_at, self.is_local_account(account), now)
    }

    /// The time of a held mail came (or it is not held): from now a normal send, else
    /// the server would get a send time it does not know. true = it waits still.
    fn waits_here(&self, q: &mut Queued) -> bool {
        if !self.is_local_account(&q.account) || q.draft.send_at.is_none() {
            return false;
        }
        if self.held_here(&q.account, &q.draft, chrono::Utc::now().timestamp()) {
            return true;
        }
        q.draft.send_at = None;
        false
    }

    /// A mail for later of a imap, pop3 or gmail account: in the Local outbox till its
    /// time. The notice says the app must be open then, there is no server that does it.
    fn hold(&mut self, mut q: Queued, cx: &mut Context<Self>) {
        let at = q.draft.send_at.unwrap_or_default();
        let saved = self.save_row(&mut q);
        if let Err(e) = &saved {
            tracing::warn!("outbox: mail for later of {} kept in memory only: {e:#}", q.account);
        }
        self.outbox.push(q);
        // the timer can sleep longer than this mail waits, start it over
        self.outbox_timer = None;
        self.ensure_outbox_timer(cx);
        let when = crate::mailbox_ui::format_local(at);
        self.notice = Some(match saved {
            Ok(()) => tr!(
                "Scheduled for {when}. It waits in the Local outbox, Kopermail sends it then when it is open", when = when),
            Err(_) => tr!(
                "Scheduled for {when}, but it could not be saved and is lost when the app closes", when = when),
        });
        cx.notify();
    }

    /// The retry pace, or sooner when a held mail is due before that.
    fn next_wake(&self) -> Duration {
        let now = chrono::Utc::now().timestamp();
        let held = self
            .outbox
            .iter()
            .filter(|q| q.refused.is_none() && self.held_here(&q.account, &q.draft, now))
            .filter_map(|q| q.draft.send_at);
        wake_after(held, now)
    }

    /// Every 5 minutes while mails wait: try each account again. A held mail for later
    /// wakes it at its time.
    fn ensure_outbox_timer(&mut self, cx: &mut Context<Self>) {
        if self.outbox_timer.is_some() {
            return;
        }
        self.outbox_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |shell, _| shell.next_wake()) else {
                    return;
                };
                cx.background_executor().timer(wait).await;
                let go_on = this.update(cx, |shell, cx| {
                    let accounts = waiting_accounts(&shell.outbox);
                    if accounts.is_empty() {
                        shell.outbox_timer = None;
                        return false;
                    }
                    for account in accounts {
                        shell.flush_outbox_for(&account, cx);
                    }
                    true
                });
                if !matches!(go_on, Ok(true)) {
                    return;
                }
            }
        }));
    }

    pub fn flush_send(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.pending_send.take() {
            self.send_now(p.q, cx);
        }
    }

    pub fn undo_send(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.pending_send.take() {
            self.notice = Some(tr!("Sending canceled").into());
            let q = p.q.taken_back();
            self.reopen_from_outbox(q.account, q.row, (q.kind, q.draft, q.dref), cx);
        }
    }

    /// A mail written while there was no account: nobody can send it, so it stays open.
    /// Gives why, and the account to send it from when there is one now.
    pub(crate) fn sender_missing(
        &mut self,
        account: &str,
        cx: &mut Context<Self>,
    ) -> Option<(&'static str, Option<String>)> {
        if !self.hidden_account(account) {
            return None;
        }
        self.needs_account(tr!("Not sent"), cx);
        if self.hidden_account(&self.active_id) {
            return Some((tr!("Not sent: add an account first, then Send again"), None));
        }
        let next = Some(self.active_id.clone());
        Some((tr!("Not sent yet: check the From address, then Send again"), next))
    }

    /// The first account keeps its id: a mail of it that stays in the outbox after a remove
    /// goes out from the next account there. So it is dropped, and said.
    fn sender_removed(&mut self, q: &Queued, cx: &mut Context<Self>) -> bool {
        // never removed in this run: then the mail stays, whatever the lists show
        let gone = self.first_life > 0 && self.hidden_account(&q.account);
        if gone {
            self.notice = Some(tr!("Not sent: the account of that mail was removed").into());
            cx.notify();
        }
        gone
    }

    /// In the outbox (and its row in the cache) with the reason in the status bar.
    fn park(&mut self, mut q: Queued, why: Option<String>, cx: &mut Context<Self>) {
        if self.sender_removed(&q, cx) {
            return;
        }
        if q.merge {
            self.merge_broke();
        }
        let saved = self.save_row(&mut q);
        if let Err(e) = &saved {
            tracing::warn!("outbox: mail of {} kept in memory only: {e:#}", q.account);
        }
        let on_disk = q.row.is_some();
        self.outbox.push(q);
        self.ensure_outbox_timer(cx);
        self.resume_merge(cx);
        let n = self.outbox.len();
        let head = why.unwrap_or_else(|| tr!("Offline").into());
        // honest: only a saved mail survives a restart
        self.notice = Some(match saved {
            Ok(()) => {
                tr!("{head}: {n} mail(s) in the Local outbox, they go out when the account is online", head = head, n = n)
            }
            // its row of before is still there
            Err(_) if on_disk => tr!("{head}: {n} mail(s) in the Local outbox", head = head, n = n),
            Err(_) => tr!(
                "{head}: {n} mail(s) in the Local outbox, but this one could not be saved and is lost when the app closes",
                head = head,
                n = n
            ),
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::rows::{decode, encode};

    fn queued(account: &str, subject: &str) -> Queued {
        fresh(
            account.into(),
            ComposeKind::New,
            Draft {
                subject: subject.into(),
                ..Draft::default()
            },
            None,
        )
    }

    #[test]
    fn a_mail_for_later_waits_here_only_on_a_local_account() {
        let now = 1_000_000;
        assert!(held(Some(now + 60), true, now));
        // exchange keeps it on the server, it goes there at once
        assert!(!held(Some(now + 60), false, now));
        // its time came, or no time at all: a normal send
        assert!(!held(Some(now), true, now));
        assert!(!held(Some(now - 5), true, now));
        assert!(!held(None, true, now));
    }

    #[test]
    fn the_timer_wakes_for_the_first_held_mail() {
        let now = 1_000_000;
        assert_eq!(wake_after(std::iter::empty(), now), RETRY_EVERY);
        assert_eq!(wake_after([now + 90, now + 30].into_iter(), now), Duration::from_secs(30));
        // later than the retry pace: the retry pace
        assert_eq!(wake_after([now + 3600].into_iter(), now), RETRY_EVERY);
        // a time that just passed: one second, never zero
        assert_eq!(wake_after([now - 10].into_iter(), now), Duration::from_secs(1));
    }

    #[test]
    fn only_the_online_account_goes() {
        let list = vec![queued("a", "1"), queued("b", "2"), queued("a", "3")];
        let (now, rest) = take_for(list, "a", |_| false);
        let subjects: Vec<_> = now.iter().map(|q| q.draft.subject.as_str()).collect();
        assert_eq!(subjects, ["1", "3"]);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].account, "b");
    }

    #[test]
    fn nothing_for_an_other_account() {
        let (now, rest) = take_for(vec![queued("b", "x")], "a", |_| false);
        assert!(now.is_empty());
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn each_waiting_account_once() {
        let list = vec![queued("b", "1"), queued("a", "2"), queued("b", "3")];
        assert_eq!(waiting_accounts(&list), ["b", "a"]);
        assert!(waiting_accounts(&[]).is_empty());
    }

    #[test]
    fn only_a_session_that_answers_takes_a_send() {
        assert!(takes_requests(&SessionState::Ready { hosts: vec![] }));
        assert!(takes_requests(&SessionState::Failed("x".into())));
        assert!(!takes_requests(&SessionState::Starting));
        assert!(!takes_requests(&SessionState::NeedsSignIn));
        assert!(!takes_requests(&SessionState::Idle));
    }

    #[test]
    fn round_trip_keeps_everything() {
        let draft = Draft {
            to: vec!["Last, First <a@x.com>".into()],
            cc: vec!["b@x.com".into()],
            subject: "Hallo é ✓".into(),
            body: "line\n\"quoted\"".into(),
            html: true,
            importance: mail::Importance::High,
            sensitivity: mail::Sensitivity::Private,
            send_at: Some(1_700_000_000),
            attachments: vec![mail::Attachment {
                name: "a.bin".into(),
                content_type: "application/octet-stream".into(),
                bytes: (0..=255u8).collect(),
                inline_id: Some("cid1".into()),
            }],
            links: vec![mail::LinkAttachment {
                name: "doc".into(),
                url: "https://x.sharepoint.com/doc".into(),
            }],
            pgp: Some(mail::PgpMode::Sign),
            ..Draft::default()
        };
        let dref = DraftRef {
            id: "AAMk=".into(),
            server_to: vec!["c@x.com".into()],
            uploaded: vec![mail::UploadedAttachment {
                id: "f1".into(),
                name: "big.pdf".into(),
                size: 9_000_000,
                hash: None,
                link: None,
            }],
            ..DraftRef::default()
        };
        let kind = ComposeKind::ReplyAll("msg-1".into());
        let mut q = fresh("a".into(), kind.clone(), draft, Some(dref.clone()));
        q.tries = 3;
        q.check = true;
        q.refused = Some("bad address".into());
        let st = decode(&encode(&q).unwrap()).unwrap();
        assert_eq!(st.v, 2);
        assert_eq!(st.kind, kind);
        assert_eq!(st.draft, q.draft);
        assert!(st.draft.outbox_id.is_some());
        assert_eq!(st.dref, Some(dref));
        assert_eq!((st.tries, st.check), (3, true));
        assert_eq!(st.refused.as_deref(), Some("bad address"));
        let none = fresh("a".into(), ComposeKind::New, Draft::default(), None);
        assert_eq!(decode(&encode(&none).unwrap()).unwrap().dref, None);
    }

    #[test]
    fn a_v1_row_still_reads() {
        // the shape before tries and the mark were kept
        let v1 = br#"{"v":1,"kind":"New","draft":{"to":["a@x.com"],"subject":"old"},"dref":null}"#;
        let st = decode(v1).unwrap();
        assert_eq!(st.v, 1);
        assert_eq!(st.draft.subject, "old");
        assert_eq!(st.draft.outbox_id, None);
        assert_eq!((st.tries, st.check, st.refused), (0, false, None));
        let mut d = st.draft;
        ensure_mark(&mut d);
        assert!(d.outbox_id.as_deref().is_some_and(mail::valid_mark));
        // a mark that is there stays
        let kept = d.outbox_id.clone();
        ensure_mark(&mut d);
        assert_eq!(d.outbox_id, kept);
    }

    #[test]
    fn the_check_decides_send_wait_or_done() {
        let found = Ok(mail::SentCheck {
            sent: true,
            drafts: vec!["d1".into()],
        });
        assert_eq!(
            after_check(&found, None),
            CheckStep::Done {
                remove: vec!["d1".into()]
            }
        );
        // not sent: the drafts of the broken try go, the one of the compose stays
        let not_found = Ok(mail::SentCheck {
            sent: false,
            drafts: vec!["keep".into(), "old".into()],
        });
        assert_eq!(
            after_check(&not_found, Some("keep")),
            CheckStep::Send {
                remove: vec!["old".into()]
            }
        );
        let broke = Err(anyhow::anyhow!("the session is not running"));
        assert_eq!(after_check(&broke, None), CheckStep::Wait);
        // why the check broke: offline waits, a busy server counts, a "no" goes blind
        let e = |t: &str| anyhow::anyhow!(t.to_owned());
        assert_eq!(
            check_failure(&e("the session is not running"), 0),
            CheckFailure::Wait
        );
        assert_eq!(
            check_failure(&e("/x gave http 503: busy"), 0),
            CheckFailure::CountAndWait
        );
        assert_eq!(
            check_failure(&e("/x gave http 503: busy"), MAX_TRIES - 1),
            CheckFailure::GoBlind
        );
        assert_eq!(
            check_failure(&e("/x gave http 400: bad filter"), 0),
            CheckFailure::GoBlind
        );
    }

    #[test]
    fn a_refused_mail_waits_for_the_user() {
        let mut r = queued("b", "refused");
        r.refused = Some("bad address".into());
        let list = vec![queued("b", "1"), r, queued("a", "2")];
        // it does not go with the flush of its account
        let (now, rest) = take_for(list, "b", |_| false);
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].draft.subject, "1");
        // and keeps no timer going
        assert_eq!(waiting_accounts(&rest), ["a"]);
        let merge = Queued { merge: true, refused: Some("no".into()), ..queued("b", "m") };
        assert_eq!(take_refused(vec![merge], "b").0.len(), 0);
        let (mine, rest) = take_refused(rest, "b");
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].refused.as_deref(), Some("bad address"));
        assert_eq!(rest.len(), 1);
        assert_eq!(refused_title("bad address"), "1 mail not sent: bad address");
        let smtp = r#"/api/x gave http 422: {"error":{"code":"imap","message":"permanent error (550): no such user"}}"#;
        assert_eq!(refused_title(smtp), "1 mail not sent: permanent error (550): no such user");
        assert_eq!(said("x {broken"), "x {broken");
        assert_eq!(
            refused_title("createreply gave http 403: ErrorAccessDenied"),
            "1 mail not sent: the server refused access"
        );
        assert!(refused_text("me@x.org", "http 403: ErrorAccessDenied").ends_with("Server: http 403: ErrorAccessDenied"));
    }

    #[test]
    fn the_remove_question_says_what_waits() {
        let none = remove_account_text(0, 0);
        assert!(!none.contains("Outbox"));
        assert_eq!(
            remove_account_text(2, 0),
            format!("{none} 2 mail(s) in its Local outbox are not sent and go too.")
        );
        assert_eq!(
            remove_account_text(0, 1),
            format!("{none} 1 local draft(s) that never reached the server are deleted too.")
        );
    }

    #[test]
    fn file_bytes_are_base64_not_a_number_list() {
        let draft = Draft {
            attachments: vec![mail::Attachment {
                bytes: vec![7u8; 3000],
                ..mail::Attachment::default()
            }],
            ..Draft::default()
        };
        let data = encode(&fresh("a".into(), ComposeKind::New, draft, None)).unwrap();
        // 3000 bytes are 4000 in base64 (plus the mark and the row fields), a json list
        // would be about 6000
        assert!(data.len() < 4600, "row is {} bytes", data.len());
    }

    #[test]
    fn bad_rows_are_errors() {
        assert!(decode(b"not json").is_err());
        assert!(decode(br#"{"v":9,"kind":"New","draft":{},"dref":null}"#).is_err());
        assert!(decode(br#"{"v":0,"kind":"New","draft":{},"dref":null}"#).is_err());
    }

    #[test]
    fn errors_sort_into_three() {
        let c = |t: &str| classify(&anyhow::anyhow!(t.to_owned()));
        assert_eq!(c("the session is not running"), Failure::NotSent);
        assert_eq!(
            c("Microsoft wants a sign-in, use Sign in when you are ready"),
            Failure::NotSent
        );
        assert_eq!(
            c("no answer within 150 seconds, the account may need a sign-in"),
            Failure::Transient
        );
        assert_eq!(
            c("the session stopped before it answered"),
            Failure::Transient
        );
        assert_eq!(
            c("fetch in page failed: TypeError: Failed to fetch"),
            Failure::Transient
        );
        assert_eq!(
            c("/api/v2.0/me/sendmail gave http 503: busy"),
            Failure::Transient
        );
        assert_eq!(c("/x gave http 429: slow down"), Failure::Transient);
        assert_eq!(
            c("/x gave http 502: smtp connection refused"),
            Failure::Transient
        );
        assert_eq!(
            c("/x gave http 400: {\"error\":{\"code\":\"ErrorInvalidRecipients\"}}"),
            Failure::Rejected
        );
        assert_eq!(c("/x gave http 403: denied"), Failure::Rejected);
        assert_eq!(
            c("/x gave http 501: not available (imap)"),
            Failure::Rejected
        );
        assert_eq!(c("no recipients"), Failure::Rejected);
    }

    #[test]
    fn timeouts_are_ambiguous_a_closed_session_not() {
        assert!(ambiguous(&anyhow::anyhow!("no answer within 150 seconds")));
        assert!(ambiguous(&anyhow::anyhow!("/x gave http 504: gateway")));
        assert!(!ambiguous(&anyhow::anyhow!("the session is not running")));
        assert!(!ambiguous(&anyhow::anyhow!("/x gave http 400: bad")));
    }

    #[test]
    fn files_of_the_original_not_in_is_never_a_maybe_sent() {
        let not_in = crate::compose::orig_files::ORIGINALS_NOT_IN;
        let timeout = anyhow::anyhow!("{not_in}, 1 file(s) missing: timed out after 30s");
        assert!(!ambiguous(&timeout));
        assert!(matches!(classify(&timeout), Failure::Transient));
        let gone = anyhow::anyhow!("{not_in}: listing gave http 404: not found");
        assert!(matches!(classify(&gone), Failure::Rejected));
        // a plain send timeout is still a maybe
        assert!(ambiguous(&anyhow::anyhow!("send timed out")));
        assert!(ambiguous(&anyhow::anyhow!("fetch in page failed: TypeError: Failed to fetch")));
        assert!(ambiguous(&anyhow::anyhow!("browser connection closed during Runtime.evaluate")));
    }
}
