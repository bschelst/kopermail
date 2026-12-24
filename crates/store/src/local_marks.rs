// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Marks of mails of an imap or pop account that only this app knows: Focused or Other
//! was decided here, and the local rules had their go at it. A row means the cache keeps
//! its own focused and categories over what a sync says (the server has no such thing).

use rusqlite::params;
use std::collections::HashSet;

use crate::{Result, SELECT, Store, row_to_message};

pub(crate) const LOCAL_MARKS_TABLE: &str = "
CREATE TABLE IF NOT EXISTS local_marks (
    id TEXT PRIMARY KEY,
    at INTEGER NOT NULL,
    ruled INTEGER NOT NULL DEFAULT 0
);";

/// When a mail came in, for the rules: what the own server says, the Date of the sender
/// only when that is not known. Else a mail with a old Date goes past every rule
const CAME_IN: &str = "CASE WHEN m.arrived > 0 THEN m.arrived ELSE m.received END";

/// More mails than this that came in within a hour of each other, all with a Date from
/// before the rules started: a mailbox that was moved or put back, that is no new mail
const MAX_LATE: usize = 20;
const LATE_WINDOW_SECS: i64 = 3600;

/// a pass looks at this many mails at most, a big first sync does the rest next time
pub const MAX_LOCAL_PASS: u32 = 500;
/// sent mails read for "people I wrote to"
const MAX_SENT_READ: u32 = 5000;
/// marks of mails gone from the cache are kept this long (a mail that comes back
/// within it is not done again)
const KEEP_GONE_SECS: i64 = 60 * 24 * 3600;
/// `at` of a mark is "last seen in the cache", refreshed at most this often
const TOUCH_EVERY_SECS: i64 = 24 * 3600;

