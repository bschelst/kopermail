// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One sign-in window at a time on the gateway. Kopermail and teams that both wanted a
//! microsoft sign-in got two windows and two mfa prompts on the same time, and those
//! broke each other. A window now first takes the turn and keeps it till it is gone. A
//! turn held longer then `stale` counts as forgotten (a window kept open minimized), the
//! next one may go then. The same user+label may take its own turn over: that is the
//! same profile coming back, and its old connection is closed right after by claim_slot.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

/// a waiter looks again at least this often, a stale turn frees nothing by itself
const RECHECK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct SignInTurn {
    /// who has the turn, for which user+label and since when
    held: Mutex<Option<Held>>,
    next: AtomicU64,
    freed: Notify,
}

struct Held {
    id: u64,
    owner: String,
    since: Instant,
}

/// The turn, given back when dropped.
pub struct TurnGuard {
    turn: Arc<SignInTurn>,
    id: u64,
}

impl SignInTurn {
    /// The turn when it is free, stale at `now` or held by the same `owner`.
    fn try_take(&self, owner: &str, now: Instant, stale: Duration) -> Option<u64> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = held.as_ref()
            && h.owner != owner
            && now.saturating_duration_since(h.since) < stale
        {
            return None;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        *held = Some(Held { id, owner: owner.to_owned(), since: now });
        Some(id)
    }

    fn give_back(&self, id: u64) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        // a turn taken over as stale is not ours anymore
        if held.as_ref().is_some_and(|h| h.id == id) {
            *held = None;
            drop(held);
            self.freed.notify_waiters();
        }
    }

    /// Wait at most `wait` for the turn. `owner` is the user+label of the profile.
    /// None: still busy, the caller tells the client.
    pub async fn take(
        self: &Arc<Self>,
        owner: &str,
        wait: Duration,
        stale: Duration,
    ) -> Option<TurnGuard> {
        let end = tokio::time::Instant::now() + wait;
        loop {
            // listen before looking, else a give_back between the two is missed
            let freed = self.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            if let Some(id) = self.try_take(owner, Instant::now(), stale) {
                return Some(TurnGuard { turn: Arc::clone(self), id });
            }
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            let _ = tokio::time::timeout(left.min(RECHECK), freed).await;
        }
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.turn.give_back(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(300);

    #[tokio::test]
    async fn a_second_window_waits_for_the_first() {
        let turn = Arc::new(SignInTurn::default());
        let first = turn.take("a", Duration::ZERO, LONG).await;
        assert!(first.is_some());
        assert!(turn.take("b", Duration::from_millis(50), LONG).await.is_none());
        let waiter = {
            let turn = Arc::clone(&turn);
            tokio::spawn(async move { turn.take("b", Duration::from_secs(5), LONG).await.is_some() })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(first);
        assert!(waiter.await.unwrap());
    }

    #[tokio::test]
    async fn a_forgotten_turn_goes_stale() {
        let turn = Arc::new(SignInTurn::default());
        let _kept = turn.take("a", Duration::ZERO, LONG).await.unwrap();
        // with a tiny stale time the held turn counts as forgotten
        let next = turn.take("b", Duration::ZERO, Duration::ZERO).await;
        assert!(next.is_some());
    }

    #[test]
    fn an_old_guard_does_not_free_the_new_turn() {
        let turn = SignInTurn::default();
        let now = Instant::now();
        let old = turn.try_take("a", now, LONG).unwrap();
        let new = turn.try_take("a", now + LONG, LONG).unwrap();
        turn.give_back(old);
        assert!(turn.try_take("b", now + LONG, LONG).is_none());
        turn.give_back(new);
        assert!(turn.try_take("a", now + LONG, LONG).is_some());
    }

    #[tokio::test]
    async fn the_same_profile_takes_its_own_turn_over() {
        let turn = Arc::new(SignInTurn::default());
        let old = turn.take("bart/kopermail", Duration::ZERO, LONG).await.unwrap();
        // same user+label comes back, no wait on itself
        let new = turn.take("bart/kopermail", Duration::ZERO, LONG).await;
        assert!(new.is_some());
        // the old one closing later does not free the turn of the new one
        drop(old);
        assert!(turn.take("bart/teams", Duration::ZERO, LONG).await.is_none());
    }
}
