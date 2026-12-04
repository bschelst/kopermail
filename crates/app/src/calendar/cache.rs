// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar in the encrypted store, per account: its calendars and the events of
//! the last weeks or months looked at. They show at once, the server answer follows.
//! An other account that does not answer in time keeps its events from here.

use mail::calendar::{Calendar, Event};
use serde::{Deserialize, Serialize};

use crate::state::Shell;

/// ranges kept, the oldest looked at goes
const MAX_RANGES: usize = 12;
/// under the 8 MB of a kv value, a month of a busy calendar is far less
const MAX_BYTES: usize = 6 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalCache {
    pub calendars: Vec<Calendar>,
    /// (start, end, events), the newest at the end
    pub ranges: Vec<(i64, i64, Vec<Event>)>,
}

impl CalCache {
    pub fn events(&self, start: i64, end: i64) -> Option<&[Event]> {
        self.ranges
            .iter()
            .find(|(s, e, _)| (*s, *e) == (start, end))
            .map(|(_, _, ev)| ev.as_slice())
    }

    /// Keep a range, as the newest. Too many or too big: the oldest go.
    pub fn put(&mut self, start: i64, end: i64, events: Vec<Event>) {
        self.ranges.retain(|(s, e, _)| (*s, *e) != (start, end));
        self.ranges.push((start, end, events));
        while self.ranges.len() > MAX_RANGES {
            self.ranges.remove(0);
        }
    }

    /// The bytes to store, the oldest ranges dropped until it fits.
    pub fn fit_bytes(&mut self) -> Option<Vec<u8>> {
        loop {
            let b = serde_json::to_vec(self).ok()?;
            if b.len() <= MAX_BYTES {
                return Some(b);
            }
            if self.ranges.len() <= 1 {
                return None;
            }
            self.ranges.remove(0);
        }
    }
}

fn key(acct: &str) -> String {
    format!("cal:{acct}")
}

impl Shell {
    /// The cache from the store, once per account: after that it lives in memory and the
    /// store is only written. A switch of account starts a new CalState, so a new read.
    fn cal_cache(&mut self) -> &mut CalCache {
        let acct = self.active_id.clone();
        if self.cal.cache.as_ref().is_none_or(|(a, _)| *a != acct) {
            let loaded = self.read_cal_cache(&acct);
            self.cal.cache = Some((acct, loaded));
        }
        &mut self.cal.cache.get_or_insert_with(Default::default).1
    }

    fn read_cal_cache(&self, acct: &str) -> CalCache {
        let Some(store) = self.store_of(acct) else {
            return CalCache::default();
        };
        let blob = match store.lock() {
            Ok(st) => st.get_kv(&key(acct)),
            Err(_) => return CalCache::default(),
        };
        match blob {
            Ok(Some((b, _))) => serde_json::from_slice(&b).unwrap_or_default(),
            Ok(None) => CalCache::default(),
            Err(e) => {
                tracing::debug!("calendar cache not read: {e}");
                CalCache::default()
            }
        }
    }

    /// The cache in memory to the store. Too big: the oldest ranges go, also in memory.
    fn write_cal_cache(&mut self) {
        let acct = self.active_id.clone();
        let Some(store) = self.store_of(&acct) else {
            return;
        };
        let Some(bytes) = self.cal_cache().fit_bytes() else {
            tracing::debug!("calendar cache too big, not written");
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let out = store
            .lock()
            .map_err(|_| "store busy".to_owned())
            .and_then(|mut st| {
                st.put_kv(&key(&acct), &bytes, now)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = out {
            tracing::debug!("calendar cache not written: {e}");
        }
    }

    /// The cached events of the range on screen, while the server is asked.
    pub(super) fn show_cached_range(&mut self, start: i64, end: i64) -> bool {
        let no_calendars = self.cal.calendars.is_empty();
        let cache = self.cal_cache();
        let calendars =
            (no_calendars && !cache.calendars.is_empty()).then(|| cache.calendars.clone());
        let events = cache.events(start, end).map(<[Event]>::to_vec);
        if let Some(calendars) = calendars {
            self.cal.hidden = calendars
                .iter()
                .skip(super::CALENDARS_ON_AT_FIRST)
                .map(|c| c.id.clone())
                .collect();
            self.cal.calendars = calendars;
        }
        let Some(events) = events else {
            return false;
        };
        self.cal.all = events;
        self.cal.apply_filter();
        true
    }

    /// After a load: keep it. Accounts that gave nothing this time keep their cached
    /// events, in `events` too, so they do not drop out of the week.
    pub(super) fn keep_cal_range(
        &mut self,
        start: i64,
        end: i64,
        events: &mut Vec<Event>,
        missing: &[String],
    ) {
        let calendars = self.cal.calendars.clone();
        let cache = self.cal_cache();
        if !missing.is_empty()
            && let Some(old) = cache.events(start, end)
        {
            let keep = old.iter().filter(|e| {
                super::foreign_account(&e.calendar_id)
                    .is_some_and(|a| missing.iter().any(|m| m == a))
            });
            events.extend(keep.cloned());
            events.sort_by_key(|e| e.start);
        }
        cache.calendars = calendars;
        cache.put(start, end, events.clone());
        self.write_cal_cache();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str) -> Event {
        Event {
            id: id.into(),
            ..Event::default()
        }
    }

    #[test]
    fn the_cache_keeps_the_newest_ranges() {
        let mut c = CalCache::default();
        for i in 0..MAX_RANGES as i64 + 3 {
            c.put(i, i + 1, vec![ev("x")]);
        }
        assert_eq!(c.ranges.len(), MAX_RANGES);
        assert!(c.events(0, 1).is_none(), "the oldest went");
        c.put(5, 6, vec![ev("y")]);
        assert_eq!(c.events(5, 6).map(|e| e[0].id.as_str()), Some("y"));
        assert_eq!(
            c.ranges.last().map(|r| r.0),
            Some(5),
            "put again is the newest"
        );
        let b = c.fit_bytes().unwrap_or_default();
        let back: CalCache = serde_json::from_slice(&b).unwrap_or_default();
        assert_eq!(back, c);
    }
}
