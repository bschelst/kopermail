// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A moved or deleted mail leaves the cache before the server has answered. When the
//! server says no it comes back from here. A sync alone is not enough for that, it only
//! looks at the newest mails of a folder.

use std::collections::{HashSet, VecDeque};

use outlook_core::MessageSummary;
use rusqlite::{Connection, params};

use crate::message_rows::upsert_rows;
use crate::{Result, Store, pending};

/// The copies on disk, for a refusal that comes after a restart. A copy leaves when the
/// server took the change or the mail is back.
pub(crate) const TAKEN_TABLE: &str = "
CREATE TABLE IF NOT EXISTS taken_copies (
    id TEXT PRIMARY KEY,
    mail TEXT NOT NULL
);
";

/// Without the text (that is fetched again when the mail opens).
const MAX_TAKEN: usize = 1000;

#[derive(Clone)]
struct Copy {
    mail: MessageSummary,
    /// the server gave the unread count of the folder after this mail left, and there it
    /// is still in: not one more when it comes back
    counted: bool,
}

/// A mail that left a folder. This one stays after the answer of the server, for a page
/// that was asked before it and comes in later.
struct Left {
    id: String,
    folder: String,
    /// the number of the last thing that happened: it left the cache, or the server took it
    at: u64,
    answered: bool,
}

/// The last mails that left the cache, oldest first.
#[derive(Default)]
pub(crate) struct Taken {
    copies: VecDeque<Copy>,
    left: VecDeque<Left>,
    /// goes one up with each removal and each answer, a clock can jump back
    now: u64,
}

/// The copies on disk of what does not have to go to the server anymore.
pub(crate) fn drop_unused(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM taken_copies WHERE id NOT IN
         (SELECT target FROM pending_ops UNION SELECT target FROM sending_ops)",
        [],
    )?;
    Ok(())
}

fn drop_copy(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM taken_copies WHERE id = ?1", [id])?;
    Ok(())
}

impl Taken {
    /// The copy of a mail goes on disk together with its move or delete.
    pub(crate) fn save_copy(&self, conn: &Connection, id: &str) -> Result<()> {
        let copy = self.copies.iter().find(|c| c.mail.id == id);
        // when this does not work the copy in memory is there still
        if let Some(json) = copy.and_then(|c| serde_json::to_string(&c.mail).ok()) {
            conn.execute(
                "INSERT OR REPLACE INTO taken_copies (id, mail) VALUES (?1, ?2)",
                params![id, json],
            )?;
        }
        Ok(())
    }

    /// At the start: the copies of what still has to go to the server.
    pub(crate) fn load(conn: &Connection) -> Result<Self> {
        drop_unused(conn)?;
        let mut st = conn.prepare("SELECT mail FROM taken_copies ORDER BY rowid DESC LIMIT ?1")?;
        let limit = i64::try_from(MAX_TAKEN).unwrap_or(0);
        let rows = st.query_map([limit], |r| r.get::<_, String>(0))?;
        let mut out = Self::default();
        for json in rows {
            // one that can not be read is as good as no copy
            if let Ok(mail) = serde_json::from_str(&json?) {
                out.copies.push_front(Copy { mail, counted: false });
            }
        }
        Ok(out)
    }

    pub(crate) fn keep(&mut self, mail: MessageSummary) {
        self.forget(&mail.id);
        self.is_back(&mail.id);
        if self.copies.len() >= MAX_TAKEN {
            self.copies.pop_front();
        }
        if self.left.len() >= MAX_TAKEN {
            self.left.pop_front();
        }
        self.now += 1;
        self.left.push_back(Left {
            id: mail.id.clone(),
            folder: mail.folder_id.clone(),
            at: self.now,
            answered: false,
        });
        self.copies.push_back(Copy { mail, counted: false });
    }