impl Store {
    /// Mails of a folder without a mark yet, newest first: not classified here.
    pub fn unmarked_in(
        &self,
        folder_id: &str,
        limit: u32,
    ) -> Result<Vec<outlook_core::MessageSummary>> {
        let mut st = self.conn.prepare(&format!(
            "{SELECT} WHERE m.folder_id = ?1
               AND NOT EXISTS (SELECT 1 FROM local_marks k WHERE k.id = m.id)
             ORDER BY m.received DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(
            params![folder_id, limit.min(MAX_LOCAL_PASS)],
            row_to_message,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Mails of a folder that came in from `since` on that have a mark but the rules did
    /// not run on them yet. Older mail is never new mail, whatever its mark says. One
    /// with a Date from before `since` waits till LATE_WINDOW_SECS after it came in, only
    /// then it is sure there is no group of them (see rule_old_marks).
    pub fn unruled_in(
        &self,
        folder_id: &str,
        since: i64,
        now: i64,
        limit: u32,
    ) -> Result<Vec<outlook_core::MessageSummary>> {
        let mut st = self.conn.prepare(&format!(
            "{SELECT} JOIN local_marks k ON k.id = m.id
             WHERE m.folder_id = ?1 AND k.ruled = 0 AND {CAME_IN} >= ?2
               AND (m.received >= ?2 OR m.arrived < ?3)
             ORDER BY m.received ASC LIMIT ?4"
        ))?;
        let rows = st.query_map(
            params![
                folder_id,
                since,
                now.saturating_sub(LATE_WINDOW_SECS),
                limit.min(MAX_LOCAL_PASS)
            ],
            row_to_message,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The marked mails of a folder that came in before `since` count as done for the
    /// rules, all in one go. Unmarked ones get their focus first, they follow later.
    /// A big group of old mail that came in together counts as old too.
    pub fn rule_old_marks(&mut self, folder_id: &str, since: i64) -> Result<usize> {
        let group = self.late_group(folder_id, since)?;
        let tx = self.conn.transaction()?;
        let mut done = tx.execute(
            &format!(
                "UPDATE local_marks SET ruled = 1
                 WHERE ruled = 0 AND id IN
                   (SELECT m.id FROM messages m WHERE m.folder_id = ?1 AND {CAME_IN} < ?2)"
            ),
            params![folder_id, since],
        )?;
        {
            let mut st = tx.prepare("UPDATE local_marks SET ruled = 1 WHERE ruled = 0 AND id = ?1")?;
            for id in &group {
                done += st.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(done)
    }

    /// The mails that came in from `since` on with a Date before it, when there are more
    /// than MAX_LATE of them around the same time. Only a few: that is new mail.
    fn late_group(&self, folder_id: &str, since: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT id, arrived FROM messages
             WHERE folder_id = ?1 AND arrived >= ?2 AND received < ?2 ORDER BY arrived",
        )?;
        let late = st
            .query_map(params![folder_id, since], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
        let mut group = Vec::new();
        // up to here they are in the group already
        let mut taken = 0;
        for (from, (_, at)) in late.iter().enumerate() {
            let to = late.partition_point(|(_, t)| *t <= at.saturating_add(LATE_WINDOW_SECS));
            if to - from > MAX_LATE {
                group.extend(late[from.max(taken)..to].iter().map(|(id, _)| id.clone()));
                taken = to;
            }
        }
        Ok(group)
    }

    /// A mark for these mails (focus decided), `ruled` when the rules are done too.
    /// An existing mark only goes from not ruled to ruled, never back.
    pub fn mark_local(&mut self, ids: &[String], ruled: bool, now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO local_marks (id, at, ruled) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET ruled = MAX(local_marks.ruled, excluded.ruled)",
            )?;
            for id in ids {
                st.execute(params![id, now, ruled])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Has this cache any mark? None at all: the local rules never ran for it.
    // only the tests use it, not in the app
    #[cfg(test)]
    pub fn has_local_marks(&self) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT EXISTS (SELECT 1 FROM local_marks)", [], |r| {
                r.get(0)
            })?)
    }

    /// Marks of mails that left the cache a long time ago go. `at` of the marks of mails
    /// still here is moved on first, so it means "last seen" and a mail that is here
    /// keeps its mark however old it is.
    pub fn prune_local_marks(&mut self, now: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE local_marks SET at = ?1 WHERE at < ?2
               AND EXISTS (SELECT 1 FROM messages m WHERE m.id = local_marks.id)",
            params![now, now - TOUCH_EVERY_SECS],
        )?;
        let gone = tx.execute(
            "DELETE FROM local_marks WHERE at < ?1
               AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = local_marks.id)",
            [now - KEEP_GONE_SECS],
        )?;
        tx.commit()?;
        Ok(gone)
    }

    /// The recipients ("Name <addr>; ...") and threads of the mails in a folder (Sent):
    /// who I wrote to, and the conversations I am in.
    pub fn recipients_and_threads(
        &self,
        folder_id: &str,
    ) -> Result<(Vec<String>, HashSet<String>)> {
        let mut st = self.conn.prepare(
            "SELECT recipients, conversation_id FROM messages WHERE folder_id = ?1
             ORDER BY received DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![folder_id, MAX_SENT_READ], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut to = Vec::new();
        let mut threads = HashSet::new();
        for r in rows {
            let (rcpt, conv) = r?;
            if !rcpt.is_empty() {
                to.push(rcpt);
            }
            if !conv.is_empty() {
                threads.insert(conv);
            }
        }
        Ok((to, threads))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use outlook_core::MessageSummary;

    const NOW: i64 = 1_800_000_000;

    fn mail(id: &str, focused: bool, cats: &[&str]) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: "inbox".into(),
            subject: "s".into(),
            from: "a".into(),
            preview: String::new(),
            received: 10,
            is_read: false,
            flagged: false,
            has_attachments: false,
            focused,
            categories: cats.iter().map(|c| c.to_string()).collect(),
            ..MessageSummary::default()
        }
    }

    #[test]
    fn a_marked_mail_keeps_its_own_focus_and_categories() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1", true, &[]), mail("2", true, &[])])
            .unwrap();
        assert_eq!(s.unmarked_in("inbox", 50).unwrap().len(), 2);
        s.set_focused("1", false).unwrap();
        s.set_categories("1", &["Red".into()]).unwrap();
        s.set_focused("2", false).unwrap();
        s.mark_local(&["1".into()], false, 100).unwrap();
        // the sync says focused and no categories again
        s.upsert_messages(&[mail("1", true, &[]), mail("2", true, &[])])
            .unwrap();
        let one = s.message("1").unwrap().unwrap();
        assert!(!one.focused);
        assert_eq!(one.categories, ["Red"]);
        // no mark: the server wins like before
        assert!(s.message("2").unwrap().unwrap().focused);
        let left: Vec<_> = s
            .unmarked_in("inbox", 50)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(left, ["2"]);
    }

    #[test]
    fn ruled_goes_one_way() {
        let mut s = Store::open_in_memory().unwrap();
        assert!(!s.has_local_marks().unwrap());
        s.upsert_messages(&[mail("1", true, &[]), mail("2", true, &[])])
            .unwrap();
        s.mark_local(&["1".into(), "2".into()], false, 1).unwrap();
        s.mark_local(&["1".into()], true, 1).unwrap();
        assert!(s.has_local_marks().unwrap());
        let ids: Vec<_> = s
            .unruled_in("inbox", 0, NOW, 50)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["2"]);
        // marking it again not ruled does not undo it
        s.mark_local(&["1".into()], false, 1).unwrap();
        assert_eq!(s.unruled_in("inbox", 0, NOW, 50).unwrap().len(), 1);
    }

    #[test]
    fn mail_from_before_the_start_is_never_new() {
        let mut s = Store::open_in_memory().unwrap();
        let at = |id: &str, received: i64| MessageSummary {
            received,
            ..mail(id, true, &[])
        };
        s.upsert_messages(&[at("old", 50), at("new", 150), at("free", 10)])
            .unwrap();
        s.mark_local(&["old".into(), "new".into()], false, 1).unwrap();
        // since 100: the old one is not handed out, even with its mark not ruled
        let ids = |s: &Store| -> Vec<String> {
            s.unruled_in("inbox", 100, NOW, 50)
                .unwrap()
                .into_iter()
                .map(|m| m.id)
                .collect()
        };
        assert_eq!(ids(&s), ["new"]);
        assert_eq!(s.rule_old_marks("inbox", 100).unwrap(), 1);
        // the unmarked one keeps no mark, its focus comes first
        assert_eq!(s.unmarked_in("inbox", 50).unwrap().len(), 1);
        // with an earlier start the old one stays done
        assert_eq!(
            s.unruled_in("inbox", 0, NOW, 50).unwrap().len(),
            1,
            "only new left"
        );
    }

    #[test]
    fn the_date_of_the_sender_does_not_decide_what_is_new() {
        let mut s = Store::open_in_memory().unwrap();
        let at = |id: &str, received: i64, arrived: i64| MessageSummary {
            received,
            arrived,
            ..mail(id, true, &[])
        };
        s.upsert_messages(&[at("faked", 5, 150), at("future", 900, 50), at("no", 5, 0)])
            .unwrap();
        s.mark_local(&["faked".into(), "future".into(), "no".into()], false, 1).unwrap();
        // done: old mail with a Date in the future, and old mail without a known time
        assert_eq!(s.rule_old_marks("inbox", 100).unwrap(), 2);
        let new = s.unruled_in("inbox", 100, NOW, 50).unwrap();
        assert_eq!(new.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["faked"]);
        // a row without the time does not take it away
        s.upsert_messages(&[at("faked", 5, 0)]).unwrap();
        assert_eq!(s.message("faked").unwrap().unwrap().arrived, 150);
    }

    #[test]
    fn a_moved_mailbox_is_not_new_mail() {
        let mut s = Store::open_in_memory().unwrap();
        let late = |i: usize, arrived: i64| MessageSummary {
            received: 5,
            arrived,
            ..mail(&format!("m{arrived}-{i}"), true, &[])
        };
        let hour = LATE_WINDOW_SECS;
        // all copied at the same moment, and much later one mail with a old Date
        let moved: Vec<_> = (0..=MAX_LATE).map(|i| late(i, 1000)).collect();
        s.upsert_messages(&moved).unwrap();
        s.upsert_messages(&[late(0, 1000 + 5 * hour)]).unwrap();
        let ids: Vec<String> = s.unmarked_in("inbox", 50).unwrap().into_iter().map(|m| m.id).collect();
        s.mark_local(&ids, false, 1).unwrap();
        assert_eq!(s.rule_old_marks("inbox", 100).unwrap(), MAX_LATE + 1);
        // the last one could still be the first of a group
        let came = 1000 + 5 * hour;
        assert!(s.unruled_in("inbox", 100, came + hour, 50).unwrap().is_empty());
        let new = s.unruled_in("inbox", 100, came + hour + 1, 50).unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].arrived, 1000 + 5 * hour);
    }

    #[test]
    fn old_marks_of_gone_mails_go() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1", true, &[])]).unwrap();
        s.mark_local(&["1".into(), "gone".into()], true, 0).unwrap();
        assert_eq!(s.prune_local_marks(KEEP_GONE_SECS + 10).unwrap(), 1);
        assert_eq!(s.prune_local_marks(KEEP_GONE_SECS + 10).unwrap(), 0);
        // the mail that stayed was seen then: it leaves the cache, its mark lives on
        s.remove_message("1").unwrap();
        assert_eq!(s.prune_local_marks(KEEP_GONE_SECS + 20).unwrap(), 0);
        assert_eq!(s.prune_local_marks(2 * KEEP_GONE_SECS + 20).unwrap(), 1);
    }

    #[test]
    fn sent_people_and_threads() {
        let mut s = Store::open_in_memory().unwrap();
        let mut m = mail("1", true, &[]);
        m.folder_id = "sent".into();
        m.to = "Ann <ann@example.com>; bob@example.com".into();
        m.conversation_id = "c1".into();
        s.upsert_messages(&[m]).unwrap();
        let (to, threads) = s.recipients_and_threads("sent").unwrap();
        assert_eq!(to, ["Ann <ann@example.com>; bob@example.com"]);
        assert!(threads.contains("c1"));
    }
}
