// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Changes made without a connection (read, flag, move, delete...). The cache has them
//! already, here they wait until the account is online again and the server gets them.
//! Oldest first, one account per cache. Sending mail is not here, that is the outbox.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Result, Store, StoreError};

/// The table, made by migrate (old caches get it there too, since 0.3.216).
pub(crate) const PENDING_TABLE: &str = "
CREATE TABLE IF NOT EXISTS pending_ops (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    params TEXT NOT NULL DEFAULT '{}',
    created INTEGER NOT NULL DEFAULT (unixepoch()),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);
CREATE INDEX IF NOT EXISTS pending_by_account ON pending_ops(account, id);
CREATE INDEX IF NOT EXISTS pending_by_target ON pending_ops(target);
";

/// a mail id of graph is ~150 chars, imap ones are short. More is no id
const MAX_TARGET: usize = 1024;
/// keep the queue sane, a bigger one is a bug somewhere
pub const MAX_PENDING: usize = 100_000;
const MAX_ERROR: usize = 500;
const MAX_CATEGORIES: usize = 25;

/// Where a moved mail goes. Same names as the move of the mail crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "to", content = "id", rename_all = "snake_case")]
pub enum Place {
    Folder(String),
    Inbox,
    Archive,
    Junk,
    DeletedItems,
}

/// One change of one mail. The kind is a column of its own (readable in the db),
/// the rest goes as json in `params`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingOp {
    Read(bool),
    Flag(bool),
    Categories(Vec<String>),
    Focused(bool),
    Move(Place),
    Delete { permanent: bool },
}

#[derive(Serialize, Deserialize)]
struct Params {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    list: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
}

/// What a change does to the same mail as an older one in the queue.
#[derive(Debug, PartialEq, Eq)]
enum Slot {
    Read,
    Flag,
    Categories,
    Focused,
    /// move, archive, junk, delete: the mail leaves the folder
    Place,
}

impl PendingOp {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Read(true) => "read",
            Self::Read(false) => "unread",
            Self::Flag(true) => "flag",
            Self::Flag(false) => "unflag",
            Self::Categories(_) => "categories",
            Self::Focused(_) => "focus",
            Self::Move(Place::Archive) => "archive",
            Self::Move(Place::Junk) => "junk",
            Self::Move(_) => "move",
            Self::Delete { permanent: true } => "delete_for_good",
            Self::Delete { permanent: false } => "delete",
        }
    }

    /// Short text for the list of waiting changes.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Read(true) => "Mark read",
            Self::Read(false) => "Mark unread",
            Self::Flag(true) => "Flag",
            Self::Flag(false) => "Unflag",
            Self::Categories(_) => "Categories",
            Self::Focused(true) => "To Focused",
            Self::Focused(false) => "To Other",
            Self::Move(Place::Archive) => "Archive",
            Self::Move(Place::Junk) => "Move to Junk",
            Self::Move(Place::DeletedItems) | Self::Delete { permanent: false } => "Delete",
            Self::Move(_) => "Move",
            Self::Delete { permanent: true } => "Delete permanently",
        }
    }

    /// The mail leaves its folder (gone from the list).
    pub fn removes(&self) -> bool {
        self.slot() == Slot::Place
    }

    fn slot(&self) -> Slot {
        match self {
            Self::Read(_) => Slot::Read,
            Self::Flag(_) => Slot::Flag,
            Self::Categories(_) => Slot::Categories,
            Self::Focused(_) => Slot::Focused,
            Self::Move(_) | Self::Delete { .. } => Slot::Place,
        }
    }

    /// the on/off of read, flag and focus
    fn switch(&self) -> Option<bool> {
        match self {
            Self::Read(b) | Self::Flag(b) | Self::Focused(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn check_target(account: &str, target: &str) -> Result<()> {
        if account.is_empty() || target.is_empty() || target.len() > MAX_TARGET {
            return Err(StoreError::Invalid("change without a good account or mail"));
        }
        Ok(())
    }

    pub(crate) fn params(&self) -> Result<String> {
        let p = Params {
            on: self.switch(),
            list: match self {
                Self::Categories(l) => Some(l.iter().take(MAX_CATEGORIES).cloned().collect()),
                _ => None,
            },
            place: match self {
                Self::Move(p) => Some(p.clone()),
                _ => None,
            },
        };
        serde_json::to_string(&p).map_err(|_| StoreError::Invalid("change can not be saved"))
    }

    /// Back from kind + params. A row of an other (newer) version gives an error.
    pub fn from_row(kind: &str, params: &str) -> Result<Self> {
        let p: Params =
            serde_json::from_str(params).map_err(|_| StoreError::Invalid("unknown change"))?;
        let on = || p.on.ok_or(StoreError::Invalid("change without its value"));
        Ok(match kind {
            "read" | "unread" => Self::Read(on()?),
            "flag" | "unflag" => Self::Flag(on()?),
            "focus" => Self::Focused(on()?),
            "categories" => Self::Categories(p.list.unwrap_or_default()),
            "archive" | "junk" | "move" => Self::Move(
                p.place
                    .ok_or(StoreError::Invalid("move without its folder"))?,
            ),
            "delete" => Self::Delete { permanent: false },
            "delete_for_good" => Self::Delete { permanent: true },
            _ => return Err(StoreError::Invalid("unknown change")),
        })
    }
}

/// One waiting change as the cache has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRow {
    pub id: i64,
    pub account: String,
    pub kind: String,
    pub target: String,
    pub params: String,
    pub created: i64,
    pub attempts: u32,
    pub last_error: Option<String>,
}

impl PendingRow {
    pub fn op(&self) -> Result<PendingOp> {
        PendingOp::from_row(&self.kind, &self.params)
    }
}

/// What adding a change did with the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    /// a new row
    Row(i64),
    /// the same change waited already, or an older one is now this one
    Merged(i64),
    /// it undid a waiting change (read then unread): both gone, nothing to send
    Cancelled,
}

