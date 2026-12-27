// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A moved or deleted mail leaves the cache before the server has answered. When the
//! server says no it comes back from here. A sync alone is not enough for that, it only
//! looks at the newest mails of a folder.

use std::collections::VecDeque;

use outlook_core::MessageSummary;
use rusqlite::params;

use crate::{Result, Store};

/// Only in memory and without the text (that is fetched again when the mail opens).
const MAX_TAKEN: usize = 1000;

/// The last mails that left the cache, oldest first.
#[derive(Default)]
pub(crate) struct Taken(VecDeque<MessageSummary>);

impl Taken {
    pub(crate) fn keep(&mut self, mail: MessageSummary) {
        self.0.retain(|m| m.id != mail.id);
        if self.0.len() >= MAX_TAKEN {
            self.0.pop_front();
        }
        self.0.push_back(mail);
    }

    fn take(&mut self, id: &str) -> Option<MessageSummary> {
        let at = self.0.iter().position(|m| m.id == id)?;
        self.0.remove(at)
    }
}

impl Store {
    /// The server refused the move or delete of this mail: back in its folder, the unread
    /// count also. False when it is not known here anymore, then only a sync can help.
    pub fn put_back(&mut self, id: &str) -> Result<bool> {
        if self.message(id)?.is_some() {
            return Ok(true);
        }
        let Some(mail) = self.taken.take(id) else {
            return Ok(false);
        };
        // the count first: a newer change that waits for this mail is done again by the
        // upsert, and that can take it off
        if !mail.is_read {
            self.conn.execute(
                "UPDATE folders SET unread = unread + 1 WHERE id = ?1",
                params![mail.folder_id],
            )?;
        }
        self.upsert_messages(&[mail])?;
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
    fn only_the_last_ones_are_kept() {
        let mut s = with_mails(&[]);
        for i in 0..=MAX_TAKEN {
            s.taken.keep(mail(&i.to_string()));
        }
        assert!(!s.put_back("0").unwrap());
        assert!(s.put_back("1").unwrap());
    }
}
