// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Push for imap accounts: one IDLE connection per account waits on the Inbox (see
//! imapmail::idle). A ping of the server starts the normal inbox check of that account,
//! a few pings close after each other give one check. The timed syncs stay as they are,
//! also when the server has no IDLE.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::Context;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::state::Shell;

/// quiet this long after the last ping before the check goes
const QUIET: Duration = Duration::from_secs(2);
/// but never longer then this after the first ping (a server that keeps pinging)
const MAX_WAIT: Duration = Duration::from_secs(10);
/// and at least this much between two checks
const MIN_GAP: Duration = Duration::from_secs(5);

/// When the next inbox check goes, after one or more pings. No clock inside, so a test
/// gives the times.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Debounce {
    first: Option<Instant>,
    last: Option<Instant>,
    ran: Option<Instant>,
}

impl Debounce {
    pub(crate) fn ping(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// The moment the check is due, None when no ping waits.
    pub(crate) fn due_at(&self) -> Option<Instant> {
        let (first, last) = (self.first?, self.last?);
        let at = (last + QUIET).min(first + MAX_WAIT);
        Some(self.ran.map_or(at, |r| at.max(r + MIN_GAP)))
    }

    pub(crate) fn ran(&mut self, now: Instant) {
        self.first = None;
        self.last = None;
        self.ran = Some(now);
    }
}

/// What the watcher task tells the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Go {
    /// new mail, do the inbox check
    Check,
    /// the server has no IDLE, dont ask again this run
    NoIdle,
}

