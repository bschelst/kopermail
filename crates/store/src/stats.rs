// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Counts for the statistics page: per folder what the cache has, when the mail came
//! in and who sends the most. All of it is about the cached mails only, the app says
//! so on the page. Sent items and drafts are no received mail, they are left out of
//! the time and sender counts.

use rusqlite::params;

use crate::{Result, Store};

/// one bucket of `received_buckets`, 15 minutes: also right for the zones with a
/// half or three quarter hour offset (india, nepal)
pub const BUCKET_SECS: i64 = 15 * 60;
/// at most this many senders, a bigger ask is cut
pub const MAX_SENDERS: u32 = 100;

/// the folders that hold no received mail: drafts (rank 1) and sent (rank 2)
const NOT_RECEIVED: &str = "folder_id NOT IN (SELECT id FROM folders WHERE rank IN (1, 2))";

/// One folder with the server counts and what the cache has of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderUsage {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    /// well-known folders below 1000 (0 inbox, 1 drafts, 2 sent...)
    pub rank: u32,
    /// the counts of the server at the last sync
    pub server_total: u64,
    pub server_unread: u64,
    /// the cached mails of it
    pub cached: u64,
    pub cached_unread: u64,
    /// sum of the mail sizes the server gave, and of how many mails it gave one
    pub bytes: u64,
    pub sized: u64,
    /// cached mails with files, and their (whole mail) size
    pub with_files: u64,
    pub with_files_bytes: u64,
}

/// A sender with how many cached mails came from that address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderCount {
    pub address: String,
    pub name: String,
    pub count: u64,
}

fn u(n: i64) -> u64 {
    n.max(0) as u64
}

