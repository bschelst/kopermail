// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What the junk filter learned (outlook_core::junk): per mail its words as numbers and
//! if it was junk. One row per mail, so a mail that goes the other way replaces its own
//! lesson and nothing has to be taken off again.

use std::collections::{HashMap, HashSet};

use outlook_core::MessageSummary;
use outlook_core::junk::{Filter, key, words};
use rusqlite::{Transaction, params};

use crate::{Result, SELECT, Store, row_to_message};

pub(crate) const JUNK_TABLE: &str = "
CREATE TABLE IF NOT EXISTS junk_learned (
    key INTEGER PRIMARY KEY,
    kind INTEGER NOT NULL,
    at INTEGER NOT NULL,
    words BLOB NOT NULL
);";

const GOOD: i64 = 0;
const JUNK: i64 = 1;
/// the filter put it in Junk itself: no lesson, else it learns from its own mistakes
const OWN: i64 = 2;

/// the newest mails looked at for a lesson, of Junk and of the other folders
const MAX_LOOK: u32 = 1000;
/// lessons kept of each kind, the oldest go
const MAX_KEPT: u32 = 2000;
/// its own moves are only a key. Far more of them: one that is forgotten while the mail
/// is still in Junk would become a lesson
const MAX_OWN: u32 = 50_000;