/// The pings of the watcher in, one "check now" out per burst. Ends when one side is gone.
async fn debounce(mut pings: UnboundedReceiver<()>, go: UnboundedSender<Go>) {
    let mut d = Debounce::default();
    loop {
        let next = match d.due_at() {
            Some(at) => tokio::time::sleep_until(at.into()),
            // nothing waits: sleep long, a ping wakes it up
            None => tokio::time::sleep(Duration::from_secs(24 * 3600)),
        };
        tokio::select! {
            p = pings.recv() => match p {
                Some(()) => d.ping(Instant::now()),
                None => return,
            },
            _ = next => {
                if d.due_at().is_some() {
                    d.ran(Instant::now());
                    if go.send(Go::Check).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// A running watcher: the tokio task stops when this is dropped.
struct Watch {
    task: tokio::task::JoinHandle<()>,
    _pump: gpui::Task<()>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The imap accounts that can push and the watchers that run.
#[derive(Default)]
pub(crate) struct Push {
    /// per account what it needs to log in, kept so the setting can turn it on again
    specs: HashMap<String, (imapmail::Account, imapmail::Auth)>,
    live: HashMap<String, Watch>,
    /// accounts whose server said it has no IDLE, with that server (host, port). Kept
    /// for the app run, so a new session does not log in only to read CAPABILITY
    no_idle: HashMap<String, (String, u16)>,
    /// a ping came while a check or sync of the account ran: one more check after it
    dirty: HashSet<String>,
}

impl Push {
    fn mark_no_idle(&mut self, id: &str) {
        if let Some((a, _)) = self.specs.get(id) {
            self.no_idle
                .insert(id.to_owned(), (a.imap_host.clone(), a.imap_port));
        }
    }

    /// The server of this account is known to have no IDLE (same host and port).
    fn known_no_idle(&self, id: &str, account: &imapmail::Account) -> bool {
        self.no_idle
            .get(id)
            .is_some_and(|(h, p)| *h == account.imap_host && *p == account.imap_port)
    }

    /// Is a extra check due now? Only once, and only when the account is not busy:
    /// else the flag waits for the next end of a check or sync.
    fn take_dirty(&mut self, id: &str, busy: bool) -> bool {
        !busy && self.dirty.remove(id)
    }
}

impl Shell {
    /// A check or a sync of the account runs, a new check would be skipped.
    fn inbox_busy(&self, id: &str) -> bool {
        if self.inbox_checks.contains(id) {
            return true;
        }
        if id == self.active_id {
            return self.sync == crate::sync::SyncStatus::Running;
        }
        self.others.iter().any(|o| o.id == id && o.syncing)
    }

    /// A ping of the server: check now, or after the check or sync that runs.
    fn push_check(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.inbox_busy(id) {
            self.push.dirty.insert(id.to_owned());
            return;
        }
        self.check_inbox(id, cx);
    }

    /// A check or sync of the account ended: the ping that came meanwhile gets its
    /// check now. That check does not set the flag again, so no loop.
    pub(crate) fn push_followup(&mut self, id: &str, cx: &mut Context<Self>) {
        let busy = self.inbox_busy(id);
        if self.push.take_dirty(id, busy) {
            self.check_inbox(id, cx);
        }
    }

    /// An imap session (re)started: its watcher starts again (when push is on).
    pub(crate) fn push_register(
        &mut self,
        id: &str,
        account: imapmail::Account,
        auth: imapmail::Auth,
        cx: &mut Context<Self>,
    ) {
        self.push.live.remove(id);
        self.push.specs.insert(id.to_owned(), (account, auth));
        if self.settings.push.imap_idle && !self.demo {
            self.push_start(id, cx);
        }
    }

    /// The account is gone: its watcher stops, its login is forgotten.
    /// Also before each session start. The "no IDLE" mark stays, it knows its server.
    pub(crate) fn push_forget(&mut self, id: &str) {
        self.push.live.remove(id);
        self.push.specs.remove(id);
        self.push.dirty.remove(id);
    }

    /// After the setting changed: all watchers off, or the missing ones on.
    pub(crate) fn push_apply(&mut self, cx: &mut Context<Self>) {
        if !self.settings.push.imap_idle || self.demo {
            self.push.live.clear();
            return;
        }
        let missing: Vec<String> = self
            .push
            .specs
            .keys()
            .filter(|id| !self.push.live.contains_key(*id))
            .cloned()
            .collect();
        for id in missing {
            self.push_start(&id, cx);
        }
    }

    fn push_start(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((account, auth)) = self.push.specs.get(id).cloned() else {
            return;
        };
        if self.push.known_no_idle(id, &account) {
            return;
        }
        let (go_tx, mut go_rx) = unbounded_channel::<Go>();
        let host = account.imap_host.clone();
        let task = self.rt.spawn(async move {
            let (ping_tx, ping_rx) = unbounded_channel::<()>();
            let end_tx = go_tx.clone();
            tokio::select! {
                end = imapmail::idle::watch(account, auth, ping_tx) => {
                    tracing::info!("imap idle {host}: stopped ({end:?})");
                    if end == imapmail::idle::IdleEnd::Unsupported {
                        let _ = end_tx.send(Go::NoIdle);
                    }
                }
                () = debounce(ping_rx, go_tx) => {}
            }
        });
        let id2 = id.to_owned();
        let pump = cx.spawn(async move |this, cx| {
            while let Some(go) = go_rx.recv().await {
                let alive = this.update(cx, |s, cx| match go {
                    Go::Check => {
                        tracing::debug!("imap idle: new mail for {id2}");
                        s.push_check(&id2, cx);
                    }
                    Go::NoIdle => s.push.mark_no_idle(&id2),
                });
                if alive.is_err() || go == Go::NoIdle {
                    break;
                }
            }
        });
        self.push
            .live
            .insert(id.to_owned(), Watch { task, _pump: pump });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(host: &str, port: u16) -> imapmail::Account {
        imapmail::Account {
            address: "a@example.org".into(),
            name: String::new(),
            imap_host: host.into(),
            imap_port: port,
            smtp_host: host.into(),
            smtp_port: 587,
            username: "a".into(),
        }
    }

    #[test]
    fn no_idle_is_kept_per_server() {
        let mut p = Push::default();
        let a = account("imap.example.org", 993);
        p.specs.insert(
            "x".into(),
            (a.clone(), imapmail::Auth::Password("pw".into())),
        );
        assert!(!p.known_no_idle("x", &a));
        p.mark_no_idle("x");
        assert!(p.known_no_idle("x", &a));
        // other account, or the account moved to a other server: ask again
        assert!(!p.known_no_idle("y", &a));
        assert!(!p.known_no_idle("x", &account("mail.example.org", 993)));
        assert!(!p.known_no_idle("x", &account("imap.example.org", 143)));
    }

    #[test]
    fn a_ping_while_busy_gives_one_extra_check() {
        let mut p = Push::default();
        // nothing pinged: no extra check
        assert!(!p.take_dirty("x", false));
        p.dirty.insert("x".into());
        // still busy: the flag waits
        assert!(!p.take_dirty("x", true));
        assert!(p.take_dirty("x", false));
        // only once, the end of that check runs nothing more
        assert!(!p.take_dirty("x", false));
    }

    #[test]
    fn nothing_due_without_a_ping() {
        assert!(Debounce::default().due_at().is_none());
    }

    #[test]
    fn a_burst_gives_one_check_after_the_quiet() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        d.ping(t0);
        d.ping(t0 + Duration::from_millis(500));
        assert_eq!(d.due_at(), Some(t0 + Duration::from_millis(500) + QUIET));
        d.ran(t0 + Duration::from_secs(3));
        assert!(d.due_at().is_none());
    }

    #[test]
    fn endless_pings_still_check_after_max_wait() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        for s in 0..30 {
            d.ping(t0 + Duration::from_secs(s));
        }
        assert_eq!(d.due_at(), Some(t0 + MAX_WAIT));
    }

    #[test]
    fn two_checks_keep_a_gap() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        d.ran(t0);
        d.ping(t0);
        assert_eq!(d.due_at(), Some(t0 + MIN_GAP));
        let mut d = Debounce::default();
        d.ran(t0);
        d.ping(t0 + Duration::from_secs(60));
        assert_eq!(d.due_at(), Some(t0 + Duration::from_secs(60) + QUIET));
    }
}
