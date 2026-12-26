// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Failed sign-ins. Per client address and user name: 5 in 10 minutes locks that pair
//! out for 15 minutes, a next lock the same day takes twice as long (max 4 hours). The
//! same wrong password again (an old one kopermail keeps retrying) counts once, so it
//! can not lock the account on its own.
//! On top a limit for all addresses together: many wrong passwords from everywhere stop
//! new sign-ins for a while, from 1 minute up to 30. A address+user that signed in well
//! the last 30 days is not stopped by that one, so a guesser elsewhere does not lock
//! out the real user.
//! Locks, their count and the known pairs are kept in lockout.json (0600), a restart of
//! the gateway does not open them again.

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const MAX_FAILS: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
pub const LOCK: Duration = Duration::from_secs(15 * 60);
const MAX_LOCK: Duration = Duration::from_secs(4 * 60 * 60);
/// the count of locks is forgotten after a day without a new one
const STRIKE_MEMORY: Duration = Duration::from_secs(24 * 60 * 60);
/// wrong passwords of all addresses together within WINDOW before new ones must wait
pub const GLOBAL_MAX: usize = 30;
const GLOBAL_LOCK: Duration = Duration::from_secs(60);
const GLOBAL_MAX_LOCK: Duration = Duration::from_secs(30 * 60);
/// a good sign-in of a address+user counts this long for the global limit
const KNOWN_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// a known pair is written again only when its last write is older than this
const KNOWN_REFRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// pairs kept at most, a flood of new ones can not eat the memory
const MAX_TRACKED: usize = 4096;
const MAX_KNOWN: usize = 256;
/// a bigger lockout.json is not ours, it is ignored
const MAX_FILE: u64 = 1024 * 1024;

/// The client address as counted: v6 per /64, one machine gets a whole /64 easy. On a
/// `[::]` socket a v4 client comes in as ::ffff:a.b.c.d, all of those are in the same /64:
/// back to v4 first, else one of them locks out everybody.
pub(crate) fn net_of(ip: IpAddr) -> IpAddr {
    let ip = ip.to_canonical();
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            let bits = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(bits.into())
        }
    }
}

/// time between two moments, zero when the clock went back
fn since(now: SystemTime, then: SystemTime) -> Duration {
    now.duration_since(then).unwrap_or(Duration::ZERO)
}

/// base, twice that for the 2nd strike and so on, never above max
fn backoff(base: Duration, strikes: u32, max: Duration) -> Duration {
    let factor = 1u32 << strikes.saturating_sub(1).min(16);
    base.saturating_mul(factor).min(max)
}

/// The strike count for a new lock: one more when the last lock is recent.
fn next_strike(strikes: u32, last_lock: Option<SystemTime>, now: SystemTime) -> u32 {
    match last_lock {
        Some(t) if since(now, t) < STRIKE_MEMORY => strikes.saturating_add(1),
        _ => 1,
    }
}

fn to_unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn from_unix(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

type Key = (IpAddr, String);

#[derive(Debug, Default)]
struct Entry {
    /// when, and a hash of the wrong password
    fails: Vec<(SystemTime, u64)>,
    locked_until: Option<SystemTime>,
    strikes: u32,
    last_lock: Option<SystemTime>,
}

impl Entry {
    fn last_seen(&self) -> Option<SystemTime> {
        self.fails
            .iter()
            .map(|(t, _)| *t)
            .chain(self.last_lock)
            .max()
    }
}

#[derive(Debug, Default)]
struct Global {
    fails: VecDeque<SystemTime>,
    locked_until: Option<SystemTime>,
    strikes: u32,
    last_lock: Option<SystemTime>,
}

/// Which lock a wrong password started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locked {
    /// this address and user
    Pair(Duration),
    /// every address that did not sign in well before
    Global(Duration),
}

