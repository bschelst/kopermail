// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A moved or deleted mail leaves the cache before the server has answered. When the
//! server says no it comes back from here. A sync alone is not enough for that, it only
//! looks at the newest mails of a folder.

use std::collections::{HashSet, VecDeque};

use outlook_core::MessageSummary;
use rusqlite::params;

use crate::message_rows::upsert_rows;
use crate::{Result, Store, pending};

/// Only in memory and without the text (that is fetched again when the mail opens).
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

impl Taken {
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

    /// The server refused it, the mail is in its folder again.
    fn is_back(&mut self, id: &str) {
        self.left.retain(|l| l.id != id);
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

    fn forget(&mut self, id: &str) {
        self.copies.retain(|c| c.mail.id != id);
    }
}

impl Store {
    /// The server took the move or delete: the copy is not needed anymore. True when a sync
    /// had put the mail back in its old folder meanwhile, it is taken out of there again.
    pub fn removal_done(&mut self, id: &str) -> Result<bool> {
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

    /// The server refused the move or delete of this mail: back in its folder, the unread
    /// count also. False when it is not known here anymore, then only a sync can help.
    pub fn put_back(&mut self, id: &str) -> Result<bool> {
        if self.message(id)?.is_some() {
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
    use crate::{PendingOp, Place, Store};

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
