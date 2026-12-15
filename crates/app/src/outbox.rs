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

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Context, Task};
use mail::{ComposeKind, Draft, DraftRef};
use outlook_core::SessionState;
use serde::{Deserialize, Serialize};

use crate::state::Shell;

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

/// What a failed send means for the mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// nothing reached the server (no session, the session stopped): wait and try again
    NotSent,
    /// it broke on the way (timeout, connection, 5xx, throttled): try again later. After
    /// a timeout the server may have sent it anyway, a retry can make a second copy
    Transient,
    /// the server said no (bad address, 4xx, mail too big) or the app can not build it:
    /// the user must fix it, no retry
    Rejected,
}

/// The rule, kept simple on purpose:
/// - an http status in the text (the session writes "... gave http 404: ..."):
///   408, 425, 429 and 5xx except 501 are transient, every other status is refused.
///   An imap account puts its smtp/imap errors under 502, so those are retried
///   (MAX_TRIES stops a smtp "no" from going on for ever).
/// - no status: the known texts of the session for "not running" are NotSent, the ones
///   for timeouts and a broken connection Transient. Anything else (a check of the
///   draft, a PGP error) is refused, a retry would give the same answer.
pub(crate) fn classify(e: &anyhow::Error) -> Failure {
    let text = format!("{e:#}");
    if let Some(status) = http_status(&text) {
        return match status {
            408 | 425 | 429 | 500 | 502..=599 => Failure::Transient,
            _ => Failure::Rejected,
        };
    }
    let lower = text.to_ascii_lowercase();
    const NOT_SENT: [&str; 2] = ["session is not running", "wants a sign-in"];
    const TRANSIENT: [&str; 7] = [
        "stopped before it answered",
        "no answer within",
        "timed out",
        "timeout",
        "connection closed",
        "fetch in page failed",
        "connection reset",
    ];
    if NOT_SENT.iter().any(|t| lower.contains(t)) {
        Failure::NotSent
    } else if TRANSIENT.iter().any(|t| lower.contains(t)) {
        Failure::Transient
    } else {
        Failure::Rejected
    }
}

/// After these the server may have the mail already, a retry can send it twice.
fn ambiguous(e: &anyhow::Error) -> bool {
    let lower = format!("{e:#}").to_ascii_lowercase();
    // the files of the original did not come: it stopped before the send
    if lower.starts_with(crate::compose::orig_files::ORIGINALS_NOT_IN) {
        return false;
    }
    [
        "no answer within",
        "timed out",
        "timeout",
        "stopped before it answered",
    ]
    .iter()
    .any(|t| lower.contains(t))
        || http_status(&lower).is_some_and(|s| s >= 500)
}

/// "... gave http 404: ..." or "http 404" to 404.
fn http_status(text: &str) -> Option<u16> {
    let mut rest = text;
    while let Some(i) = rest.find("http ") {
        let tail = &rest[i + 5..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if digits.len() == 3 {
            return digits.parse().ok();
        }
        rest = tail;
    }
    None
}

/// The row in the cache. v:1 had only the mail, v:2 also the tries, the check after an
/// unclear failure and the refused reason (the mark is in the draft itself).
const ROW_VERSION: u8 = 2;

#[derive(Serialize)]
struct StoredRef<'a> {
    v: u8,
    kind: &'a ComposeKind,
    draft: &'a Draft,
    dref: Option<&'a DraftRef>,
    tries: u32,
    check: bool,
    refused: Option<&'a str>,
}

/// A row read back, v:1 rows get the defaults for what they did not have.
#[derive(Deserialize)]
pub(crate) struct Stored {
    v: u8,
    pub kind: ComposeKind,
    pub draft: Draft,
    pub dref: Option<DraftRef>,
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub check: bool,
    #[serde(default)]
    pub refused: Option<String>,
}

pub(crate) fn encode(q: &Queued) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec(&StoredRef {
        v: ROW_VERSION,
        kind: &q.kind,
        draft: &q.draft,
        dref: q.dref.as_ref(),
        tries: q.tries,
        check: q.check,
        refused: q.refused.as_deref(),
    })?)
}

pub(crate) fn decode(data: &[u8]) -> anyhow::Result<Stored> {
    let s: Stored = serde_json::from_slice(data)?;
    if !(1..=ROW_VERSION).contains(&s.v) {
        anyhow::bail!("outbox row of an unknown version {}", s.v);
    }
    Ok(s)
}

