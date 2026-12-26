// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the gateway is doing right now, for the tray: listening or not, and the open
//! connections. The server writes it, the tray reads a snapshot when it changes.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::SystemTime;

use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Starting,
    Listening(SocketAddr),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnInfo {
    pub id: u64,
    pub user: String,
    pub label: String,
    /// "RackSpace on Bart-laptop" as kopermail sent it, empty: none. Never in a log
    pub name: String,
    pub peer: SocketAddr,
    pub since: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub health: Health,
    pub conns: Vec<ConnInfo>,
    /// the last connection that went wrong, for the tray
    pub last_error: Option<String>,
}

/// What `claim` found.
#[derive(Debug)]
pub enum Claim {
    Added(u64, watch::Receiver<bool>),
    /// this profile is open in that connection
    Busy(u64),
    Full,
    Closed,
}

struct Inner {
    health: Health,
    last_error: Option<String>,
    /// shutting down: no new connections
    closed: bool,
    next_id: u64,
    /// the info and the switch that stops that connection
    conns: BTreeMap<u64, (ConnInfo, watch::Sender<bool>)>,
}

pub struct Status {
    inner: Mutex<Inner>,
    /// a counter that goes up on every change, the tray waits on it
    changed: watch::Sender<u64>,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                health: Health::Starting,
                last_error: None,
                closed: false,
                next_id: 1,
                conns: BTreeMap::new(),
            }),
            changed: watch::Sender::new(0),
        }
    }
}

impl Status {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub fn set_health(&self, health: Health) {
        self.lock().health = health;
        self.bump();
    }

    pub fn set_error(&self, text: String) {
        self.lock().last_error = Some(text);
        self.bump();
    }

    /// Take a slot for this profile, all checks under one lock so two connections at
    /// the same time can not both get it. The receiver turns true when it must stop.
    pub fn claim(&self, user: &str, label: &str, peer: SocketAddr, max: usize) -> Claim {
        let claim = {
            let mut inner = self.lock();
            if inner.closed {
                return Claim::Closed;
            }
            if let Some((c, _)) = inner
                .conns
                .values()
                .find(|(c, _)| c.user == user && c.label == label)
            {
                return Claim::Busy(c.id);
            }
            if inner.conns.len() >= max {
                return Claim::Full;
            }
            let (stop_tx, stop_rx) = watch::channel(false);
            let id = inner.next_id;
            inner.next_id += 1;
            let info = ConnInfo {
                id,
                user: user.to_owned(),
                label: label.to_owned(),
                name: String::new(),
                peer,
                since: SystemTime::now(),
            };
            inner.conns.insert(id, (info, stop_tx));
            Claim::Added(id, stop_rx)
        };
        self.bump();
        claim
    }

    /// The name kopermail sent for this connection, for the tray.
    pub fn set_name(&self, id: u64, name: &str) {
        let changed = match self.lock().conns.get_mut(&id) {
            Some((c, _)) if c.name != name => {
                c.name = name.to_owned();
                true
            }
            _ => false,
        };
        if changed {
            self.bump();
        }
    }

    /// No new connections from now, and stop the open ones.
    pub fn close(&self) {
        self.lock().closed = true;
        self.disconnect_all();
    }

    /// Stop the connections of users that may not stay: out of the list, or with a new
    /// password.
    pub fn keep_users(&self, still_there: impl Fn(&str) -> bool) {
        for (c, stop) in self.lock().conns.values() {
            if !still_there(&c.user) {
                tracing::info!(
                    "{} was removed or has a new password, closing {}",
                    c.user,
                    crate::logging::pseudo(&c.label)
                );
                let _ = stop.send(true);
            }
        }
    }

    pub fn remove(&self, id: u64) {
        let removed = self.lock().conns.remove(&id).is_some();
        if removed {
            self.bump();
        }
    }

    pub fn disconnect(&self, id: u64) {
        if let Some((_, stop)) = self.lock().conns.get(&id) {
            let _ = stop.send(true);
        }
    }

    pub fn disconnect_all(&self) {
        for (_, stop) in self.lock().conns.values() {
            let _ = stop.send(true);
        }
    }

    pub fn is_open(&self, id: u64) -> bool {
        self.lock().conns.contains_key(&id)
    }

    pub fn count(&self) -> usize {
        self.lock().conns.len()
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.lock();
        Snapshot {
            health: inner.health.clone(),
            conns: inner.conns.values().map(|(c, _)| c.clone()).collect(),
            last_error: inner.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer() -> SocketAddr {
        "192.168.122.1:50000".parse().unwrap()
    }

    fn add(s: &Status, user: &str, label: &str) -> (u64, watch::Receiver<bool>) {
        match s.claim(user, label, peer(), 8) {
            Claim::Added(id, stop) => (id, stop),
            other => panic!("not added: {other:?}"),
        }
    }

    #[test]
    fn add_disconnect_remove() {
        let s = Status::default();
        let mut changes = s.subscribe();
        let (id, stop) = add(&s, "bart", "primary");
        assert!(changes.has_changed().unwrap());
        changes.mark_unchanged();
        assert_eq!(s.count(), 1);
        assert!(matches!(s.claim("bart", "primary", peer(), 8), Claim::Busy(b) if b == id));
        assert!(matches!(s.claim("bart", "other", peer(), 1), Claim::Full));
        assert!(!*stop.borrow());
        s.disconnect(id);
        assert!(*stop.borrow());
        s.remove(id);
        assert!(changes.has_changed().unwrap());
        assert!(!s.is_open(id));
        assert_eq!(s.snapshot().conns.len(), 0);
    }

    #[test]
    fn a_name_can_be_set() {
        let s = Status::default();
        let (id, _stop) = add(&s, "bart", "a17");
        assert_eq!(s.snapshot().conns[0].name, "");
        s.set_name(id, "RackSpace on pc");
        assert_eq!(s.snapshot().conns[0].name, "RackSpace on pc");
        s.set_name(999, "nobody");
        assert_eq!(s.count(), 1);
    }

    #[test]
    fn disconnect_all_stops_every_one() {
        let s = Status::default();
        let (_, a) = add(&s, "bart", "primary");
        let (_, b) = add(&s, "bart", "a17");
        s.disconnect_all();
        assert!(*a.borrow() && *b.borrow());
    }

    #[test]
    fn closed_refuses_new_ones() {
        let s = Status::default();
        let (_, a) = add(&s, "bart", "primary");
        s.close();
        assert!(*a.borrow());
        assert!(matches!(
            s.claim("anna", "primary", peer(), 8),
            Claim::Closed
        ));
    }

    #[test]
    fn removed_users_are_stopped() {
        let s = Status::default();
        let (_, a) = add(&s, "bart", "primary");
        let (_, b) = add(&s, "anna", "primary");
        s.keep_users(|u| u == "anna");
        assert!(*a.borrow() && !*b.borrow());
    }
}
