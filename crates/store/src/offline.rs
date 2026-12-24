// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What "Available offline" keeps next to the mails: the attachment list of a mail
//! and the bytes of its pictures and files, so a mail opens whole without a server.
//! And the cleanup that leaves those folders alone.

use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::{PruneReport, Result, Store, StoreError};

pub(crate) const OFFLINE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS att_lists (
    message_id TEXT PRIMARY KEY,
    list TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS att_files (
    message_id TEXT NOT NULL,
    att_id TEXT NOT NULL,
    bytes BLOB NOT NULL,
    PRIMARY KEY (message_id, att_id)
);
";

/// one file kept, at most (the setting can not go over this either)
pub const MAX_OFFLINE_FILE: usize = 100 * 1024 * 1024;
/// an attachment list as text, at most
const MAX_LIST_BYTES: usize = 512 * 1024;

/// How far an offline folder is: mails in the cache, and the ones that are whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OfflineCount {
    pub messages: u64,
    pub ready: u64,
    /// texts and files of the folder, roughly
    pub bytes: u64,
}

/// "column NOT IN (?, ?, ...)" for `n` folders, "1" when there are none
fn not_in(column: &str, n: usize, offset: usize) -> String {
    if n == 0 {
        return "1".into();
    }
    let marks: Vec<String> = (0..n).map(|i| format!("?{}", i + offset)).collect();
    format!("{column} NOT IN ({})", marks.join(", "))
}

/// a mail of the folder is whole: a text, and its attachment list when it has files
/// or pictures in the text
const READY: &str = "EXISTS (SELECT 1 FROM bodies b WHERE b.id = m.id)
    AND (m.has_attachments = 0 AND NOT EXISTS (SELECT 1 FROM bodies b WHERE b.id = m.id
          AND b.html LIKE '%cid:%')
         OR EXISTS (SELECT 1 FROM att_lists a WHERE a.message_id = m.id))";

impl Store {
    pub fn put_att_list(&mut self, message_id: &str, list: &str) -> Result<()> {
        if list.len() > MAX_LIST_BYTES {
            return Err(StoreError::Invalid("attachment list too big"));
        }
        self.conn.execute(
            "INSERT INTO att_lists (message_id, list) VALUES (?1, ?2)
             ON CONFLICT(message_id) DO UPDATE SET list = excluded.list",
            params![message_id, list],
        )?;
        Ok(())
    }

