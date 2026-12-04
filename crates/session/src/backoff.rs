// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Wait longer after each failed start of something (the render browser), so a broken
//! setup does not start a browser again on every click.

use std::time::{Duration, Instant};

const FIRST: Duration = Duration::from_secs(5);
const MAX: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Default, Clone)]
pub struct Backoff {
    fails: u32,
    until: Option<Instant>,
}

impl Backoff {
    /// May it be tried at `now`?
    pub fn ready(&self, now: Instant) -> bool {
        self.until.is_none_or(|u| now >= u)
    }

    /// Time left before the next try, zero when ready.
    pub fn left(&self, now: Instant) -> Duration {
        self.until
            .map(|u| u.saturating_duration_since(now))
            .unwrap_or_default()
    }

    /// One more failure: returns the wait before the next try (5 s, 10 s, ... max 5 min).
    pub fn failed(&mut self, now: Instant) -> Duration {
        self.fails = self.fails.saturating_add(1);
        let shift = (self.fails - 1).min(16);
        let wait = FIRST.saturating_mul(1u32 << shift).min(MAX);
        self.until = Some(now + wait);
        wait
    }

    /// It worked, start over.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_and_stop_at_max() {
        let t = Instant::now();
        let mut b = Backoff::default();
        assert!(b.ready(t));
        let waits: Vec<u64> = (0..10).map(|_| b.failed(t).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300, 300, 300]);
        // many many fails do not overflow
        for _ in 0..100 {
            b.failed(t);
        }
        assert_eq!(b.left(t), MAX);
    }

    #[test]
    fn blocks_until_the_wait_is_over_and_reset_clears() {
        let t = Instant::now();
        let mut b = Backoff::default();
        b.failed(t);
        assert!(!b.ready(t + Duration::from_secs(4)));
        assert!(b.ready(t + Duration::from_secs(5)));
        assert_eq!(b.left(t + Duration::from_secs(2)), Duration::from_secs(3));
        b.reset();
        assert!(b.ready(t));
        assert_eq!(b.failed(t), FIRST);
    }
}
