// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Connection statistics: bytes per open connection and the history of the whole
//! gateway. The relay only adds counts to a Meter, a tick every second moves them
//! into the history. Content is never looked at here.

mod history;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use session::remote::stats::{Bytes, ConnStat, GatewayStats};

pub use history::{DaysFile, History, Ring};

/// seconds the rate of a connection is the average of
const RATE_SECS: usize = 3;

/// The counters of one connection, the relay adds to them.
#[derive(Debug, Default)]
pub struct Meter {
    inn: AtomicU64,
    out: AtomicU64,
}

impl Meter {
    pub fn add_in(&self, n: usize) {
        self.inn.fetch_add(n as u64, Ordering::Relaxed);
    }

    pub fn add_out(&self, n: usize) {
        self.out.fetch_add(n as u64, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn snapshot_in(&self) -> u64 {
        self.inn.load(Ordering::Relaxed)
    }

    fn read(&self) -> Bytes {
        Bytes::new(self.inn.load(Ordering::Relaxed), self.out.load(Ordering::Relaxed))
    }
}

struct Live {
    user: String,
    label: String,
    peer: IpAddr,
    since: u64,
    meter: Arc<Meter>,
    /// what the meter said at the last tick
    seen: Bytes,
    recent: Ring<Bytes>,
}

impl Live {
    fn rate(&self) -> Bytes {
        let n = self.recent.len().max(1) as u64;
        let sum = self.recent.iter().fold(Bytes::default(), |a, b| a.plus(*b));
        Bytes::new(sum.inn / n, sum.out / n)
    }
}

struct Inner {
    live: BTreeMap<u64, Live>,
    history: History,
    /// counted by connections that closed before the next tick
    pending: Bytes,
    since_start: Bytes,
    served: u64,
}

pub struct Traffic {
    inner: Mutex<Inner>,
    started: u64,
    /// where the daily totals are kept, None in tests
    file: Option<PathBuf>,
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_of(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Traffic {
    /// Load the daily totals of a earlier run; a broken file is only a warning, the
    /// numbers are nice to have, never a reason not to start.
    pub fn load(file: Option<PathBuf>) -> Self {
        let now = unix_now();
        let days = file
            .as_ref()
            .and_then(|f| match std::fs::read(f) {
                Ok(data) => serde_json::from_slice::<DaysFile>(&data)
                    .map_err(|e| tracing::warn!("{}: {e}, the daily totals start again", f.display()))
                    .ok(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::warn!("cannot read {}: {e}", f.display());
                    None
                }
            })
            .map(|d| d.days)
            .unwrap_or_default();
        Self {
            inner: Mutex::new(Inner {
                live: BTreeMap::new(),
                history: History::with_days(days, now),
                pending: Bytes::default(),
                since_start: Bytes::default(),
                served: 0,
            }),
            started: now,
            file,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A browser connection starts; the relay counts into the meter.
    pub fn open(&self, id: u64, user: &str, label: &str, peer: IpAddr, since: SystemTime) -> Arc<Meter> {
        let meter = Arc::new(Meter::default());
        let mut inner = self.lock();
        inner.served += 1;
        inner.live.insert(
            id,
            Live {
                user: user.to_owned(),
                label: label.to_owned(),
                peer,
                since: unix_of(since),
                meter: meter.clone(),
                seen: Bytes::default(),
                recent: Ring::new(RATE_SECS),
            },
        );
        meter
    }

    /// The connection is gone; what it counted after the last tick still counts.
    pub fn close(&self, id: u64) {
        let mut inner = self.lock();
        if let Some(l) = inner.live.remove(&id) {
            let now = l.meter.read();
            let rest = Bytes::new(now.inn.saturating_sub(l.seen.inn), now.out.saturating_sub(l.seen.out));
            inner.pending = inner.pending.plus(rest);
        }
    }

    /// Once a second: move the counts into the history. True when the daily totals
    /// changed and a minute ended, then it is time to save them.
    pub fn tick(&self, now: u64) -> bool {
        let mut inner = self.lock();
        let mut delta = std::mem::take(&mut inner.pending);
        for l in inner.live.values_mut() {
            let m = l.meter.read();
            let d = Bytes::new(m.inn.saturating_sub(l.seen.inn), m.out.saturating_sub(l.seen.out));
            l.seen = m;
            l.recent.push(d);
            delta = delta.plus(d);
        }
        inner.since_start = inner.since_start.plus(delta);
        inner.history.record(now, delta);
        now.is_multiple_of(60) && inner.history.days_dirty
    }

    /// Write the daily totals (small, a few KB at most).
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let data = {
            let mut inner = self.lock();
            if !inner.history.days_dirty {
                return;
            }
            inner.history.days_dirty = false;
            DaysFile {
                days: inner.history.per_day(),
            }
        };
        let written = serde_json::to_vec(&data)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| crate::files::write_private(file, &bytes));
        if let Err(e) = written {
            tracing::warn!("cannot save the daily traffic: {e:#}");
        }
    }

    pub fn snapshot(&self, now: u64) -> GatewayStats {
        let inner = self.lock();
        let conns = inner
            .live
            .values()
            .map(|l| ConnStat {
                user: l.user.clone(),
                account: crate::logging::pseudo(&l.label),
                peer: l.peer.to_string(),
                since: l.since,
                bytes: l.meter.read(),
                rate: l.rate(),
            })
            .collect();
        GatewayStats {
            now,
            started: self.started,
            served: inner.served,
            conns,
            per_second: inner.history.per_second(),
            per_minute: inner.history.per_minute(),
            per_day: inner.history.per_day(),
            since_start: inner.since_start,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_700_000_040;

    fn ip() -> IpAddr {
        "fe80::1234:5678:9abc:def0".parse().unwrap()
    }

    #[test]
    fn counts_rates_and_closed_connections() {
        let t = Traffic::load(None);
        let m = t.open(1, "bart", "primary", ip(), SystemTime::now());
        m.add_in(100);
        m.add_out(1000);
        t.tick(T0);
        let s = t.snapshot(T0);
        assert_eq!(s.served, 1);
        assert_eq!(s.conns.len(), 1);
        let c = &s.conns[0];
        // the account as in the logs, never the id itself
        assert_eq!(c.account, crate::logging::pseudo("primary"));
        assert!(!serde_json::to_string(&s).unwrap().contains("primary"));
        assert_eq!(c.peer, "fe80::1234:5678:9abc:def0");
        assert_eq!(c.bytes, Bytes::new(100, 1000));
        assert_eq!(c.rate, Bytes::new(100, 1000));
        // bytes after the last tick of a closed connection are not lost
        m.add_out(5);
        t.close(1);
        t.tick(T0 + 1);
        let s = t.snapshot(T0 + 1);
        assert!(s.conns.is_empty());
        assert_eq!(s.since_start, Bytes::new(100, 1005));
        assert_eq!(*s.per_second.last().unwrap(), Bytes::new(0, 5));
        assert_eq!(s.today(), Bytes::new(100, 1005));
    }

    #[test]
    fn daily_totals_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("traffic.json");
        let t = Traffic::load(Some(file.clone()));
        let m = t.open(1, "bart", "primary", ip(), SystemTime::now());
        m.add_in(7);
        let now = unix_now();
        t.tick(now);
        t.save();
        let again = Traffic::load(Some(file.clone()));
        assert_eq!(again.snapshot(now).today(), Bytes::new(7, 0));
        // only numbers on disk, no account or address
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("primary") && !text.contains("bart") && !text.contains("fe80"), "{text}");
        // a broken file: start empty, no error
        std::fs::write(&file, "{nope").unwrap();
        assert!(Traffic::load(Some(file)).snapshot(now).per_day.is_empty());
    }

    #[test]
    fn many_connections_stay_bounded() {
        let t = Traffic::load(None);
        for i in 0..50 {
            t.open(i, "bart", &format!("acc{i}"), ip(), SystemTime::now()).add_in(1);
        }
        for s in 0..2000 {
            t.tick(T0 + s);
        }
        let s = t.snapshot(T0 + 2000);
        assert_eq!(s.conns.len(), 50);
        assert_eq!(s.per_second.len(), session::remote::stats::SECONDS);
        assert_eq!(s.per_minute.len(), session::remote::stats::MINUTES);
    }
}
