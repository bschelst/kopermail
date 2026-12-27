// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The folders of the cache and their counts.

use super::*;

impl Store {
    pub fn upsert_folders(&mut self, folders: &[Folder]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO folders (id, name, unread, parent_id, total) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, unread = excluded.unread,
                   parent_id = excluded.parent_id, total = excluded.total",
            )?;
            for f in folders {
                st.execute(params![f.id, f.name, f.unread, f.parent_id, f.total])?;
            }
        }
        tx.commit()?;
        folders.iter().for_each(|f| self.taken.counted(&f.id));
        Ok(())
    }

    /// Inbox, drafts, sent... get a low rank so they come first, the rest stays alphabetic.
    pub fn set_folder_ranks(&mut self, ranks: &[(String, u32)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE folders SET rank = 1000", [])?;
        {
            let mut st = tx.prepare("UPDATE folders SET rank = ?2 WHERE id = ?1")?;
            for (id, rank) in ranks {
                st.execute(params![id, rank])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The unread count of one folder as the server says it.
    pub fn set_unread(&mut self, folder_id: &str, unread: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE folders SET unread = ?2 WHERE id = ?1",
            params![folder_id, unread],
        )?;
        self.taken.counted(folder_id);
        Ok(())
    }

    /// New unread counts for folders already cached, nothing else changes.
    pub fn update_unread(&mut self, folders: &[Folder]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("UPDATE folders SET unread = ?2 WHERE id = ?1")?;
            for f in folders {
                st.execute(params![f.id, f.unread])?;
            }
        }
        tx.commit()?;
        folders.iter().for_each(|f| self.taken.counted(&f.id));
        Ok(())
    }

    /// The well-known folders from the last full sync, (id, rank).
    pub fn folder_ranks(&self) -> Result<Vec<(String, u32)>> {
        let mut st = self
            .conn
            .prepare("SELECT id, rank FROM folders WHERE rank < 1000 ORDER BY rank")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn folders(&self) -> Result<Vec<Folder>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, unread, parent_id, total FROM folders ORDER BY rank, name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Folder {
                id: r.get(0)?,
                name: r.get(1)?,
                unread: r.get(2)?,
                parent_id: r.get(3)?,
                total: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Id of a well-known folder by its rank from the sync: 0 inbox, 1 drafts, 2 sent,
    /// 3 deleted, 4 junk, 5 archive.
    pub fn folder_by_rank(&self, rank: u32) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE rank = ?1 LIMIT 1",
                params![rank],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// After a full folder sync: folders the server no longer has go, with their mail.
    pub fn retain_folders(&mut self, keep: &[String]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS keep_ids (id TEXT PRIMARY KEY); DELETE FROM keep_ids;",
        )?;
        {
            let mut st = tx.prepare("INSERT OR IGNORE INTO keep_ids (id) VALUES (?1)")?;
            for id in keep {
                st.execute(params![id])?;
            }
        }
        tx.execute(
            "DELETE FROM bodies WHERE id IN (SELECT id FROM messages
               WHERE folder_id NOT IN (SELECT id FROM keep_ids))",
            [],
        )?;
        tx.execute(
            "DELETE FROM messages WHERE folder_id NOT IN (SELECT id FROM keep_ids)",
            [],
        )?;
        let gone = tx.execute(
            "DELETE FROM folders WHERE id NOT IN (SELECT id FROM keep_ids)",
            [],
        )?;
        tx.execute_batch("DELETE FROM keep_ids;")?;
        tx.commit()?;
        Ok(gone)
    }

    /// Rows without a parent that are not in `top` (the real top level), with their mail.
    pub fn drop_stale_top_level(&mut self, top: &[String]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS top_ids (id TEXT PRIMARY KEY); DELETE FROM top_ids;",
        )?;
        {
            let mut st = tx.prepare("INSERT OR IGNORE INTO top_ids (id) VALUES (?1)")?;
            for id in top {
                st.execute(params![id])?;
            }
        }
        let stale =
            "SELECT id FROM folders WHERE parent_id IS NULL AND id NOT IN (SELECT id FROM top_ids)";
        tx.execute(
            &format!("DELETE FROM bodies WHERE id IN (SELECT id FROM messages WHERE folder_id IN ({stale}))"),
            [],
        )?;
        tx.execute(
            &format!("DELETE FROM messages WHERE folder_id IN ({stale})"),
            [],
        )?;
        let gone = tx.execute(&format!("DELETE FROM folders WHERE id IN ({stale})"), [])?;
        tx.execute_batch("DELETE FROM top_ids;")?;
        tx.commit()?;
        Ok(gone)
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE folders SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
        Ok(())
    }

    pub fn folder_stats(&self, folder_id: &str) -> Result<FolderStats> {
        let (messages, unread, oldest, newest): (i64, i64, i64, i64) = self.conn.query_row(
            "SELECT count(*), COALESCE(SUM(is_read = 0), 0), COALESCE(MIN(received), 0),
                    COALESCE(MAX(received), 0)
             FROM messages WHERE folder_id = ?1",
            [folder_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let bodies: i64 = self.conn.query_row(
            "SELECT count(*) FROM bodies b JOIN messages m ON m.id = b.id WHERE m.folder_id = ?1",
            [folder_id],
            |r| r.get(0),
        )?;
        Ok(FolderStats {
            messages: messages.max(0) as u64,
            unread: unread.max(0) as u64,
            bodies: bodies.max(0) as u64,
            oldest,
            newest,
        })
    }
}
