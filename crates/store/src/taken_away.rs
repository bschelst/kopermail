// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A moved or deleted mail leaves the cache before the server has answered. When the
//! server says no it comes back from here. A sync alone is not enough for that, it only
//! looks at the newest mails of a folder.

use std::collections::VecDeque;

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

/// The last mails that left the cache, oldest first.
#[derive(Default)]
pub(crate) struct Taken(VecDeque<Copy>);

impl Taken {
    pub(crate) fn keep(&mut self, mail: MessageSummary) {
        self.forget(&mail.id);
        if self.0.len() >= MAX_TAKEN {
            self.0.pop_front();
        }
        self.0.push_back(Copy { mail, counted: false });
    }

    /// The folder has the count of the server now.
    pub(crate) fn counted(&mut self, folder: &str) {
        for c in self.0.iter_mut().filter(|c| c.mail.folder_id == folder) {
            c.counted = true;
        }
    }

    fn forget(&mut self, id: &str) {
        self.0.retain(|c| c.mail.id != id);
    }
}

impl Store {
    /// The server took the move or delete: the copy is not needed anymore.
    pub fn removal_done(&mut self, id: &str) {
        self.taken.forget(id);
    }

    /// The server refused the move or delete of this mail: back in its folder, the unread
    /// count also. False when it is not known here anymore, then only a sync can help.
    pub fn put_back(&mut self, id: &str) -> Result<bool> {
        if self.message(id)?.is_some() {
            self.taken.forget(id);
            return Ok(true);
        }
        let Some(Copy { mail, counted }) = self.taken.0.iter().find(|c| c.mail.id == id).cloned()
        else {
            return Ok(false);
        };
        let tx = self.conn.transaction()?;
        // the count first: a newer change that waits for this mail is done again below,
        // and that can take it off
        if !counted {
            tx.execute(
                "UPDATE folders SET total = total + 1, unread = unread + ?2 WHERE id = ?1",
                params![mail.folder_id, u32::from(!mail.is_read)],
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
        } else if let Some(c) = self.taken.0.iter_mut().find(|c| c.mail.id == id) {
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
            total: ids.len() as u32,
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
        assert_eq!(s.folders().unwrap()[0].total, 1);
        assert!(s.put_back("a").unwrap());
        assert_eq!(s.folders().unwrap()[0].total, 2);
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
        s.removal_done("a");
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
    fn only_the_last_ones_are_kept() {
        let mut s = with_mails(&[]);
        for i in 0..=MAX_TAKEN {
            s.taken.keep(mail(&i.to_string()));
        }
        assert!(!s.put_back("0").unwrap());
        assert!(s.put_back("1").unwrap());
    }
}
