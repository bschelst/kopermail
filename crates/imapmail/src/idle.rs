// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Push for new mail over IMAP IDLE (RFC 2177): a own connection that only watches the
//! Inbox, so the normal requests never wait on it. The server says EXISTS or RECENT
//! when a mail comes in, then a ping goes to the app, the app does its inbox check.
//! Without IDLE in the capabilities it stops at once, the polling stays as it was.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::{MailboxDatum, Response};
use async_imap::types::{Capability, UnsolicitedResponse};
use tokio::sync::mpsc::UnboundedSender;

use crate::auth::Auth;
use crate::conn::{Account, Session, connect};

/// IDLE is ended and sent again after this, RFC 2177 says at least every 29 minutes
pub const REISSUE: Duration = Duration::from_secs(25 * 60);
/// one command (capability, examine, idle start and done) may take this long
const STEP_WAIT: Duration = Duration::from_secs(60);
/// the first wait after a error, doubled each time up to MAX_BACKOFF
const FIRST_BACKOFF: Duration = Duration::from_secs(10);
const MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// a IDLE that held this long shows the connection really works
const PROVEN_IDLE: Duration = Duration::from_secs(60);

/// How the watcher ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEnd {
    /// the server has no IDLE, the normal polling does the work
    Unsupported,
    /// nobody listens anymore (account gone, app closing)
    Stopped,
}

/// Has the server IDLE in its capability list? Atoms are compared without case.
pub fn has_idle<'a>(atoms: impl IntoIterator<Item = &'a str>) -> bool {
    atoms.into_iter().any(|a| a.eq_ignore_ascii_case("IDLE"))
}

/// How long to wait after the `n`th error in a row (1 is the first): 10 s, 20 s, 40 s ...
/// and never more then 15 minutes.
pub fn backoff(n: u32) -> Duration {
    let shift = n.saturating_sub(1).min(16);
    FIRST_BACKOFF
        .checked_mul(1u32 << shift)
        .unwrap_or(MAX_BACKOFF)
        .min(MAX_BACKOFF)
}

/// May the backoff start over after this IDLE? Only when it did really work: it held
/// a minute, the server sent data, or it ended with a clean DONE. A server that takes
/// the login but drops IDLE at once so keeps the growing wait, no login every 10 s.
pub fn idle_proved(lasted: Duration, got_data: bool, clean_done: bool) -> bool {
    clean_done || got_data || lasted >= PROVEN_IDLE
}

/// a new mail in the selected box: EXISTS (the count grew) or RECENT
fn is_new_mail(r: &Response<'_>) -> bool {
    matches!(
        r,
        Response::MailboxData(MailboxDatum::Exists(_) | MailboxDatum::Recent(_))
    )
}

/// Watch the Inbox until the receiver of `ping` is gone or the server has no IDLE.
/// Errors (connection lost, login refused) are retried with a growing wait.
pub async fn watch(account: Account, auth: Auth, ping: UnboundedSender<()>) -> IdleEnd {
    let mut errors: u32 = 0;
    // after a lost connection mail can have come in, the very first start not: the
    // app does its own sync then
    let mut reconnect = false;
    loop {
        if ping.is_closed() {
            return IdleEnd::Stopped;
        }
        match round(&account, &auth, &ping, &mut errors, reconnect).await {
            Ok(end) => return end,
            Err(e) => {
                reconnect = true;
                errors = errors.saturating_add(1);
                let wait = backoff(errors);
                tracing::info!(
                    "imap idle {}: {e:#}, again in {}s",
                    account.imap_host,
                    wait.as_secs()
                );
                // a ping that goes nowhere ends the wait early: no reason to stay
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = ping.closed() => return IdleEnd::Stopped,
                }
            }
        }
    }
}

async fn step<T, E>(what: &str, f: impl std::future::Future<Output = Result<T, E>>) -> Result<T>
where
    E: std::error::Error + Send + Sync + 'static,
{
    tokio::time::timeout(STEP_WAIT, f)
        .await
        .with_context(|| format!("no answer on {what} in time"))?
        .with_context(|| format!("{what} failed"))
}

/// One connection: log in, check IDLE, then idle on the Inbox until a error.
/// `catch_up`: after a reconnect, one ping once the first IDLE runs.
async fn round(
    account: &Account,
    auth: &Auth,
    ping: &UnboundedSender<()>,
    errors: &mut u32,
    mut catch_up: bool,
) -> Result<IdleEnd> {
    // a server or google that never answers does not hang the watcher
    let login = tokio::time::timeout(STEP_WAIT, auth.login())
        .await
        .context("no answer on the sign-in in time")??;
    let connected = tokio::time::timeout(STEP_WAIT, connect(account, &login))
        .await
        .context("no answer on connect and login in time")
        .and_then(|r| r);
    let mut s = match connected {
        Ok(s) => s,
        Err(e) => {
            // a refused google token: the next try asks a fresh one
            auth.forget_token().await;
            return Err(e);
        }
    };
    let caps = step("CAPABILITY", s.capabilities()).await?;
    let atoms: Vec<String> = caps
        .iter()
        .filter_map(|c| match c {
            Capability::Atom(a) => Some(a.to_string()),
            _ => None,
        })
        .collect();
    if !has_idle(atoms.iter().map(String::as_str)) {
        let _ = tokio::time::timeout(STEP_WAIT, s.logout()).await;
        return Ok(IdleEnd::Unsupported);
    }
    // read-only: the watcher never changes a flag
    step("EXAMINE INBOX", s.examine("INBOX")).await?;
    while s.unsolicited_responses.try_recv().is_ok() {}
    loop {
        let (got, proved) = idle_once(s, ping, catch_up).await;
        catch_up = false;
        // only a IDLE that worked starts the backoff over, not the login alone
        if proved {
            *errors = 0;
        }
        s = got?;
        if ping.is_closed() {
            let _ = tokio::time::timeout(STEP_WAIT, s.logout()).await;
            return Ok(IdleEnd::Stopped);
        }
    }
}

