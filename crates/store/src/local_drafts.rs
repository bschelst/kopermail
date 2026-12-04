// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Drafts kept on this computer when the server could not take them (offline, signed
//! out, refused). Own table, never the outbox, so a draft can not be send by accident.
//! It lives only in the encrypted cache, the row is a opaque blob the app encodes.

use rusqlite::params;

use crate::{MAX_OUTBOX_BYTES, Result, Store, StoreError};

/// Same limit as a waiting mail, a draft has the same files on it
pub const MAX_LOCAL_DRAFT_BYTES: usize = MAX_OUTBOX_BYTES;

/// Made by migrate, old caches get it there too.
pub(crate) const LOCAL_DRAFTS_TABLE: &str = "
CREATE TABLE IF NOT EXISTS local_drafts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    data BLOB NOT NULL,
    updated INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS local_drafts_by_account ON local_drafts(account, id);
";

fn check(data: &[u8]) -> Result<()> {
    if data.is_empty() || data.len() > MAX_LOCAL_DRAFT_BYTES {
        return Err(StoreError::Invalid("local draft is empty or too big"));
    }
    Ok(())
}

impl Store {
    /// Keep a draft of `account` here, gives the row id back (autosave updates that row).
    pub fn local_draft_add(&mut self, account: &str, data: &[u8]) -> Result<i64> {
        if account.is_empty() {
            return Err(StoreError::Invalid("local draft without account"));
        }
        check(data)?;
        self.conn.execute(
            "INSERT INTO local_drafts (account, data) VALUES (?1, ?2)",
            params![account, data],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The local drafts of `account` as (id, data, updated unix secs), oldest first.
    pub fn local_drafts(&self, account: &str) -> Result<Vec<(i64, Vec<u8>, i64)>> {
        let mut st = self.conn.prepare(
            "SELECT id, data, updated FROM local_drafts WHERE account = ?1 ORDER BY id",
        )?;
        let rows = st.query_map([account], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// New text for a kept draft, the row id stays. False when the row is gone.
    pub fn local_draft_update(&mut self, id: i64, data: &[u8]) -> Result<bool> {
        check(data)?;
        Ok(self.conn.execute(
            "UPDATE local_drafts SET data = ?2, updated = unixepoch() WHERE id = ?1",
            params![id, data],
        )? > 0)
    }

    pub fn local_draft_count(&self, account: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM local_drafts WHERE account = ?1",
            [account],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Gone after it reached the server Drafts, or after Discard / Delete.
    pub fn local_draft_remove(&mut self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM local_drafts WHERE id = ?1", params![id])?
            > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn datas(s: &Store, acc: &str) -> Vec<(i64, Vec<u8>)> {
        s.local_drafts(acc)
            .unwrap()
            .into_iter()
            .map(|(id, d, _)| (id, d))
            .collect()
    }

    #[test]
    fn add_list_update_remove_per_account() {
        let mut s = Store::open_in_memory().unwrap();
        let a1 = s.local_draft_add("a", b"one").unwrap();
        let b1 = s.local_draft_add("b", b"two").unwrap();
        let a2 = s.local_draft_add("a", b"three").unwrap();
        assert_eq!(datas(&s, "a"), vec![(a1, b"one".to_vec()), (a2, b"three".to_vec())]);
        assert_eq!(datas(&s, "b"), vec![(b1, b"two".to_vec())]);
        assert!(s.local_draft_update(a1, b"one, edited").unwrap());
        assert_eq!(datas(&s, "a")[0], (a1, b"one, edited".to_vec()));
        assert!(!s.local_draft_update(999, b"x").unwrap());
        assert!(s.local_draft_update(a1, b"").is_err());
        assert_eq!(s.local_draft_count("a").unwrap(), 2);
        assert_eq!(s.local_draft_count("c").unwrap(), 0);
        assert!(s.local_draft_remove(a1).unwrap());
        assert!(!s.local_draft_remove(a1).unwrap());
        assert_eq!(datas(&s, "a"), vec![(a2, b"three".to_vec())]);
        assert!(s.local_drafts("a").unwrap()[0].2 > 0);
    }

    #[test]
    fn never_mixed_with_the_outbox() {
        let mut s = Store::open_in_memory().unwrap();
        s.local_draft_add("a", b"draft").unwrap();
        assert!(s.outbox("a").unwrap().is_empty());
        assert_eq!(s.outbox_count("a").unwrap(), 0);
        s.outbox_add("a", b"send me").unwrap();
        assert_eq!(datas(&s, "a").len(), 1);
    }

    #[test]
    fn refuses_bad_rows() {
        let mut s = Store::open_in_memory().unwrap();
        assert!(s.local_draft_add("", b"x").is_err());
        assert!(s.local_draft_add("a", b"").is_err());
        assert!(
            s.local_draft_add("a", &vec![0u8; MAX_LOCAL_DRAFT_BYTES + 1])
                .is_err()
        );
        assert!(s.local_drafts("a").unwrap().is_empty());
    }

    #[test]
    fn survives_a_reopen_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.local_draft_add("a", b"kept").unwrap();
            // a cache clear is for synced mail, a local draft is from nowhere else
            s.clear().unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(datas(&s, "a"), vec![(1, b"kept".to_vec())]);
    }

    #[test]
    fn no_draft_text_in_the_clear_on_disk() {
        const MARKER: &str = "ZZ-local-draft-marker-4711-secret-text";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        let key = "5a".repeat(32);
        {
            let (mut s, _) = Store::open_encrypted(&path, &key).unwrap();
            let body = format!("Subject: plan\n\n{MARKER} {MARKER}");
            s.local_draft_add("a", body.as_bytes()).unwrap();
            // also while it is open, the wal has the fresh page
            check_files(dir.path(), MARKER);
        }
        check_files(dir.path(), MARKER);
        // and it is realy there, read back with the key
        let (s, _) = Store::open_encrypted(&path, &key).unwrap();
        let rows = s.local_drafts("a").unwrap();
        assert!(String::from_utf8_lossy(&rows[0].1).contains(MARKER));
    }

    #[test]
    fn the_disk_check_does_see_plain_text() {
        // controle of the check itself: a plain cache does show the marker
        const MARKER: &str = "ZZ-plain-marker-0815";
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("plain.db")).unwrap();
        s.local_draft_add("a", MARKER.as_bytes()).unwrap();
        assert!(marker_on_disk(dir.path(), MARKER));
    }

    fn marker_on_disk(dir: &std::path::Path, marker: &str) -> bool {
        std::fs::read_dir(dir).unwrap().any(|e| {
            let bytes = std::fs::read(e.unwrap().path()).unwrap();
            bytes.windows(marker.len()).any(|w| w == marker.as_bytes())
        })
    }

    fn check_files(dir: &std::path::Path, marker: &str) {
        let seen: u64 = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert!(seen > 0, "nothing on disk to check");
        assert!(!marker_on_disk(dir, marker), "draft text found in the clear on disk");
    }
}