    /// The server took it. Gives the folder it left, only the first time: the same id can be
    /// in that folder again later (pop3 keeps the id when a mail moves back).
    fn answered(&mut self, id: &str) -> Option<String> {
        self.forget(id);
        let left = self.left.iter_mut().find(|l| l.id == id && !l.answered)?;
        self.now += 1;
        left.at = self.now;
        left.answered = true;
        Some(left.folder.clone())
    }

    /// The server refused it or never gets it, the mail is in its folder again.
    pub(crate) fn is_back(&mut self, id: &str) {
        self.left.retain(|l| l.id != id);
    }

    /// Its change was thrown away. When the server took an earlier one the mail is really gone.
    pub(crate) fn not_sent(&mut self, id: &str) {
        self.left.retain(|l| l.id != id || l.answered);
    }

    /// What left a folder after `since`: (id, folder).
    fn left_after(&self, since: u64) -> HashSet<(&str, &str)> {
        self.left
            .iter()
            .filter(|l| l.at > since)
            .map(|l| (l.id.as_str(), l.folder.as_str()))
            .collect()
    }

    /// The folder has the count of the server now.
    pub(crate) fn counted(&mut self, folder: &str) {
        for c in self.copies.iter_mut().filter(|c| c.mail.folder_id == folder) {
            c.counted = true;
        }
    }

    /// The mail as it was when it left.
    pub(crate) fn copy_of(&self, id: &str) -> Option<&MessageSummary> {
        self.copies.iter().find(|c| c.mail.id == id).map(|c| &c.mail)
    }

    fn forget(&mut self, id: &str) {
        self.copies.retain(|c| c.mail.id != id);
    }
}

impl Store {
    /// The server took the move or delete: the copy is not needed anymore. True when a sync
    /// had put the mail back in its old folder meanwhile, it is taken out of there again.
    pub fn removal_done(&mut self, id: &str) -> Result<bool> {
        drop_copy(&self.conn, id)?;
        let Some(folder) = self.taken.answered(id) else { return Ok(false) };
        Ok(self.drop_gone(&folder, &[id.to_owned()], None)? > 0)
    }

    /// Ask this before a page of a folder, `upsert_page` wants it back.
    pub fn removals_so_far(&self) -> u64 {
        self.taken.now
    }

    /// A page the server gave. What the user moved or deleted after it was asked (`since`)
    /// is still in it, that does not come back.
    pub fn upsert_page(&mut self, page: &[MessageSummary], since: u64) -> Result<()> {
        let left = self.taken.left_after(since);
        if left.is_empty() {
            return self.upsert_messages(page);
        }
        let rows: Vec<MessageSummary> = page
            .iter()
            .filter(|m| !left.contains(&(m.id.as_str(), m.folder_id.as_str())))
            .cloned()
            .collect();
        self.upsert_messages(&rows)
    }

    /// The rows of a server search without what the user moved or deleted, for a list that
    /// goes on screen as it is. `since` like for `upsert_page`. A move or delete the server
    /// did not get yet is looked up in the queue: thrown away there, the mail shows again.
    /// A mail that was found in the folder it moved to stays.
    pub fn still_there(&self, hits: &[MessageSummary], since: u64) -> Result<Vec<MessageSummary>> {
        let left = self.taken.left_after(since);
        let waiting = pending::leaving(&self.conn)?;
        let gone = |m: &MessageSummary| {
            left.contains(&(m.id.as_str(), m.folder_id.as_str()))
                || waiting.get(&m.id).is_some_and(|to| to.as_ref() != Some(&m.folder_id))
        };
        Ok(hits.iter().filter(|m| !gone(m)).cloned().collect())
    }

    /// How many mails of this page `upsert_page` leaves out. The same mail can be in it
    /// twice when new mail came in between, that is one.
    pub(crate) fn left_out(&self, page: &[MessageSummary], since: u64) -> usize {
        let left = self.taken.left_after(since);
        page.iter()
            .map(|m| (m.id.as_str(), m.folder_id.as_str()))
            .filter(|m| left.contains(m))
            .collect::<HashSet<_>>()
            .len()
    }