#[derive(Debug, Default)]
pub struct Lockout {
    map: HashMap<Key, Entry>,
    /// random per run, the hashes say nothing outside this process
    hasher: RandomState,
    global: Global,
    /// pairs with a good sign-in, and when
    known: HashMap<Key, SystemTime>,
    /// lockout.json, None in tests that keep it in memory
    file: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SavedPair {
    net: Option<IpAddr>,
    user: String,
    locked_until: Option<u64>,
    strikes: u32,
    last_lock: Option<u64>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SavedKnown {
    net: Option<IpAddr>,
    user: String,
    at: u64,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SavedGlobal {
    locked_until: Option<u64>,
    strikes: u32,
    last_lock: Option<u64>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    pairs: Vec<SavedPair>,
    known: Vec<SavedKnown>,
    global: SavedGlobal,
}

/// A lock end read from the file: never further away than the max, a clock that was
/// set wrong once can not lock someone out for a year.
fn clamp_until(secs: Option<u64>, now: SystemTime, max: Duration) -> Option<SystemTime> {
    secs.map(|s| from_unix(s).min(now + max))
}

impl Lockout {
    fn key(ip: IpAddr, user: &str) -> Key {
        (net_of(ip), user.to_owned())
    }

    /// The state from lockout.json, empty when there is none. A broken file is
    /// reported and ignored: the gateway must still start.
    pub fn load(path: PathBuf, now: SystemTime) -> Self {
        let mut l = Self {
            file: Some(path.clone()),
            ..Self::default()
        };
        let text = match std::fs::metadata(&path) {
            Err(_) => return l,
            Ok(m) if m.len() > MAX_FILE => {
                tracing::warn!("{} is too big, starting without old locks", path.display());
                return l;
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => {
                    tracing::warn!(
                        "cannot read {}: {e}, starting without old locks",
                        path.display()
                    );
                    return l;
                }
            },
        };
        let saved: Saved = match serde_json::from_str(&text) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(
                    "{} is broken ({e}), starting without old locks",
                    path.display()
                );
                return l;
            }
        };
        l.restore(saved, now);
        l
    }

    fn restore(&mut self, saved: Saved, now: SystemTime) {
        for p in saved.pairs.into_iter().take(MAX_TRACKED) {
            let Some(net) = p.net else { continue };
            let entry = Entry {
                fails: Vec::new(),
                locked_until: clamp_until(p.locked_until, now, MAX_LOCK),
                strikes: p.strikes.min(16),
                last_lock: p.last_lock.map(from_unix),
            };
            self.map.insert((net_of(net), p.user), entry);
        }
        for k in saved.known.into_iter().take(MAX_KNOWN) {
            let at = from_unix(k.at);
            if let Some(net) = k.net
                && since(now, at) < KNOWN_FOR
            {
                self.known.insert((net_of(net), k.user), at);
            }
        }
        self.global = Global {
            fails: VecDeque::new(),
            locked_until: clamp_until(saved.global.locked_until, now, GLOBAL_MAX_LOCK),
            strikes: saved.global.strikes.min(16),
            last_lock: saved.global.last_lock.map(from_unix),
        };
    }

    fn snapshot(&self) -> Saved {
        let pairs = self
            .map
            .iter()
            .filter(|(_, e)| e.last_lock.is_some())
            .map(|((net, user), e)| SavedPair {
                net: Some(*net),
                user: user.clone(),
                locked_until: e.locked_until.map(to_unix),
                strikes: e.strikes,
                last_lock: e.last_lock.map(to_unix),
            })
            .collect();
        let known = self
            .known
            .iter()
            .map(|((net, user), at)| SavedKnown {
                net: Some(*net),
                user: user.clone(),
                at: to_unix(*at),
            })
            .collect();
        Saved {
            pairs,
            known,
            global: SavedGlobal {
                locked_until: self.global.locked_until.map(to_unix),
                strikes: self.global.strikes,
                last_lock: self.global.last_lock.map(to_unix),
            },
        }
    }

    /// Write lockout.json. A failure only costs the locks after a restart.
    fn save(&self) {
        let Some(path) = &self.file else { return };
        let written = serde_json::to_vec(&self.snapshot())
            .map_err(anyhow::Error::from)
            .and_then(|data| crate::files::write_private(path, &data));
        if let Err(e) = written {
            tracing::warn!("cannot save the sign-in locks: {e:#}");
        }
    }

    fn is_known(&self, key: &Key, now: SystemTime) -> bool {
        self.known
            .get(key)
            .is_some_and(|at| since(now, *at) < KNOWN_FOR)
    }

    /// Somebody signed in from this address before.
    pub fn knows_address(&self, ip: IpAddr, now: SystemTime) -> bool {
        let net = net_of(ip);
        self.known.iter().any(|((of, _), at)| *of == net && since(now, *at) < KNOWN_FOR)
    }

    /// Some(time left) when this address may not try this user now.
    pub fn locked(&mut self, ip: IpAddr, user: &str, now: SystemTime) -> Option<Duration> {
        let key = Self::key(ip, user);
        if let Some(entry) = self.map.get_mut(&key) {
            match entry.locked_until {
                Some(until) if until > now => return Some(since(until, now).min(MAX_LOCK)),
                Some(_) => entry.locked_until = None,
                None => {}
            }
        }
        match self.global.locked_until {
            Some(until) if until > now && !self.is_known(&key, now) => {
                Some(since(until, now).min(GLOBAL_MAX_LOCK))
            }
            _ => None,
        }
    }

    /// A wrong password. Some when this one started a lock.
    pub fn fail(&mut self, ip: IpAddr, user: &str, pass: &str, now: SystemTime) -> Option<Locked> {
        let key = Self::key(ip, user);
        if self.map.len() >= MAX_TRACKED && !self.map.contains_key(&key) {
            self.make_room(now);
        }
        let hash = self.hasher.hash_one(pass);
        let entry = self.map.entry(key).or_default();
        entry.fails.retain(|(t, _)| since(now, *t) < WINDOW);
        if entry.fails.iter().any(|(_, h)| *h == hash) {
            return None;
        }
        entry.fails.push((now, hash));
        let mut started = None;
        if entry.fails.len() >= MAX_FAILS {
            entry.strikes = next_strike(entry.strikes, entry.last_lock, now);
            let lock = backoff(LOCK, entry.strikes, MAX_LOCK);
            entry.locked_until = Some(now + lock);
            entry.last_lock = Some(now);
            entry.fails.clear();
            started = Some(Locked::Pair(lock));
        }
        if let Some(g) = self.count_global(now) {
            started = started.or(Some(Locked::Global(g)));
        }
        if started.is_some() {
            self.save();
        }
        started
    }

    /// One more wrong password for the limit of all addresses together. Some(lock)
    /// when it started a global lock.
    fn count_global(&mut self, now: SystemTime) -> Option<Duration> {
        let g = &mut self.global;
        while g.fails.front().is_some_and(|t| since(now, *t) >= WINDOW) {
            g.fails.pop_front();
        }
        g.fails.push_back(now);
        if g.fails.len() < GLOBAL_MAX {
            return None;
        }
        g.strikes = next_strike(g.strikes, g.last_lock, now);
        let lock = backoff(GLOBAL_LOCK, g.strikes, GLOBAL_MAX_LOCK);
        g.locked_until = Some(now + lock);
        g.last_lock = Some(now);
        g.fails.clear();
        Some(lock)
    }

    /// A good sign-in clears the count of that pair and remembers it as known.
    pub fn success(&mut self, ip: IpAddr, user: &str, now: SystemTime) {
        let key = Self::key(ip, user);
        let had_lock = self.map.remove(&key).is_some_and(|e| e.last_lock.is_some());
        let fresh = self
            .known
            .get(&key)
            .is_some_and(|at| since(now, *at) < KNOWN_REFRESH);
        if !fresh {
            self.known.retain(|_, at| since(now, *at) < KNOWN_FOR);
            if self.known.len() >= MAX_KNOWN && !self.known.contains_key(&key) {
                // the oldest one goes
                let oldest = self
                    .known
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(k, _)| k.clone());
                if let Some(k) = oldest {
                    self.known.remove(&k);
                }
            }
            self.known.insert(key, now);
        }
        if had_lock || !fresh {
            self.save();
        }
    }

