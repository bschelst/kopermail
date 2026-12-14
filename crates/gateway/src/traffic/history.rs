// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The throughput history in fixed rings: per second for 10 minutes, per minute for
//! 24 hours, per day for 30 days. Only byte counts, never what went through.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use session::remote::stats::{Bytes, DAYS, DayTotal, MINUTES, SECONDS};

const DAY_SECS: u64 = 86_400;

/// A queue that drops its oldest item when full, so memory stays fixed.
#[derive(Debug, Clone)]
pub struct Ring<T> {
    items: VecDeque<T>,
    cap: usize,
}

impl<T: Clone> Ring<T> {
    pub fn new(cap: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(cap),
            cap,
        }
    }

    pub fn push(&mut self, v: T) {
        if self.items.len() == self.cap {
            self.items.pop_front();
        }
        self.items.push_back(v);
    }

    pub fn back_mut(&mut self) -> Option<&mut T> {
        self.items.back_mut()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter()
    }
}

/// What lands on disk: only the daily totals.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DaysFile {
    pub days: Vec<DayTotal>,
    /// the same per user, under the pseudonym of the name (never the name itself).
    /// A file of a older gateway has none
    #[serde(default)]
    pub users: std::collections::BTreeMap<String, Vec<DayTotal>>,
}

pub struct History {
    secs: Ring<Bytes>,
    mins: Ring<Bytes>,
    cur_min: Bytes,
    days: Ring<DayTotal>,
    last_sec: Option<u64>,
    /// days changed since the last save
    pub days_dirty: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            secs: Ring::new(SECONDS),
            mins: Ring::new(MINUTES),
            cur_min: Bytes::default(),
            days: Ring::new(DAYS),
            last_sec: None,
            days_dirty: false,
        }
    }
}

/// `v` with zeros in front up to `n` long.
fn padded(v: impl Iterator<Item = Bytes>, len: usize, n: usize) -> Vec<Bytes> {
    let mut out = vec![Bytes::default(); n.saturating_sub(len)];
    out.extend(v);
    out
}

impl History {
    /// Start with the days of a earlier run, the ones in the last 30 days only.
    pub fn with_days(mut saved: Vec<DayTotal>, now: u64) -> Self {
        let today = now / DAY_SECS;
        saved.retain(|d| d.day <= today && d.day + DAYS as u64 > today);
        saved.sort_by_key(|d| d.day);
        saved.dedup_by_key(|d| d.day);
        let mut h = Self::default();
        for d in saved {
            h.days.push(d);
        }
        h
    }

    /// Bytes that went through in second `sec` (unix). Seconds that were skipped
    /// (a sleep, a busy machine) count as zero. A clock that went back adds to the
    /// last second, the rings never go back.
    pub fn record(&mut self, sec: u64, delta: Bytes) {
        match self.last_sec {
            Some(last) if sec <= last => match self.secs.back_mut() {
                Some(b) => *b = b.plus(delta),
                None => self.secs.push(delta),
            },
            Some(last) => {
                let (from_min, to_min) = (last / 60, sec / 60);
                if to_min > from_min {
                    self.mins.push(self.cur_min);
                    self.cur_min = Bytes::default();
                    // a ring never takes more than its size, so a long sleep stays cheap
                    for _ in 0..(to_min - from_min - 1).min(MINUTES as u64) {
                        self.mins.push(Bytes::default());
                    }
                }
                for _ in 0..(sec - last - 1).min(SECONDS as u64) {
                    self.secs.push(Bytes::default());
                }
                self.secs.push(delta);
                self.last_sec = Some(sec);
            }
            None => {
                self.secs.push(delta);
                self.last_sec = Some(sec);
            }
        }
        self.cur_min = self.cur_min.plus(delta);
        self.add_day(sec / DAY_SECS, delta);
    }

    fn add_day(&mut self, day: u64, delta: Bytes) {
        match self.days.back_mut() {
            // same day, or the clock went back a day: on the newest one
            Some(d) if d.day >= day => {
                if delta.total() > 0 {
                    d.bytes = d.bytes.plus(delta);
                    self.days_dirty = true;
                }
            }
            _ => {
                self.days.push(DayTotal { day, bytes: delta });
                self.days_dirty = true;
            }
        }
    }