/// One IDLE of at most REISSUE, then DONE. Gives the session back for the next one,
/// and if this IDLE did really work (see idle_proved).
async fn idle_once(
    s: Session,
    ping: &UnboundedSender<()>,
    catch_up: bool,
) -> (Result<Session>, bool) {
    let mut h = s.idle();
    if let Err(e) = step("IDLE", h.init()).await {
        return (Err(e), false);
    }
    let started = Instant::now();
    if catch_up {
        // watching again: what came in during the outage gets a check
        let _ = ping.send(());
    }
    let mut got_data = false;
    let mut broke = None;
    loop {
        let left = REISSUE.saturating_sub(started.elapsed());
        if left.is_zero() || ping.is_closed() {
            break;
        }
        // the timeout of the crate starts over at each keepalive of the server, this
        // outer one does not, so IDLE is really sent again within REISSUE
        let (wait, stop) = h.wait_with_timeout(left);
        let got = tokio::time::timeout(left, wait).await;
        drop(stop);
        match got {
            Err(_) => break,
            Ok(Err(e)) => {
                broke = Some(anyhow::Error::new(e).context("the idle connection broke"));
                break;
            }
            Ok(Ok(IdleResponse::Timeout)) => break,
            // also when the server closed the stream, DONE below finds that out
            Ok(Ok(IdleResponse::ManualInterrupt)) => break,
            Ok(Ok(IdleResponse::NewData(d))) => {
                got_data = true;
                if is_new_mail(d.parsed()) && ping.send(()).is_err() {
                    break;
                }
            }
        }
    }
    let lasted = started.elapsed();
    if let Some(e) = broke {
        return (Err(e), idle_proved(lasted, got_data, false));
    }
    let s = match step("DONE", h.done()).await {
        Ok(s) => s,
        Err(e) => return (Err(e), idle_proved(lasted, got_data, false)),
    };
    // what came in between DONE and its OK
    let mut fresh = false;
    while let Ok(u) = s.unsolicited_responses.try_recv() {
        fresh |= matches!(
            u,
            UnsolicitedResponse::Exists(_) | UnsolicitedResponse::Recent(_)
        );
    }
    if fresh {
        let _ = ping.send(());
    }
    (Ok(s), idle_proved(lasted, got_data, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_in_the_capabilities() {
        assert!(has_idle(["IMAP4rev1", "IDLE", "UIDPLUS"]));
        assert!(has_idle(["imap4rev1", "idle"]));
        assert!(!has_idle(["IMAP4rev1", "IDLEX", "MOVE"]));
        assert!(!has_idle(std::iter::empty::<&str>()));
    }

    #[test]
    fn backoff_grows_and_stops_at_the_cap() {
        assert_eq!(backoff(0), Duration::from_secs(10));
        assert_eq!(backoff(1), Duration::from_secs(10));
        assert_eq!(backoff(2), Duration::from_secs(20));
        assert_eq!(backoff(3), Duration::from_secs(40));
        assert_eq!(backoff(7), Duration::from_secs(640));
        assert_eq!(backoff(8), MAX_BACKOFF);
        assert_eq!(backoff(u32::MAX), MAX_BACKOFF);
    }

    #[test]
    fn only_a_working_idle_resets_the_backoff() {
        let short = Duration::from_secs(2);
        // login ok but IDLE dropped at once: the wait keeps growing
        assert!(!idle_proved(Duration::ZERO, false, false));
        assert!(!idle_proved(short, false, false));
        assert!(!idle_proved(
            PROVEN_IDLE - Duration::from_millis(1),
            false,
            false
        ));
        // held a minute, data from the server, or a clean DONE
        assert!(idle_proved(PROVEN_IDLE, false, false));
        assert!(idle_proved(short, true, false));
        assert!(idle_proved(short, false, true));
    }

    #[test]
    fn reissue_before_the_rfc_limit() {
        assert!(REISSUE <= Duration::from_secs(29 * 60));
        assert!(REISSUE <= Duration::from_secs(25 * 60));
    }

    #[test]
    fn only_exists_and_recent_are_new_mail() {
        assert!(is_new_mail(&Response::MailboxData(MailboxDatum::Exists(3))));
        assert!(is_new_mail(&Response::MailboxData(MailboxDatum::Recent(1))));
        assert!(!is_new_mail(&Response::Expunge(2)));
    }
}
