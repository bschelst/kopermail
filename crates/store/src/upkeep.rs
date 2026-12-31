// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Size, cleaning and migration of the cache.

use super::*;

/// An unencrypted sqlite file starts with this header, an encrypted one looks random.
pub(super) fn is_plain_sqlite(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|_| &head == b"SQLite format 3\0")
}

pub(super) fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(p));
    }
}

/// Databases from before the rank column get it added once.
pub(super) fn migrate(conn: &Connection) -> Result<()> {
    let has_rank = conn
        .prepare("SELECT 1 FROM pragma_table_info('folders') WHERE name = 'rank'")?
        .exists([])?;
    if !has_rank {
        conn.execute_batch("ALTER TABLE folders ADD COLUMN rank INTEGER NOT NULL DEFAULT 1000")?;
    }
    // table, column and type come from this fixed list, never from input
    let added = [
        ("messages", "flagged", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "has_attachments", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "from_address", "TEXT NOT NULL DEFAULT ''"),
        ("messages", "conversation_id", "TEXT NOT NULL DEFAULT ''"),
        ("messages", "categories", "TEXT NOT NULL DEFAULT ''"),
        ("messages", "focused", "INTEGER NOT NULL DEFAULT 1"),
        ("messages", "is_draft", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "high_importance", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "mentioned", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "recipients", "TEXT NOT NULL DEFAULT ''"),
        ("messages", "invite", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "size", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "verb", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "sender_auth", "INTEGER NOT NULL DEFAULT 0"),
        ("messages", "arrived", "INTEGER NOT NULL DEFAULT 0"),
        ("folders", "parent_id", "TEXT"),
        ("folders", "total", "INTEGER NOT NULL DEFAULT 0"),
        ("bodies", "html", "TEXT"),
        ("bodies", "sender", "TEXT NOT NULL DEFAULT ''"),
    ];
    for (table, col, ty) in added {
        let exists = conn
            .prepare(&format!(
                "SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"
            ))?
            .exists([col])?;
        if !exists {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {ty}"))?;
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS messages_by_conversation ON messages(conversation_id);
         CREATE INDEX IF NOT EXISTS local_state_pinned ON local_state(pinned) WHERE pinned = 1;
         CREATE INDEX IF NOT EXISTS messages_unread_by_folder
           ON messages(folder_id, focused, is_read, received DESC);
         -- for the statistics page (since 0.3.183): covering, so no table reads
         CREATE INDEX IF NOT EXISTS messages_stats
           ON messages(folder_id, is_read, has_attachments, size);
         CREATE INDEX IF NOT EXISTS messages_by_sender
           ON messages(from_address COLLATE NOCASE, folder_id);",
    )?;
    // mails that wait for their account to be online (since 0.3.170)
    conn.execute_batch(outbox::OUTBOX_TABLE)?;
    // drafts kept here when the server could not take them (since 0.3.248)
    conn.execute_batch(local_drafts::LOCAL_DRAFTS_TABLE)?;
    // changes made without a connection, they wait for the server (since 0.3.216)
    conn.execute_batch(pending::PENDING_TABLE)?;
    // moves and deletes on their way, for when the app stops before the answer
    conn.execute_batch(sending::SENDING_TABLE)?;
    // and the mails of those, for when the server says no
    conn.execute_batch(crate::taken_away::TAKEN_TABLE)?;
    // focus and rules done here for imap and pop mails
    conn.execute_batch(local_marks::LOCAL_MARKS_TABLE)?;
    conn.execute_batch(crate::junk_learned::JUNK_TABLE)?;
    // person photos kept between starts (since 0.4.16)
    conn.execute_batch(photos::PHOTOS_TABLE)?;
    Ok(())
}

impl Store {
    /// A pragma that answers one number. SQLCipher answers some of them as text (column
    /// cipher_page_size), so both are read.
    pub(super) fn pragma_number(&self, name: &'static str) -> Result<i64> {
        use rusqlite::types::Value;
        // name comes from the fixed calls above, never from input
        let v: Value = self
            .conn
            .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?;
        Ok(match v {
            Value::Integer(n) => n,
            Value::Text(t) => t.trim().parse().unwrap_or(0),
            Value::Real(f) => f as i64,
            _ => 0,
        })
    }

    pub fn stats(&self) -> Result<StorageStats> {
        let page_count = self.pragma_number("page_count")?;
        let page_size = self.pragma_number("page_size")?;
        let count = |table: &str| -> Result<u64> {
            // table names come from the fixed list below, never from input
            let n: i64 =
                self.conn
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            Ok(n.max(0) as u64)
        };
        Ok(StorageStats {
            bytes: (page_count.max(0) as u64) * (page_size.max(0) as u64),
            folders: count("folders")?,
            messages: count("messages")?,
            bodies: count("bodies")?,
        })
    }

    /// Bytes of the kept full texts and the offline files, over the whole cache.
    pub fn local_bytes(&self) -> Result<LocalBytes> {
        let texts: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(length(text) + COALESCE(length(html), 0)), 0) FROM bodies",
            [],
            |r| r.get(0),
        )?;
        let files: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(length(bytes)), 0) FROM att_files",
            [],
            |r| r.get(0),
        )?;
        Ok(LocalBytes {
            texts: texts.max(0) as u64,
            files: files.max(0) as u64,
        })
    }

    /// Drop messages received before `keep_since` (unix seconds) and keep at most
    /// `max_bodies` full texts, the ones of the newest messages win.
    // only the tests use it, not in the app
    #[cfg(test)]
    pub fn prune(&mut self, keep_since: i64, max_bodies: u32) -> Result<PruneReport> {
        self.prune_except(keep_since, max_bodies, &[])
    }

    /// Give free pages back to the disk. Also folds the wal file into the database.
    pub fn compact(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        Ok(())
    }

    /// Everything out, also the outbox, the local drafts and the marks: the account of
    /// this cache is removed, but the file itself is used again (the first account).
    pub fn wipe(&mut self) -> Result<()> {
        let tables: Vec<String> = {
            let mut q = self.conn.prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
            )?;
            let names = q.query_map([], |r| r.get(0))?;
            names.collect::<rusqlite::Result<_>>()?
        };
        // all or nothing, a half empty cache shows mails without a folder
        let tx = self.conn.transaction()?;
        for t in &tables {
            tx.execute(&format!("DELETE FROM \"{}\"", t.replace('"', "\"\"")), [])?;
        }
        tx.commit()?;
        self.compact()
    }

    /// Empty the whole cache. The next sync downloads everything again.
    /// The outbox stays: those mails are not on the server yet.
    pub fn clear(&mut self) -> Result<()> {
        // only what the server gives again. Proposals of agents, pins and snoozes and
        // the local marks are only here, they stay (like the outbox and local drafts)
        self.conn.execute_batch(
            "DELETE FROM att_files; DELETE FROM att_lists; DELETE FROM bodies; DELETE FROM messages; DELETE FROM folders; DELETE FROM photos; DELETE FROM taken_copies;",
        )?;
        self.compact()
    }
}
