// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Moves and deletes that are on their way to the server now. They are written here before
//! they go and leave when the answer is in. What is still here at the start of the app was
//! cut off (crash, kill, quit), that goes in the queue of `pending` and is sent again.
//! Only moves and deletes: a lost read or flag does no harm.
//! Its own table, so the count of waiting changes and the sync see nothing of it.

use rusqlite::params;

use crate::pending::{MAX_PENDING, PendingOp, reapply};
use crate::{Result, Store};

/// AUTOINCREMENT: an id never comes back, a late answer can not take off a newer row
pub(crate) const SENDING_TABLE: &str = "
CREATE TABLE IF NOT EXISTS sending_ops (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    params TEXT NOT NULL DEFAULT '{}',
    created INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX IF NOT EXISTS sending_by_target ON sending_ops(account, target);
";

impl Store {
    /// Write down the moves and deletes of a batch before they go, all or nothing. Other
    /// changes in it are left out. Gives the rows for `sending_done`.
    pub fn sending_add<'a>(
        &mut self,
        account: &str,
        changes: impl IntoIterator<Item = (&'a str, &'a PendingOp)>,
    ) -> Result<Vec<i64>> {
        let tx = self.conn.transaction()?;
        let mut rows = Vec::new();
        {
            let mut st = tx.prepare(
                "INSERT INTO sending_ops (account, kind, target, params) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (target, op) in changes.into_iter().filter(|(_, op)| op.removes()) {
                PendingOp::check_target(account, target)?;
                rows.push(st.insert(params![account, op.kind(), target, op.params()?])?);
                self.taken.save_copy(&tx, target)?;
            }
        }
        tx.commit()?;
        Ok(rows)
    }

    /// The answer is in, good or bad: these are not on their way anymore.
    pub fn sending_done(&mut self, rows: &[i64]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("DELETE FROM sending_ops WHERE id = ?1")?;
            for id in rows {
                st.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// What was cut off goes in the queue, at the end. Only the last one of each mail, and
    /// none when a move or delete of that mail waits there already. Gives how many went over.
    /// Only for the start of an account: what is really on its way would go twice.
    pub fn sending_recover(&mut self, account: &str) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let waiting: usize = tx.query_row("SELECT COUNT(*) FROM pending_ops", [], |r| {
            r.get::<_, i64>(0).map(|n| usize::try_from(n).unwrap_or(MAX_PENDING))
        })?;
        let room = i64::try_from(MAX_PENDING.saturating_sub(waiting)).unwrap_or(0);
        let moved = tx.execute(
            "INSERT INTO pending_ops (account, kind, target, params, created)
             SELECT account, kind, target, params, created FROM sending_ops s
             WHERE account = ?1
               AND id = (SELECT MAX(id) FROM sending_ops l WHERE l.account = ?1 AND l.target = s.target)
               AND NOT EXISTS (SELECT 1 FROM pending_ops p WHERE p.account = ?1 AND p.target = s.target
                 AND p.kind IN ('move', 'archive', 'junk', 'delete', 'delete_for_good'))
             ORDER BY id LIMIT ?2",
            params![account, room],
        )?;
        tx.execute("DELETE FROM sending_ops WHERE account = ?1", [account])?;
        // a sync can have put the mail back in the list before the app stopped
        if moved > 0 {
            reapply(&tx)?;
        }
        tx.commit()?;
        Ok(moved)
    }
}

#[cfg(test)]
#[path = "sending_tests.rs"]
mod tests;
