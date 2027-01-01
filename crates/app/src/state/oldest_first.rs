// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Oldest on top": the real first mails of a folder come from the server. Before this
//! the list only turned around what was in the cache, so it started at a mail of last
//! week.

use lang::tr;
use super::*;
use std::sync::Weak;

impl Shell {
    pub(crate) fn oldest_on_top(&self) -> bool {
        self.list_sort == crate::list_view::SortBy::Date && !self.list_desc
    }

    /// The folder in the list is whole, from its first mail to the newest one.
    pub(crate) fn folder_is_whole(&self) -> bool {
        self.selected_folder.as_ref().is_some_and(|f| self.whole_folders.contains(&self.whole_key(f)))
    }

    /// The oldest mail of the list on screen is on its way.
    pub(crate) fn oldest_on_its_way(&self) -> bool {
        if self.combined_open() { self.fetching_oldest_all } else { self.fetching_oldest }
    }

    /// All inboxes is of no account.
    fn whole_key(&self, folder: &str) -> (String, String) {
        let combined = folder == crate::accounts::ALL_INBOXES;
        let account = if combined { String::new() } else { self.active_id.clone() };
        (account, folder.to_owned())
    }

    /// Sorted on oldest and the first mails are not here yet: ask them. Called when the
    /// sort changes and when a folder opens or synced.
    pub(crate) fn want_oldest(&mut self, cx: &mut Context<Self>) {
        if !self.oldest_on_top() || self.folder_is_whole() || self.search_results.is_some() {
            return;
        }
        let have = self.oldest_targets().iter().all(|(id, _, store, folder)| {
            self.whole_folders.contains(&(id.clone(), folder.clone()))
                || store.lock().is_ok_and(|s| s.old_end(folder).ok().flatten().is_some())
        });
        if !have {
            self.fetch_oldest(cx);
        }
    }

    /// What to ask: the open folder, or the inbox of each account in All inboxes.
    fn oldest_targets(&self) -> Vec<crate::all_inboxes_older::Target> {
        if self.in_archive() || self.in_pst() || self.in_local_box() || self.in_search_folder() {
            return Vec::new();
        }
        match (&self.selected_folder, &self.handle) {
            (Some(f), _) if f == crate::accounts::ALL_INBOXES => self.older_targets(),
            (Some(f), Some(h)) => {
                vec![(self.active_id.clone(), h.clone(), self.store.clone(), f.clone())]
            }
            _ => Vec::new(),
        }
    }

