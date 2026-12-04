// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Made-up statistics for --demo: a few accounts with believable numbers, one without
//! a server count and one new one with an empty cache. Never reads a real cache.

use chrono::{DateTime, Datelike as _, Local};
use store::{FolderUsage, SenderCount};

use super::{AccountStats, DAYS, StatsData};

const MB: u64 = 1024 * 1024;

/// a fixed little noise, so the demo looks the same every run
fn noise(i: usize, seed: u64) -> u64 {
    let x = (i as u64 + 1).wrapping_mul(2_654_435_761).wrapping_add(seed * 97);
    (x >> 7) % 100
}

fn folder(id: &str, name: &str, rank: u32, total: u64, cached: u64, mb: u64) -> FolderUsage {
    FolderUsage {
        id: id.into(),
        name: name.into(),
        parent_id: None,
        rank,
        server_total: total,
        server_unread: (total / 37).min(140),
        cached,
        cached_unread: (cached / 41).min(90),
        bytes: mb * MB,
        sized: cached,
        with_files: cached / 6,
        with_files_bytes: mb * MB * 6 / 10,
    }
}

/// busy on work days, quiet in the weekend
fn days(now: DateTime<Local>, per_day: u64, seed: u64) -> Vec<u64> {
    let today = now.date_naive();
    (0..DAYS)
        .map(|i| {
            let day = today - chrono::Days::new((DAYS - 1 - i) as u64);
            let weekend = day.weekday().number_from_monday() >= 6;
            let base = if weekend { per_day / 5 } else { per_day };
            base + base * noise(i, seed) / 120
        })
        .collect()
}

/// most mail in office hours, a bump after lunch
fn hours(scale: u64) -> [u64; 24] {
    let shape = [
        2, 1, 1, 1, 1, 2, 5, 14, 38, 52, 47, 40, 28, 36, 44, 41, 33, 22, 12, 9, 8, 6, 4, 3,
    ];
    shape.map(|h| h * scale)
}

fn sender(name: &str, address: &str, count: u64) -> SenderCount {
    SenderCount {
        address: address.into(),
        name: name.into(),
        count,
    }
}

pub fn data(now: DateTime<Local>) -> StatsData {
    let work = AccountStats {
        id: "primary".into(),
        label: "Dana Peeters".into(),
        address: "dana.peeters@contoso.example".into(),
        kind: "Microsoft 365",
        cache_bytes: 412 * MB,
        text_bytes: 180 * MB,
        file_bytes: 120 * MB,
        bodies: 4_870,
        folders: vec![
            folder("inbox", "Inbox", 0, 18_204, 6_120, 980),
            folder("drafts", "Drafts", 1, 12, 12, 1),
            folder("sent", "Sent Items", 2, 7_411, 2_390, 410),
            folder("deleted", "Deleted Items", 3, 3_902, 1_204, 160),
            folder("junk", "Junk Email", 4, 288, 288, 22),
            folder("archive", "Archive", 5, 41_230, 0, 0),
            folder("p-alpha", "Project Alpha", 1000, 2_918, 1_405, 530),
            folder("vendors", "Vendors and contracts with a long folder name", 1000, 1_207, 640, 1_900),
            folder("news", "Newsletters", 1000, 5_590, 2_011, 120),
            folder("tickets", "Service Desk", 1000, 9_870, 3_300, 75),
            folder("hr", "HR", 1000, 402, 210, 95),
            folder("travel", "Travel", 1000, 156, 156, 210),
        ],
        days: days(now, 64, 1),
        hours: hours(9),
        senders: vec![
            sender("Service Desk", "servicedesk@contoso.example", 1_840),
            sender("Team Lead", "lead@contoso.example", 912),
            sender("Alex Mertens", "alex.mertens@contoso.example", 655),
            sender("Cloud Billing", "billing@cloud.example", 402),
        ],
        failed: None,
        // all folders on the server, microsoft gives no quota
        server_size: Some(mail::MailboxSize { used: 5_960 * MB, limit: None }),
    };
    let private = AccountStats {
        id: "acct2".into(),
        label: "Home (Outlook.com)".into(),
        address: "dana.home@outlook.example".into(),
        kind: "Outlook.com",
        cache_bytes: 96 * MB,
        text_bytes: 40 * MB,
        file_bytes: 22 * MB,
        bodies: 1_120,
        folders: vec![
            folder("inbox", "Inbox", 0, 4_410, 2_200, 310),
            folder("sent", "Sent", 2, 620, 300, 44),
            folder("news", "Newsletters", 1000, 2_045, 1_100, 80),
            folder("photos", "Family photos", 1000, 380, 380, 920),
        ],
        days: days(now, 18, 2),
        hours: hours(2),
        senders: vec![
            sender("Shop Weekly", "news@shop.example", 610),
            sender("Mom", "mom@family.example", 233),
            sender("Bank", "noreply@bank.example", 118),
        ],
        failed: None,
        server_size: Some(mail::MailboxSize { used: 1_480 * MB, limit: None }),
    };
    // an imap server from before the mail count: the server total is not known
    let imap = AccountStats {
        id: "acct3".into(),
        label: "info@bakery.example".into(),
        address: "info@bakery.example".into(),
        kind: "IMAP",
        cache_bytes: 31 * MB,
        text_bytes: 9 * MB,
        file_bytes: 0,
        bodies: 260,
        folders: vec![
            FolderUsage {
                server_total: 0,
                ..folder("INBOX", "Inbox", 0, 0, 1_502, 140)
            },
            FolderUsage {
                server_total: 0,
                ..folder("Orders", "Orders", 1000, 0, 806, 66)
            },
        ],
        days: days(now, 11, 3),
        hours: hours(1),
        senders: vec![
            sender("Orders", "orders@bakery.example", 790),
            sender("Supplier", "sales@flour.example", 140),
            sender("Team Lead", "lead@contoso.example", 12),
        ],
        failed: None,
        // the QUOTA of the imap server, with its limit
        server_size: Some(mail::MailboxSize { used: 2_150 * MB, limit: Some(15 * 1024 * MB) }),
    };
    // just added, nothing synced yet
    let new = AccountStats {
        id: "acct4".into(),
        label: "New account (signing in)".into(),
        address: String::new(),
        kind: "Microsoft 365",
        days: vec![0; DAYS],
        ..AccountStats::default()
    };
    StatsData {
        accounts: vec![work, private, imap, new],
        made: now.timestamp(),
    }
}

impl crate::state::Shell {
    /// The other states of the page for --demo-open: "stats-empty" (no account),
    /// "stats-new" (only an account that never synced) and "stats-loading" (a
    /// counting on its way over the old numbers).
    pub fn stats_demo_state(&mut self, which: &str) {
        let now = Local::now();
        match which {
            "stats-empty" => {
                self.stats.data = Some(std::sync::Arc::new(StatsData {
                    accounts: Vec::new(),
                    made: now.timestamp(),
                }));
            }
            "stats-new" => {
                let mut d = data(now);
                d.accounts.retain(|a| a.cached() == 0);
                self.stats.data = Some(std::sync::Arc::new(d));
            }
            "stats-loading" => self.stats.loading = true,
            _ => {}
        }
    }
}
