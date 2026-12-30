// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Oldest on top": the first mails of a folder are in the cache while the mails
//! between those and the newest ones are not. The time of the last one of that old part
//! is kept per folder, so the normal list does not jump over the hole and "Load older
//! mail" goes on from the right place. When both parts meet the mark goes.

use super::*;

fn key(folder_id: &str) -> String {
    format!("old_end:{folder_id}")
}

impl Store {
    /// The received time up to where the old part goes, None when there is no hole.
    pub fn old_end(&self, folder_id: &str) -> Result<Option<i64>> {
        let Some((v, _)) = self.get_kv(&key(folder_id))? else {
            return Ok(None);
        };
        let Some(end) = std::str::from_utf8(&v).ok().and_then(|t| t.parse::<i64>().ok()) else {
            return Ok(None);
        };
        // a clean up of old mail can take the whole part away, then it is no part
        Ok((self.old_count(folder_id, end)? > 0).then_some(end))
    }

    fn old_count(&self, folder_id: &str, end: i64) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE folder_id = ?1 AND received <= ?2",
            params![folder_id, end],
            |r| r.get(0),
        )?)
    }

    /// How many mails of the old part are here.
    pub fn old_have(&self, folder_id: &str) -> Result<u32> {
        match self.old_end(folder_id)? {
            Some(end) => self.old_count(folder_id, end),
            None => Ok(0),
        }
    }

    /// A page of the oldest mails came. `total` is the count of the server: with as many
    /// here, and the dates that meet, there is no hole any more and that gives true. Only looking if the dates
    /// meet was not enough, one old search hit in the cache closed the hole then.
    /// `whole`: the page went up to the newest mail. `since` is what `removals_so_far` gave
    /// before the count and the page were asked.
    pub fn add_oldest(
        &mut self,
        folder_id: &str,
        msgs: &[MessageSummary],
        total: u64,
        whole: bool,
        since: u64,
    ) -> Result<bool> {
        // before the new ones go in, else they count as the normal part
        let normal = self.oldest(folder_id)?;
        let end = msgs.iter().map(|m| m.received).max();
        let end = end.max(self.old_end(folder_id)?);
        // deleted here while the page was on its way: not in the list, and one less to have
        let total = total.saturating_sub(self.left_out(msgs, since) as u64);
        self.upsert_page(msgs, since)?;
        // both: rows that are deleted on the server already make the count too high
        let met = end.is_some_and(|e| normal > 0 && normal <= e)
            && u64::from(self.old_count(folder_id, i64::MAX)?) >= total;
        if whole || met {
            self.drop_old_end(folder_id)?;
            return Ok(true);
        }
        if let Some(end) = end {
            self.put_kv(&key(folder_id), end.to_string().as_bytes(), end)?;
        }
        Ok(false)
    }

    /// All mail from `down_to` till now is in the cache: the hole is gone when that
    /// touches the old part.
    pub fn filled_down_to(&mut self, folder_id: &str, down_to: i64) -> Result<()> {
        if self.old_end(folder_id)?.is_some_and(|end| down_to <= end) {
            self.drop_old_end(folder_id)?;
        }
        Ok(())
    }

    fn drop_old_end(&mut self, folder_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM kv WHERE key = ?1", params![key(folder_id)])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: "f".into(),
            received,
            ..Default::default()
        }
    }

    fn ids(l: Vec<MessageSummary>) -> Vec<String> {
        l.into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn the_hole_stays_out_of_the_normal_list() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n2", 1000), mail("n1", 900)]).unwrap();
        assert!(!s.add_oldest("f", &[mail("a", 1), mail("b", 2)], 1000, false, 0).unwrap());
        assert_eq!(ids(s.messages("f", 10).unwrap()), ["n2", "n1"]);
        // load older goes on from the newest part
        assert_eq!(s.oldest("f").unwrap(), 900);
        // the oldest ones, given newest first like the other lists
        assert_eq!(ids(s.messages_oldest("f", Focus::All, 10).unwrap()), ["b", "a"]);
        assert_eq!(ids(s.messages_oldest("f", Focus::All, 1).unwrap()), ["a"]);
        assert_eq!(s.old_have("f").unwrap(), 2);
        // not there yet
        s.filled_down_to("f", 500).unwrap();
        assert_eq!(s.old_end("f").unwrap(), Some(2));
        s.filled_down_to("f", 2).unwrap();
        assert_eq!(s.old_end("f").unwrap(), None);
        assert_eq!(ids(s.messages("f", 10).unwrap()), ["n2", "n1", "b", "a"]);
        assert_eq!(s.oldest("f").unwrap(), 1);
    }

    #[test]
    fn a_page_that_meets_the_newest_closes_the_hole() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n", 900)]).unwrap();
        assert!(!s.add_oldest("f", &[mail("a", 1)], 3, false, 0).unwrap());
        assert!(s.add_oldest("f", &[mail("b", 2), mail("n", 900)], 3, false, 0).unwrap());
        assert_eq!(s.old_end("f").unwrap(), None);
        // all of the folder at once
        let mut s = Store::open_in_memory().unwrap();
        assert!(s.add_oldest("f", &[mail("a", 1)], 1, true, 0).unwrap());
        assert_eq!(s.messages("f", 10).unwrap().len(), 1);
    }

    #[test]
    fn a_mail_deleted_while_the_oldest_load_stays_away() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n", 900), mail("b", 2)]).unwrap();
        let since = s.removals_so_far();
        s.remove_message("b").unwrap();
        // three on the server when it was asked, the two that are left are both here
        let page = [mail("a", 1), mail("b", 2), mail("n", 900)];
        assert!(s.add_oldest("f", &page, 3, false, since).unwrap());
        assert_eq!(ids(s.messages("f", 10).unwrap()), ["n", "a"]);
    }

    #[test]
    fn one_old_search_hit_does_not_close_the_hole() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n", 900), mail("hit", 2)]).unwrap();
        let page = [mail("a", 1), mail("hit", 2), mail("b", 3)];
        assert!(!s.add_oldest("f", &page, 1000, false, 0).unwrap());
        assert_eq!(s.old_end("f").unwrap(), Some(3));
        assert_eq!(ids(s.messages_oldest("f", Focus::All, 10).unwrap()), ["b", "hit", "a"]);
        assert_eq!(s.oldest("f").unwrap(), 900);
    }

    #[test]
    fn mails_deleted_on_the_server_do_not_close_the_hole() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n3", 903), mail("n2", 902), mail("n1", 901)]).unwrap();
        // the server has 4, two of ours are gone there
        assert!(!s.add_oldest("f", &[mail("a", 1)], 4, false, 0).unwrap());
        assert_eq!(s.old_end("f").unwrap(), Some(1));
    }

    #[test]
    fn an_old_part_that_was_cleaned_up_is_no_hole() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("n", 900)]).unwrap();
        s.add_oldest("f", &[mail("a", 1)], 1000, false, 0).unwrap();
        s.conn
            .execute("DELETE FROM messages WHERE id = 'a'", [])
            .unwrap();
        assert_eq!(s.old_end("f").unwrap(), None);
        assert_eq!(s.old_have("f").unwrap(), 0);
    }
}
