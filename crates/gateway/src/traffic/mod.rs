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
/// seconds of the graph of one session on the phone, 16 bytes each
pub const GRAPH_SECS: usize = 300;
/// most users whose numbers are kept, a gateway has a hand full
const MAX_USERS: usize = 256;

/// The numbers of one user: kopermail gets only its own, an other user is none of
/// its business
#[derive(Default)]
struct PerUser {
    history: History,
    /// counted after the last tick, by this user's connections
    pending: Bytes,
    since_start: Bytes,
    served: u64,
}

/// The key of a user in the per-user numbers, also on disk: no name in the file
fn user_key(user: &str) -> String {
    crate::logging::pseudo(user)
}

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
        Bytes::new(
            self.inn.load(Ordering::Relaxed),
            self.out.load(Ordering::Relaxed),
        )
    }
}

struct Live {
    user: String,
    label: String,
    /// the name kopermail sent, only for the statistics, never in a log
    name: String,
    peer: IpAddr,
    since: u64,
    meter: Arc<Meter>,
    /// what the meter said at the last tick
    seen: Bytes,
    recent: Ring<Bytes>,
    /// per second, for the graph of the session
    graph: Ring<Bytes>,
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
    /// per user_key
    users: BTreeMap<String, PerUser>,
}

impl Inner {
    /// The numbers of a user, made when new. None when there are too many users.
    fn user_mut(&mut self, user: &str) -> Option<&mut PerUser> {
        let key = user_key(user);
        if !self.users.contains_key(&key) && self.users.len() >= MAX_USERS {
            return None;
        }
        Some(self.users.entry(key).or_default())
    }
}