/// A new mark for a mail that has none yet (or a odd one from a old row).
fn ensure_mark(draft: &mut Draft) {
    if !draft.outbox_id.as_deref().is_some_and(mail::valid_mark) {
        draft.outbox_id = Some(uuid::Uuid::new_v4().simple().to_string());
    }
}

/// What to do with a mail after the look in Sent Items.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CheckStep {
    /// it went out already: the row goes, these leftover drafts too
    Done { remove: Vec<String> },
    /// not there: send it (again), drafts of the broken try go first
    Send { remove: Vec<String> },
    /// the check itself broke (still offline): do not send, keep waiting
    Wait,
}

/// The draft of the compose (`keep`) is the one the retry uses, that one never goes.
pub(crate) fn after_check(res: &anyhow::Result<mail::SentCheck>, keep: Option<&str>) -> CheckStep {
    match res {
        Err(_) => CheckStep::Wait,
        Ok(c) if c.sent => CheckStep::Done {
            remove: c.drafts.clone(),
        },
        Ok(c) => CheckStep::Send {
            remove: c
                .drafts
                .iter()
                .filter(|d| Some(d.as_str()) != keep)
                .cloned()
                .collect(),
        },
    }
}

/// What a broken look in Sent Items means.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CheckFailure {
    /// nothing answered (no session): wait, it is not a try
    Wait,
    /// a timeout or 5xx while the session is there: wait, but it counts as a try
    CountAndWait,
    /// the account can not answer it (a 4xx, or MAX_TRIES of them): send without
    GoBlind,
}

pub(crate) fn check_failure(e: &anyhow::Error, tries: u32) -> CheckFailure {
    match classify(e) {
        Failure::NotSent => CheckFailure::Wait,
        Failure::Transient if tries + 1 < MAX_TRIES => CheckFailure::CountAndWait,
        Failure::Transient | Failure::Rejected => CheckFailure::GoBlind,
    }
}

/// What the send task gives back.
enum Step {
    Sent(anyhow::Result<()>),
    /// found in Sent Items, this many leftover drafts removed
    WentBefore(usize),
    CheckFailed(anyhow::Error),
}

/// The text of the remove question of an account, with its waiting mails.
/// Local drafts are only on this computer, they go with it.
pub(crate) fn remove_account_text(waiting: usize, local_drafts: usize) -> String {
    let mut text =
        "Its cache and sign-in on this computer go too. The mailbox itself stays as it is.".to_owned();
    if waiting > 0 {
        text.push_str(&format!(" {waiting} mail(s) in its Local outbox are not sent and go too."));
    }
    if local_drafts > 0 {
        text.push_str(&format!(
            " {local_drafts} local draft(s) that never reached the server are deleted too."
        ));
    }
    text
}

/// The bell line of a refused mail. A known server code gets plain words, the code
/// self goes to the detail line (see refused_text)
pub(crate) fn refused_title(why: &str) -> String {
    match plain_reason(why) {
        Some(plain) => format!("1 mail not sent: {plain}"),
        None => format!("1 mail not sent: {}", short_why(why)),
    }
}

/// The detail line under refused_title: where the mail waits, and the raw answer of
/// the server when the title shows the plain words in stead
pub(crate) fn refused_text(from: &str, why: &str) -> String {
    match plain_reason(why) {
        Some(_) => format!("From {from}, it waits in the Local outbox. Server: {}", short_why(why)),
        None => format!("From {from}, it waits in the Local outbox"),
    }
}

fn short_why(why: &str) -> String {
    why.chars().take(120).collect()
}

/// Plain words for the answers a user sees most, None for the rest
fn plain_reason(why: &str) -> Option<&'static str> {
    let w = why.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| w.contains(k));
    if has(&["http 403", "accessdenied", "access denied"]) {
        Some("the server refused access")
    } else if has(&["http 401", "unauthorized", "authentication failed"]) {
        Some("sign in again")
    } else if has(&["quota", "mailbox full", "552 "]) {
        Some("the mailbox is full")
    } else if has(&["timed out", "timeout"]) {
        Some("the server did not answer in time")
    } else {
        None
    }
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