    /// First the expired ones; still full, then the oldest half that is not locked.
    /// Locked pairs stay, else a flood would open them again.
    fn make_room(&mut self, now: SystemTime) {
        self.map.retain(|_, e| {
            e.locked_until.is_some_and(|u| u > now)
                || e.last_lock.is_some_and(|t| since(now, t) < STRIKE_MEMORY)
                || e.fails.iter().any(|(t, _)| since(now, *t) < WINDOW)
        });
        if self.map.len() < MAX_TRACKED {
            return;
        }
        let mut open: Vec<(SystemTime, Key)> = self
            .map
            .iter()
            .filter(|(_, e)| e.locked_until.is_none_or(|u| u <= now))
            .map(|(k, e)| (e.last_seen().unwrap_or(now), k.clone()))
            .collect();
        open.sort_unstable_by_key(|(t, _)| *t);
        for (_, k) in open.into_iter().take(MAX_TRACKED / 2) {
            self.map.remove(&k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, n])
    }

    fn wrong(i: usize) -> String {
        format!("wrong password {i}")
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// lock the pair with MAX_FAILS different wrong passwords at t
    fn lock_pair(l: &mut Lockout, t: SystemTime) -> Option<Locked> {
        let mut last = None;
        for i in 0..MAX_FAILS {
            last = l.fail(ip(1), "bart", &wrong(i), t);
        }
        last
    }

    #[test]
    fn locks_after_five_and_opens_again() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        for i in 0..MAX_FAILS - 1 {
            assert_eq!(l.fail(ip(1), "bart", &wrong(i), t + secs(i as u64)), None);
            assert!(l.locked(ip(1), "bart", t).is_none());
        }
        assert_eq!(
            l.fail(ip(1), "bart", &wrong(99), t + secs(10)),
            Some(Locked::Pair(LOCK))
        );
        assert!(l.locked(ip(1), "bart", t + secs(11)).is_some());
        // a other address or a other user is not touched
        assert!(l.locked(ip(2), "bart", t).is_none());
        assert!(l.locked(ip(1), "anna", t).is_none());
        // after the lock time it may try again
        assert!(l.locked(ip(1), "bart", t + LOCK + secs(11)).is_none());
    }