    /// The first page of the oldest mails, or the page after the ones we have.
    pub(crate) fn fetch_oldest(&mut self, cx: &mut Context<Self>) {
        let targets = self.oldest_targets();
        let Some(asked) = self.selected_folder.as_ref().map(|f| self.whole_key(f)) else {
            return;
        };
        if targets.is_empty() || self.oldest_on_its_way() {
            return;
        }
        let all = self.combined_open();
        if all {
            self.fetching_oldest_all = true;
        } else {
            self.fetching_oldest = true;
        }
        let account = self.account_gen;
        // weak: the removal of an account waits till nobody has its store anymore
        let stores: Vec<_> =
            targets.iter().map(|(id, _, store, _)| (id.clone(), Arc::downgrade(store))).collect();
        let life = self.first_life;
        let known = self.whole_folders.clone();
        let task = self.rt.spawn(async move {
            let mut whole = Vec::new();
            let mut failed = None;
            // one account after the other, not all at once
            for (id, h, store, folder) in targets {
                let key = (id, folder);
                if known.contains(&key) {
                    whole.push(key);
                    continue;
                }
                match mail::fetch_oldest(&h, &store, &key.1).await {
                    Ok(true) => whole.push(key),
                    Ok(false) => failed = failed.or(Some(None)),
                    Err(e) => {
                        tracing::warn!("oldest mail of {} not loaded: {e:#}", key.0);
                        failed = Some(Some(format!("{e:#}")));
                    }
                }
            }
            (whole, failed)
        });
        cx.spawn(async move |this, cx| {
            let out = task.await;
            let _ = this.update(cx, |shell, cx| {
                // an other account can be open by now, see forget_open_parts: what came in is
                // still true for its own account, the rest is about a list that is gone
                let open = all || shell.account_gen == account;
                if all {
                    shell.fetching_oldest_all = false;
                } else if open {
                    shell.fetching_oldest = false;
                }
                match out {
                    Ok((whole, rest)) => {
                        // the first account keeps its id and store after a removal, its life not
                        let gone = replaced(&stores, |id| {
                            let same = id != crate::accounts::PRIMARY || shell.first_life == life;
                            shell.store_for(id).filter(|_| same)
                        });
                        shell.whole_folders.extend(whole.into_iter().filter(|(id, _)| !gone.contains(id)));
                        match rest {
                            // every one is whole, so the list of all of them too
                            None if gone.is_empty() => {
                                shell.whole_folders.insert(asked);
                            }
                            Some(Some(e)) if open => {
                                shell.notice = Some(tr!("Oldest mail not loaded: {e}", e = e));
                            }
                            _ => {}
                        }
                        shell.reload_from_store();
                    }
                    Err(e) if open => shell.notice = Some(tr!("Oldest mail not loaded: {e}", e = e)),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// The accounts that are removed since the load began, also when a new one has the same id:
/// that one has an other store. A switch of account takes the store along.
fn replaced<T>(began: &[(String, Weak<T>)], now: impl Fn(&str) -> Option<Arc<T>>) -> Vec<String> {
    began
        .iter()
        .filter(|(id, store)| !now(id).is_some_and(|n| Weak::ptr_eq(&Arc::downgrade(&n), store)))
        .map(|(id, _)| id.clone())
        .collect()
}

/// The rows of a folder for the list, from the side the sort starts at.
pub(crate) fn rows_of(
    store: &store::Store,
    folder: &str,
    focus: store::Focus,
    limit: u32,
    oldest: bool,
) -> Vec<MessageSummary> {
    let rows = if oldest {
        store.messages_oldest(folder, focus, limit)
    } else {
        store.messages_in(folder, focus, limit)
    };
    rows.unwrap_or_default()
}

/// All inboxes with the oldest on top: one account has its mail till 2020 here and an
/// other one till 2024. After the first of those ends the list would skip mails, so it
/// stops there. `rows` is newest first, the oldest `limit` stay.
pub(crate) fn cut_oldest(
    mut rows: Vec<MessageSummary>,
    ends: &[Option<i64>],
    limit: usize,
) -> Vec<MessageSummary> {
    if let Some(end) = ends.iter().flatten().min() {
        rows.retain(|m| m.received <= *end);
    }
    let extra = rows.len().saturating_sub(limit);
    rows.split_off(extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_answer_counts_only_for_the_account_it_was_asked_for() {
        let (one, two, new) = (Arc::new(1), Arc::new(2), Arc::new(1));
        let began = [("one".to_owned(), Arc::downgrade(&one)), ("two".to_owned(), Arc::downgrade(&two))];
        // remove_first waits for this
        assert_eq!(Arc::strong_count(&one), 1);
        let look = |now: Vec<(&'static str, Arc<i32>)>| {
            replaced(&began, |id| now.iter().find(|(i, _)| *i == id).map(|(_, s)| s.clone()))
        };
        // the order says which one is open, a switch changes nothing
        assert!(look(vec![("two", two.clone()), ("one", one.clone())]).is_empty());
        assert_eq!(look(vec![("one", one)]), ["two"]);
        // removed, and a new account got the same id
        assert_eq!(look(vec![("one", new), ("two", two)]), ["one"]);
    }

    #[test]
    fn the_combined_list_stops_at_the_first_hole() {
        let m = |t: i64| MessageSummary { received: t, ..Default::default() };
        let times = |l: Vec<MessageSummary>| l.iter().map(|m| m.received).collect::<Vec<_>>();
        let rows = vec![m(9), m(6), m(4), m(2), m(1)];
        assert_eq!(times(cut_oldest(rows.clone(), &[Some(4), Some(6), None], 10)), [4, 2, 1]);
        assert_eq!(times(cut_oldest(rows.clone(), &[None], 2)), [2, 1]);
        assert_eq!(times(cut_oldest(rows, &[], 10)).len(), 5);
    }
}