/// The refused mails of `account` and the rest.
fn take_refused(list: Vec<Queued>, account: &str) -> (Vec<Queued>, Vec<Queued>) {
    list.into_iter()
        .partition(|q| q.account == account && q.refused.is_some())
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
            self.notice = Some("Demo mode: nothing was sent".into());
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
            "your mail".to_owned()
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
        let outcome = rt.block_on(async move {
            tokio::time::timeout(Duration::from_secs(30), async move {
                match mime {
                    Some(Ok(m)) => send_pgp(&h, &kind, m, dref).await,
                    Some(Err(e)) => Err(anyhow::anyhow!(e)),
                    None => mail::send(&h, &kind, &draft, dref).await,
                }
            })
            .await
        });
        match outcome {
            Ok(Ok(())) => {
                tracing::info!("waiting mail sent on quit");
                // gone out: its row away, else the next start sends it again
                self.forget_row(&q.account, q.row);
                self.add_reply_reminder(&q.account, &q.kind, &q.draft);
            }
            Ok(Err(e)) => {
                tracing::warn!("waiting mail not sent on quit, kept in the outbox: {e:#}");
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

    fn keep_on_quit(&mut self, q: &mut Queued) {
        // save_row: the row is often there already (made at queue time), the check
        // flag must reach it too
        if let Err(e) = self.save_row(q) {
            tracing::warn!("outbox: the waiting mail could not be saved, it is lost: {e:#}");
        }
    }

    /// Mails that are only in memory (saving failed before) get one more go on quit.
    fn save_unsaved_outbox(&mut self) {
        let mut list = std::mem::take(&mut self.outbox);
        for q in list.iter_mut().filter(|q| q.row.is_none()) {
            if let Err(e) = self.persist(q) {
                tracing::warn!("outbox: a waiting mail could not be saved, it is lost: {e:#}");
            }
        }
        self.outbox = list;
    }

    /// The cache of an account, open or in the background.
    pub(crate) fn store_for(&self, id: &str) -> Option<Arc<Mutex<store::Store>>> {
        if id == self.active_id {
            return Some(self.store.clone());
        }
        self.others
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.store.clone())
    }

    fn session_of(&self, id: &str) -> Option<&SessionState> {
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

    /// Save the mail in the cache of its account (once, a row stays until the send).
    fn persist(&mut self, q: &mut Queued) -> anyhow::Result<()> {
        if q.row.is_some() {
            return Ok(());
        }
        let store = self
            .store_for(&q.account)
            .ok_or_else(|| anyhow::anyhow!("no cache for account {}", q.account))?;
        let data = encode(q)?;
        let mut s = store
            .lock()
            .map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        q.row = Some(s.outbox_add(&q.account, &data)?);
        Ok(())
    }

    /// Like persist, but a row that is there gets the new tries, check and refused.
    pub(crate) fn save_row(&mut self, q: &mut Queued) -> anyhow::Result<()> {
        let Some(row) = q.row else {
            return self.persist(q);
        };
        let store = self
            .store_for(&q.account)
            .ok_or_else(|| anyhow::anyhow!("no cache for account {}", q.account))?;
        let data = encode(q)?;
        let mut s = store
            .lock()
            .map_err(|_| anyhow::anyhow!("the cache is locked"))?;
        if !s.outbox_update(row, &data)? {
            // the row went meanwhile (should not), a new one keeps the mail
            q.row = Some(s.outbox_add(&q.account, &data)?);
        }
        Ok(())
    }

    /// Every mail of `account` saved again in its row (after Retry cleared the mark).
    pub(crate) fn save_rows_of(&mut self, account: &str) {
        let mut list = std::mem::take(&mut self.outbox);
        for q in list.iter_mut().filter(|q| q.account == account) {
            if let Err(e) = self.save_row(q) {
                tracing::warn!("outbox: row of a mail of {account} not updated: {e:#}");
            }
        }
        self.outbox = list;
    }

    /// Mails of `account` that wait, in memory or only in its cache (a row a later
    /// version reads): the bigger one, for the remove question.
    pub(crate) fn outbox_waiting(&self, account: &str) -> usize {
        let in_memory = self.outbox.iter().filter(|q| q.account == account).count();
        let in_cache = self
            .store_for(account)
            .and_then(|s| s.lock().ok().and_then(|s| s.outbox_count(account).ok()))
            .unwrap_or(0);
        in_memory.max(in_cache)
    }

    pub(crate) fn forget_row(&mut self, account: &str, row: Option<i64>) {
        let Some(row) = row else {
            return;
        };
        let Some(store) = self.store_for(account) else {
            return;
        };
        let res = match store.lock() {
            Ok(mut s) => s.outbox_remove(row).map(|_| ()),
            Err(_) => Ok(()),
        };
        if let Err(e) = res {
            tracing::warn!("outbox: row {row} not removed, the mail may go twice: {e}");
        }
    }

    /// At start: the mails that waited in the cache of `account` come back.
    pub(crate) fn load_outbox(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.demo {
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        let rows = match store.lock().map(|s| s.outbox(account)) {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                tracing::warn!("outbox of {account} not read: {e}");
                return;
            }
            Err(_) => return,
        };
        let mut loaded = 0;
        let mut refused = Vec::new();
        for (row, data) in rows {
            let known = self
                .outbox
                .iter()
                .any(|q| q.account == account && q.row == Some(row))
                || self.sending_rows.contains(&(account.to_owned(), row))
                // the mail in its undo seconds, else it goes before the undo time is over
                || self
                    .pending_send
                    .as_ref()
                    .is_some_and(|p| p.q.account == account && p.q.row == Some(row));
            if known {
                continue;
            }
            match decode(&data) {
                Ok(st) => {
                    let mut draft = st.draft;
                    // a v:1 row has no mark, it gets one for the next try
                    ensure_mark(&mut draft);
                    if let Some(why) = &st.refused {
                        refused.push(why.clone());
                    }
                    self.outbox.push(Queued {
                        account: account.to_owned(),
                        kind: st.kind,
                        draft,
                        dref: st.dref,
                        row: Some(row),
                        tries: st.tries,
                        check: st.check,
                        refused: st.refused,
                    });
                    loaded += 1;
                }
                // left in the cache, a later version may read it
                Err(e) => tracing::warn!("outbox row {row} of {account} not readable: {e:#}"),
            }
        }
        if loaded > 0 {
            tracing::info!("outbox: {loaded} mail(s) of {account} wait from before");
            // a running timer may sleep past a mail for later that came back: start over
            self.outbox_timer = None;
            self.ensure_outbox_timer(cx);
            self.flush_outbox_for(account, cx);
        }
        // refused before the restart: they stay in the Outbox, the bell tells it
        for why in refused {
            self.bell_refused(account, &why, cx);
        }
    }

    /// A removed account: its waiting mails go with its cache.
    pub(crate) fn drop_outbox_of(&mut self, account: &str) -> usize {
        let before = self.outbox.len();
        self.outbox.retain(|q| q.account != account);
        before - self.outbox.len()
    }

    /// The account can send again (Ready, or the retry timer): what waited for it goes.
    pub(crate) fn flush_outbox_for(&mut self, account: &str, cx: &mut Context<Self>) {
        if self.outbox.is_empty() || self.ready_handle(account).is_none() {
            return;
        }
        // a mail for later of a imap, pop3 or gmail account waits here till its time
        let clock = chrono::Utc::now().timestamp();
        let list = std::mem::take(&mut self.outbox);
        let (now, rest) = take_for(list, account, |q| self.held_here(&q.account, &q.draft, clock));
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
            Ok(()) => format!(
                "Scheduled for {when}. It waits in the Local outbox, Kopermail sends it then when it is open"
            ),
            Err(_) => format!(
                "Scheduled for {when}, but it could not be saved and is lost when the app closes"
            ),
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
            self.notice = Some("Sending canceled".into());
            let q = p.q;
            self.reopen_from_outbox(q.account, q.row, (q.kind, q.draft, q.dref), cx);
        }
    }

    /// In the outbox (and its row in the cache) with the reason in the status bar.
    fn park(&mut self, mut q: Queued, why: Option<String>, cx: &mut Context<Self>) {
        let saved = self.save_row(&mut q);
        if let Err(e) = &saved {
            tracing::warn!("outbox: mail of {} kept in memory only: {e:#}", q.account);
        }
        self.outbox.push(q);
        self.ensure_outbox_timer(cx);
        let n = self.outbox.len();
        let head = why.unwrap_or_else(|| "Offline".into());
        // honest: only a saved mail survives a restart
        self.notice = Some(match saved {
            Ok(()) => {
                format!("{head}: {n} mail(s) in the Local outbox, they go out when the account is online")
            }
            Err(_) => format!(
                "{head}: {n} mail(s) in the Local outbox, but this one could not be saved and is lost when the app closes"
            ),
        });
        cx.notify();
    }

    fn send_now(&mut self, mut q: Queued, cx: &mut Context<Self>) {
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
        if let Err(e) = self.save_row(&mut q) {
            tracing::warn!("outbox: mail not saved before the send, a restart now loses it: {e:#}");
        }
        q.check = check_now;
        if let Some(r) = q.row {
            self.sending_rows.insert((q.account.clone(), r));
        }
        let Queued {
            account,
            kind,
            draft,
            dref,
            row,
            tries,
            check,
            refused: _,
        } = q;
        // after a unclear failure: first look if it went out anyway
        let mark = check.then(|| draft.outbox_id.clone()).flatten();
        // Send was pressed before the files of the original were in: get them here
        let store = draft.originals.as_ref().and_then(|_| self.store_for(&account));
        // files of the original that never go along (too big, a item): told after the send
        let left = Arc::new(Mutex::new(Vec::<String>::new()));
        let left_here = left.clone();
        let task = self.rt.spawn(async move {
            let step = match mark {
                Some(m) => match check_sent(&h, &m, scheduled, dref.as_ref()).await {
                    Ok(Some(gone)) => Some(Step::WentBefore(gone)),
                    Ok(None) => None,
                    Err(e) => Some(Step::CheckFailed(e)),
                },
                None => None,
            };
            let step = match step {
                Some(s) => s,
                None => Step::Sent(match mime {
                    Some(m) => send_pgp(&h, &kind, m, dref.clone()).await,
                    None => match with_originals(store.as_deref(), &h, &draft, &left).await {
                        // the draft in the outbox stays without them, a retry gets them again
                        Ok(d) => mail::send(&h, &kind, &d, dref.clone()).await,
                        Err(e) => Err(e),
                    },
                }),
            };
            (step, kind, draft, dref)
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(r) = row {
                    shell.sending_rows.remove(&(account.clone(), r));
                }
                match outcome {
                    Ok((Step::WentBefore(gone), kind, draft, _)) => {
                        shell.add_reply_reminder(&account, &kind, &draft);
                        tracing::info!(
                            "outbox: a mail of {account} was in Sent Items already, not sent again ({gone} leftover draft(s) removed)"
                        );
                        shell.forget_row(&account, row);
                        shell.notice = Some("Sent (it went out before the retry)".into());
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
                        };
                        shell.check_failed(q, e, cx);
                    }
                    Ok((Step::Sent(Ok(())), kind, draft, _)) => {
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
                        let left = left_here.lock().map(|l| l.clone()).unwrap_or_default();
                        shell.notice = Some(match (scheduled, left.is_empty()) {
                            (true, true) => "Scheduled, the server sends it at the chosen time".into(),
                            (false, true) => "Sent".into(),
                            (_, false) => format!(
                                "{} without these files of the original (too big or not a file): {}",
                                if scheduled { "Scheduled" } else { "Sent" },
                                left.join(", ")
                            ),
                        });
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
                        };
                        shell.send_failed(q, e, cx);
                    }
                    // the mail is gone from memory, a saved row comes back at the next start
                    Err(e) => shell.notice = Some(format!("Sending crashed: {e}")),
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
            CheckFailure::GoBlind => true,
        };
        if blind {
            tracing::warn!(
                "outbox: Sent Items of {} can not be checked ({e:#}), the mail goes without the check and may go twice",
                q.account
            );
            q.check = false;
        }
        self.park(q, Some("Not sent yet".into()), cx);
    }

    fn send_failed(&mut self, mut q: Queued, e: anyhow::Error, cx: &mut Context<Self>) {
        let failure = match classify(&e) {
            Failure::Transient if q.tries + 1 >= MAX_TRIES => {
                tracing::warn!("outbox: {MAX_TRIES} tries for one mail, it stops here");
                Failure::Rejected
            }
            f => f,
        };
        match failure {
            Failure::NotSent => {
                tracing::info!("outbox: not sent, the session was not there: {e:#}");
                self.park(q, Some("Not sent yet".into()), cx);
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
                self.park(q, Some(format!("Sending failed ({e:#})")), cx);
            }
            Failure::Rejected => self.refused(q, format!("{e:#}"), cx),
        }
    }

    /// The server (or the PGP check) said no. Of the open account: the row goes, the
    /// mail opens again to fix. Of a background account it stays marked refused and the
    /// bell tells it, no window pops up for a account the user is not looking at.
    fn refused(&mut self, mut q: Queued, why: String, cx: &mut Context<Self>) {
        tracing::warn!("outbox: mail of {} refused: {why}", q.account);
        // also of the open account it stays in the Outbox: no compose pops up by itself,
        // the notice has Open again and Retry
        q.refused = Some(why.clone());
        q.check = false;
        if let Err(e) = self.save_row(&mut q) {
            tracing::warn!("outbox: refused mail kept in memory only: {e:#}");
        }
        let account = q.account.clone();
        self.outbox.push(q);
        self.bell_refused(&account, &why, cx);
        let from = self.notice_address(&account);
        self.notice = Some(format!("{} (from {from})", refused_title(&why)));
        cx.notify();
    }

    /// A refused mail of a background account into the bell (and a card in the window).
    fn bell_refused(&mut self, account: &str, why: &str, cx: &mut Context<Self>) {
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

    /// The refused mails of `account` open again in a compose each, their rows go.
    pub(crate) fn open_refused_for(&mut self, account: &str, cx: &mut Context<Self>) {
        let (mine, rest) = take_refused(std::mem::take(&mut self.outbox), account);
        self.outbox = rest;
        let mut last = None;
        for q in mine {
            last = q.refused.clone();
            self.reopen_from_outbox(q.account, q.row, (q.kind, q.draft, q.dref), cx);
        }
        if let Some(why) = last {
            self.notice = Some(format!("Not sent: {why}. The mail is open again to fix it"));
            cx.notify();
        }
    }

    /// Mails that wait for the user (refused), for the status bar.
    pub(crate) fn outbox_refused(&self) -> usize {
        self.outbox.iter().filter(|q| q.refused.is_some()).count()
    }
}

/// Look in Sent Items for the mark of a mail before it goes again. Ok(Some(n)): it went
/// out, n leftover drafts removed. Ok(None): not there, send it. Err: not known.
async fn check_sent(
    h: &session::SessionHandle,
    mark: &str,
    scheduled: bool,
    dref: Option<&DraftRef>,
) -> anyhow::Result<Option<usize>> {
    let res = mail::find_sent(h, mark, scheduled).await;
    let (done, remove) = match after_check(&res, dref.map(|r| r.id.as_str())) {
        CheckStep::Wait => return Err(res.err().unwrap_or_else(|| anyhow::anyhow!("no answer"))),
        CheckStep::Done { remove } => (true, remove),
        CheckStep::Send { remove } => (false, remove),
    };
    let mut gone = 0;
    for id in &remove {
        match mail::discard(h, id).await {
            Ok(()) => gone += 1,
            Err(e) => tracing::debug!("outbox: leftover draft not removed: {e:#}"),
        }
    }
    if !done && gone > 0 {
        tracing::info!("outbox: {gone} draft(s) of the broken try removed before the retry");
    }
    Ok(done.then_some(gone))
}

/// A mail that was never in the outbox yet. It gets its mark here, before the first
/// try, so the server draft has it when a send breaks half way.
fn fresh(account: String, kind: ComposeKind, mut draft: Draft, dref: Option<DraftRef>) -> Queued {
    ensure_mark(&mut draft);
    Queued {
        account,
        kind,
        draft,
        dref,
        row: None,
        tries: 0,
        check: false,
        refused: None,
    }
}

/// A PGP mail: the protected mime as it is, then the server draft (if any) goes.
async fn send_pgp(
    h: &session::SessionHandle,
    kind: &ComposeKind,
    mime: Vec<u8>,
    dref: Option<DraftRef>,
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
        && let Err(e) = mail::discard(h, &r.id).await
    {
        tracing::debug!("the draft of a PGP mail stays: {e:#}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let (mine, rest) = take_refused(rest, "b");
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].refused.as_deref(), Some("bad address"));
        assert_eq!(rest.len(), 1);
        assert_eq!(refused_title("bad address"), "1 mail not sent: bad address");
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
    }
}