fn conn_stat(l: &Live) -> ConnStat {
    ConnStat {
        user: l.user.clone(),
        account: crate::logging::pseudo(&l.label),
        peer: l.peer.to_string(),
        since: l.since,
        bytes: l.meter.read(),
        rate: l.rate(),
        name: l.name.clone(),
    }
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
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Traffic {
    /// Load the daily totals of a earlier run; a broken file is only a warning, the
    /// numbers are nice to have, never a reason not to start.
    pub fn load(file: Option<PathBuf>) -> Self {
        let now = unix_now();
        let saved = file
            .as_ref()
            .and_then(|f| match std::fs::read(f) {
                Ok(data) => serde_json::from_slice::<DaysFile>(&data)
                    .map_err(|e| {
                        tracing::warn!("{}: {e}, the daily totals start again", f.display())
                    })
                    .ok(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::warn!("cannot read {}: {e}", f.display());
                    None
                }
            })
            .unwrap_or_default();
        let users = saved
            .users
            .into_iter()
            .take(MAX_USERS)
            .map(|(key, days)| {
                let history = History::with_days(days, now);
                (
                    key,
                    PerUser {
                        history,
                        ..PerUser::default()
                    },
                )
            })
            .collect();
        Self {
            inner: Mutex::new(Inner {
                live: BTreeMap::new(),
                history: History::with_days(saved.days, now),
                pending: Bytes::default(),
                since_start: Bytes::default(),
                served: 0,
                users,
            }),
            started: now,
            file,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A browser connection starts; the relay counts into the meter.
    pub fn open(
        &self,
        id: u64,
        user: &str,
        label: &str,
        peer: IpAddr,
        since: SystemTime,
    ) -> Arc<Meter> {
        let meter = Arc::new(Meter::default());
        let mut inner = self.lock();
        inner.served += 1;
        if let Some(u) = inner.user_mut(user) {
            u.served += 1;
        }
        inner.live.insert(
            id,
            Live {
                user: user.to_owned(),
                label: label.to_owned(),
                name: String::new(),
                peer,
                since: unix_of(since),
                meter: meter.clone(),
                seen: Bytes::default(),
                recent: Ring::new(RATE_SECS),
                graph: Ring::new(GRAPH_SECS),
            },
        );
        meter
    }

    /// The name kopermail sent for this connection ("RackSpace on Bart-laptop").
    pub fn set_name(&self, id: u64, name: &str) {
        if let Some(l) = self.lock().live.get_mut(&id) {
            l.name = name.to_owned();
        }
    }

    /// The connection is gone; what it counted after the last tick still counts.
    pub fn close(&self, id: u64) {
        let mut inner = self.lock();
        if let Some(l) = inner.live.remove(&id) {
            let now = l.meter.read();
            let rest = Bytes::new(
                now.inn.saturating_sub(l.seen.inn),
                now.out.saturating_sub(l.seen.out),
            );
            inner.pending = inner.pending.plus(rest);
            if let Some(u) = inner.users.get_mut(&user_key(&l.user)) {
                u.pending = u.pending.plus(rest);
            }
        }
    }

    /// Once a second: move the counts into the history. True when the daily totals
    /// changed and a minute ended, then it is time to save them.
    pub fn tick(&self, now: u64) -> bool {
        let mut inner = self.lock();
        let Inner {
            live,
            history,
            pending,
            since_start,
            users,
            ..
        } = &mut *inner;
        let mut delta = std::mem::take(pending);
        for l in live.values_mut() {
            let m = l.meter.read();
            let d = Bytes::new(
                m.inn.saturating_sub(l.seen.inn),
                m.out.saturating_sub(l.seen.out),
            );
            l.seen = m;
            l.recent.push(d);
            l.graph.push(d);
            delta = delta.plus(d);
            if let Some(u) = users.get_mut(&user_key(&l.user)) {
                u.pending = u.pending.plus(d);
            }
        }
        *since_start = since_start.plus(delta);
        history.record(now, delta);
        // every user, also without traffic: its rings go on with zeros
        let mut users_dirty = false;
        for u in users.values_mut() {
            let d = std::mem::take(&mut u.pending);
            u.since_start = u.since_start.plus(d);
            u.history.record(now, d);
            users_dirty |= u.history.days_dirty;
        }
        now.is_multiple_of(60) && (history.days_dirty || users_dirty)
    }

    /// Write the daily totals (small, a few KB at most).
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let data = {
            let mut inner = self.lock();
            if !inner.history.days_dirty && !inner.users.values().any(|u| u.history.days_dirty) {
                return;
            }
            inner.history.days_dirty = false;
            for u in inner.users.values_mut() {
                u.history.days_dirty = false;
            }
            DaysFile {
                days: inner.history.per_day(),
                users: inner
                    .users
                    .iter()
                    .map(|(key, u)| (key.clone(), u.history.per_day()))
                    .filter(|(_, days)| !days.is_empty())
                    .collect(),
            }
        };
        let written = serde_json::to_vec(&data)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| crate::files::write_private(file, &bytes));
        if let Err(e) = written {
            tracing::warn!("cannot save the daily traffic: {e:#}");
        }
    }

    /// All users together: for the statistics window of the tray on windows and the
    /// screen of the android app (the admin of the gateway itself), and the tests.
    /// Kopermail only gets snapshot_for
    pub fn snapshot(&self, now: u64) -> GatewayStats {
        let inner = self.lock();
        let conns = inner.live.values().map(conn_stat).collect();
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

    /// What kopermail of `user` gets: its own connections and traffic, nothing of the
    /// other users of this gateway (no names, no addresses, no totals of all).
    pub fn snapshot_for(&self, user: &str, now: u64) -> GatewayStats {
        let inner = self.lock();
        let conns = inner
            .live
            .values()
            .filter(|l| l.user == user)
            .map(conn_stat)
            .collect();
        let empty = PerUser::default();
        let u = inner.users.get(&user_key(user)).unwrap_or(&empty);
        GatewayStats {
            now,
            started: self.started,
            served: u.served,
            conns,
            per_second: u.history.per_second(),
            per_minute: u.history.per_minute(),
            per_day: u.history.per_day(),
            since_start: u.since_start,
        }
    }
}

impl Traffic {
    /// One session (user and account pseudonym, as in ConnStat): its open connections
    /// and the bytes per second of them together, exactly GRAPH_SECS values with the
    /// newest last. Seconds before the connection count as zero.
    pub fn session(&self, user: &str, account: &str) -> (Vec<ConnStat>, Vec<Bytes>) {
        let inner = self.lock();
        let mut conns = Vec::new();
        let mut sum = vec![Bytes::default(); GRAPH_SECS];
        for l in inner.live.values() {
            let c = conn_stat(l);
            if c.user != user || c.account != account {
                continue;
            }
            // all rings got the same ticks, so they line up at the end
            let skip = GRAPH_SECS - l.graph.len().min(GRAPH_SECS);
            for (slot, b) in sum.iter_mut().skip(skip).zip(l.graph.iter()) {
                *slot = slot.plus(*b);
            }
            conns.push(c);
        }
        (conns, sum)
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
    fn the_sent_name_is_in_the_numbers() {
        let t = Traffic::load(None);
        t.open(1, "bart", "a17", ip(), SystemTime::now());
        assert_eq!(t.snapshot(T0).conns[0].name, "");
        t.set_name(1, "RackSpace on pc");
        assert_eq!(t.snapshot(T0).conns[0].name, "RackSpace on pc");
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
    fn session_graph_sums_its_connections_only() {
        let t = Traffic::load(None);
        let a = t.open(1, "bart", "primary", ip(), SystemTime::now());
        let other = t.open(2, "bart", "work", ip(), SystemTime::now());
        a.add_in(10);
        other.add_in(999);
        t.tick(T0);
        // a second connection of the same session, it starts later
        let b = t.open(3, "bart", "primary", ip(), SystemTime::now());
        a.add_out(1);
        b.add_out(2);
        t.tick(T0 + 1);
        let acct = crate::logging::pseudo("primary");
        let (conns, graph) = t.session("bart", &acct);
        assert_eq!(conns.len(), 2);
        assert_eq!(graph.len(), GRAPH_SECS);
        assert_eq!(graph[GRAPH_SECS - 2], Bytes::new(10, 0));
        assert_eq!(graph[GRAPH_SECS - 1], Bytes::new(0, 3));
        assert_eq!(graph[0], Bytes::default());
        // a other user with the same account name sees nothing of it
        let (none, _) = t.session("eve", &acct);
        assert!(none.is_empty());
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
        assert!(
            !text.contains("primary") && !text.contains("bart") && !text.contains("fe80"),
            "{text}"
        );
        // a broken file: start empty, no error
        std::fs::write(&file, "{nope").unwrap();
        assert!(Traffic::load(Some(file)).snapshot(now).per_day.is_empty());
    }

    #[test]
    fn a_user_only_sees_its_own_numbers() {
        let t = Traffic::load(None);
        t.open(1, "bart", "primary", ip(), SystemTime::now())
            .add_in(10);
        t.open(
            2,
            "anna",
            "work",
            "10.0.0.7".parse().unwrap(),
            SystemTime::now(),
        )
        .add_in(500);
        t.tick(T0);
        let bart = t.snapshot_for("bart", T0);
        assert_eq!(bart.conns.len(), 1);
        assert_eq!(bart.conns[0].user, "bart");
        assert_eq!(bart.served, 1);
        assert_eq!(bart.since_start, Bytes::new(10, 0));
        assert_eq!(bart.today(), Bytes::new(10, 0));
        // nothing of anna in it, not her name, address or bytes
        let text = serde_json::to_string(&bart).unwrap();
        assert!(
            !text.contains("anna") && !text.contains("10.0.0.7"),
            "{text}"
        );
        assert_eq!(t.snapshot_for("anna", T0).since_start, Bytes::new(500, 0));
        // a user without any connection gets an empty answer, no totals of the others
        let nobody = t.snapshot_for("piet", T0);
        assert!(nobody.conns.is_empty());
        assert_eq!(nobody.since_start, Bytes::default());
        assert_eq!(nobody.today(), Bytes::default());
        // the tray of the gateway (windows) still sees all
        assert_eq!(t.snapshot(T0).since_start, Bytes::new(510, 0));
    }

    #[test]
    fn per_user_days_survive_a_restart_without_names_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("traffic.json");
        let t = Traffic::load(Some(file.clone()));
        t.open(1, "bart", "primary", ip(), SystemTime::now())
            .add_in(7);
        let now = unix_now();
        t.tick(now);
        t.save();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("bart"), "{text}");
        let again = Traffic::load(Some(file));
        assert_eq!(again.snapshot_for("bart", now).today(), Bytes::new(7, 0));
        assert_eq!(again.snapshot_for("anna", now).today(), Bytes::default());
    }

    #[test]
    fn a_file_of_a_older_gateway_still_loads() {
        let d: DaysFile = serde_json::from_str(r#"{"days":[]}"#).unwrap();
        assert!(d.users.is_empty());
    }

    #[test]
    fn many_connections_stay_bounded() {
        let t = Traffic::load(None);
        for i in 0..50 {
            t.open(i, "bart", &format!("acc{i}"), ip(), SystemTime::now())
                .add_in(1);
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
