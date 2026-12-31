// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Who mailed for the first time: the senders in a folder that this cache does not know.

use std::collections::HashSet;

use super::*;

/// A sender nobody here had mail from or wrote to before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSender {
    /// lower case
    pub address: String,
    pub name: String,
    /// their mails in the folder
    pub mails: u32,
}

impl Store {
    /// The senders in `folder` whose first mail came at `since` or later, newest first,
    /// without the ones `known` knows. Not new either: who has a older mail in the cache
    /// (Junk does not count), who you wrote to, and who answered in a conversation you
    /// wrote in.
    pub fn new_senders(
        &self,
        folder: &str,
        since: i64,
        known: impl Fn(&str) -> bool,
    ) -> Result<Vec<NewSender>> {
        // first the senders, then one look per sender: per mail it was slow for a list
        let mut st = self.conn.prepare(&format!(
            "WITH recent AS MATERIALIZED (
               SELECT lower(m.from_address) AS address, m.sender AS name, count(*) AS mails,
                      max(m.received) AS last
               FROM messages m LEFT JOIN local_state l ON l.id = m.id
               WHERE m.folder_id = ?1 AND m.received >= ?2 AND m.from_address <> ''
                 AND m.is_draft = 0 AND {VISIBLE}
               GROUP BY lower(m.from_address))
             SELECT address, name, mails FROM recent r
             WHERE NOT EXISTS (
                 SELECT 1 FROM messages o
                 WHERE o.from_address = r.address COLLATE NOCASE AND o.received < ?2
                   AND o.folder_id NOT IN (SELECT id FROM folders WHERE rank = 4))
               AND NOT EXISTS (
                 SELECT 1 FROM (
                     SELECT DISTINCT conversation_id AS conv FROM messages
                     WHERE from_address = r.address COLLATE NOCASE AND conversation_id <> '') o
                 JOIN messages s ON s.conversation_id = o.conv
                 WHERE s.folder_id IN (SELECT id FROM folders WHERE rank = 2))
             ORDER BY last DESC"
        ))?;
        let rows = st.query_map(params![folder, since], |r| {
            Ok(NewSender { address: r.get(0)?, name: r.get(1)?, mails: r.get(2)? })
        })?;
        let mut found = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        found.retain(|n| !known(&n.address));
        if found.is_empty() {
            return Ok(found);
        }
        // Sent is only read when there is somebody to look for
        let wrote_to = self.all_sent_to()?;
        found.retain(|n| !wrote_to.contains(&n.address));
        Ok(found)
    }

    /// The addresses in To of all the Sent Items in the cache, lower case.
    fn all_sent_to(&self) -> Result<HashSet<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT recipients FROM messages
             WHERE folder_id IN (SELECT id FROM folders WHERE rank = 2) AND recipients <> ''",
        )?;
        let mut out = HashSet::new();
        for line in st.query_map([], |r| r.get::<_, String>(0))? {
            out.extend(line?.split("; ").map(people::suggestion_key));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str, folder: &str, from: &str, received: i64) -> MessageSummary {
        MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            from: from.into(),
            from_address: format!("{from}@x.example"),
            received,
            ..Default::default()
        }
    }

    fn store(mails: &[MessageSummary]) -> Store {
        let mut s = Store::open_in_memory().unwrap();
        let folder = |id: &str| Folder { id: id.into(), name: id.into(), ..Default::default() };
        s.upsert_folders(&[folder("in"), folder("sent"), folder("junk"), folder("old")]).unwrap();
        s.set_folder_ranks(&[("in".into(), 0), ("sent".into(), 2), ("junk".into(), 4)]).unwrap();
        s.upsert_messages(mails).unwrap();
        s
    }

    fn names(s: &Store) -> Vec<String> {
        s.new_senders("in", 100, |_| false).unwrap().into_iter().map(|n| n.address).collect()
    }

    #[test]
    fn only_who_never_mailed_before_is_new() {
        let mut upper = mail("4", "in", "Ann", 130);
        upper.from_address = "ANN@X.example".into();
        let s = store(&[
            mail("1", "in", "Bob", 120),
            mail("2", "old", "Bob", 50),
            mail("3", "in", "Ann", 110),
            upper,
            mail("5", "in", "Early", 99),
        ]);
        let got = s.new_senders("in", 100, |_| false).unwrap();
        assert_eq!(got, [NewSender { address: "ann@x.example".into(), name: "Ann".into(), mails: 2 }]);
    }

    #[test]
    fn a_old_mail_in_junk_does_not_make_a_sender_known() {
        let s = store(&[mail("1", "in", "Spam", 120), mail("2", "junk", "Spam", 50)]);
        assert_eq!(names(&s), ["spam@x.example"]);
    }

    #[test]
    fn who_you_wrote_to_is_known() {
        let mut sent = mail("2", "sent", "me", 130);
        sent.to = "Zoe <zoe@y.example>; BOB@x.example".into();
        let s = store(&[mail("1", "in", "bob", 120), sent]);
        assert!(names(&s).is_empty());
    }

    #[test]
    fn who_answers_in_your_conversation_is_known() {
        let in_conv = |m: MessageSummary| MessageSummary { conversation_id: "c".into(), ..m };
        let s = store(&[
            in_conv(mail("1", "in", "colleague", 120)),
            mail("2", "in", "colleague", 125),
            in_conv(mail("3", "sent", "me", 110)),
            mail("4", "in", "cold", 120),
        ]);
        assert_eq!(names(&s), ["cold@x.example"]);
    }

    #[test]
    fn a_answer_that_moved_to_a_other_folder_still_counts() {
        let in_conv = |m: MessageSummary| MessageSummary { conversation_id: "c".into(), ..m };
        let s = store(&[
            in_conv(mail("1", "old", "colleague", 120)),
            mail("2", "in", "colleague", 125),
            in_conv(mail("3", "sent", "me", 110)),
        ]);
        assert!(names(&s).is_empty());
    }

    #[test]
    fn snoozed_mail_and_known_senders_do_not_wait() {
        let mut s = store(&[mail("1", "in", "later", 120), mail("2", "in", "ann", 120)]);
        s.snooze("1", Some(i64::from(u32::MAX))).unwrap();
        assert_eq!(names(&s), ["ann@x.example"]);
        assert!(s.new_senders("in", 100, |a| a == "ann@x.example").unwrap().is_empty());
    }

    #[test]
    fn the_line_of_other_leaves_out_who_waits() {
        let other = |id: &str, from: &str| MessageSummary { focused: false, ..mail(id, "in", from, 120) };
        let nobody = MessageSummary { from_address: String::new(), ..other("3", "shop") };
        let s = store(&[other("1", "ann"), other("2", "shop"), nobody]);
        assert_eq!(s.other_unread_without("in", &["ann@x.example"]).unwrap(), (2, vec!["shop".into()]));
        assert_eq!(s.other_unread("in").unwrap().0, 3);
    }
}