    /// The server refused the move or delete of this mail: back in its folder, the unread
    /// count also. False when it is not known here anymore, then only a sync can help.
    pub fn put_back(&mut self, id: &str) -> Result<bool> {
        if self.message(id)?.is_some() {
            drop_copy(&self.conn, id)?;
            self.taken.forget(id);
            self.taken.is_back(id);
            return Ok(true);
        }
        let Some(Copy { mail, counted }) = self.taken.copies.iter().find(|c| c.mail.id == id).cloned()
        else {
            return Ok(false);
        };
        let tx = self.conn.transaction()?;
        // the count first: a newer change that waits for this mail is done again below,
        // and that can take it off
        if !mail.is_read && !counted {
            tx.execute(
                "UPDATE folders SET unread = unread + 1 WHERE id = ?1",
                params![mail.folder_id],
            )?;
        }
        upsert_rows(&tx, &[mail])?;
        pending::reapply(&tx)?;
        let there: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if there {
            drop_copy(&tx, id)?;
        }
        tx.commit()?;
        if there {
            self.taken.forget(id);
            self.taken.is_back(id);
        } else if let Some(c) = self.taken.copies.iter_mut().find(|c| c.mail.id == id) {
            // a waiting delete took it again, and one off the count. That one can be
            // refused too, so the copy stays
            c.counted = false;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use outlook_core::{Folder, MessageSummary};

    use super::MAX_TAKEN;
    use crate::{Added, PendingOp, Place, Store};

    fn mail(id: &str) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: "inbox".into(),
            subject: format!("subject {id}"),
            ..Default::default()
        }
    }

    fn with_mails(ids: &[&str]) -> Store {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_folders(&[Folder {
            id: "inbox".into(),
            name: "Inbox".into(),
            unread: ids.len() as u32,
            ..Default::default()
        }])
        .unwrap();
        s.upsert_messages(&ids.iter().map(|i| mail(i)).collect::<Vec<_>>()).unwrap();
        s
    }

