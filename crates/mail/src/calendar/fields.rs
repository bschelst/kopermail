// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which field set the calendar view asks first. A set the server refused is skipped a
//! while, per host (work or personal outlook), and only when less fields did work.

use std::time::{Duration, Instant};

/// after this the full set is tried again, the server can know the field by then
pub(super) const RETRY_FULL_AFTER: Duration = Duration::from_secs(30 * 60);

/// The smaller set that worked after a refusal, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lowered {
    pub at: usize,
    pub since: Instant,
}

/// work and personal, the hosts that can differ in what they know
type Memo = [Option<Lowered>; 2];

#[cfg(not(test))]
static MEMO: std::sync::Mutex<Memo> = std::sync::Mutex::new([None, None]);
// per test thread, else the tests see each others refusals
#[cfg(test)]
thread_local! {
    static MEMO: std::cell::Cell<Memo> = const { std::cell::Cell::new([None, None]) };
}

#[cfg(not(test))]
fn with_memo<R>(f: impl FnOnce(&mut Memo) -> R) -> R {
    // a poisoned lock only holds a hint, go on with it
    let mut m = MEMO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut m)
}

#[cfg(test)]
fn with_memo<R>(f: impl FnOnce(&mut Memo) -> R) -> R {
    MEMO.with(|c| {
        let mut m = c.get();
        let r = f(&mut m);
        c.set(m);
        r
    })
}

/// The set to start with: the lowered one when it is still fresh, else the full one.
pub(super) fn first_set(memo: Option<Lowered>, now: Instant, last: usize) -> usize {
    match memo {
        Some(l) if now.saturating_duration_since(l.since) < RETRY_FULL_AFTER => l.at.min(last),
        _ => 0,
    }
}

/// What to keep after set `at` worked, when the load started at `first`.
pub(super) fn after_success(memo: Option<Lowered>, first: usize, at: usize, now: Instant) -> Option<Lowered> {
    if at == 0 {
        // the full set works (again), nothing to remember
        None
    } else if at != first {
        Some(Lowered { at, since: now })
    } else {
        // the same lowered set as before, the clock of the refusal keeps running
        memo
    }
}

pub(super) fn start_at(personal: bool, last: usize) -> usize {
    let now = Instant::now();
    with_memo(|m| first_set(m[usize::from(personal)], now, last))
}

pub(super) fn worked(personal: bool, first: usize, at: usize) {
    let now = Instant::now();
    with_memo(|m| {
        let slot = &mut m[usize::from(personal)];
        *slot = after_success(*slot, first, at, now);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lowered_set_expires_and_only_success_lowers_it() {
        let t0 = Instant::now();
        assert_eq!(first_set(None, t0, 2), 0);
        let low = after_success(None, 0, 2, t0);
        assert_eq!(low, Some(Lowered { at: 2, since: t0 }));
        assert_eq!(first_set(low, t0 + Duration::from_secs(60), 2), 2);
        // after the wait the full set is asked again
        assert_eq!(first_set(low, t0 + RETRY_FULL_AFTER, 2), 0);
        // the full set worked again: forgotten
        assert_eq!(after_success(low, 0, 0, t0 + RETRY_FULL_AFTER), None);
        // again the lowered one: the old time stays, it still expires
        assert_eq!(after_success(low, 2, 2, t0 + Duration::from_secs(600)), low);
        // a bad memo index is kept in range
        let wild = Some(Lowered { at: 9, since: t0 });
        assert_eq!(first_set(wild, t0, 2), 2);
    }
}
