// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The connection statistics the gateway gives on request: the open connections and
//! how much went through, never what. Read by kopermail (Settings > Gateway) after a
//! normal sign-in, so the same password and lockout as a browser connection.

use serde::{Deserialize, Serialize};

/// samples in the per second history (10 minutes)
pub const SECONDS: usize = 600;
/// samples in the per minute history (24 hours)
pub const MINUTES: usize = 1440;
/// days with a total (30 days)
pub const DAYS: usize = 30;
/// connections in one answer at most, the gateway has max_connections far below it
pub const MAX_CONNS: usize = 256;
/// the stats line can be much longer than a handshake line
pub const MAX_STATS_LINE: usize = 512 * 1024;

/// Bytes in (from kopermail to the browser) and out (from the browser to kopermail).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bytes {
    #[serde(rename = "i")]
    pub inn: u64,
    #[serde(rename = "o")]
    pub out: u64,
}

impl Bytes {
    pub const fn new(inn: u64, out: u64) -> Self {
        Self { inn, out }
    }

    pub const fn total(self) -> u64 {
        self.inn.saturating_add(self.out)
    }

    pub const fn plus(self, other: Self) -> Self {
        Self {
            inn: self.inn.saturating_add(other.inn),
            out: self.out.saturating_add(other.out),
        }
    }
}

/// One open connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnStat {
    /// the gateway user it signed in with
    pub user: String,
    /// the kopermail account, as pseudonym (acct-1a2b3c4d), the same as in the logs
    pub account: String,
    /// ip of kopermail, no port
    pub peer: String,
    /// unix seconds
    pub since: u64,
    pub bytes: Bytes,
    /// bytes per second over the last seconds
    pub rate: Bytes,
    /// "RackSpace on Bart-laptop" as kopermail sent it in the hello, empty: none. Left
    /// out when empty, so a older kopermail or phone app reads it as before
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// One day: days since 1970-01-01 (utc) and what went through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayTotal {
    pub day: u64,
    pub bytes: Bytes,
}

/// The whole answer. The histories are oldest first and end at `now` (per second),
/// at the current minute and at today.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayStats {
    /// unix seconds on the gateway when this was made
    pub now: u64,
    /// unix seconds the gateway started
    pub started: u64,
    /// connections signed in since the start (browsers, not tests)
    pub served: u64,
    pub conns: Vec<ConnStat>,
    pub per_second: Vec<Bytes>,
    pub per_minute: Vec<Bytes>,
    pub per_day: Vec<DayTotal>,
    pub since_start: Bytes,
}

impl GatewayStats {
    /// Cut everything to the documented sizes, a gateway is not trusted with memory.
    pub fn bounded(mut self) -> Self {
        self.conns.truncate(MAX_CONNS);
        // the name comes from a other machine: one short line only
        for c in &mut self.conns {
            c.name = super::proto::clean_name(&c.name);
        }
        keep_last(&mut self.per_second, SECONDS);
        keep_last(&mut self.per_minute, MINUTES);
        keep_last(&mut self.per_day, DAYS);
        self
    }

    /// Today: the last day in the list when it is today, else nothing went through.
    pub fn today(&self) -> Bytes {
        let today = self.now / 86_400;
        self.per_day
            .iter()
            .rev()
            .find(|d| d.day == today)
            .map(|d| d.bytes)
            .unwrap_or_default()
    }

    /// All days in the list together (30 days at most).
    pub fn month(&self) -> Bytes {
        self.per_day
            .iter()
            .fold(Bytes::default(), |acc, d| acc.plus(d.bytes))
    }
}

fn keep_last<T>(v: &mut Vec<T>, n: usize) {
    if v.len() > n {
        v.drain(..v.len() - n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_is_compact() {
        let s = GatewayStats {
            now: 86_400 * 3 + 5,
            per_second: vec![Bytes::new(1, 2); 3],
            per_day: vec![
                DayTotal { day: 2, bytes: Bytes::new(10, 20) },
                DayTotal { day: 3, bytes: Bytes::new(1, 1) },
            ],
            ..GatewayStats::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains("{\"i\":1,\"o\":2}"), "{text}");
        assert_eq!(serde_json::from_str::<GatewayStats>(&text).unwrap(), s);
        assert_eq!(s.today(), Bytes::new(1, 1));
        assert_eq!(s.month(), Bytes::new(11, 21));
    }

    #[test]
    fn full_histories_fit_in_the_line() {
        let s = GatewayStats {
            per_second: vec![Bytes::new(u64::MAX, u64::MAX); SECONDS],
            per_minute: vec![Bytes::new(u64::MAX, u64::MAX); MINUTES],
            ..GatewayStats::default()
        };
        assert!(serde_json::to_vec(&s).unwrap().len() < MAX_STATS_LINE);
    }

    #[test]
    fn bounded_cuts_the_oldest() {
        let s = GatewayStats {
            per_second: (0..SECONDS as u64 + 5).map(|i| Bytes::new(i, 0)).collect(),
            ..GatewayStats::default()
        }
        .bounded();
        assert_eq!(s.per_second.len(), SECONDS);
        assert_eq!(s.per_second[0].inn, 5);
    }
}
