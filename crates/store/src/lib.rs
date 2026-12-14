// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Local sqlite cache: folders, message summaries and drafts proposed by agents.

use std::path::{Path, PathBuf};

use outlook_core::{Folder, MessageBody, MessageSummary};
use rusqlite::{Connection, OptionalExtension, params};

mod local_drafts;
mod local_marks;
mod offline;
mod outbox;
mod pending;
mod photos;
mod query_search;
mod search_filter;
mod stats;
pub use local_drafts::MAX_LOCAL_DRAFT_BYTES;
pub use local_marks::MAX_LOCAL_PASS;
pub use offline::{MAX_OFFLINE_FILE, OfflineCount};
pub use outbox::MAX_OUTBOX_BYTES;
pub use photos::{CachedPhoto, KEEP_PHOTO_SECS, MAX_PHOTO_ADDRESS, MAX_PHOTO_BYTES};
pub use pending::{Added, MAX_PENDING, PendingOp, PendingRow, Place};
pub use search_filter::LocalFilter;
pub use stats::{BUCKET_SECS, FolderUsage, MAX_SENDERS, SenderCount};

pub const MAX_PAGE: u32 = 200;

/// A time window on the received time, unix seconds. `from` counts in, `until` not,
/// None is open at that side
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceivedRange {
    pub from: Option<i64>,
    pub until: Option<i64>,
}
/// rows one folder list can show after loading older mail a few times
pub const MAX_LIST: u32 = 5000;
/// the columns every message read takes, the local pin comes from local_state
macro_rules! message_cols {
    () => {
        "SELECT m.id, m.folder_id, m.subject, m.sender, m.preview, m.received, m.is_read,
    m.flagged, m.has_attachments, m.from_address, m.conversation_id, m.categories, m.focused,
    m.is_draft, m.high_importance, COALESCE(l.pinned, 0), m.mentioned,
    m.recipients, m.invite, m.size, m.verb, m.sender_auth"
    };
}
/// every message read goes through this
const SELECT: &str = concat!(
    message_cols!(),
    " FROM messages m LEFT JOIN local_state l ON l.id = m.id"
);
/// the pinned ones only: starts from the (few) pins, not from the whole folder.
/// CROSS JOIN keeps sqlite at that order
const SELECT_PINNED: &str = concat!(
    message_cols!(),
    " FROM local_state l CROSS JOIN messages m ON m.id = l.id"
);
/// page cache per connection in KiB (negative = KiB for sqlite), every page from disk
/// is decrypted again so the default 2 MB costs a lot on a big cache. Not more,
/// there are several connections per account and a few accounts
const CACHE_KIB: i64 = 16 * 1024;
/// page cache of a read-only connection, these do short reads only
const READER_CACHE_KIB: i64 = 4 * 1024;
/// page cache of an account in the background, it only syncs and nobody reads it
const BACKGROUND_CACHE_KIB: i64 = 4 * 1024;
/// snoozed messages stay hidden until their time
const VISIBLE: &str = "(l.snooze_until IS NULL OR l.snooze_until <= unixepoch())";
const SEP: char = '\u{1e}';
const MAX_SUGGESTIONS: u32 = 20;

/// Which part of a focused inbox to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    All,
    Focused,
    Other,
}
pub const MAX_DRAFT_BYTES: usize = 64 * 1024;
/// the biggest blob put_kv takes (a cache of to do is far less)
pub const MAX_KV_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("invalid input: {0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageStats {
    pub bytes: u64,
    pub folders: u64,
    pub messages: u64,
    pub bodies: u64,
}

/// What the local cache holds in bytes, roughly: the kept full texts and the files of
/// offline mails. The rest of the file is the mail list itself and its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalBytes {
    pub texts: u64,
    pub files: u64,
}

