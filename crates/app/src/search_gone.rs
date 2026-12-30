// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Found mails that the user moved or deleted. The hits of a server are not read again from
//! the cache, so such a row is taken out of them here, and kept for when the server says no.

use gpui::Context;
use outlook_core::MessageSummary;
use settings::SearchScope;
use store::{PendingOp, Store};

use crate::pending::Change;
use crate::row_owner::{owner, real_id, row_of};
use crate::search_run::{merge_hits, still_there};
use crate::state::Shell;

/// The rows that left the hits: the account, and the mail with its own id.
#[derive(Default)]
pub struct GoneHits(Vec<(String, MessageSummary)>);

impl GoneHits {
    fn keep(&mut self, account: &str, mail: MessageSummary) {
        if !self.0.iter().any(|(a, m)| a == account && m.id == mail.id) {
            self.0.push((account.to_owned(), mail));
        }
    }

    /// A quick step marks read and then moves: when the move is refused the row comes back,
    /// and has to be read then.
    fn follow(&mut self, account: &str, took: &[Change], cache: Option<&Store>) {
        for (_, m) in self.0.iter_mut().filter(|(a, _)| a == account) {
            follow(std::slice::from_mut(m), account, account, took, cache);
        }
    }

    /// Takes the ones out that `back` says yes to.
    fn take(&mut self, back: impl Fn(&str, &MessageSummary) -> bool) -> Vec<(String, MessageSummary)> {
        let (back, stay) = std::mem::take(&mut self.0).into_iter().partition(|(a, m)| back(a, m));
        self.0 = stay;
        back
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The hits without the mails `ids` of `account`, and those mails.
fn without(
    hits: Vec<MessageSummary>,
    account: &str,
    open: &str,
    ids: &[String],
) -> (Vec<MessageSummary>, Vec<MessageSummary>) {
    let (gone, stay): (Vec<_>, Vec<_>) = hits.into_iter().partition(|m| {
        owner(&m.id).unwrap_or(open) == account && ids.iter().any(|id| id == real_id(&m.id))
    });
    let gone = gone.into_iter().map(|m| MessageSummary { id: real_id(&m.id).to_owned(), ..m });
    (stay, gone.collect())
}

/// The server took these read marks and flags: the rows of those mails get them too. What the
/// cache says goes first, the user can have changed it again meanwhile.
fn follow(rows: &mut [MessageSummary], open: &str, account: &str, took: &[Change], cache: Option<&Store>) {
    for c in took {
        let mut of_mail = rows
            .iter_mut()
            .filter(|m| owner(&m.id).unwrap_or(open) == account && real_id(&m.id) == c.id);
        let Some(row) = of_mail.next() else { continue };
        let now = cache.and_then(|s| s.message(&c.id).ok().flatten());
        match c.op {
            PendingOp::Read(read) => row.is_read = now.map_or(read, |m| m.is_read),
            PendingOp::Flag(flag) => row.flagged = now.map_or(flag, |m| m.flagged),
            _ => {}
        }
    }
}

/// The hits of a server, and apart the ones the user moved or deleted.
pub(crate) fn split_gone(
    store: &Store,
    hits: Vec<MessageSummary>,
    since: u64,
) -> (Vec<MessageSummary>, Vec<MessageSummary>) {
    let stay = still_there(store, hits.clone(), since);
    if stay.len() == hits.len() {
        return (stay, Vec::new());
    }
    let known: std::collections::HashSet<(&str, &str)> =
        stay.iter().map(|m| (m.id.as_str(), m.folder_id.as_str())).collect();
    let gone = hits
        .iter()
        .filter(|m| !known.contains(&(m.id.as_str(), m.folder_id.as_str())))
        .cloned()
        .collect();
    (stay, gone)
}

/// In its folder in the cache, and no move or delete of it is on its way: a sync can put it
/// back in between, and then it is gone after all.
fn is_back(store: &Store, m: &MessageSummary) -> bool {
    store.message(&m.id).ok().flatten().is_some_and(|now| now.folder_id == m.folder_id)
        && !is_leaving(store, m)
}

/// Does a move or delete of this mail wait, or is it on its way?
fn is_leaving(store: &Store, m: &MessageSummary) -> bool {
    !split_gone(store, vec![m.clone()], u64::MAX).1.is_empty()
}

/// A sync found it in an other folder in between, the row of the old folder is not right then.
fn is_elsewhere(store: &Store, m: &MessageSummary) -> bool {
    store.message(&m.id).ok().flatten().is_some_and(|now| now.folder_id != m.folder_id)
}

/// The mails with a move or delete that waits, for when that is thrown away. `only`: one row.
pub(crate) fn waiting_removals(store: &Store, account: &str, only: Option<i64>) -> Vec<String> {
    let rows = store.pending(account).unwrap_or_default();
    rows.into_iter()
        .filter(|r| only.is_none_or(|id| id == r.id) && r.op().is_ok_and(|op| op.removes()))
        .map(|r| r.target)
        .collect()
}

impl Shell {
    /// These were left out of an answer of the server, see `split_gone`. They take the place
    /// of what was kept for this account: a search that fails keeps the ones of before.
    pub(crate) fn hits_left_out(&mut self, account: &str, gone: Vec<MessageSummary>) {
        // with scope Current folder only that one is shown
        let only = (self.search_scope() == SearchScope::Folder).then(|| self.scope_folder()).flatten();
        self.gone_hits.take(|a, _| a == account);
        for m in gone {
            if only.as_ref().is_none_or(|f| *f == m.folder_id) {
                self.gone_hits.keep(account, m);
            }
        }
    }

    /// The hits of a server do not come from the cache, so they stayed like they were. Only
    /// after the answer: a refused one keeps what the server has.
    pub(crate) fn hits_follow(&mut self, account: &str, took: &[Change]) {
        let store = self.store_for(account);
        let Some(rows) = &mut self.search_results else { return };
        let cache = store.as_ref().and_then(|s| s.lock().ok());
        follow(rows, &self.active_id, account, took, cache.as_deref());
        self.gone_hits.follow(account, took, cache.as_deref());
    }

    /// The user moves or deletes these: out of the found mails at once.
    pub(crate) fn hits_leave(&mut self, account: &str, ids: &[String]) {
        let Some(hits) = self.search_results.take() else {
            return;
        };
        let (stay, gone) = without(hits, account, &self.active_id, ids);
        for m in gone {
            self.gone_hits.keep(account, m);
        }
        self.show_results(Some(stay));
    }

    /// The server took these, they do not come back.
    pub(crate) fn hits_done(&mut self, account: &str, ids: &[String]) {
        self.gone_hits.take(|a, m| a == account && ids.contains(&m.id));
    }

    /// The server refused these: between the found mails again.
    pub(crate) fn hits_back(&mut self, account: &str, ids: &[String], cx: &mut Context<Self>) {
        let store = self.store_for(account);
        let back = self.gone_hits.take(|a, m| {
            // not when an other move or delete of it still waits
            let out = |s: &Store| is_leaving(s, m) || is_elsewhere(s, m);
            let out = || store.as_ref().is_some_and(|s| s.lock().is_ok_and(|s| out(&s)));
            a == account && ids.contains(&m.id) && !out()
        });
        self.show_again(back, cx);
    }

    /// The ones that are in the cache again: a change that waited was refused or thrown away.
    pub(crate) fn hits_in_cache_again(&mut self, cx: &mut Context<Self>) {
        if self.gone_hits.0.is_empty() || self.search_results.is_none() {
            return;
        }
        let mut gone = std::mem::take(&mut self.gone_hits);
        let back = gone.take(|account, m| {
            self.store_for(account).is_some_and(|s| s.lock().is_ok_and(|s| is_back(&s, m)))
        });
        self.gone_hits = gone;
        self.show_again(back, cx);
    }

    fn show_again(&mut self, back: Vec<(String, MessageSummary)>, cx: &mut Context<Self>) {
        if back.is_empty() || self.search_results.is_none() {
            return;
        }
        let rows = back.into_iter().map(|(a, m)| row_of(&a, &self.active_id, m)).collect();
        let hits = self.search_results.take().unwrap_or_default();
        self.show_results(Some(merge_hits(hits, rows)));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str) -> MessageSummary {
        MessageSummary { id: id.into(), folder_id: "inbox".into(), ..Default::default() }
    }

    fn ids(rows: &[MessageSummary]) -> Vec<&str> {
        rows.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn only_the_mail_of_that_account_leaves_the_hits() {
        // every pop account counts from 1, so "1" is there twice
        let hits = vec![mail("1"), row_of("b", "a", mail("1")), mail("2")];
        let (stay, gone) = without(hits.clone(), "b", "a", &["1".into()]);
        assert_eq!(ids(&stay), ["1", "2"]);
        assert_eq!(ids(&gone), ["1"]);
        let (stay, gone) = without(hits, "a", "a", &["1".into()]);
        assert_eq!(owner(&stay[0].id), Some("b"));
        assert_eq!((stay.len(), ids(&gone)), (2, vec!["1"]));
    }

    #[test]
    fn a_row_follows_what_the_server_took() {
        let read = |rows: &[MessageSummary]| rows.iter().map(|m| m.is_read).collect::<Vec<_>>();
        let took = |op| [Change::new("1", op)];
        let mut rows = vec![mail("1"), row_of("b", "a", mail("1")), mail("2")];
        // the mail with that id of the other account, not in the cache
        follow(&mut rows, "a", "b", &took(PendingOp::Read(true)), None);
        assert_eq!(read(&rows), [false, true, false]);
        follow(&mut rows, "a", "a", &took(PendingOp::Flag(true)), None);
        assert_eq!(rows.iter().map(|m| m.flagged).collect::<Vec<_>>(), [true, false, false]);
        // read, and unread again before the answer
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1")]).unwrap();
        follow(&mut rows, "a", "a", &took(PendingOp::Read(true)), Some(&s));
        assert_eq!(read(&rows), [false, true, false]);
        s.set_read("1", true).unwrap();
        follow(&mut rows, "a", "a", &took(PendingOp::Read(true)), Some(&s));
        assert_eq!(read(&rows), [true, true, false]);
    }

    #[test]
    fn a_hit_that_left_gets_the_read_mark_too() {
        let mut g = GoneHits::default();
        g.keep("a", mail("1"));
        g.keep("b", mail("1"));
        g.follow("a", &[Change::new("1", PendingOp::Read(true))], None);
        let read: Vec<bool> = g.take(|_, _| true).iter().map(|(_, m)| m.is_read).collect();
        assert_eq!(read, [true, false], "the same id of an other account stays unread");
        // unread again by the user before the answer came: that one goes first
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1")]).unwrap();
        g.keep("a", mail("1"));
        g.follow("a", &[Change::new("1", PendingOp::Read(true))], Some(&s));
        assert!(!g.take(|_, _| true)[0].1.is_read);
    }

    #[test]
    fn a_hit_that_left_is_kept_once_and_comes_back_once() {
        let mut g = GoneHits::default();
        g.keep("a", mail("1"));
        g.keep("a", mail("1"));
        g.keep("b", mail("1"));
        assert_eq!(g.take(|a, m| a == "a" && m.id == "1").len(), 1);
        assert!(g.take(|a, _| a == "a").is_empty());
        assert_eq!(g.take(|_, _| true).len(), 1);
    }

    #[test]
    fn a_mail_a_sync_put_back_is_not_back_while_its_delete_waits() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1")]).unwrap();
        s.remove_message("1").unwrap();
        assert!(!is_back(&s, &mail("1")));
        s.pending_add("a", "1", &PendingOp::Delete { permanent: false }).unwrap();
        s.pending_add("a", "2", &PendingOp::Read(true)).unwrap();
        s.upsert_messages(&[mail("1")]).unwrap();
        assert!(!is_back(&s, &mail("1")) && is_leaving(&s, &mail("1")));
        // only what goes away counts, not the read mark of an other mail
        assert_eq!(waiting_removals(&s, "a", None), ["1"]);
        let row = s.pending("a").unwrap()[0].id;
        assert_eq!(waiting_removals(&s, "a", Some(row)), ["1"]);
        assert!(waiting_removals(&s, "a", Some(row + 1)).is_empty());
        s.pending_clear("a").unwrap();
        s.upsert_messages(&[mail("1")]).unwrap();
        assert!(is_back(&s, &mail("1")) && !is_leaving(&s, &mail("1")));
    }

    #[test]
    fn a_mail_that_a_sync_found_in_an_other_folder_is_elsewhere() {
        let mut s = Store::open_in_memory().unwrap();
        assert!(!is_elsewhere(&s, &mail("1")), "not in the cache, only the server has it");
        s.upsert_messages(&[mail("1")]).unwrap();
        assert!(!is_elsewhere(&s, &mail("1")));
        s.upsert_messages(&[MessageSummary { folder_id: "archive".into(), ..mail("1") }]).unwrap();
        assert!(is_elsewhere(&s, &mail("1")));
    }

    #[test]
    fn a_mail_that_is_on_its_way_out_is_set_apart() {
        let mut s = Store::open_in_memory().unwrap();
        s.upsert_messages(&[mail("1"), mail("2")]).unwrap();
        let since = s.removals_so_far();
        s.remove_message("1").unwrap();
        let (stay, gone) = split_gone(&s, vec![mail("1"), mail("2")], since);
        assert_eq!((ids(&stay), ids(&gone)), (vec!["2"], vec!["1"]));
        let (stay, gone) = split_gone(&s, vec![mail("2")], since);
        assert_eq!((stay.len(), gone.len()), (1, 0));
    }
}
