// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The mails of the cache: write, read and list them.

use super::*;

/// The rows only, the caller puts the waiting changes over it.
pub(crate) fn upsert_rows(conn: &Connection, messages: &[MessageSummary]) -> Result<()> {
    let mut st = conn.prepare(
        "INSERT INTO messages (id, folder_id, subject, sender, preview, received, is_read, flagged,
           has_attachments, from_address, conversation_id, categories, focused, is_draft,
           high_importance, mentioned, recipients, invite, size, verb, sender_auth, arrived)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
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
           sender_auth = CASE WHEN excluded.sender_auth > 0 THEN excluded.sender_auth ELSE messages.sender_auth END,
           arrived = CASE WHEN excluded.arrived > 0 THEN excluded.arrived ELSE messages.arrived END",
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
            m.sender_auth,
            m.arrived
        ])?;
    }
    Ok(())
}

impl Store {
    /// Oldest received time in a folder, where "load older" goes on from. The part that
    /// "Oldest on top" fetched does not count, see old_end.rs
    pub fn oldest(&self, folder_id: &str) -> Result<i64> {
        let after = self.old_end(folder_id)?.unwrap_or(i64::MIN);
        Ok(self.conn.query_row(
            "SELECT COALESCE(MIN(received), 0) FROM messages WHERE folder_id = ?1 AND received > ?2",
            params![folder_id, after],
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

    /// All mails of a folder that are in the cache.
    pub fn message_ids(&self, folder_id: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare_cached("SELECT id FROM messages WHERE folder_id = ?1")?;
        let rows = st.query_map([folder_id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Mails that are not on the server any more (deleted or moved on an other device).
    /// Only out of this folder, only when newer than `newer_than`, and never one that has
    /// a change waiting: that one goes to the server first.
    pub fn drop_gone(&mut self, folder_id: &str, ids: &[String], newer_than: Option<i64>) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut n = 0;
        {
            let mut row = tx.prepare_cached(
                "DELETE FROM messages WHERE id = ?1 AND folder_id = ?2 AND received > ?3
                 AND NOT EXISTS (SELECT 1 FROM pending_ops p WHERE p.target = ?1)",
            )?;
            let mut body = tx.prepare_cached("DELETE FROM bodies WHERE id = ?1")?;
            for id in ids {
                if row.execute(params![id, folder_id, newer_than.unwrap_or(i64::MIN)])? > 0 {
                    body.execute([id])?;
                    n += 1;
                }
            }
        }
        tx.commit()?;
        Ok(n)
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

    pub fn upsert_messages(&mut self, messages: &[MessageSummary]) -> Result<()> {
        let tx = self.conn.transaction()?;
        upsert_rows(&tx, messages)?;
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
        self.messages_from(folder_id, focus, limit, false)
    }

    /// The oldest mails of a folder, for "Oldest on top". Also given newest first, the
    /// callers group and sort the list after this.
    pub fn messages_oldest(
        &self,
        folder_id: &str,
        focus: Focus,
        limit: u32,
    ) -> Result<Vec<MessageSummary>> {
        self.messages_from(folder_id, focus, limit, true)
    }

    fn messages_from(
        &self,
        folder_id: &str,
        focus: Focus,
        limit: u32,
        oldest: bool,
    ) -> Result<Vec<MessageSummary>> {
        let limit = limit.clamp(1, MAX_LIST);
        // a hole between the oldest and the newest mails: only the part of this side
        let (order, from, till) = match (oldest, self.old_end(folder_id)?) {
            (false, end) => ("DESC", end.map_or(i64::MIN, |e| e.saturating_add(1)), i64::MAX),
            (true, end) => ("ASC", i64::MIN, end.unwrap_or(i64::MAX)),
        };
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
               AND COALESCE(l.pinned, 0) = 0 AND m.received BETWEEN ?3 AND ?4
             ORDER BY m.received {order} LIMIT ?2"
        ))?;
        let mut rows = st
            .query_map(params![folder_id, rest, from, till], row_to_message)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if oldest {
            rows.reverse();
        }
        out.extend(rows);
        Ok(out)
    }

    /// Unread mail in Other of a folder: how many, and the newest few senders (each
    /// once), for the "Other mails" line on top of Focused.
    pub fn other_unread(&self, folder_id: &str) -> Result<(u32, Vec<String>)> {
        self.other_unread_without(folder_id, &[])
    }

    /// The same without the mail of the addresses in `skip` (lower case).
    pub fn other_unread_without(
        &self,
        folder_id: &str,
        skip: &[&str],
    ) -> Result<(u32, Vec<String>)> {
        // a char that is in no address, so a part of one never fits
        let skip = format!("{SEP}{}{SEP}", skip.join(&SEP.to_string()));
        // a mail without a address is always counted
        let kept = format!(
            "(m.from_address = '' OR instr(?2, '{SEP}' || lower(m.from_address) || '{SEP}') = 0)"
        );
        let count: u32 = self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages m LEFT JOIN local_state l ON l.id = m.id
                 WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE} AND {kept}"
            ),
            params![folder_id, skip],
            |r| r.get(0),
        )?;
        let mut st = self.conn.prepare(&format!(
            "SELECT m.sender FROM messages m LEFT JOIN local_state l ON l.id = m.id
             WHERE m.folder_id = ?1 AND m.focused = 0 AND m.is_read = 0 AND {VISIBLE} AND {kept}
             ORDER BY m.received DESC LIMIT 20"
        ))?;
        let mut senders: Vec<String> = Vec::new();
        for name in st.query_map(params![folder_id, skip], |r| r.get::<_, String>(0))? {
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
        // a copy for when the server says no, see put_back
        let mail = self.message(id)?;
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
        if let Some(mail) = mail {
            self.taken.keep(mail);
        }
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
}