/// What the cache has of one folder, for the card when you hover it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FolderStats {
    pub messages: u64,
    pub unread: u64,
    pub bodies: u64,
    /// unix seconds of the oldest and newest cached mail, 0 when there is none
    pub oldest: i64,
    pub newest: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PruneReport {
    pub messages: usize,
    pub bodies: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftProposal {
    pub id: i64,
    pub reply_to: String,
    pub body: String,
    pub source: String,
}

pub struct Store {
    conn: Connection,
    /// how a second read-only connection finds this cache, None for in memory
    reader: Option<ReaderSpec>,
}

/// File and key of a cache on disk, to open an extra read-only connection with
/// (the search runs on that one so it does not wait on the shared store lock).
/// No Debug on purpose: the key must not end up in a log.
#[derive(Clone)]
pub struct ReaderSpec {
    path: PathBuf,
    key_hex: Option<String>,
}

impl ReaderSpec {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A read-only connection on the same file. WAL mode lets it read while the main
    /// connection writes.
    pub fn open(&self) -> Result<Store> {
        use rusqlite::OpenFlags;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.path, flags)?;
        if let Some(key) = &self.key_hex {
            // checked as 64 hex chars in open_encrypted, safe inside the pragma
            conn.execute_batch(&format!("PRAGMA key = \"x'{key}'\";"))?;
        }
        conn.pragma_update(None, "query_only", true)?;
        conn.pragma_update(None, "cache_size", -READER_CACHE_KIB)?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| StoreError::Invalid("cannot open the mail cache for reading"))?;
        Ok(Store { conn, reader: None })
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS folders (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    unread INTEGER NOT NULL DEFAULT 0,
    rank INTEGER NOT NULL DEFAULT 1000,
    parent_id TEXT,
    total INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    folder_id TEXT NOT NULL,
    subject TEXT NOT NULL,
    sender TEXT NOT NULL,
    preview TEXT NOT NULL,
    received INTEGER NOT NULL,
    is_read INTEGER NOT NULL,
    flagged INTEGER NOT NULL DEFAULT 0,
    has_attachments INTEGER NOT NULL DEFAULT 0,
    from_address TEXT NOT NULL DEFAULT '',
    conversation_id TEXT NOT NULL DEFAULT '',
    categories TEXT NOT NULL DEFAULT '',
    focused INTEGER NOT NULL DEFAULT 1,
    is_draft INTEGER NOT NULL DEFAULT 0,
    high_importance INTEGER NOT NULL DEFAULT 0,
    mentioned INTEGER NOT NULL DEFAULT 0,
    recipients TEXT NOT NULL DEFAULT '',
    invite INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    verb INTEGER NOT NULL DEFAULT 0,
    sender_auth INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS local_state (
    id TEXT PRIMARY KEY,
    pinned INTEGER NOT NULL DEFAULT 0,
    snooze_until INTEGER
);
CREATE TABLE IF NOT EXISTS kv (
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL,
    saved INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS bodies (
    id TEXT PRIMARY KEY,
    recipients TEXT NOT NULL,
    text TEXT NOT NULL,
    html TEXT,
    sender TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS messages_by_folder ON messages(folder_id, received DESC);
CREATE TABLE IF NOT EXISTS draft_proposals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    reply_to TEXT NOT NULL,
    body TEXT NOT NULL,
    source TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT (unixepoch())
);
";

impl Store {
    /// Plain database, only for tests and the in-memory demo. The app uses open_encrypted.
    pub fn open(path: &Path) -> Result<Self> {
        let reader = ReaderSpec {
            path: path.to_path_buf(),
            key_hex: None,
        };
        Self::init(Connection::open(path)?, Some(reader))
    }

    /// SQLCipher database. `key_hex` is 64 hex chars (32 random bytes, raw key, no kdf).
    /// An old unencrypted cache at `path` is removed first, it is only a cache and the
    /// next sync fills it again. Returns whether such an old cache was removed.
    pub fn open_encrypted(path: &Path, key_hex: &str) -> Result<(Self, bool)> {
        let valid = key_hex.len() == 64 && key_hex.bytes().all(|b| b.is_ascii_hexdigit());
        if !valid {
            return Err(StoreError::Invalid("cache key must be 64 hex chars"));
        }
        let replaced_plain = is_plain_sqlite(path);
        if replaced_plain {
            remove_db_files(path);
        }
        let conn = Connection::open(path)?;
        // key_hex is checked above to be hex only, so it cannot break out of the pragma
        conn.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))?;
        // the first real read fails here when the key is wrong
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| StoreError::Invalid("cannot open the mail cache with this key"))?;
        let reader = ReaderSpec {
            path: path.to_path_buf(),
            key_hex: Some(key_hex.to_owned()),
        };
        Ok((Self::init(conn, Some(reader))?, replaced_plain))
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    /// The page cache for the open account (big) or a background one (small). Making
    /// it smaller frees the pages above the new size right away.
    pub fn set_background(&self, background: bool) -> Result<()> {
        let kib = if background { BACKGROUND_CACHE_KIB } else { CACHE_KIB };
        self.conn.pragma_update(None, "cache_size", -kib)?;
        Ok(())
    }

    /// For a extra read-only connection, None for a cache in memory.
    pub fn reader_spec(&self) -> Option<ReaderSpec> {
        self.reader.clone()
    }

    fn init(conn: Connection, reader: Option<ReaderSpec>) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // FULL also in WAL: the outbox and local drafts are here, a power cut must not
        // take the last commit (NORMAL can)
        conn.pragma_update(None, "synchronous", "FULL")?;
        // the window app and the terminal version can write at the same time: the
        // second waits a moment for the lock in stead of failing with "locked"
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "cache_size", -CACHE_KIB)?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(offline::OFFLINE_SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn, reader })
    }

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

    /// Oldest received time in a folder, where "load older" goes on from.
    pub fn oldest(&self, folder_id: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MIN(received), 0) FROM messages WHERE folder_id = ?1",
            params![folder_id],
            |r| r.get(0),
        )?)
    }

    /// Newest received time in a folder, to see if a sync brought new mail.
    pub fn newest(&self, folder_id: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(received), 0) FROM messages WHERE folder_id = ?1",
            params![folder_id],
            |r| r.get(0),
        )?)
    }

    /// Unread messages newer than `since`, for the new mail notification.
    pub fn unread_since(
        &self,
        folder_id: &str,
        since: i64,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.folder_id = ?1 AND m.received > ?2 AND m.is_read = 0
             ORDER BY m.received DESC LIMIT ?3"
        ))?;
        let rows = st.query_map(
            params![folder_id, since, limit.clamp(1, MAX_PAGE)],
            row_to_message,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

    pub fn upsert_messages(&mut self, messages: &[MessageSummary]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO messages (id, folder_id, subject, sender, preview, received, is_read, flagged,
                   has_attachments, from_address, conversation_id, categories, focused, is_draft,
                   high_importance, mentioned, recipients, invite, size, verb, sender_auth)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                 ON CONFLICT(id) DO UPDATE SET folder_id = excluded.folder_id, subject = excluded.subject,
                   sender = excluded.sender, preview = excluded.preview, received = excluded.received,
                   is_read = excluded.is_read, flagged = excluded.flagged,
                   has_attachments = excluded.has_attachments, from_address = excluded.from_address,
                   conversation_id = excluded.conversation_id,
                   categories = CASE WHEN EXISTS (SELECT 1 FROM local_marks k WHERE k.id = messages.id)
                     THEN messages.categories ELSE excluded.categories END,
                   focused = CASE WHEN EXISTS (SELECT 1 FROM local_marks k WHERE k.id = messages.id)
                     THEN messages.focused ELSE excluded.focused END,
                   is_draft = excluded.is_draft,
                   high_importance = excluded.high_importance, mentioned = excluded.mentioned,
                   recipients = excluded.recipients, invite = excluded.invite,
                   size = CASE WHEN excluded.size > 0 THEN excluded.size ELSE messages.size END,
                   verb = excluded.verb,
                   sender_auth = CASE WHEN excluded.sender_auth > 0 THEN excluded.sender_auth ELSE messages.sender_auth END",
            )?;
            for m in messages {
                st.execute(params![
                    m.id,
                    m.folder_id,
                    m.subject,
                    m.from,
                    m.preview,
                    m.received,
                    m.is_read,
                    m.flagged,
                    m.has_attachments,
                    m.from_address,
                    m.conversation_id,
                    join(&m.categories),
                    m.focused,
                    m.is_draft,
                    m.high_importance,
                    m.mentioned,
                    m.to,
                    m.invite,
                    m.size.min(i64::MAX as u64) as i64,
                    m.verb,
                    m.sender_auth
                ])?;
            }
        }
        // what the user changed offline stays over what the server says, until it is sent
        pending::reapply(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Newest first. `limit` is capped at MAX_PAGE so a caller cannot ask for the whole mailbox.
    pub fn messages(&self, folder_id: &str, limit: u32) -> Result<Vec<MessageSummary>> {
        self.messages_in(folder_id, Focus::All, limit)
    }

    /// Pinned first, then newest first. Snoozed ones are left out until their time.
    pub fn messages_in(
        &self,
        folder_id: &str,
        focus: Focus,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        let limit = limit.clamp(1, MAX_LIST);
        let focus_sql = match focus {
            Focus::All => "",
            Focus::Focused => " AND m.focused = 1",
            Focus::Other => " AND m.focused = 0",
        };
        // two steps so both go over an index: the pinned ones of the folder first, then
        // the rest newest first straight from messages_by_folder. In one query with
        // ORDER BY pinned sqlite had to sort the whole folder (64 ms at 40k mails)
        let mut st = self.conn.prepare(&format!(
            "{SELECT_PINNED} WHERE l.pinned = 1 AND m.folder_id = ?1 AND {VISIBLE}{focus_sql}
             ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let mut out: Vec<MessageSummary> = st
            .query_map(params![folder_id, limit], row_to_message)?
            .collect::<rusqlite::Result<_>>()?;
        let rest = limit.saturating_sub(out.len() as u32);
        if rest == 0 {
            return Ok(out);
        }
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.folder_id = ?1 AND {VISIBLE}{focus_sql}
               AND COALESCE(l.pinned, 0) = 0
             ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![folder_id, rest], row_to_message)?;
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Unread mail in Other of a folder: how many, and the newest few senders (each
    /// once), for the "Other mails" line on top of Focused.
    pub fn other_unread(&self, folder_id: &str) -> Result<(u32, Vec<String>)> {
        let count: u32 = self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages m LEFT JOIN local_state l ON l.id = m.id
                 WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE}"
            ),
            params![folder_id],
            |r| r.get(0),
        )?;
        let mut st = self.conn.prepare(&format!(
            "SELECT m.sender FROM messages m LEFT JOIN local_state l ON l.id = m.id
             WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE}
             ORDER BY m.received DESC LIMIT 20"
        ))?;
        let mut senders: Vec<String> = Vec::new();
        for name in st.query_map(params![folder_id], |r| r.get::<_, String>(0))? {
            let name = name?;
            if !name.is_empty() && !senders.contains(&name) {
                senders.push(name);
            }
            if senders.len() == 3 {
                break;
            }
        }
        Ok((count, senders))
    }

    /// The whole thread over all folders, oldest first like a conversation reads.
    pub fn conversation(&self, conversation_id: &str) -> Result<Vec<MessageSummary>> {
        if conversation_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.conversation_id = ?1 ORDER BY m.received ASC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![conversation_id, MAX_PAGE], row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The mails of a thread over all folders (Sent too), newest first, for the opened
    /// conversation in the list. Snoozed ones stay away like in the folder list.
    pub fn conversation_newest(&self, conversation_id: &str) -> Result<Vec<MessageSummary>> {
        if conversation_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.conversation_id = ?1 AND {VISIBLE} ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![conversation_id, MAX_PAGE], row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many mails each of these threads has over all folders. Empty ids are left out.
    pub fn conversation_counts(
        &self,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, usize>> {
        let mut out = std::collections::HashMap::new();
        let ids: Vec<&String> = ids.iter().filter(|i| !i.is_empty()).collect();
        // in bits, sqlite has a limit on the number of ? in one query
        for part in ids.chunks(400) {
            let marks = vec!["?"; part.len()].join(",");
            let mut st = self.conn.prepare(&format!(
                "SELECT m.conversation_id, COUNT(*) FROM messages m \
                 LEFT JOIN local_state l ON l.id = m.id \
                 WHERE m.conversation_id IN ({marks}) AND {VISIBLE} \
                 GROUP BY m.conversation_id"
            ))?;
            let rows = st.query_map(rusqlite::params_from_iter(part.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (id, n) = row?;
                out.insert(id, usize::try_from(n).unwrap_or(0));
            }
        }
        Ok(out)
    }

    /// The flagged mails over all folders, newest first (the "Flagged email" of to do).
    pub fn flagged(&self, limit: u32) -> Result<Vec<MessageSummary>> {
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.flagged = 1 AND {VISIBLE} ORDER BY m.received DESC LIMIT ?1"
        ))?;
        let rows = st.query_map(params![limit.min(MAX_LIST)], row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn message(&self, id: &str) -> Result<Option<MessageSummary>> {
        Ok(self
            .conn
            .query_row(
                &format!("{SELECT} WHERE m.id = ?1"),
                params![id],
                row_to_message,
            )
            .optional()?)
    }

    /// A small blob of the app (a cache of to do), encrypted like the rest of the
    /// store. Over MAX_KV_BYTES is refused.
    pub fn put_kv(&mut self, key: &str, value: &[u8], saved: i64) -> Result<()> {
        if value.len() > MAX_KV_BYTES {
            return Err(StoreError::Invalid("too big for the cache"));
        }
        self.conn.execute(
            "INSERT INTO kv (key, value, saved) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, saved = excluded.saved",
            params![key, value, saved],
        )?;
        Ok(())
    }

    /// The blob and when it was saved (unix seconds).
    pub fn get_kv(&self, key: &str) -> Result<Option<(Vec<u8>, i64)>> {
        let mut st = self
            .conn
            .prepare("SELECT value, saved FROM kv WHERE key = ?1")?;
        let mut rows = st.query(params![key])?;
        match rows.next()? {
            Some(r) => Ok(Some((r.get(0)?, r.get(1)?))),
            None => Ok(None),
        }
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO local_state (id, pinned) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET pinned = excluded.pinned",
            params![id, pinned],
        )?;
        Ok(())
    }

    /// Hide until `until` (unix seconds). None wakes it up now.
    pub fn snooze(&mut self, id: &str, until: Option<i64>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO local_state (id, snooze_until) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET snooze_until = excluded.snooze_until",
            params![id, until],
        )?;
        Ok(())
    }

    /// Snoozed messages whose time has come, so the app can mark them unread again.
    pub fn take_woken(&mut self) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        let ids: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT id FROM local_state
                 WHERE snooze_until IS NOT NULL AND snooze_until <= unixepoch()",
            )?;
            st.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        tx.execute(
            "UPDATE local_state SET snooze_until = NULL WHERE snooze_until <= unixepoch()",
            [],
        )?;
        tx.commit()?;
        Ok(ids)
    }

    pub fn set_categories(&mut self, id: &str, categories: &[String]) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET categories = ?2 WHERE id = ?1",
            params![id, join(categories)],
        )?;
        Ok(())
    }

    pub fn set_focused(&mut self, id: &str, focused: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET focused = ?2 WHERE id = ?1",
            params![id, focused],
        )?;
        Ok(())
    }

    /// "Name <address>" of people seen before, for the To/Cc/Bcc suggestions.
    pub fn suggest_addresses(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, MAX_SUGGESTIONS);
        // who you wrote to first, like outlook. Before only senders came from the
        // cache, someone you only mailed was only found by the server, and that one
        // came late or not at all
        let mut out = self.sent_to_matches(prefix, limit)?;
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|l| suggestion_key(l)).collect();
        for l in self.sender_matches(prefix, limit)? {
            if out.len() >= limit as usize {
                break;
            }
            if seen.insert(suggestion_key(&l)) {
                out.push(l);
            }
        }
        Ok(out)
    }

    /// The To people of the Sent Items (rank 2 of the sync) that fit the typed part,
    /// newest mail first.
    fn sent_to_matches(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let any = format!("%{}%", like_escape(prefix));
        let mut st = self.conn.prepare(
            "SELECT recipients FROM messages
             WHERE folder_id IN (SELECT id FROM folders WHERE rank = 2)
               AND recipients LIKE ?1 ESCAPE '\\'
             ORDER BY received DESC LIMIT 200",
        )?;
        let rows = st.query_map(params![any], |r| r.get::<_, String>(0))?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for line in rows {
            for one in line?.split("; ") {
                let one = one.trim();
                if !recipient_fits(one, prefix) || !seen.insert(suggestion_key(one)) {
                    continue;
                }
                out.push(one.to_owned());
                if out.len() >= limit as usize {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    fn sender_matches(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        let escaped = like_escape(prefix);
        let starts = format!("{escaped}%");
        let words = format!("% {escaped}%");
        let mut st = self.conn.prepare(
            "SELECT sender, from_address, max(received) AS last FROM messages
             WHERE from_address <> '' AND (from_address LIKE ?1 ESCAPE '\\'
               OR sender LIKE ?1 ESCAPE '\\' OR sender LIKE ?2 ESCAPE '\\')
             GROUP BY lower(from_address) ORDER BY last DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![starts, words, limit], |r| {
            let name: String = r.get(0)?;
            let addr: String = r.get(1)?;
            Ok(if name.is_empty() || name.eq_ignore_ascii_case(&addr) {
                addr
            } else {
                format!("{name} <{addr}>")
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Also moves the folder unread count, so the list stays right without a sync.
    pub fn set_read(&mut self, id: &str, read: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        let current: Option<(bool, String)> = tx
            .query_row(
                "SELECT is_read, folder_id FROM messages WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((was, folder)) = current
            && was != read
        {
            tx.execute(
                "UPDATE messages SET is_read = ?2 WHERE id = ?1",
                params![id, read],
            )?;
            let delta: i64 = if read { -1 } else { 1 };
            tx.execute(
                "UPDATE folders SET unread = MAX(0, unread + ?2) WHERE id = ?1",
                params![folder, delta],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_flagged(&mut self, id: &str, flagged: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET flagged = ?2 WHERE id = ?1",
            params![id, flagged],
        )?;
        Ok(())
    }

    /// After a move or delete on the server. The next sync brings it back in its new folder.
    pub fn remove_message(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        // an unread mail that goes away takes one off the unread count of its folder
        tx.execute(
            "UPDATE folders SET unread = MAX(unread - 1, 0)
             WHERE id = (SELECT folder_id FROM messages WHERE id = ?1 AND is_read = 0)",
            params![id],
        )?;
        tx.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
        tx.execute("DELETE FROM bodies WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn put_body(&mut self, body: &MessageBody) -> Result<()> {
        let recipients = format!(
            "{}\u{1f}{}\u{1f}{}",
            join(&body.to),
            join(&body.cc),
            join(&body.bcc)
        );
        self.conn.execute(
            "INSERT INTO bodies (id, recipients, text, html, sender) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET recipients = excluded.recipients, text = excluded.text,
               html = excluded.html, sender = excluded.sender",
            params![body.id, recipients, body.text, body.html, body.from],
        )?;
        Ok(())
    }

    pub fn body(&self, id: &str) -> Result<Option<MessageBody>> {
        let row: Option<(String, String, Option<String>, String)> = self
            .conn
            .query_row(
                "SELECT recipients, text, html, sender FROM bodies WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(row.map(|(recipients, text, html, from)| {
            let mut parts = recipients.split('\u{1f}');
            let mut next = || split(parts.next().unwrap_or(""));
            MessageBody {
                id: id.to_owned(),
                to: next(),
                cc: next(),
                bcc: next(),
                from,
                text,
                html,
            }
        }))
    }

    /// Search the local cache in subject, sender and preview. Newest first.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<MessageSummary>> {
        self.search_in(query, None, limit)
    }

    /// The same, only in one folder when `folder` is given.
    pub fn search_in(
        &self,
        query: &str,
        folder: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", like_escape(query));
        // ?3 null: every folder
        let mut st = self.conn.prepare(&format!(
            "{SELECT}
             WHERE (m.subject LIKE ?1 ESCAPE '\\' OR m.sender LIKE ?1 ESCAPE '\\'
               OR m.preview LIKE ?1 ESCAPE '\\' OR m.from_address LIKE ?1 ESCAPE '\\')
               AND (?3 IS NULL OR m.folder_id = ?3)
             ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(
            params![pattern, limit.clamp(1, MAX_PAGE), folder],
            row_to_message,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// For agents: one page of a folder, newest first, pinned ones not on top. Only the
    /// mails received in `range` (unix seconds, from included, until not). Skips
    /// `offset` mails and gives at most `limit` (max MAX_PAGE). The bool says there
    /// is more after this page: one extra is asked for that
    pub fn messages_page(
        &self,
        folder_id: &str,
        range: ReceivedRange,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<MessageSummary>, bool)> {
        let limit = limit.clamp(1, MAX_PAGE);
        // m.id too, else mails with the same time can swap between two pages
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.folder_id = ?1 AND {VISIBLE}
               AND (?4 IS NULL OR m.received >= ?4) AND (?5 IS NULL OR m.received < ?5)
             ORDER BY m.received DESC, m.id DESC LIMIT ?2 OFFSET ?3"
        ))?;
        let rows = st.query_map(
            params![folder_id, limit + 1, offset, range.from, range.until],
            row_to_message,
        )?;
        let all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(split_more(all, limit))
    }

    /// The same as `search_in` for one folder, in pages like `messages_page`.
    pub fn search_page(
        &self,
        query: &str,
        folder_id: &str,
        range: ReceivedRange,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<MessageSummary>, bool)> {
        let query = query.trim();
        if query.is_empty() {
            return Ok((Vec::new(), false));
        }
        let limit = limit.clamp(1, MAX_PAGE);
        let pattern = format!("%{}%", like_escape(query));
        let mut st = self.conn.prepare(&format!(
            "{SELECT}
             WHERE (m.subject LIKE ?1 ESCAPE '\\' OR m.sender LIKE ?1 ESCAPE '\\'
               OR m.preview LIKE ?1 ESCAPE '\\' OR m.from_address LIKE ?1 ESCAPE '\\')
               AND m.folder_id = ?2
               AND (?5 IS NULL OR m.received >= ?5) AND (?6 IS NULL OR m.received < ?6)
             ORDER BY m.received DESC, m.id DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let rows = st.query_map(
            params![pattern, folder_id, limit + 1, offset, range.from, range.until],
            row_to_message,
        )?;
        let all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(split_more(all, limit))
    }

    /// A pragma that answers one number. SQLCipher answers some of them as text (column
    /// cipher_page_size), so both are read.
    fn pragma_number(&self, name: &'static str) -> Result<i64> {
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

    /// Empty the whole cache. The next sync downloads everything again.
    /// The outbox stays: those mails are not on the server yet.
    pub fn clear(&mut self) -> Result<()> {
        // only what the server gives again. Proposals of agents, pins and snoozes and
        // the local marks are only here, they stay (like the outbox and local drafts)
        self.conn.execute_batch(
            "DELETE FROM att_files; DELETE FROM att_lists; DELETE FROM bodies; DELETE FROM messages; DELETE FROM folders; DELETE FROM photos;",
        )?;
        self.compact()
    }

    /// Agents never send mail. They only leave a proposal here and the user decides.
    pub fn propose_draft(&mut self, reply_to: &str, body: &str, source: &str) -> Result<i64> {
        if body.trim().is_empty() {
            return Err(StoreError::Invalid("draft body is empty"));
        }
        if body.len() > MAX_DRAFT_BYTES {
            return Err(StoreError::Invalid("draft body too large"));
        }
        if self.message(reply_to)?.is_none() {
            return Err(StoreError::Invalid("unknown message id"));
        }
        self.conn.execute(
            "INSERT INTO draft_proposals (reply_to, body, source) VALUES (?1, ?2, ?3)",
            params![reply_to, body, source],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn draft_proposals(&self) -> Result<Vec<DraftProposal>> {
        let mut st = self
            .conn
            .prepare("SELECT id, reply_to, body, source FROM draft_proposals ORDER BY id DESC")?;
        let rows = st.query_map([], |r| {
            Ok(DraftProposal {
                id: r.get(0)?,
                reply_to: r.get(1)?,
                body: r.get(2)?,
                source: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn discard_draft(&mut self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM draft_proposals WHERE id = ?1", params![id])?
            > 0)
    }
}

/// An unencrypted sqlite file starts with this header, an encrypted one looks random.
fn is_plain_sqlite(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|_| &head == b"SQLite format 3\0")
}

fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(std::path::PathBuf::from(p));
    }
}

/// Databases from before the rank column get it added once.
fn migrate(conn: &Connection) -> Result<()> {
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
    // focus and rules done here for imap and pop mails
    conn.execute_batch(local_marks::LOCAL_MARKS_TABLE)?;
    // person photos kept between starts (since 0.4.16)
    conn.execute_batch(photos::PHOTOS_TABLE)?;
    Ok(())
}

fn row_to_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageSummary> {
    Ok(MessageSummary {
        id: r.get(0)?,
        folder_id: r.get(1)?,
        subject: r.get(2)?,
        from: r.get(3)?,
        preview: r.get(4)?,
        received: r.get(5)?,
        is_read: r.get(6)?,
        flagged: r.get(7)?,
        has_attachments: r.get(8)?,
        from_address: r.get(9)?,
        conversation_id: r.get(10)?,
        categories: split(&r.get::<_, String>(11)?),
        focused: r.get(12)?,
        is_draft: r.get(13)?,
        high_importance: r.get(14)?,
        pinned: r.get(15)?,
        mentioned: r.get(16)?,
        to: r.get(17)?,
        invite: r.get(18)?,
        size: r.get::<_, i64>(19)?.max(0) as u64,
        verb: r.get(20)?,
        sender_auth: r.get(21)?,
    })
}

fn join(list: &[String]) -> String {
    let mut out = String::new();
    for (i, s) in list.iter().enumerate() {
        if i > 0 {
            out.push(SEP);
        }
        // the separators can not be part of a value
        out.extend(s.chars().filter(|&c| c != SEP && c != '\u{1f}'));
    }
    out
}

fn split(s: &str) -> Vec<String> {
    s.split(SEP)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect()
}

/// a page asked with one extra: that one only says there is more
fn split_more(mut all: Vec<MessageSummary>, limit: u32) -> (Vec<MessageSummary>, bool) {
    let more = all.len() > limit as usize;
    all.truncate(limit as usize);
    (all, more)
}

/// escape like wildcards, the user types plain text
fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// "Name <address>" or a bare address split, the address lower case
fn split_recipient(line: &str) -> (&str, String) {
    match line.rsplit_once('<') {
        Some((name, rest)) if rest.ends_with('>') => (
            name.trim(),
            rest.trim_end_matches('>').trim().to_ascii_lowercase(),
        ),
        _ => ("", line.trim().to_ascii_lowercase()),
    }
}

/// the address of a suggestion line, so one person comes only once
fn suggestion_key(line: &str) -> String {
    split_recipient(line).1
}

/// same rule as the senders: the address starts with it, or a word of the name does
fn recipient_fits(line: &str, prefix: &str) -> bool {
    let (name, addr) = split_recipient(line);
    let p = prefix.to_lowercase();
    if !addr.contains('@') {
        return false;
    }
    addr.starts_with(&p)
        || name
            .to_lowercase()
            .split_whitespace()
            .any(|w| w.starts_with(&p))
        || name.to_lowercase().starts_with(&p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_you_wrote_to_come_first_in_the_suggestions() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[
            Folder {
                id: "in".into(),
                name: "Inbox".into(),
                ..Default::default()
            },
            Folder {
                id: "sent".into(),
                name: "Sent Items".into(),
                ..Default::default()
            },
        ])
        .unwrap();
        s.set_folder_ranks(&[("in".into(), 0), ("sent".into(), 2)])
            .unwrap();
        let mut a = msg("a", 10);
        a.folder_id = "in".into();
        a.from = "Andy Matthews".into();
        a.from_address = "andy.matthews@x.example".into();
        let mut b = msg("b", 5);
        b.folder_id = "sent".into();
        b.to = "matt.burrows@y.example; Mayur Chauhan <mayur@x.example>".into();
        s.upsert_messages(&[a, b]).unwrap();
        let got = s.suggest_addresses("matt", 6).unwrap();
        assert_eq!(
            got,
            ["matt.burrows@y.example", "Andy Matthews <andy.matthews@x.example>"]
        );
        assert_eq!(
            s.suggest_addresses("mayur", 6).unwrap(),
            ["Mayur Chauhan <mayur@x.example>"]
        );
        // a word in the middle of a address is no hit, like by the senders
        assert!(s.suggest_addresses("burrows", 6).unwrap().is_empty());
    }

    fn msg(id: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: "inbox".into(),
            subject: format!("subject {id}"),
            from: "a@example.com".into(),
            preview: "hi".into(),
            received,
            is_read: false,
            flagged: false,
            has_attachments: false,
            ..Default::default()
        }
    }

    #[test]
    fn other_unread_counts_and_names_senders_once() {
        let mut s = Store::open_in_memory().unwrap();
        let other = |id: &str, from: &str, t: i64, read: bool| MessageSummary {
            from: from.into(),
            is_read: read,
            focused: false,
            ..msg(id, t)
        };
        let focused = MessageSummary {
            focused: true,
            ..msg("f", 50)
        };
        s.upsert_messages(&[
            other("1", "Shop", 10, false),
            other("2", "News", 30, false),
            other("3", "Shop", 40, false),
            other("4", "Old", 5, true),
            focused,
        ])
        .unwrap();
        let (n, who) = s.other_unread("inbox").unwrap();
        assert_eq!(n, 3);
        assert_eq!(who, ["Shop", "News"]);
    }

    #[test]
    fn messages_newest_first_and_capped() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[msg("1", 10), msg("2", 30), msg("3", 20)])
            .unwrap();
        let ids: Vec<_> = s
            .messages("inbox", 2)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["2", "3"]);
        assert_eq!(s.messages("inbox", 0).unwrap().len(), 1);
    }

    #[test]
    fn upsert_updates_existing() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[msg("1", 10)]).unwrap();
        s.upsert_messages(&[MessageSummary {
            is_read: true,
            ..msg("1", 10)
        }])
        .unwrap();
        assert!(s.message("1").unwrap().unwrap().is_read);
    }

    #[test]
    fn read_flag_and_unread_count() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[Folder {
            id: "inbox".into(),
            name: "Inbox".into(),
            unread: 1,
            ..Default::default()
        }])
        .unwrap();
        s.upsert_messages(&[msg("1", 10)]).unwrap();
        s.set_read("1", true).unwrap();
        s.set_read("1", true).unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 0);
        s.set_read("1", false).unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 1);
        s.set_flagged("1", true).unwrap();
        assert!(s.message("1").unwrap().unwrap().flagged);
        let f = s.flagged(10).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].id, "1");
        s.remove_message("1").unwrap();
        assert!(s.message("1").unwrap().is_none());
        // it was unread, so the folder count went down with it
        assert_eq!(s.folders().unwrap()[0].unread, 0);
        s.set_unread("inbox", 7).unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 7);
    }

    #[test]
    fn bodies_roundtrip() {
        let mut s = Store::open_in_memory().unwrap();
        let b = MessageBody {
            id: "1".into(),
            to: vec!["a@x".into(), "b@x".into()],
            cc: vec![],
            text: "hi".into(),
            ..Default::default()
        };
        s.put_body(&b).unwrap();
        assert_eq!(s.body("1").unwrap().unwrap(), b);
        assert!(s.body("2").unwrap().is_none());
    }

    #[test]
    fn search_escapes_wildcards() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[
            msg("1", 10),
            MessageSummary {
                subject: "100% done".into(),
                ..msg("2", 20)
            },
        ])
        .unwrap();
        assert_eq!(s.search("100%", 10).unwrap().len(), 1);
        assert_eq!(s.search("%", 10).unwrap().len(), 1);
        assert_eq!(s.search("subject", 10).unwrap().len(), 1);
        assert!(s.search("  ", 10).unwrap().is_empty());
    }

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn encrypted_cache_needs_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        {
            let (mut s, replaced) = Store::open_encrypted(&path, KEY).unwrap();
            assert!(!replaced);
            s.upsert_messages(&[msg("1", 10)]).unwrap();
            s.compact().unwrap();
            // sqlcipher answers page_size as text, that broke the storage page
            let st = s.stats().unwrap();
            assert!(st.bytes > 0 && st.messages == 1);
        }
        // no plain sqlite header and no readable subject on disk
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.starts_with(b"SQLite format 3"));
        assert!(!raw.windows(9).any(|w| w == b"subject 1"));
        let wrong = KEY.replace('0', "1");
        assert!(Store::open_encrypted(&path, &wrong).is_err());
        let (s, _) = Store::open_encrypted(&path, KEY).unwrap();
        assert_eq!(s.message("1").unwrap().unwrap().subject, "subject 1");
        assert!(Store::open_encrypted(&path, "short").is_err());
    }

    #[test]
    fn reader_sees_writes_and_cannot_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        let (mut s, _) = Store::open_encrypted(&path, KEY).unwrap();
        let spec = s.reader_spec().expect("on disk");
        let mut reader = spec.open().unwrap();
        s.upsert_messages(&[msg("1", 10)]).unwrap();
        // written after the reader opened, still seen
        assert_eq!(reader.search("subject", 10).unwrap().len(), 1);
        assert!(reader.upsert_messages(&[msg("2", 20)]).is_err());
        assert!(Store::open_in_memory().unwrap().reader_spec().is_none());
    }

    #[test]
    fn old_plain_cache_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        {
            let mut plain = Store::open(&path).unwrap();
            plain.upsert_messages(&[msg("old", 10)]).unwrap();
        }
        let (s, replaced) = Store::open_encrypted(&path, KEY).unwrap();
        assert!(replaced);
        assert!(s.message("old").unwrap().is_none());
    }

    #[test]
    fn prune_stats_and_clear() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[msg("old", 10), msg("new", 1000), msg("newer", 2000)])
            .unwrap();
        for id in ["old", "new", "newer", "gone"] {
            s.put_body(&MessageBody {
                id: id.into(),
                to: vec![],
                cc: vec![],
                text: "t".into(),
                ..Default::default()
            })
            .unwrap();
        }
        let r = s.prune(500, 1).unwrap();
        assert_eq!(r.messages, 1);
        // old (with its message), gone (orphan) and new (over the limit of 1)
        assert!(s.body("newer").unwrap().is_some() && s.body("new").unwrap().is_none());
        let st = s.stats().unwrap();
        assert_eq!((st.messages, st.bodies), (2, 1));
        assert!(st.bytes > 0);
        s.clear().unwrap();
        assert_eq!(s.stats().unwrap().messages, 0);
    }

    #[test]
    fn folders_roundtrip() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[Folder {
            id: "inbox".into(),
            name: "Inbox".into(),
            unread: 3,
            ..Default::default()
        }])
        .unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 3);
    }

    #[test]
    fn well_known_folders_come_first() {
        let mut s = Store::open_in_memory().unwrap();
        let f = |id: &str, name: &str| Folder {
            id: id.into(),
            name: name.into(),
            unread: 0,
            ..Default::default()
        };
        s.upsert_folders(&[f("a", "2020"), f("b", "Postvak IN"), f("c", "archief")])
            .unwrap();
        s.set_folder_ranks(&[("b".into(), 0)]).unwrap();
        let names: Vec<_> = s.folders().unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Postvak IN", "2020", "archief"]);
    }

    #[test]
    fn old_database_gets_rank_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch("CREATE TABLE folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, unread INTEGER NOT NULL DEFAULT 0);").unwrap();
        drop(old);
        let mut s = Store::open(&path).unwrap();
        s.upsert_folders(&[Folder {
            id: "x".into(),
            name: "X".into(),
            unread: 1,
            ..Default::default()
        }])
        .unwrap();
        s.set_folder_ranks(&[("x".into(), 0)]).unwrap();
        assert_eq!(s.folders().unwrap().len(), 1);
    }

    #[test]
    fn draft_validation() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[msg("1", 10)]).unwrap();
        assert!(s.propose_draft("1", "   ", "t").is_err());
        assert!(s.propose_draft("missing", "hello", "t").is_err());
        assert!(
            s.propose_draft("1", &"x".repeat(MAX_DRAFT_BYTES + 1), "t")
                .is_err()
        );
        let id = s.propose_draft("1", "hello", "agent").unwrap();
        assert_eq!(s.draft_proposals().unwrap().len(), 1);
        assert!(s.discard_draft(id).unwrap());
        assert!(s.draft_proposals().unwrap().is_empty());
    }

    #[test]
    fn pins_snooze_focus_and_threads() {
        let mut s = Store::open_in_memory().unwrap();
        let other = MessageSummary {
            focused: false,
            conversation_id: "c".into(),
            ..msg("2", 30)
        };
        let first = MessageSummary {
            conversation_id: "c".into(),
            categories: vec!["Red".into(), "Blue".into()],
            ..msg("1", 10)
        };
        s.upsert_messages(&[first, other, msg("3", 20)]).unwrap();
        s.set_pinned("1", true).unwrap();
        let ids = |s: &Store, f| -> Vec<String> {
            s.messages_in("inbox", f, 10)
                .unwrap()
                .into_iter()
                .map(|m| m.id)
                .collect()
        };
        assert_eq!(ids(&s, Focus::All), ["1", "2", "3"]);
        assert_eq!(ids(&s, Focus::Other), ["2"]);
        assert_eq!(s.message("1").unwrap().unwrap().categories, ["Red", "Blue"]);

        s.snooze("3", Some(i64::MAX)).unwrap();
        assert_eq!(ids(&s, Focus::Focused), ["1"]);
        s.snooze("3", Some(1)).unwrap();
        assert_eq!(s.take_woken().unwrap(), ["3"]);
        assert_eq!(ids(&s, Focus::Focused), ["1", "3"]);

        let thread: Vec<_> = s
            .conversation("c")
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(thread, ["1", "2"]);
        assert!(s.conversation("").unwrap().is_empty());
    }

    #[test]
    fn conversation_over_folders_newest_first() {
        let mut s = Store::open_in_memory().unwrap();
        let in_conv = |id: &str, folder: &str, at: i64| MessageSummary {
            folder_id: folder.into(),
            conversation_id: "t".into(),
            ..msg(id, at)
        };
        s.upsert_messages(&[
            in_conv("a", "inbox", 10),
            in_conv("b", "sent", 30),
            in_conv("c", "inbox", 20),
            in_conv("d", "archive", 5),
            msg("x", 40),
        ])
        .unwrap();
        let ids: Vec<_> = s
            .conversation_newest("t")
            .unwrap()
            .into_iter()
            .map(|m| (m.id, m.folder_id))
            .collect();
        assert_eq!(
            ids,
            [
                ("b".to_owned(), "sent".to_owned()),
                ("c".into(), "inbox".into()),
                ("a".into(), "inbox".into()),
                ("d".into(), "archive".into())
            ]
        );
        assert!(s.conversation_newest("").unwrap().is_empty());
        // a snoozed one is not shown and not counted
        s.snooze("d", Some(i64::MAX)).unwrap();
        assert_eq!(s.conversation_newest("t").unwrap().len(), 3);
        let counts = s
            .conversation_counts(&["t".into(), "".into(), "none".into()])
            .unwrap();
        assert_eq!(counts.get("t"), Some(&3));
        assert_eq!(counts.len(), 1);
    }

    #[test]
    fn address_suggestions() {
        let mut s = Store::open_in_memory().unwrap();
        let ann = MessageSummary {
            from: "Ann Smith".into(),
            from_address: "ann@example.com".into(),
            ..msg("1", 10)
        };
        let ann_again = MessageSummary {
            from_address: "ANN@example.com".into(),
            ..msg("2", 20)
        };
        s.upsert_messages(&[ann, ann_again]).unwrap();
        assert_eq!(s.suggest_addresses("smi", 5).unwrap().len(), 1);
        assert_eq!(s.suggest_addresses("ann", 5).unwrap().len(), 1);
        assert!(s.suggest_addresses("%", 5).unwrap().is_empty());
        assert!(s.suggest_addresses(" ", 5).unwrap().is_empty());
    }

    #[test]
    fn retain_drops_gone_folders_with_mail() {
        let mut s = Store::open_in_memory().unwrap();
        let f = |id: &str| Folder {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        s.upsert_folders(&[f("inbox"), f("old")]).unwrap();
        s.upsert_messages(&[MessageSummary {
            folder_id: "old".into(),
            ..msg("x", 1)
        }])
        .unwrap();
        assert_eq!(s.retain_folders(&["inbox".into()]).unwrap(), 1);
        assert!(s.message("x").unwrap().is_none());
        assert_eq!(s.folders().unwrap().len(), 1);
    }

    #[test]
    fn body_keeps_html_bcc_and_sender() {
        let mut s = Store::open_in_memory().unwrap();
        let b = MessageBody {
            id: "m".into(),
            to: vec!["a@x.com".into()],
            bcc: vec!["b@x.com".into()],
            from: "Ann <ann@x.com>".into(),
            text: "hi".into(),
            html: Some("<p>hi</p>".into()),
            ..Default::default()
        };
        s.put_body(&b).unwrap();
        assert_eq!(s.body("m").unwrap().unwrap(), b);
    }

    #[test]
    fn local_bytes_counts_texts_and_files() {
        let mut s = Store::open_in_memory().unwrap();
        assert_eq!(s.local_bytes().unwrap(), LocalBytes::default());
        s.upsert_messages(&[msg("a", 100)]).unwrap();
        s.put_body(&MessageBody {
            id: "a".into(),
            text: "hello".into(),
            ..Default::default()
        })
        .unwrap();
        s.put_att_file("a", "f1", &[0u8; 10]).unwrap();
        assert_eq!(s.local_bytes().unwrap(), LocalBytes { texts: 5, files: 10 });
    }

    #[test]
    fn folder_stats_count_only_that_folder() {
        let mut s = Store::open_in_memory().unwrap();
        let mut read = msg("b", 200);
        read.is_read = true;
        let mut other = msg("c", 300);
        other.folder_id = "sent".into();
        s.upsert_messages(&[msg("a", 100), read, other]).unwrap();
        s.put_body(&MessageBody {
            id: "a".into(),
            text: "t".into(),
            ..Default::default()
        })
        .unwrap();
        let f = s.folder_stats("inbox").unwrap();
        assert_eq!(
            (f.messages, f.unread, f.bodies, f.oldest, f.newest),
            (2, 1, 1, 100, 200)
        );
        assert_eq!(s.folder_stats("none").unwrap(), FolderStats::default());
    }

    #[test]
    fn kv_keeps_a_blob_and_refuses_a_huge_one() {
        let mut st = Store::open(std::path::Path::new(":memory:")).unwrap();
        assert!(st.get_kv("todo:a").unwrap().is_none());
        st.put_kv("todo:a", b"one", 10).unwrap();
        st.put_kv("todo:a", b"two", 20).unwrap();
        assert_eq!(st.get_kv("todo:a").unwrap(), Some((b"two".to_vec(), 20)));
        assert!(st.put_kv("big", &vec![0; MAX_KV_BYTES + 1], 1).is_err());
    }

    /// the plan of a query as one string, for the index checks below
    fn plan(s: &Store, sql: &str) -> String {
        let mut st = s.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows = st
            .query_map(params!["inbox", 100], |r| r.get::<_, String>(3))
            .unwrap();
        rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
    }

    #[test]
    fn folder_list_goes_over_indexes_without_sorting() {
        let s = Store::open_in_memory().unwrap();
        let rest = plan(
            &s,
            &format!(
                "{SELECT} WHERE m.folder_id = ?1 AND {VISIBLE} AND COALESCE(l.pinned, 0) = 0
                 ORDER BY m.received DESC LIMIT ?2"
            ),
        );
        assert!(rest.contains("messages_by_folder"), "{rest}");
        assert!(!rest.contains("TEMP B-TREE"), "{rest}");
        let pinned = plan(
            &s,
            &format!(
                "{SELECT_PINNED} WHERE l.pinned = 1 AND m.folder_id = ?1 AND {VISIBLE}
                 ORDER BY m.received DESC LIMIT ?2"
            ),
        );
        assert!(pinned.contains("local_state_pinned"), "{pinned}");
        assert!(!pinned.contains("SCAN m"), "{pinned}");
        let other = plan(
            &s,
            &format!(
                "SELECT m.sender FROM messages m LEFT JOIN local_state l ON l.id = m.id
                 WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE}
                 ORDER BY m.received DESC LIMIT ?2"
            ),
        );
        assert!(other.contains("messages_unread_by_folder"), "{other}");
        assert!(!other.contains("TEMP B-TREE"), "{other}");
    }

    #[test]
    fn pinned_first_then_newest_also_over_the_limit() {
        let mut s = Store::open_in_memory().unwrap();
        let all: Vec<_> = (0..10).map(|n| msg(&n.to_string(), n)).collect();
        s.upsert_messages(&all).unwrap();
        s.set_pinned("2", true).unwrap();
        s.set_pinned("5", true).unwrap();
        // a pin of an other folder does not come in
        let mut away = msg("x", 100);
        away.folder_id = "sent".into();
        s.upsert_messages(&[away]).unwrap();
        s.set_pinned("x", true).unwrap();
        let ids = |s: &Store, limit| -> Vec<String> {
            s.messages_in("inbox", Focus::All, limit)
                .unwrap()
                .into_iter()
                .map(|m| m.id)
                .collect()
        };
        assert_eq!(ids(&s, 4), ["5", "2", "9", "8"]);
        assert_eq!(ids(&s, 1), ["5"]);
        assert_eq!(ids(&s, 100).len(), 10);
        s.set_pinned("5", false).unwrap();
        assert_eq!(ids(&s, 3), ["2", "9", "8"]);
    }

    #[test]
    fn page_cache_is_raised() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.pragma_number("cache_size").unwrap(), -CACHE_KIB);
    }

    #[test]
    fn reader_has_a_small_page_cache() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("c.db")).unwrap();
        let r = s.reader_spec().unwrap().open().unwrap();
        assert_eq!(r.pragma_number("cache_size").unwrap(), -READER_CACHE_KIB);
    }

    #[test]
    fn a_background_account_has_a_small_page_cache() {
        let s = Store::open_in_memory().unwrap();
        s.set_background(true).unwrap();
        assert_eq!(s.pragma_number("cache_size").unwrap(), -BACKGROUND_CACHE_KIB);
        s.set_background(false).unwrap();
        assert_eq!(s.pragma_number("cache_size").unwrap(), -CACHE_KIB);
    }
}