const ROW: &str =
    "SELECT id, account, kind, target, params, created, attempts, last_error FROM pending_ops";

fn to_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PendingRow> {
    Ok(PendingRow {
        id: r.get(0)?,
        account: r.get(1)?,
        kind: r.get(2)?,
        target: r.get(3)?,
        params: r.get(4)?,
        created: r.get(5)?,
        attempts: u32::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
        last_error: r.get(7)?,
    })
}

impl Store {
    /// Keep a change for later. Same mail and same sort as one that waits: they are put
    /// together (read then unread is nothing, two moves is the last move).
    pub fn pending_add(&mut self, account: &str, target: &str, op: &PendingOp) -> Result<Added> {
        PendingOp::check_target(account, target)?;
        let params = op.params()?;
        let tx = self.conn.transaction()?;
        let older = {
            let mut st = tx.prepare(&format!(
                "{ROW} WHERE account = ?1 AND target = ?2 ORDER BY id DESC"
            ))?;
            let rows = st.query_map(params![account, target], to_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let same = older
            .iter()
            .find(|r| r.op().is_ok_and(|o| o.slot() == op.slot()));
        let added = match same.map(|r| (r, r.op())) {
            Some((r, Ok(o))) if o.switch().is_some() && o.switch() != op.switch() => {
                // read then unread: the server never needs to know
                tx.execute("DELETE FROM pending_ops WHERE id = ?1", [r.id])?;
                Added::Cancelled
            }
            Some((r, _)) => {
                // the last one wins, on the place of the old one in the order
                tx.execute(
                    "UPDATE pending_ops SET kind = ?2, params = ?3, attempts = 0, last_error = NULL
                     WHERE id = ?1",
                    params![r.id, op.kind(), params],
                )?;
                Added::Merged(r.id)
            }
            None => {
                let n: i64 = tx.query_row("SELECT COUNT(*) FROM pending_ops", [], |r| r.get(0))?;
                if usize::try_from(n).unwrap_or(usize::MAX) >= MAX_PENDING {
                    return Err(StoreError::Invalid("too many changes wait already"));
                }
                tx.execute(
                    "INSERT INTO pending_ops (account, kind, target, params) VALUES (?1, ?2, ?3, ?4)",
                    params![account, op.kind(), target, params],
                )?;
                Added::Row(tx.last_insert_rowid())
            }
        };
        if op.removes() {
            self.taken.save_copy(&tx, target)?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Every waiting change of `account`, oldest first.
    pub fn pending(&self, account: &str) -> Result<Vec<PendingRow>> {
        let mut st = self
            .conn
            .prepare(&format!("{ROW} WHERE account = ?1 ORDER BY id"))?;
        let rows = st.query_map([account], to_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The oldest waiting change, the next one to send.
    pub fn pending_first(&self, account: &str) -> Result<Option<PendingRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("{ROW} WHERE account = ?1 ORDER BY id LIMIT 1"),
                [account],
                to_row,
            )
            .optional()?)
    }

    /// The oldest one after row `after`, for a round that leaves some behind.
    pub fn pending_after(&self, account: &str, after: i64) -> Result<Option<PendingRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("{ROW} WHERE account = ?1 AND id > ?2 ORDER BY id LIMIT 1"),
                params![account, after],
                to_row,
            )
            .optional()?)
    }

