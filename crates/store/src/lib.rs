// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Local sqlite cache: folders, message summaries and drafts proposed by agents.

mod folder_rows;
mod junk_learned;
mod message_rows;
mod new_senders;
mod old_end;
mod people;
mod upkeep;

use upkeep::{is_plain_sqlite, migrate, remove_db_files};

use std::path::{Path, PathBuf};

use outlook_core::{Folder, MessageBody, MessageSummary};
use rusqlite::{Connection, OptionalExtension, params};

mod local_drafts;
mod local_marks;
mod offline;
mod outbox;
mod pending;
mod sending;
mod photos;
mod query_search;
mod search_filter;
mod stats;
mod taken_away;
pub use local_drafts::MAX_LOCAL_DRAFT_BYTES;
pub use local_marks::MAX_LOCAL_PASS;
pub use new_senders::NewSender;
pub use offline::{MAX_OFFLINE_FILE, OfflineCount};
pub use outbox::MAX_OUTBOX_BYTES;
pub use photos::{CachedPhoto, KEEP_PHOTO_SECS, MAX_PHOTO_ADDRESS, MAX_PHOTO_BYTES};
pub use query_search::DayStart;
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
    m.recipients, m.invite, m.size, m.verb, m.sender_auth, m.arrived"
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
    /// what left the cache before the server said yes
    taken: taken_away::Taken,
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
        Ok(Store { conn, reader: None, taken: Default::default() })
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
    sender_auth INTEGER NOT NULL DEFAULT 0,
    arrived INTEGER NOT NULL DEFAULT 0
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

    /// Whose cache this is: its file, every account has an own one. A mail id is only
    /// unique in there, two pop accounts both have a mail 1. None for one in memory.
    pub fn owner(&self) -> Option<String> {
        self.conn.path().filter(|p| !p.is_empty()).map(str::to_owned)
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
        let taken = taken_away::Taken::load(&conn)?;
        Ok(Self { conn, reader, taken })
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
        arrived: r.get(22)?,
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

#[cfg(test)]
mod tests;