    #[test]
    fn a_refused_mail_is_back_with_its_unread_count() {
        let mut s = with_mails(&["a", "b"]);
        let before = format!("{:?}", s.message("a").unwrap());
        s.remove_message("a").unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 1);
        assert!(s.put_back("a").unwrap());
        assert_eq!(format!("{:?}", s.message("a").unwrap()), before);
        assert_eq!(s.folders().unwrap()[0].unread, 2);
        // a second time does not count it double
        assert!(s.put_back("a").unwrap());
        assert_eq!(s.folders().unwrap()[0].unread, 2);
    }

    #[test]
    fn what_a_sync_brought_already_stays_like_that() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        let newer = MessageSummary { folder_id: "other".into(), ..mail("a") };
        s.upsert_messages(&[newer]).unwrap();
        assert!(s.put_back("a").unwrap());
        assert_eq!(s.message("a").unwrap().unwrap().folder_id, "other");
    }

    #[test]
    fn an_unknown_mail_is_not_made_up() {
        let mut s = with_mails(&["a"]);
        assert!(!s.put_back("never-seen").unwrap());
        assert!(s.message("never-seen").unwrap().is_none());
    }

    #[test]
    fn a_newer_delete_that_waits_still_counts() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
        s.put_back("a").unwrap();
        assert!(s.message("a").unwrap().is_none());
        assert_eq!(s.folders().unwrap()[0].unread, 0);
    }

    #[test]
    fn a_waiting_delete_that_is_refused_later_brings_it_back() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
        s.put_back("a").unwrap();
        assert!(s.message("a").unwrap().is_none());
        // the waiting one is refused also
        s.pending_clear("acc").unwrap();
        assert!(s.put_back("a").unwrap());
        assert!(s.message("a").unwrap().is_some());
        assert_eq!(s.folders().unwrap()[0].unread, 1);
    }

    #[test]
    fn a_count_of_the_server_is_not_raised_again() {
        let mut s = with_mails(&["a", "b"]);
        s.remove_message("a").unwrap();
        s.remove_message("b").unwrap();
        // the server has them still, so its count is with these two
        s.set_unread("inbox", 2).unwrap();
        s.put_back("a").unwrap();
        s.put_back("b").unwrap();
        assert_eq!(s.folders().unwrap()[0].unread, 2);
    }

    #[test]
    fn a_removal_the_server_took_leaves_no_copy() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        assert!(!s.removal_done("a").unwrap());
        assert!(!s.put_back("a").unwrap());
        assert!(s.message("a").unwrap().is_none());
    }

    #[test]
    fn a_restore_that_fails_changes_nothing_and_can_be_done_again() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        s.conn
            .execute_batch(
                "CREATE TRIGGER no BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'no'); END;",
            )
            .unwrap();
        assert!(s.put_back("a").is_err());
        assert_eq!(s.folders().unwrap()[0].unread, 0);
        s.conn.execute_batch("DROP TRIGGER no;").unwrap();
        assert!(s.put_back("a").unwrap());
        assert_eq!(s.folders().unwrap()[0].unread, 1);
    }

    #[test]
    fn a_page_from_before_the_removal_does_not_bring_it_back() {
        let mut s = with_mails(&["a", "b"]);
        let since = s.removals_so_far();
        s.remove_message("a").unwrap();
        s.upsert_page(&[mail("a"), mail("b")], since).unwrap();
        assert!(s.message("a").unwrap().is_none());
        assert!(s.message("b").unwrap().is_some());
        // asked while the delete was on its way, written after the answer
        let since = s.removals_so_far();
        s.removal_done("a").unwrap();
        s.upsert_page(&[mail("a")], since).unwrap();
        assert!(s.message("a").unwrap().is_none());
        // it went to an other folder with the same id, that is no old row
        let moved = MessageSummary { folder_id: "other".into(), ..mail("a") };
        s.upsert_page(&[moved], since).unwrap();
        assert_eq!(s.message("a").unwrap().unwrap().folder_id, "other");
    }

    #[test]
    fn a_page_asked_later_shows_what_the_server_has() {
        let mut s = with_mails(&["a"]);
        s.remove_message("a").unwrap();
        s.removal_done("a").unwrap();
        let since = s.removals_so_far();
        s.upsert_page(&[mail("a")], since).unwrap();
        assert!(s.message("a").unwrap().is_some());
        // a second answer for the same id does not touch it
        assert!(!s.removal_done("a").unwrap());
        assert!(s.message("a").unwrap().is_some());
    }

    #[test]
    fn the_answer_takes_out_what_a_sync_put_back() {
        let mut s = with_mails(&["a", "b"]);
        s.remove_message("a").unwrap();
        let since = s.removals_so_far();
        s.upsert_page(&[mail("a"), mail("b")], since).unwrap();
        assert!(s.message("a").unwrap().is_some());
        assert!(s.removal_done("a").unwrap());
        assert!(s.message("a").unwrap().is_none());
        assert!(s.message("b").unwrap().is_some());
        // in its new folder already: stays
        s.remove_message("b").unwrap();
        let moved = MessageSummary { folder_id: "other".into(), ..mail("b") };
        s.upsert_messages(&[moved]).unwrap();
        assert!(!s.removal_done("b").unwrap());
        assert!(s.message("b").unwrap().is_some());
    }

    #[test]
    fn a_refused_mail_stays_when_an_older_page_comes_in() {
        let mut s = with_mails(&["a"]);
        let since = s.removals_so_far();
        s.remove_message("a").unwrap();
        s.put_back("a").unwrap();
        let read = MessageSummary { is_read: true, ..mail("a") };
        s.upsert_page(&[read], since).unwrap();
        assert!(s.message("a").unwrap().unwrap().is_read);
    }

    #[test]
    fn a_search_does_not_show_what_is_deleted() {
        let mut s = with_mails(&["a", "b", "c"]);
        let ids = |l: Vec<MessageSummary>| l.into_iter().map(|m| m.id).collect::<Vec<_>>();
        // the server did not say yes yet when the search was asked
        let gone = PendingOp::Delete { permanent: false };
        s.remove_message("a").unwrap();
        let on_its_way = s.sending_add("acc", [("a", &gone)]).unwrap();
        let since = s.removals_so_far();
        // and this one goes while it looks
        s.remove_message("b").unwrap();
        s.removal_done("b").unwrap();
        let hits = [mail("a"), mail("b"), mail("c")];
        assert_eq!(ids(s.still_there(&hits, since).unwrap()), ["c"]);
        // found in the folder it moved to
        let moved = MessageSummary { folder_id: "other".into(), ..mail("b") };
        assert_eq!(ids(s.still_there(&[moved], since).unwrap()), ["b"]);
        // refused: it is there again
        s.put_back("a").unwrap();
        s.sending_done(&on_its_way).unwrap();
        assert_eq!(ids(s.still_there(&hits, since).unwrap()), ["a", "c"]);
        // a new search knows better than an old delete
        let since = s.removals_so_far();
        assert_eq!(ids(s.still_there(&hits, since).unwrap()), ["a", "b", "c"]);
    }

    #[test]
    fn a_search_shows_a_mail_again_when_its_waiting_change_is_thrown_away() {
        let mut s = with_mails(&["a", "b", "c"]);
        let ids = |l: Vec<MessageSummary>| l.into_iter().map(|m| m.id).collect::<Vec<_>>();
        let hits = [mail("a"), mail("b"), mail("c")];
        // a list of before the deletes that stays on screen
        let old = s.removals_so_far();
        s.remove_message("a").unwrap();
        let gone = PendingOp::Delete { permanent: false };
        let Added::Row(row) = s.pending_add("acc", "a", &gone).unwrap() else { panic!("no row") };
        s.remove_message("b").unwrap();
        s.pending_add("acc", "b", &PendingOp::Move(Place::Folder("other".into()))).unwrap();
        // a read that waits hides nothing
        s.pending_add("acc", "c", &PendingOp::Read(true)).unwrap();
        // a search after it, also after a new start: nothing in memory then
        let since = s.removals_so_far();
        assert_eq!(ids(s.still_there(&hits, since).unwrap()), ["c"]);
        let taken = std::mem::take(&mut s.taken);
        assert_eq!(ids(s.still_there(&hits, 0).unwrap()), ["c"]);
        s.taken = taken;
        let moved = MessageSummary { folder_id: "other".into(), ..mail("b") };
        assert_eq!(ids(s.still_there(&[moved], 0).unwrap()), ["b"]);
        assert!(s.pending_remove(row).unwrap() && !s.pending_remove(row).unwrap());
        assert_eq!(ids(s.still_there(&hits, old).unwrap()), ["a", "c"]);
        s.pending_clear("acc").unwrap();
        assert_eq!(ids(s.still_there(&hits, old).unwrap()), ["a", "b", "c"]);
        // first moved, that is on its way, and then to an other folder
        let to = |f: &str| PendingOp::Move(Place::Folder(f.into()));
        s.sending_add("acc", [("a", &to("one"))]).unwrap();
        s.pending_add("acc", "a", &to("two")).unwrap();
        let moved = MessageSummary { folder_id: "two".into(), ..mail("a") };
        assert_eq!(ids(s.still_there(&[moved], old).unwrap()), ["a"]);
    }

    #[test]
    fn a_flag_that_is_thrown_away_does_not_bring_a_moved_mail_back() {
        let mut s = with_mails(&["a"]);
        let old = s.removals_so_far();
        s.remove_message("a").unwrap();
        s.removal_done("a").unwrap();
        // the flag waits still, the move went
        let Added::Row(row) = s.pending_add("acc", "a", &PendingOp::Flag(true)).unwrap() else { panic!("no row") };
        assert!(s.pending_remove(row).unwrap());
        assert!(s.still_there(&[mail("a")], old).unwrap().is_empty());
        s.pending_add("acc", "a", &PendingOp::Flag(true)).unwrap();
        s.pending_clear("acc").unwrap();
        assert!(s.still_there(&[mail("a")], old).unwrap().is_empty());
    }

    #[test]
    fn the_same_mail_twice_in_a_page_is_left_out_once() {
        let mut s = with_mails(&["a", "b"]);
        let since = s.removals_so_far();
        s.remove_message("a").unwrap();
        assert_eq!(s.left_out(&[mail("a"), mail("b"), mail("a")], since), 1);
    }

    fn copies_on_disk(s: &Store) -> i64 {
        s.conn.query_row("SELECT COUNT(*) FROM taken_copies", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_mail_refused_after_a_restart_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        let inbox = Folder { id: "inbox".into(), name: "Inbox".into(), unread: 3, ..Default::default() };
        let before;
        {
            let mut s = Store::open(&path).unwrap();
            s.upsert_folders(&[inbox]).unwrap();
            s.upsert_messages(&[mail("waits"), mail("on-its-way"), mail("never-sent")]).unwrap();
            before = s.message("waits").unwrap();
            for id in ["waits", "on-its-way", "never-sent"] {
                s.remove_message(id).unwrap();
            }
            s.pending_add("acc", "waits", &PendingOp::Move(Place::Archive)).unwrap();
            s.sending_add("acc", [("on-its-way", &PendingOp::Delete { permanent: false })]).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        assert_eq!(copies_on_disk(&s), 2);
        s.sending_recover("acc").unwrap();
        // still waiting: opening the cache alone does not show it
        assert!(s.message("waits").unwrap().is_none());
        for row in s.pending("acc").unwrap() {
            s.pending_sent(&row).unwrap();
            assert!(s.put_back(&row.target).unwrap());
        }
        assert_eq!(s.message("waits").unwrap(), before);
        assert!(s.message("on-its-way").unwrap().is_some());
        assert_eq!(s.folders().unwrap()[0].unread, 2);
        assert!(!s.put_back("never-sent").unwrap());
        assert_eq!(copies_on_disk(&s), 0);
    }

    #[test]
    fn what_the_server_took_after_a_restart_leaves_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.upsert_messages(&[mail("a")]).unwrap();
            s.remove_message("a").unwrap();
            s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        s.removal_done("a").unwrap();
        assert_eq!(copies_on_disk(&s), 0);
        assert!(!s.put_back("a").unwrap());
    }

    #[test]
    fn a_broken_copy_does_not_stop_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
            s.conn.execute("INSERT INTO taken_copies (id, mail) VALUES ('a', 'no json')", []).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        assert!(!s.put_back("a").unwrap());
    }

    #[test]
    fn only_what_waits_for_the_server_is_on_disk() {
        let mut s = with_mails(&["a", "b", "c"]);
        for id in ["a", "b", "c"] {
            s.remove_message(id).unwrap();
        }
        assert_eq!(copies_on_disk(&s), 0);
        s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
        s.sending_add("acc", [("b", &PendingOp::Delete { permanent: true })]).unwrap();
        assert_eq!(copies_on_disk(&s), 2);
        // thrown away by the user
        s.pending_clear("acc").unwrap();
        assert_eq!(copies_on_disk(&s), 0);
        s.pending_add("acc", "a", &PendingOp::Move(Place::Archive)).unwrap();
        s.clear().unwrap();
        assert_eq!(copies_on_disk(&s), 0);
    }

    #[test]
    fn only_the_last_ones_are_kept() {
        let mut s = with_mails(&[]);
        for i in 0..=MAX_TAKEN {
            s.taken.keep(mail(&i.to_string()));
        }
        assert!(!s.put_back("0").unwrap());
        assert!(s.put_back("1").unwrap());
        assert!(s.taken.left.len() <= MAX_TAKEN);
    }
}
