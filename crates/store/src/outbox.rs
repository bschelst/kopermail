// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The offline outbox: mails that wait for their account to be online. They live here,
//! in the encrypted cache, so a restart does not lose them and no mail text lands on
//! disk in the clear. The row is an opaque blob, the app does the encoding.

use rusqlite::params;

use crate::{Result, Store, StoreError};

/// One waiting mail with all its files (25 MB of files at most, base64 on top),
/// a bigger row is refused
pub const MAX_OUTBOX_BYTES: usize = 48 * 1024 * 1024;

/// The table, made by migrate (old caches get it there too).
pub(crate) const OUTBOX_TABLE: &str = "
CREATE TABLE IF NOT EXISTS outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    data BLOB NOT NULL,
    created INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS outbox_by_account ON outbox(account, id);
";

impl Store {
    /// Keep a mail for `account`, returns its row id (to remove it after the send).
    pub fn outbox_add(&mut self, account: &str, data: &[u8]) -> Result<i64> {
        if account.is_empty() {
            return Err(StoreError::Invalid("outbox mail without account"));
        }
        if data.is_empty() || data.len() > MAX_OUTBOX_BYTES {
            return Err(StoreError::Invalid("outbox mail is empty or too big"));
        }
        self.conn.execute(
            "INSERT INTO outbox (account, data) VALUES (?1, ?2)",
            params![account, data],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// More mails at once, all of them or none. Gives their row ids, in the same order.
    pub fn outbox_add_all(&mut self, account: &str, mails: &[Vec<u8>]) -> Result<Vec<i64>> {
        if account.is_empty() {
            return Err(StoreError::Invalid("outbox mail without account"));
        }
        if mails.iter().any(|m| m.is_empty() || m.len() > MAX_OUTBOX_BYTES) {
            return Err(StoreError::Invalid("outbox mail is empty or too big"));
        }
        let tx = self.conn.transaction()?;
        let mut ids = Vec::with_capacity(mails.len());
        for data in mails {
            tx.execute("INSERT INTO outbox (account, data) VALUES (?1, ?2)", params![account, data])?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        Ok(ids)
    }

    /// More rows gone at once, all of them or none.
    pub fn outbox_remove_all(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM outbox WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The waiting mails of `account`, oldest first.
    pub fn outbox(&self, account: &str) -> Result<Vec<(i64, Vec<u8>)>> {
        let mut st = self
            .conn
            .prepare("SELECT id, data FROM outbox WHERE account = ?1 ORDER BY id")?;
        let rows = st.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A new shape of a waiting mail (its tries, refused...), the row id stays.
    pub fn outbox_update(&mut self, id: i64, data: &[u8]) -> Result<bool> {
        if data.is_empty() || data.len() > MAX_OUTBOX_BYTES {
            return Err(StoreError::Invalid("outbox mail is empty or too big"));
        }
        Ok(self.conn.execute(
            "UPDATE outbox SET data = ?2 WHERE id = ?1",
            params![id, data],
        )? > 0)
    }

    /// How many mails wait for `account` (the remove question of an account says it).
    pub fn outbox_count(&self, account: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM outbox WHERE account = ?1",
            [account],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Gone after a send that worked (or a mail the server refused for good).
    pub fn outbox_remove(&mut self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM outbox WHERE id = ?1", params![id])?
            > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_merge_or_nothing() {
        let mut s = Store::open_in_memory().unwrap();
        let ids = s.outbox_add_all("a", &[b"one".to_vec(), b"two".to_vec(), b"three".to_vec()]).unwrap();
        let rows = s.outbox("a").unwrap();
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), ids);
        assert_eq!(rows[2].1, b"three");
        assert!(s.outbox_add_all("a", &[b"four".to_vec(), Vec::new()]).is_err());
        assert!(s.outbox_add_all("", &[b"four".to_vec()]).is_err());
        assert_eq!(s.outbox_count("a").unwrap(), 3);
        s.outbox_remove_all(&ids[1..]).unwrap();
        assert_eq!(s.outbox("a").unwrap(), vec![(ids[0], b"one".to_vec())]);
    }

    #[test]
    fn add_list_remove_per_account() {
        let mut s = Store::open_in_memory().unwrap();
        let a1 = s.outbox_add("a", b"one").unwrap();
        let b1 = s.outbox_add("b", b"two").unwrap();
        let a2 = s.outbox_add("a", b"three").unwrap();
        let a = s.outbox("a").unwrap();
        assert_eq!(a, vec![(a1, b"one".to_vec()), (a2, b"three".to_vec())]);
        assert_eq!(s.outbox("b").unwrap(), vec![(b1, b"two".to_vec())]);
        assert!(s.outbox("c").unwrap().is_empty());
        assert!(s.outbox_remove(a1).unwrap());
        assert!(!s.outbox_remove(a1).unwrap());
        assert_eq!(s.outbox("a").unwrap(), vec![(a2, b"three".to_vec())]);
        assert_eq!(s.outbox("b").unwrap().len(), 1);
    }

    #[test]
    fn update_keeps_the_row_and_counts() {
        let mut s = Store::open_in_memory().unwrap();
        let a1 = s.outbox_add("a", b"one").unwrap();
        s.outbox_add("b", b"two").unwrap();
        assert!(s.outbox_update(a1, b"one, try 2").unwrap());
        assert_eq!(s.outbox("a").unwrap(), vec![(a1, b"one, try 2".to_vec())]);
        assert!(!s.outbox_update(999, b"x").unwrap());
        assert!(s.outbox_update(a1, b"").is_err());
        assert_eq!(s.outbox_count("a").unwrap(), 1);
        assert_eq!(s.outbox_count("c").unwrap(), 0);
    }

    #[test]
    fn refuses_bad_rows() {
        let mut s = Store::open_in_memory().unwrap();
        assert!(s.outbox_add("", b"x").is_err());
        assert!(s.outbox_add("a", b"").is_err());
        assert!(s.outbox_add("a", &vec![0u8; MAX_OUTBOX_BYTES + 1]).is_err());
        assert!(s.outbox("a").unwrap().is_empty());
    }

    #[test]
    fn a_wipe_takes_the_outbox_too_and_the_cache_still_works() {
        let mut s = Store::open_in_memory().unwrap();
        s.outbox_add("a", b"gone").unwrap();
        s.wipe().unwrap();
        assert!(s.outbox("a").unwrap().is_empty());
        s.outbox_add("a", b"new").unwrap();
        assert_eq!(s.outbox("a").unwrap().len(), 1);
    }

    #[test]
    fn survives_a_reopen_and_clear() {
        let dir = std::env::temp_dir().join(format!("outbox-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mail.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.outbox_add("a", b"kept").unwrap();
            // a cache clear is for synced mail, the outbox is not synced from anywhere
            s.clear().unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.outbox("a").unwrap().len(), 1);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
