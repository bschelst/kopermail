// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Person photos kept between starts, in the same encrypted cache as the mail. A row
//! without bytes means "this person has no photo", so it is not asked on every start.

use rusqlite::{OptionalExtension as _, params};

use crate::{Result, Store, StoreError};

pub(crate) const PHOTOS_TABLE: &str = "
CREATE TABLE IF NOT EXISTS photos (
    address TEXT PRIMARY KEY,
    bytes BLOB,
    saved INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS photos_by_saved ON photos(saved);";

/// a photo over this is not kept on disk, the server sends 96 px ones of a few kb
/// (a bigger answer still shows, it is only not saved)
pub const MAX_PHOTO_BYTES: usize = 256 * 1024;
/// most photos kept, the oldest go first
const MAX_PHOTOS: i64 = 2000;
/// older then this is deleted, also when the server could not be asked again
pub const KEEP_PHOTO_SECS: i64 = 30 * 24 * 3600;
/// a address longer then this is no address
pub const MAX_PHOTO_ADDRESS: usize = 320;

/// A photo from the cache: None bytes for "no photo", `saved` in unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedPhoto {
    pub bytes: Option<Vec<u8>>,
    pub saved: i64,
}

fn key(address: &str) -> Result<String> {
    let a = address.trim().to_ascii_lowercase();
    if a.is_empty() || a.len() > MAX_PHOTO_ADDRESS {
        return Err(StoreError::Invalid("not a address for a photo"));
    }
    Ok(a)
}

impl Store {
    /// The kept photo, not when it is older then KEEP_PHOTO_SECS at `now`.
    pub fn get_photo(&self, address: &str, now: i64) -> Result<Option<CachedPhoto>> {
        let a = key(address)?;
        Ok(self
            .conn
            .query_row(
                "SELECT bytes, saved FROM photos WHERE address = ?1 AND saved >= ?2",
                params![a, now.saturating_sub(KEEP_PHOTO_SECS)],
                |r| Ok(CachedPhoto { bytes: r.get(0)?, saved: r.get(1)? }),
            )
            .optional()?)
    }

    /// Keep a photo (or "no photo" with None). Too big is refused. Old rows and the
    /// ones over the limit go in the same go.
    pub fn put_photo(&mut self, address: &str, bytes: Option<&[u8]>, saved: i64) -> Result<()> {
        let a = key(address)?;
        if bytes.is_some_and(|b| b.is_empty() || b.len() > MAX_PHOTO_BYTES) {
            return Err(StoreError::Invalid("photo too big for the cache"));
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO photos (address, bytes, saved) VALUES (?1, ?2, ?3)
             ON CONFLICT(address) DO UPDATE SET bytes = excluded.bytes, saved = excluded.saved",
            params![a, bytes, saved],
        )?;
        tx.execute(
            "DELETE FROM photos WHERE saved < ?1",
            params![saved.saturating_sub(KEEP_PHOTO_SECS)],
        )?;
        let count: i64 = tx.query_row("SELECT count(*) FROM photos", [], |r| r.get(0))?;
        if count > MAX_PHOTOS {
            tx.execute(
                "DELETE FROM photos WHERE address IN
                   (SELECT address FROM photos ORDER BY saved ASC LIMIT ?1)",
                params![count - MAX_PHOTOS],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// All kept photos gone, how many there were.
    pub fn clear_photos(&mut self) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM photos", [])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_and_no_photo_come_back() {
        let mut st = Store::open_in_memory().unwrap();
        st.put_photo("Ann@Example.com", Some(b"png"), 10).unwrap();
        st.put_photo("bob@example.com", None, 11).unwrap();
        let ann = st.get_photo("ann@example.com", 20).unwrap().unwrap();
        assert_eq!(ann.bytes.as_deref(), Some(&b"png"[..]));
        assert_eq!(ann.saved, 10);
        assert_eq!(st.get_photo("BOB@example.com", 20).unwrap().unwrap().bytes, None);
        assert!(st.get_photo("carl@example.com", 20).unwrap().is_none());
    }

    #[test]
    fn too_big_or_old_is_not_kept() {
        let mut st = Store::open_in_memory().unwrap();
        assert!(st.put_photo("a@x.com", Some(&vec![1; MAX_PHOTO_BYTES + 1]), 1).is_err());
        assert!(st.put_photo("a@x.com", Some(&[]), 1).is_err());
        assert!(st.put_photo(&"a".repeat(400), None, 1).is_err());
        st.put_photo("old@x.com", None, 1).unwrap();
        st.put_photo("new@x.com", None, 1 + KEEP_PHOTO_SECS + 1).unwrap();
        assert!(st.get_photo("old@x.com", 20).unwrap().is_none());
        assert!(st.get_photo("new@x.com", 20).unwrap().is_some());
        // too old at the time of reading: as if it is not there
        assert!(st.get_photo("new@x.com", 3 * KEEP_PHOTO_SECS).unwrap().is_none());
    }

    #[test]
    fn the_cache_clear_takes_the_photos_too() {
        let mut st = Store::open_in_memory().unwrap();
        st.put_photo("a@x.com", Some(b"png"), 5).unwrap();
        st.clear().unwrap();
        assert!(st.get_photo("a@x.com", 20).unwrap().is_none());
        st.put_photo("b@x.com", None, 5).unwrap();
        assert_eq!(st.clear_photos().unwrap(), 1);
        assert!(st.get_photo("b@x.com", 20).unwrap().is_none());
    }
}