    #[test]
    fn a_next_lock_the_same_day_takes_longer() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        assert_eq!(lock_pair(&mut l, t), Some(Locked::Pair(LOCK)));
        let t2 = t + LOCK + secs(1);
        assert_eq!(lock_pair(&mut l, t2), Some(Locked::Pair(LOCK * 2)));
        let left = l.locked(ip(1), "bart", t2 + secs(1)).unwrap();
        assert!(left > LOCK, "{left:?}");
        // never above the max
        assert_eq!(backoff(LOCK, 30, MAX_LOCK), MAX_LOCK);
        // a day later it starts at 15 minutes again
        let t3 = t2 + STRIKE_MEMORY + secs(1);
        assert_eq!(lock_pair(&mut l, t3), Some(Locked::Pair(LOCK)));
    }

    #[test]
    fn the_same_wrong_password_counts_once() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        for _ in 0..GLOBAL_MAX * 3 {
            assert_eq!(l.fail(ip(1), "bart", "old password", t), None);
        }
        assert!(l.locked(ip(1), "bart", t).is_none());
        assert!(l.locked(ip(9), "x", t).is_none(), "no global lock either");
    }

    #[test]
    fn v6_counts_per_64() {
        let a: IpAddr = "fd00:1:2:3::10".parse().unwrap();
        let b: IpAddr = "fd00:1:2:3:ffff::1".parse().unwrap();
        let c: IpAddr = "fd00:1:2:4::10".parse().unwrap();
        assert_eq!(net_of(a), net_of(b));
        assert_ne!(net_of(a), net_of(c));
    }

    #[test]
    fn v4_on_a_v6_socket_counts_per_address() {
        let a: IpAddr = "::ffff:192.0.2.1".parse().unwrap();
        let b: IpAddr = "::ffff:192.0.2.2".parse().unwrap();
        assert_ne!(net_of(a), net_of(b));
        assert_eq!(net_of(a), "192.0.2.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn an_address_that_signed_in_is_known() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        assert!(!l.knows_address(ip(1), t));
        l.success(ip(1), "bart", t);
        assert!(l.knows_address(ip(1), t) && !l.knows_address(ip(2), t));
        assert!(!l.knows_address(ip(1), t + KNOWN_FOR + Duration::from_secs(1)));
    }

    #[test]
    fn old_failures_fall_out_of_the_window() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        for i in 0..MAX_FAILS - 1 {
            l.fail(ip(1), "bart", &wrong(i), t);
        }
        assert_eq!(
            l.fail(ip(1), "bart", &wrong(99), t + WINDOW + secs(1)),
            None
        );
    }

    #[test]
    fn success_clears_only_its_pair() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        for i in 0..MAX_FAILS - 1 {
            l.fail(ip(1), "bart", &wrong(i), t);
            l.fail(ip(1), "anna", &wrong(i), t);
        }
        l.success(ip(1), "bart", t);
        assert_eq!(l.fail(ip(1), "bart", &wrong(50), t), None);
        assert!(l.fail(ip(1), "anna", &wrong(50), t).is_some());
    }

    #[test]
    fn many_addresses_start_a_global_lock_but_not_for_the_known_user() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        // the real user signed in before from its own address
        l.success(ip(1), "bart", t);
        let mut started = None;
        for n in 0..GLOBAL_MAX {
            // every guess from a other address, so no pair lock
            started = l.fail(IpAddr::from([10, 0, 0, n as u8]), "bart", &wrong(n), t);
        }
        assert_eq!(started, Some(Locked::Global(GLOBAL_LOCK)));
        assert!(
            l.locked(ip(200), "bart", t + secs(1)).is_some(),
            "a new address waits"
        );
        assert!(
            l.locked(ip(1), "bart", t + secs(1)).is_none(),
            "the known one does not"
        );
        assert!(
            l.locked(ip(200), "bart", t + GLOBAL_LOCK + secs(1))
                .is_none()
        );
    }

    #[test]
    fn locks_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lockout.json");
        let t = SystemTime::now();
        let mut l = Lockout::load(path.clone(), t);
        assert!(lock_pair(&mut l, t).is_some());
        l.success(ip(7), "anna", t);
        drop(l);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut again = Lockout::load(path.clone(), t + secs(5));
        let left = again.locked(ip(1), "bart", t + secs(5)).unwrap();
        assert!(left <= LOCK && left > LOCK - secs(10), "{left:?}");
        assert!(again.is_known(&Lockout::key(ip(7), "anna"), t + secs(5)));
        // the strike count came along: the next lock is longer
        let t2 = t + LOCK + secs(1);
        assert_eq!(lock_pair(&mut again, t2), Some(Locked::Pair(LOCK * 2)));
    }

    #[test]
    fn a_broken_or_wrong_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lockout.json");
        let t = SystemTime::now();
        std::fs::write(&path, "not json").unwrap();
        let mut l = Lockout::load(path.clone(), t);
        assert!(l.locked(ip(1), "bart", t).is_none());
        // a lock end far in the future (clock was wrong) is held to the max
        let far = to_unix(t) + 365 * 24 * 3600;
        let text = format!(
            r#"{{"pairs":[{{"net":"192.168.1.1","user":"bart","locked_until":{far},"strikes":1,"last_lock":{}}}]}}"#,
            to_unix(t)
        );
        std::fs::write(&path, text).unwrap();
        let mut l = Lockout::load(path, t);
        let left = l.locked(ip(1), "bart", t).unwrap();
        assert!(left <= MAX_LOCK, "{left:?}");
    }

    #[test]
    fn memory_stays_bounded_and_locks_survive() {
        let mut l = Lockout::default();
        let t = SystemTime::now();
        lock_pair(&mut l, t);
        for a in 0..=255u8 {
            for b in 0..=40u8 {
                l.fail(IpAddr::from([10, 0, a, b]), "x", "y", t);
            }
        }
        assert!(l.map.len() <= MAX_TRACKED);
        assert!(l.locked(ip(1), "bart", t).is_some());
    }
}