    /// Exactly SECONDS values, the last one is the newest second.
    pub fn per_second(&self) -> Vec<Bytes> {
        padded(self.secs.iter().copied(), self.secs.len(), SECONDS)
    }

    /// Exactly MINUTES values, the last one is the minute that runs now.
    pub fn per_minute(&self) -> Vec<Bytes> {
        let done = self.mins.len().min(MINUTES - 1);
        let skip = self.mins.len() - done;
        let list = self
            .mins
            .iter()
            .skip(skip)
            .copied()
            .chain(std::iter::once(self.cur_min));
        padded(list, done + 1, MINUTES)
    }

    pub fn per_day(&self) -> Vec<DayTotal> {
        self.days.iter().copied().collect()
    }

    #[cfg(test)]
    pub fn newest_day(&self) -> Option<DayTotal> {
        self.days.iter().last().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_700_000_000 - 1_700_000_000 % 60;

    #[test]
    fn ring_stays_bounded() {
        let mut r = Ring::new(3);
        for i in 0..10 {
            r.push(i);
        }
        assert_eq!(r.iter().copied().collect::<Vec<_>>(), vec![7, 8, 9]);
    }

    #[test]
    fn seconds_minutes_and_days_add_up() {
        let mut h = History::default();
        for s in 0..120 {
            h.record(T0 + s, Bytes::new(1, 2));
        }
        let secs = h.per_second();
        assert_eq!(secs.len(), SECONDS);
        assert_eq!(secs.iter().filter(|b| b.inn == 1).count(), 120);
        let mins = h.per_minute();
        assert_eq!(mins.len(), MINUTES);
        // one minute closed, the running one has its 60 seconds too
        assert_eq!(mins[MINUTES - 2], Bytes::new(60, 120));
        assert_eq!(mins[MINUTES - 1], Bytes::new(60, 120));
        assert_eq!(mins[MINUTES - 3], Bytes::default());
        assert_eq!(h.newest_day().unwrap().bytes, Bytes::new(120, 240));
    }

    #[test]
    fn a_gap_is_zeros_and_a_long_sleep_is_cheap() {
        let mut h = History::default();
        h.record(T0, Bytes::new(5, 5));
        h.record(T0 + 3, Bytes::new(7, 7));
        let secs = h.per_second();
        assert_eq!(
            &secs[SECONDS - 4..],
            &[
                Bytes::new(5, 5),
                Bytes::default(),
                Bytes::default(),
                Bytes::new(7, 7)
            ]
        );
        // a week asleep: the rings are just full of zeros
        h.record(T0 + 7 * 86_400, Bytes::new(1, 0));
        assert_eq!(h.per_second().len(), SECONDS);
        assert_eq!(h.per_minute().iter().filter(|b| b.total() > 0).count(), 1);
    }

    #[test]
    fn a_clock_going_back_adds_to_the_last_second() {
        let mut h = History::default();
        h.record(T0 + 10, Bytes::new(1, 1));
        h.record(T0 + 5, Bytes::new(2, 2));
        assert_eq!(*h.per_second().last().unwrap(), Bytes::new(3, 3));
    }

    #[test]
    fn days_roll_and_old_ones_are_dropped() {
        let mut h = History::default();
        for d in 0..40 {
            h.record(T0 + d * 86_400, Bytes::new(d, 0));
        }
        let days = h.per_day();
        assert_eq!(days.len(), DAYS);
        assert_eq!(days.last().unwrap().bytes.inn, 39);
        // saved days from long ago and from the future are left out
        let now = T0 + 100 * 86_400;
        let today = now / 86_400;
        let saved = vec![
            DayTotal {
                day: today - 40,
                bytes: Bytes::new(1, 1),
            },
            DayTotal {
                day: today - 2,
                bytes: Bytes::new(2, 2),
            },
            DayTotal {
                day: today + 3,
                bytes: Bytes::new(3, 3),
            },
        ];
        let h = History::with_days(saved, now);
        assert_eq!(h.per_day().len(), 1);
        assert_eq!(h.per_day()[0].day, today - 2);
    }
}