    pub fn pending_count(&self, account: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending_ops WHERE account = ?1",
            [account],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// The user dropped it (or this version can not send it): gone from the queue. The
    /// server keeps the mail, so a search may show it again.
    pub fn pending_remove(&mut self, id: i64) -> Result<bool> {
        let target: Option<String> = self
            .conn
            .query_row("DELETE FROM pending_ops WHERE id = ?1 RETURNING target", [id], |r| r.get(0))
            .optional()?;
        self.not_leaving(target.as_slice())?;
        Ok(target.is_some())
    }

    /// These wait no more. What has an other move or delete that waits or is on its way
    /// stays away, and what the server took already too.
    fn not_leaving(&mut self, targets: &[String]) -> Result<()> {
        let still = leaving(&self.conn)?;
        for t in targets.iter().filter(|t| !still.contains_key(*t)) {
            self.taken.not_sent(t);
        }
        crate::taken_away::drop_unused(&self.conn)?;
        Ok(())
    }

    /// Like `pending_remove`, but only when it is still the change that was sent: a newer
    /// one for the same mail can be put in this row while the server was busy, that one stays.
    pub fn pending_sent(&mut self, row: &PendingRow) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM pending_ops WHERE id = ?1 AND kind = ?2 AND params = ?3",
            params![row.id, row.kind, row.params],
        )? > 0)
    }

    /// A try that did not work. `refused`: the server said no, that counts as a try.
    /// Like `pending_sent` only when it is still the change that was sent, else 0: a newer
    /// one in this row did not go yet.
    pub fn pending_failed(&mut self, row: &PendingRow, error: &str, refused: bool) -> Result<u32> {
        let error: String = error.chars().take(MAX_ERROR).collect();
        let same = self.conn.execute(
            "UPDATE pending_ops SET last_error = ?2, attempts = attempts + ?3
             WHERE id = ?1 AND kind = ?4 AND params = ?5",
            params![row.id, error, i64::from(refused), row.kind, row.params],
        )?;
        if same == 0 {
            return Ok(0);
        }
        let n: Option<i64> = self
            .conn
            .query_row(
                "SELECT attempts FROM pending_ops WHERE id = ?1",
                [row.id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(n.and_then(|n| u32::try_from(n).ok()).unwrap_or(0))
    }

    /// The user threw the waiting changes away. The next sync shows the server again.
    /// Also what is on its way, else that comes back at the next start.
    pub fn pending_clear(&mut self, account: &str) -> Result<usize> {
        let rows = self.pending(account)?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM sending_ops WHERE account = ?1", [account])?;
        let n = tx.execute("DELETE FROM pending_ops WHERE account = ?1", [account])?;
        tx.commit()?;
        let targets: Vec<String> = rows.into_iter().map(|r| r.target).collect();
        self.not_leaving(&targets)?;
        Ok(n)
    }

    /// Put the waiting changes over the cache again, after mails came from the server.
    pub fn pending_reapply(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        reapply(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

/// The waiting changes over what is in the cache now: a mail moved without a
/// connection must not come back in its old folder with the next sync. Each step
/// only changes what is not like that yet, so running it twice does nothing more.
pub(crate) fn reapply(conn: &Connection) -> Result<()> {
    let rows = {
        let mut st = conn.prepare(&format!("{ROW} ORDER BY id"))?;
        let rows = st.query_map([], to_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for row in rows {
        // a row this version does not know stays as it is
        let Ok(op) = row.op() else { continue };
        apply(conn, &row.target, &op)?;
    }
    Ok(())
}

/// The mails with a move or delete the server did not get yet, waiting or on its way, and
/// the folder they go to when that is known.
pub(crate) fn leaving(conn: &Connection) -> Result<HashMap<String, Option<String>>> {
    // what waits comes after what is on its way, the last one says where the mail goes
    let mut st = conn.prepare(
        "SELECT target, kind, params, 0 AS late, id FROM sending_ops
         UNION ALL SELECT target, kind, params, 1, id FROM pending_ops
         ORDER BY late, id",
    )?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (target, kind, params) = row?;
        // a row this version does not know hides nothing
        match PendingOp::from_row(&kind, &params) {
            Ok(PendingOp::Move(Place::Folder(to))) => out.insert(target, Some(to)),
            Ok(op) if op.removes() => out.insert(target, None),
            _ => continue,
        };
    }
    Ok(out)
}

fn apply(conn: &Connection, id: &str, op: &PendingOp) -> Result<()> {
    match op {
        PendingOp::Read(read) => {
            let folder: Option<String> = conn
                .query_row(
                    "SELECT folder_id FROM messages WHERE id = ?1 AND is_read != ?2",
                    params![id, read],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(folder) = folder {
                conn.execute(
                    "UPDATE messages SET is_read = ?2 WHERE id = ?1",
                    params![id, read],
                )?;
                let delta: i64 = if *read { -1 } else { 1 };
                conn.execute(
                    "UPDATE folders SET unread = MAX(0, unread + ?2) WHERE id = ?1",
                    params![folder, delta],
                )?;
            }
        }
        PendingOp::Flag(on) => {
            conn.execute(
                "UPDATE messages SET flagged = ?2 WHERE id = ?1 AND flagged != ?2",
                params![id, on],
            )?;
        }
        PendingOp::Focused(on) => {
            conn.execute(
                "UPDATE messages SET focused = ?2 WHERE id = ?1 AND focused != ?2",
                params![id, on],
            )?;
        }
        PendingOp::Categories(list) => {
            conn.execute(
                "UPDATE messages SET categories = ?2 WHERE id = ?1",
                params![id, crate::join(list)],
            )?;
        }
        PendingOp::Move(_) | PendingOp::Delete { .. } => {
            conn.execute(
                "UPDATE folders SET unread = MAX(unread - 1, 0)
                 WHERE id = (SELECT folder_id FROM messages WHERE id = ?1 AND is_read = 0)",
                params![id],
            )?;
            conn.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
            conn.execute("DELETE FROM bodies WHERE id = ?1", params![id])?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod tests;
