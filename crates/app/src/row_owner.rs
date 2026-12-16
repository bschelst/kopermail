// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which account a row is of, in a list with mails of more accounts (All inboxes, search).
//! Mail ids are only unique in one account: every pop account starts counting at 1. So a
//! second row with the same id gets a id of its own in the list, and the real one is
//! taken back just before the cache or the server is asked.

use std::collections::{HashMap, HashSet};

use gpui::Context;
use outlook_core::MessageSummary;

const TWIN: &str = "twin:";
/// between the account and the real id, it is in neither of them
const SEP: char = '\u{1f}';

/// The id of a row as its own account knows it.
pub(crate) fn real_id(id: &str) -> &str {
    id.strip_prefix(TWIN)
        .and_then(|rest| rest.split_once(SEP))
        .map_or(id, |(_, real)| real)
}

/// Puts a row of `account` in the owners. A id that a row before it has already gets its
/// own one, else both rows would be the same mail for every button.
pub(crate) fn own_row(
    owners: &mut HashMap<String, String>,
    account: &str,
    mut m: MessageSummary,
) -> MessageSummary {
    if owners.contains_key(&m.id) {
        m.id = format!("{TWIN}{account}{SEP}{}", m.id);
    }
    owners.insert(m.id.clone(), account.to_owned());
    m
}

/// The account of every hit of a search: the ones in `others`, the rest is of `account`.
/// All of them, nothing stays from a search before.
pub(crate) fn hit_owners(
    hits: &[MessageSummary],
    others: Vec<(String, String)>,
    account: &str,
) -> HashMap<String, String> {
    let shown: HashSet<&str> = hits.iter().map(|m| m.id.as_str()).collect();
    let mut owners: HashMap<String, String> =
        others.into_iter().filter(|(id, _)| shown.contains(id.as_str())).collect();
    for m in hits {
        owners.entry(m.id.clone()).or_insert_with(|| account.to_owned());
    }
    owners
}

impl crate::state::Shell {
    /// The account of a row on the screen. None in a normal folder: there every mail is of
    /// the open account, also when an other one has a mail with the same id.
    pub(crate) fn listed_owner(&self, id: &str) -> Option<&String> {
        if self.search_results.is_some() {
            self.hit_owner.get(id)
        } else if self.combined_open() {
            self.mail_owner.get(id)
        } else {
            None
        }
    }

    /// The account of this row becomes the open one, for what works on the open account
    /// only (a window, a tab). Gives the id the mail has there.
    pub(crate) fn bring_row(&mut self, id: String, cx: &mut Context<Self>) -> String {
        if self.other_owner(&id).is_some() {
            self.open_message(id.clone(), cx);
        }
        real_id(&id).to_owned()
    }

    /// For the buttons of a mail window: its account opens first, the main window can be
    /// in an other one by now. False when that account is gone, then nothing may happen.
    pub(crate) fn back_to_account(&mut self, account: &str, id: &str, cx: &mut Context<Self>) -> bool {
        self.switch_account(account, cx);
        if self.active_id != account {
            self.notice = Some("The account of this mail is not in Kopermail anymore".into());
            return false;
        }
        // the results on screen can have a mail of an other account with this id
        if self.other_owner(id).is_some() {
            self.leave_search_state();
        }
        // All inboxes the same: a normal folder has only mails of the open account
        if self.other_owner(id).is_some() {
            self.selected_folder = self.inbox_id.clone();
            self.reload_from_store();
        }
        self.other_owner(id).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str) -> MessageSummary {
        MessageSummary { id: id.into(), ..Default::default() }
    }

    #[test]
    fn the_same_id_in_two_accounts_stays_two_rows() {
        let mut owners = HashMap::new();
        let a = own_row(&mut owners, "acc1", mail("m.cG9w.1.5"));
        let b = own_row(&mut owners, "acc2", mail("m.cG9w.1.5"));
        let c = own_row(&mut owners, "acc3", mail("m.cG9w.1.5"));
        assert_eq!(a.id, "m.cG9w.1.5");
        assert_ne!(a.id, b.id);
        assert_ne!(b.id, c.id);
        assert_eq!(owners[&a.id], "acc1");
        assert_eq!(owners[&b.id], "acc2");
        assert_eq!(owners[&c.id], "acc3");
        for row in [&a, &b, &c] {
            assert_eq!(real_id(&row.id), "m.cG9w.1.5");
        }
    }

    #[test]
    fn a_normal_id_is_its_own_real_id() {
        for id in ["", "AAMk=", "m.cG9w.1.5", "twin:", "twin:no-separator"] {
            assert_eq!(real_id(id), id);
        }
    }

    #[test]
    fn every_hit_has_an_owner_and_old_ones_are_gone() {
        let hits = [mail("a"), mail("c")];
        let others = vec![("c".to_owned(), "acc2".to_owned()), ("old".to_owned(), "acc2".to_owned())];
        let owners = hit_owners(&hits, others, "acc1");
        assert_eq!(owners.len(), 2);
        assert_eq!(owners["a"], "acc1");
        assert_eq!(owners["c"], "acc2");
    }
}