impl Store {
    /// Every folder with its counts; a folder without cached mail has zeros. Mails of a
    /// folder that is gone from the tree are not in it.
    pub fn folder_usage(&self) -> Result<Vec<FolderUsage>> {
        // one pass over the stats index, grouped on its first column
        let mut st = self.conn.prepare(
            "SELECT f.id, f.name, f.parent_id, f.rank, f.total, f.unread,
                    COALESCE(m.n, 0), COALESCE(m.unread, 0), COALESCE(m.bytes, 0),
                    COALESCE(m.sized, 0), COALESCE(m.files, 0), COALESCE(m.files_bytes, 0)
             FROM folders f LEFT JOIN (
                SELECT folder_id, count(*) AS n, SUM(is_read = 0) AS unread,
                       SUM(size) AS bytes, SUM(size > 0) AS sized,
                       SUM(has_attachments) AS files,
                       SUM(CASE WHEN has_attachments THEN size ELSE 0 END) AS files_bytes
                FROM messages INDEXED BY messages_stats GROUP BY folder_id
             ) m ON m.folder_id = f.id
             ORDER BY f.rank, f.name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| {
            Ok(FolderUsage {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get(2)?,
                rank: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(1000),
                server_total: u(r.get(4)?),
                server_unread: u(r.get(5)?),
                cached: u(r.get(6)?),
                cached_unread: u(r.get(7)?),
                bytes: u(r.get(8)?),
                sized: u(r.get(9)?),
                with_files: u(r.get(10)?),
                with_files_bytes: u(r.get(11)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Received mails per `BUCKET_SECS`: (start of the bucket in unix seconds, count),
    /// oldest first. The app turns them into local days and hours, so summer time
    /// is right for old mail too. At most one row per cached mail.
    pub fn received_buckets(&self) -> Result<Vec<(i64, u64)>> {
        // received sits in the folder index next to folder_id: no table reads
        let sql = format!(
            "SELECT received / {BUCKET_SECS} AS b, count(*) FROM messages
             WHERE received > 0 AND {NOT_RECEIVED} GROUP BY b ORDER BY b"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, i64>(0)? * BUCKET_SECS, u(r.get(1)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The addresses most cached mail came from, most first. The same address in
    /// other capitals counts as one.
    pub fn top_senders(&self, limit: u32) -> Result<Vec<SenderCount>> {
        let limit = limit.min(MAX_SENDERS);
        if limit == 0 {
            return Ok(Vec::new());
        }
        // the sender index has the address with nocase: a walk over it, no sorting
        let sql = format!(
            "SELECT from_address, count(*) AS n FROM messages INDEXED BY messages_by_sender
             WHERE from_address != '' AND {NOT_RECEIVED}
             GROUP BY from_address COLLATE NOCASE ORDER BY n DESC, from_address LIMIT ?1"
        );
        let top: Vec<(String, u64)> = {
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map(params![limit], |r| Ok((r.get(0)?, u(r.get(1)?))))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // a name for each, one index look up (not the newest: that reads all its mails)
        let mut name = self.conn.prepare(
            "SELECT sender FROM messages WHERE from_address = ?1 COLLATE NOCASE
             AND sender != '' LIMIT 1",
        )?;
        let mut out = Vec::with_capacity(top.len());
        for (address, count) in top {
            let n: Option<String> = name
                .query_row([&address], |r| r.get(0))
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })?;
            out.push(SenderCount {
                address,
                name: n.unwrap_or_default(),
                count,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use outlook_core::{Folder, MessageSummary};

    use crate::Store;

    fn folder(id: &str, total: u32, unread: u32) -> Folder {
        Folder {
            id: id.into(),
            name: id.to_uppercase(),
            unread,
            parent_id: None,
            total,
        }
    }

    fn mail(id: &str, folder: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            subject: "s".into(),
            from: "Ann".into(),
            from_address: "ann@example.com".into(),
            received,
            ..Default::default()
        }
    }

    fn seeded() -> Store {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[
            folder("inbox", 10, 2),
            folder("sent", 4, 0),
            folder("drafts", 1, 0),
            folder("empty", 0, 0),
        ])
        .unwrap();
        s.set_folder_ranks(&[("inbox".into(), 0), ("drafts".into(), 1), ("sent".into(), 2)])
            .unwrap();
        s
    }

    #[test]
    fn folder_usage_sums_per_folder_and_keeps_empty_ones() {
        let mut s = seeded();
        s.upsert_messages(&[
            MessageSummary {
                size: 1000,
                has_attachments: true,
                ..mail("1", "inbox", 100)
            },
            MessageSummary {
                size: 500,
                is_read: true,
                ..mail("2", "inbox", 200)
            },
            // no size from the server
            mail("3", "inbox", 300),
            MessageSummary {
                size: 70,
                ..mail("4", "sent", 300)
            },
        ])
        .unwrap();
        let all = s.folder_usage().unwrap();
        assert_eq!(all.len(), 4);
        let inbox = all.iter().find(|f| f.id == "inbox").unwrap();
        assert_eq!(inbox.rank, 0);
        assert_eq!((inbox.server_total, inbox.server_unread), (10, 2));
        assert_eq!((inbox.cached, inbox.cached_unread), (3, 2));
        assert_eq!((inbox.bytes, inbox.sized), (1500, 2));
        assert_eq!((inbox.with_files, inbox.with_files_bytes), (1, 1000));
        let empty = all.iter().find(|f| f.id == "empty").unwrap();
        assert_eq!((empty.cached, empty.bytes, empty.rank), (0, 0, 1000));
        assert_eq!(all.iter().find(|f| f.id == "sent").unwrap().bytes, 70);
    }

    #[test]
    fn buckets_skip_sent_and_drafts() {
        let mut s = seeded();
        let b = super::BUCKET_SECS;
        s.upsert_messages(&[
            mail("1", "inbox", 10),
            mail("2", "inbox", 20),
            mail("3", "inbox", b + 5),
            mail("4", "sent", 30),
            mail("5", "drafts", 40),
            // no date at all: not in a bucket
            mail("6", "inbox", 0),
        ])
        .unwrap();
        assert_eq!(s.received_buckets().unwrap(), vec![(0, 2), (b, 1)]);
    }

    #[test]
    fn top_senders_count_an_address_once_whatever_its_case() {
        let mut s = seeded();
        let from = |id: &str, name: &str, addr: &str, t: i64| MessageSummary {
            from: name.into(),
            from_address: addr.into(),
            ..mail(id, "inbox", t)
        };
        s.upsert_messages(&[
            from("1", "Bob", "bob@example.com", 1),
            from("2", "Bob B.", "BOB@example.com", 5),
            from("3", "Bob", "bob@example.com", 2),
            from("4", "Ann", "ann@example.com", 3),
            from("5", "", "", 4),
            // my own sent mail is no sender
            MessageSummary {
                from_address: "me@example.com".into(),
                ..mail("6", "sent", 9)
            },
        ])
        .unwrap();
        let top = s.top_senders(10).unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].address.to_lowercase(), "bob@example.com");
        assert_eq!(top[0].count, 3);
        // a name of that address
        assert!(top[0].name.starts_with("Bob"), "{}", top[0].name);
        assert_eq!((top[1].name.as_str(), top[1].count), ("Ann", 1));
        assert_eq!(s.top_senders(1).unwrap().len(), 1);
        assert!(s.top_senders(0).unwrap().is_empty());
    }

    #[test]
    fn an_empty_cache_gives_empty_stats() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.folder_usage().unwrap().is_empty());
        assert!(s.received_buckets().unwrap().is_empty());
        assert!(s.top_senders(10).unwrap().is_empty());
    }

    #[test]
    fn the_queries_use_the_indexes() {
        let s = seeded();
        let plan = |sql: &str| -> String {
            let mut st = s.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let rows = st.query_map([], |r| r.get::<_, String>(3)).unwrap();
            rows.map(Result::unwrap).collect::<Vec<_>>().join(" | ")
        };
        let senders = plan(
            "SELECT from_address, count(*) AS n FROM messages INDEXED BY messages_by_sender
             WHERE from_address != '' GROUP BY from_address COLLATE NOCASE",
        );
        assert!(senders.contains("COVERING INDEX messages_by_sender"), "{senders}");
        assert!(!senders.contains("TEMP B-TREE FOR GROUP BY"), "{senders}");
        let usage = plan(
            "SELECT folder_id, count(*), SUM(size), SUM(has_attachments), SUM(is_read = 0)
             FROM messages INDEXED BY messages_stats GROUP BY folder_id",
        );
        assert!(usage.contains("COVERING INDEX messages_stats"), "{usage}");
        let buckets = plan(&format!(
            "SELECT received / 900 AS b, count(*) FROM messages
             WHERE received > 0 AND {} GROUP BY b",
            super::NOT_RECEIVED
        ));
        assert!(buckets.contains("COVERING INDEX"), "{buckets}");
    }

    /// Timing on a big cache: `cargo test --release -p store -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn timing_on_a_big_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("big.db")).unwrap();
        let folders: Vec<Folder> = (0..40).map(|i| folder(&format!("f{i}"), 5000, 10)).collect();
        s.upsert_folders(&folders).unwrap();
        s.set_folder_ranks(&[("f0".into(), 0), ("f1".into(), 1), ("f2".into(), 2)])
            .unwrap();
        let n = 150_000;
        let batch: Vec<MessageSummary> = (0..n)
            .map(|i| MessageSummary {
                id: format!("m{i}"),
                folder_id: format!("f{}", (i * 7) % 40),
                subject: format!("subject of mail {i} about something"),
                from: format!("Sender {}", i % 900),
                from_address: format!("sender{}@example{}.com", i % 900, i % 13),
                preview: "x".repeat(250),
                to: "Ann <a@example.com>; Bob <b@example.com>".into(),
                received: 1_600_000_000 + i * 600,
                size: 20_000 + (i as u64 % 50) * 1000,
                has_attachments: i % 5 == 0,
                is_read: i % 3 != 0,
                ..Default::default()
            })
            .collect();
        for chunk in batch.chunks(5000) {
            s.upsert_messages(chunk).unwrap();
        }
        let r = s.reader_spec().unwrap().open().unwrap();
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let f = r.folder_usage().unwrap();
            let a = t.elapsed();
            let b = r.received_buckets().unwrap();
            let bt = t.elapsed() - a;
            let top = r.top_senders(10).unwrap();
            let c = t.elapsed() - a - bt;
            println!(
                "{n} mails: folder_usage {a:?} ({} rows), buckets {bt:?} ({} rows), \
                 top_senders {c:?} ({} rows)",
                f.len(),
                b.len(),
                top.len()
            );
        }
    }
}