    pub fn att_list(&self, message_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT list FROM att_lists WHERE message_id = ?1",
                params![message_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn put_att_file(&mut self, message_id: &str, att_id: &str, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_OFFLINE_FILE {
            return Err(StoreError::Invalid("attachment too big to keep"));
        }
        self.conn.execute(
            "INSERT INTO att_files (message_id, att_id, bytes) VALUES (?1, ?2, ?3)
             ON CONFLICT(message_id, att_id) DO UPDATE SET bytes = excluded.bytes",
            params![message_id, att_id, bytes],
        )?;
        Ok(())
    }

    pub fn att_file(&self, message_id: &str, att_id: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT bytes FROM att_files WHERE message_id = ?1 AND att_id = ?2",
                params![message_id, att_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn has_att_file(&self, message_id: &str, att_id: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM att_files WHERE message_id = ?1 AND att_id = ?2",
            params![message_id, att_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Mails of a folder that are not whole yet, newest first.
    pub fn offline_todo(&self, folder_id: &str, limit: u32) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT m.id FROM messages m WHERE m.folder_id = ?1 AND NOT ({READY})
             ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![folder_id, limit.clamp(1, 1000)], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many of the given ids the cache already has.
    pub fn known_ids(&self, ids: &[String]) -> Result<usize> {
        let mut st = self
            .conn
            .prepare("SELECT count(*) FROM messages WHERE id = ?1")?;
        let mut n = 0;
        for id in ids {
            let c: i64 = st.query_row(params![id], |r| r.get(0))?;
            if c > 0 {
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn offline_count(&self, folder_id: &str) -> Result<OfflineCount> {
        let (messages, ready): (i64, i64) = self.conn.query_row(
            &format!(
                "SELECT count(*), COALESCE(SUM(CASE WHEN {READY} THEN 1 ELSE 0 END), 0)
                 FROM messages m WHERE m.folder_id = ?1"
            ),
            params![folder_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let texts: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(length(b.text) + COALESCE(length(b.html), 0)), 0)
             FROM bodies b JOIN messages m ON m.id = b.id WHERE m.folder_id = ?1",
            params![folder_id],
            |r| r.get(0),
        )?;
        let files: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(length(f.bytes)), 0)
             FROM att_files f JOIN messages m ON m.id = f.message_id WHERE m.folder_id = ?1",
            params![folder_id],
            |r| r.get(0),
        )?;
        Ok(OfflineCount {
            messages: messages.max(0) as u64,
            ready: ready.max(0) as u64,
            bytes: (texts.max(0) + files.max(0)) as u64,
        })
    }

    /// The average size the server gave for the mails of a folder, None when it gave
    /// none (for the guess in the "big folder" question).
    pub fn average_size(&self, folder_id: &str) -> Result<Option<u64>> {
        let avg: Option<f64> = self.conn.query_row(
            "SELECT AVG(size) FROM messages WHERE folder_id = ?1 AND size > 0",
            params![folder_id],
            |r| r.get(0),
        )?;
        Ok(avg.filter(|a| a.is_finite() && *a > 0.).map(|a| a as u64))
    }

    /// Like `prune`, but the mails of `keep` (offline folders) stay, with their texts
    /// and files, and do not count for the cap on texts either.
    pub fn prune_except(
        &mut self,
        keep_since: i64,
        max_bodies: u32,
        keep: &[String],
    ) -> Result<PruneReport> {
        let tx = self.conn.transaction()?;
        let n = keep.len();
        let other = not_in("folder_id", n, 2);
        let other_m = not_in("m.folder_id", n, 2);
        let with_since = |sql: &str| -> rusqlite::Result<usize> {
            let mut args: Vec<rusqlite::types::Value> = vec![keep_since.into()];
            args.extend(keep.iter().map(|k| k.clone().into()));
            tx.execute(sql, params_from_iter(args))
        };
        with_since(&format!(
            "DELETE FROM bodies WHERE id IN (SELECT id FROM messages WHERE received < ?1 AND {other})"
        ))?;
        let messages =
            with_since(&format!("DELETE FROM messages WHERE received < ?1 AND {other}"))?;
        let orphans = tx.execute(
            "DELETE FROM bodies WHERE id NOT IN (SELECT id FROM messages)",
            [],
        )?;
        tx.execute(
            "DELETE FROM att_lists WHERE message_id NOT IN (SELECT id FROM messages)",
            [],
        )?;
        tx.execute(
            "DELETE FROM att_files WHERE message_id NOT IN (SELECT id FROM messages)",
            [],
        )?;
        // the cap: only over the texts of the other folders
        let mut args: Vec<rusqlite::types::Value> = vec![i64::from(max_bodies).into()];
        args.extend(keep.iter().map(|k| k.clone().into()));
        let over = tx.execute(
            &format!(
                "DELETE FROM bodies WHERE id IN (
                    SELECT b.id FROM bodies b JOIN messages m ON m.id = b.id
                    WHERE {other_m}
                    ORDER BY m.received DESC LIMIT -1 OFFSET ?1)"
            ),
            params_from_iter(args),
        )?;
        tx.commit()?;
        Ok(PruneReport {
            messages,
            bodies: orphans + over,
        })
    }

    /// The kept files and lists of a folder away (it is not offline anymore). The
    /// mails and texts stay, the normal cleanup takes those.
    pub fn drop_offline_files(&mut self, folder_id: &str) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let files = tx.execute(
            "DELETE FROM att_files WHERE message_id IN (SELECT id FROM messages WHERE folder_id = ?1)",
            params![folder_id],
        )?;
        tx.execute(
            "DELETE FROM att_lists WHERE message_id IN (SELECT id FROM messages WHERE folder_id = ?1)",
            params![folder_id],
        )?;
        tx.commit()?;
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use outlook_core::{MessageBody, MessageSummary};

    use super::*;

    fn msg(id: &str, folder: &str, received: i64, files: bool) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            subject: "s".into(),
            from: "f".into(),
            preview: "p".into(),
            received,
            is_read: true,
            flagged: false,
            has_attachments: files,
            from_address: String::new(),
            conversation_id: String::new(),
            categories: Vec::new(),
            focused: true,
            is_draft: false,
            high_importance: false,
            pinned: false,
            mentioned: false,
            to: String::new(),
            invite: false,
            size: 2000,
            verb: 0,
            sender_auth: 0,
            arrived: 0,
        }
    }

    fn body(id: &str, html: Option<&str>) -> MessageBody {
        MessageBody {
            id: id.into(),
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
            from: String::new(),
            text: "hello".into(),
            html: html.map(str::to_owned),
        }
    }

    fn store() -> Store {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[
            msg("old-off", "off", 100, true),
            msg("new-off", "off", 900, false),
            msg("old-in", "in", 100, false),
            msg("new-in", "in", 900, false),
            msg("mid-in", "in", 500, false),
        ])
        .unwrap();
        for id in ["old-off", "new-off", "old-in", "new-in", "mid-in"] {
            s.put_body(&body(id, None)).unwrap();
        }
        s.put_att_list("old-off", "[]").unwrap();
        s.put_att_file("old-off", "a1", b"file").unwrap();
        s.put_att_list("old-in", "[]").unwrap();
        s
    }

    #[test]
    fn cleanup_skips_offline_folders() {
        let mut s = store();
        let r = s.prune_except(400, 1000, &["off".to_string()]).unwrap();
        assert_eq!(r.messages, 1);
        assert!(s.message("old-off").unwrap().is_some());
        assert!(s.body("old-off").unwrap().is_some());
        assert_eq!(s.att_file("old-off", "a1").unwrap().as_deref(), Some(&b"file"[..]));
        assert!(s.message("old-in").unwrap().is_none());
        // the list of a mail that is gone goes too
        assert!(s.att_list("old-in").unwrap().is_none());
    }

    #[test]
    fn body_cap_does_not_count_offline_texts() {
        let mut s = store();
        s.prune_except(0, 1, &["off".to_string()]).unwrap();
        // the newest of the other folder stays, the rest of its texts go
        assert!(s.body("new-in").unwrap().is_some());
        assert!(s.body("mid-in").unwrap().is_none());
        assert!(s.body("old-in").unwrap().is_none());
        // offline texts all stay
        assert!(s.body("old-off").unwrap().is_some());
        assert!(s.body("new-off").unwrap().is_some());
    }

    #[test]
    fn without_offline_folders_it_is_the_normal_cleanup() {
        let mut s = store();
        let r = s.prune_except(400, 1000, &[]).unwrap();
        assert_eq!(r.messages, 2);
        assert!(s.message("old-off").unwrap().is_none());
        assert!(s.att_file("old-off", "a1").unwrap().is_none());
    }

    #[test]
    fn todo_and_count_follow_texts_and_lists() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[
            msg("a", "f", 3, true),
            msg("b", "f", 2, false),
            msg("c", "f", 1, false),
        ])
        .unwrap();
        // b: a text without pictures, whole; c: a text with a cid picture, needs a list
        s.put_body(&body("b", None)).unwrap();
        s.put_body(&body("c", Some("<img src=\"cid:x\">"))).unwrap();
        assert_eq!(s.offline_todo("f", 10).unwrap(), vec!["a", "c"]);
        let c = s.offline_count("f").unwrap();
        assert_eq!((c.messages, c.ready), (3, 1));
        s.put_body(&body("a", None)).unwrap();
        s.put_att_list("a", "[]").unwrap();
        s.put_att_list("c", "[]").unwrap();
        assert!(s.offline_todo("f", 10).unwrap().is_empty());
        assert_eq!(s.offline_count("f").unwrap().ready, 3);
        assert_eq!(s.known_ids(&["a".into(), "zz".into()]).unwrap(), 1);
        assert_eq!(s.average_size("f").unwrap(), Some(2000));
    }

    #[test]
    fn dropping_offline_files_keeps_the_mails() {
        let mut s = store();
        assert_eq!(s.drop_offline_files("off").unwrap(), 1);
        assert!(s.att_list("old-off").unwrap().is_none());
        assert!(s.message("old-off").unwrap().is_some());
        assert!(s.has_att_file("old-off", "a1").is_ok_and(|b| !b));
    }
}