fn to_blob(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn from_blob(b: &[u8]) -> Vec<u32> {
    b.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

fn put(tx: &Transaction<'_>, m: &MessageSummary, kind: i64, now: i64) -> Result<()> {
    let words = if kind == OWN { Vec::new() } else { to_blob(&words(m)) };
    tx.execute(
        "INSERT OR REPLACE INTO junk_learned (key, kind, at, words) VALUES (?1, ?2, ?3, ?4)",
        params![key(m), kind, now, words],
    )?;
    Ok(())
}

impl Store {
    /// Looks what is in Junk (rank 4) and what is read in the other folders, a mail that
    /// was moved since the last time gets its new kind.
    pub fn learn_junk(&mut self, now: i64) -> Result<()> {
        let Some(junk) = self.folder_by_rank(4)? else {
            return Ok(());
        };
        let known = self.kinds()?;
        let bad = self.rows("m.folder_id = ?1", &junk)?;
        // not Drafts, Sent and Deleted: that is no mail that somebody kept
        let good = self.rows(
            "m.folder_id <> ?1 AND m.is_draft = 0 AND m.is_read = 1 AND m.folder_id IN
               (SELECT id FROM folders WHERE rank NOT IN (1, 2, 3, 4))",
            &junk,
        )?;
        let in_junk: HashSet<i64> = bad.iter().map(key).collect();
        let tx = self.conn.transaction()?;
        for m in &bad {
            if matches!(known.get(&key(m)), None | Some(&GOOD)) {
                put(&tx, m, JUNK, now)?;
            }
        }
        for m in good.iter().filter(|m| !in_junk.contains(&key(m))) {
            // also one that was in Junk before. Not read it does not come here, that can be
            // a move to Junk that the server refused
            if known.get(&key(m)) != Some(&GOOD) {
                put(&tx, m, GOOD, now)?;
            }
        }
        for (kind, keep) in [(GOOD, MAX_KEPT), (JUNK, MAX_KEPT), (OWN, MAX_OWN)] {
            tx.execute(
                "DELETE FROM junk_learned WHERE kind = ?1 AND key NOT IN
                   (SELECT key FROM junk_learned WHERE kind = ?1 ORDER BY at DESC, key LIMIT ?2)",
                params![kind, keep],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Report junk (`junk`) or "It's not junk" on these mails, also when they left the
    /// cache for it already.
    pub fn learn_choice(&mut self, ids: &[String], junk: bool, now: i64) -> Result<()> {
        let mut mails = Vec::new();
        for id in ids {
            let m = match self.taken.copy_of(id) {
                Some(m) => Some(m.clone()),
                None => self.message(id)?,
            };
            mails.extend(m);
        }
        let tx = self.conn.transaction()?;
        for m in &mails {
            put(&tx, m, if junk { JUNK } else { GOOD }, now)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The filter moves this mail to Junk.
    pub fn junk_by_filter(&mut self, m: &MessageSummary, now: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        put(&tx, m, OWN, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Everything learned, and the keys of all mails that were seen before. Those the
    /// filter leaves alone: one that somebody took out of Junk must not go back.
    pub fn junk_filter(&self) -> Result<(Filter, HashSet<i64>)> {
        let mut st = self.conn.prepare("SELECT key, kind, words FROM junk_learned")?;
        let mut rows = st.query([])?;
        let mut filter = Filter::default();
        let mut seen = HashSet::new();
        while let Some(r) = rows.next()? {
            seen.insert(r.get(0)?);
            let kind: i64 = r.get(1)?;
            if kind != OWN {
                filter.learn(&from_blob(&r.get::<_, Vec<u8>>(2)?), kind == JUNK);
            }
        }
        Ok((filter, seen))
    }

    fn kinds(&self) -> Result<HashMap<i64, i64>> {
        let mut st = self.conn.prepare("SELECT key, kind FROM junk_learned")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `wanted` is a fixed text from here, never input.
    fn rows(&self, wanted: &str, junk: &str) -> Result<Vec<MessageSummary>> {
        let mut st = self
            .conn
            .prepare(&format!("{SELECT} WHERE {wanted} ORDER BY m.received DESC LIMIT ?2"))?;
        let rows = st.query_map(params![junk, MAX_LOOK], row_to_message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use outlook_core::Folder;

    fn store() -> Store {
        let mut s = Store::open_in_memory().unwrap();
        let names = ["inbox", "drafts", "sent", "trash", "junk", "archive", "own"];
        let list: Vec<Folder> = names
            .iter()
            .map(|n| Folder { id: (*n).into(), name: (*n).into(), ..Folder::default() })
            .collect();
        s.upsert_folders(&list).unwrap();
        let ranks: Vec<(String, u32)> = names[..6].iter().zip(0u32..).map(|(n, r)| ((*n).into(), r)).collect();
        s.set_folder_ranks(&ranks).unwrap();
        s
    }

    fn mail(folder: &str, n: i64, read: bool) -> MessageSummary {
        MessageSummary {
            id: format!("{folder}.{n}"),
            folder_id: folder.into(),
            subject: format!("subject {n}"),
            from_address: "a@x.example".into(),
            received: n,
            is_read: read,
            ..MessageSummary::default()
        }
    }

    fn kind(s: &Store, n: i64) -> Option<i64> {
        s.kinds().unwrap().get(&key(&mail("inbox", n, true))).copied()
    }

    #[test]
    fn it_learns_from_junk_and_from_read_mail() {
        let mut s = store();
        s.upsert_messages(&[
            mail("junk", 1, false),
            mail("inbox", 2, true),
            mail("inbox", 3, false),
            mail("own", 4, true),
            mail("trash", 5, true),
            mail("sent", 6, true),
        ])
        .unwrap();
        s.learn_junk(9).unwrap();
        let got: Vec<_> = (1..=6).map(|n| kind(&s, n)).collect();
        assert_eq!(got, [Some(JUNK), Some(GOOD), None, Some(GOOD), None, None]);
    }

    #[test]
    fn a_mail_that_moves_changes_its_lesson() {
        let mut s = store();
        s.upsert_messages(&[mail("junk", 1, false), mail("inbox", 2, true)]).unwrap();
        s.learn_junk(1).unwrap();
        s.remove_message("junk.1").unwrap();
        s.remove_message("inbox.2").unwrap();
        // back in the inbox, and the other one to Junk
        s.upsert_messages(&[mail("inbox", 1, true), mail("junk", 2, true)]).unwrap();
        s.learn_junk(2).unwrap();
        assert_eq!((kind(&s, 1), kind(&s, 2)), (Some(GOOD), Some(JUNK)));
    }

    #[test]
    fn its_own_moves_are_no_lesson_till_somebody_takes_it_back() {
        let mut s = store();
        let m = mail("inbox", 1, false);
        s.junk_by_filter(&m, 1).unwrap();
        s.upsert_messages(&[mail("junk", 1, false)]).unwrap();
        s.learn_junk(2).unwrap();
        assert_eq!(kind(&s, 1), Some(OWN));
        s.remove_message("junk.1").unwrap();
        // the server refused the move: no lesson, but the filter does not try it again
        s.upsert_messages(std::slice::from_ref(&m)).unwrap();
        s.learn_junk(3).unwrap();
        assert_eq!(kind(&s, 1), Some(OWN));
        assert!(s.junk_filter().unwrap().1.contains(&key(&m)));
        s.set_read("inbox.1", true).unwrap();
        s.learn_junk(4).unwrap();
        assert_eq!(kind(&s, 1), Some(GOOD));
    }

    #[test]
    fn a_choice_by_hand_counts_after_the_mail_left_the_cache() {
        let mut s = store();
        s.upsert_messages(&[mail("inbox", 1, false), mail("junk", 2, false)]).unwrap();
        s.remove_message("inbox.1").unwrap();
        s.learn_choice(&["inbox.1".into(), "gone".into()], true, 1).unwrap();
        s.learn_choice(&["junk.2".into()], false, 1).unwrap();
        assert_eq!((kind(&s, 1), kind(&s, 2)), (Some(JUNK), Some(GOOD)));
    }

    #[test]
    fn a_lot_of_unread_mail_does_not_hide_the_read_ones() {
        let mut s = store();
        let mut list: Vec<_> = (10..1200).map(|n| mail("inbox", n, false)).collect();
        list.push(mail("inbox", 1, true));
        s.upsert_messages(&list).unwrap();
        s.learn_junk(1).unwrap();
        assert_eq!(kind(&s, 1), Some(GOOD));
        assert_eq!(s.kinds().unwrap().len(), 1);
    }

    #[test]
    fn without_a_junk_folder_nothing_is_learned() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("inbox", 1, true)]).unwrap();
        s.learn_junk(1).unwrap();
        assert!(s.kinds().unwrap().is_empty());
    }

    #[test]
    fn the_words_come_back_from_disk() {
        let w = [0, 1, u32::MAX, 77];
        assert_eq!(from_blob(&to_blob(&w)), w);
        // a broken row is no crash
        assert_eq!(from_blob(&[1, 2, 3]), Vec::<u32>::new());
    }
}
