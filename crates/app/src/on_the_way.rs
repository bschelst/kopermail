// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Moves and deletes are written in the cache before they go to the server. The mail has
//! left the list then, and when the app stopped before the answer it came back later
//! without a word. Now they go again at the next start.

use std::collections::HashSet;
use std::sync::Mutex;

use store::Store;

use crate::pending::Change;
use crate::state::Shell;

/// Before the batch goes. When it can not be written it goes anyway, like it always did.
fn write_down(store: &Mutex<Store>, account: &str, changes: &[Change]) -> Vec<i64> {
    // a read or flag is not written, no need to wait for the cache
    if !changes.iter().any(|c| c.op.removes()) {
        return Vec::new();
    }
    let Ok(mut s) = store.lock() else {
        tracing::warn!("changes on their way not written, the cache is broken");
        return Vec::new();
    };
    s.sending_add(account, changes.iter().map(|c| (c.id.as_str(), &c.op)))
        .unwrap_or_else(|e| {
            tracing::warn!("changes on their way not written: {e}");
            Vec::new()
        })
}

fn take_off(store: &Mutex<Store>, rows: &[i64]) {
    if rows.is_empty() {
        return;
    }
    match store.lock().map(|mut s| s.sending_done(rows)) {
        Ok(Ok(())) => {}
        // they go once more at the next start, the server says then that it is done
        Ok(Err(e)) => tracing::warn!("answered changes stay written: {e}"),
        Err(_) => tracing::warn!("answered changes stay written, the cache is broken"),
    }
}

/// Once for each account in a run of the app: later on there can be changes that are
/// really on their way, and those would go twice. True when there were any, then mails can
/// be gone from the cache.
fn recover_once(done: &mut HashSet<String>, store: Option<&Mutex<Store>>, account: &str) -> bool {
    if !done.insert(account.to_owned()) {
        return false;
    }
    let Some(store) = store else { return false };
    match store.lock().map(|mut s| s.sending_recover(account)) {
        Ok(Ok(0)) => {}
        Ok(Ok(n)) => {
            tracing::info!("{n} move(s) or delete(s) were cut off last time, they go again");
            return true;
        }
        Ok(Err(e)) => tracing::warn!("changes that were cut off stay written: {e}"),
        Err(_) => tracing::warn!("changes that were cut off not read, the cache is broken"),
    }
    false
}

impl Shell {
    pub(crate) fn changes_leave(&self, account: &str, changes: &[Change]) -> Vec<i64> {
        self.store_for(account).map(|s| write_down(&s, account, changes)).unwrap_or_default()
    }

    pub(crate) fn changes_answered(&self, account: &str, rows: &[i64]) {
        if let Some(s) = self.store_for(account) {
            take_off(&s, rows);
        }
    }

    pub(crate) fn recover_cut_off(&mut self, account: &str) -> bool {
        let store = self.store_for(account);
        recover_once(&mut self.pending_recovered, store.as_deref(), account)
    }
}

#[cfg(test)]
mod tests {
    use store::{PendingOp, Place};

    use super::*;

    const ACC: &str = "primary";

    fn cache() -> Mutex<Store> {
        Mutex::new(Store::open_in_memory().unwrap())
    }

    fn recovered(s: &Mutex<Store>) -> usize {
        s.lock().unwrap().sending_recover(ACC).unwrap()
    }

    #[test]
    fn a_answered_batch_does_not_go_again() {
        let s = cache();
        let batch = [
            Change::new("a", PendingOp::Delete { permanent: true }),
            Change::new("b", PendingOp::Move(Place::Archive)),
        ];
        let rows = write_down(&s, ACC, &batch);
        assert_eq!(rows.len(), 2);
        take_off(&s, &rows);
        assert_eq!(recovered(&s), 0);
    }

    #[test]
    fn a_batch_without_answer_goes_again() {
        let s = cache();
        write_down(&s, ACC, &[Change::new("a", PendingOp::Delete { permanent: false })]);
        assert_eq!(recovered(&s), 1);
    }

    #[test]
    fn what_is_on_its_way_in_this_run_is_left_alone() {
        let s = cache();
        let mut done = HashSet::new();
        write_down(&s, ACC, &[Change::new("a", PendingOp::Move(Place::Junk))]);
        assert!(recover_once(&mut done, Some(&s), ACC), "the list has to be read again");
        assert_eq!(s.lock().unwrap().pending_count(ACC).unwrap(), 1);
        write_down(&s, ACC, &[Change::new("b", PendingOp::Move(Place::Junk))]);
        assert!(!recover_once(&mut done, Some(&s), ACC));
        assert_eq!(s.lock().unwrap().pending_count(ACC).unwrap(), 1);
        assert_eq!(recovered(&s), 1, "b is still written");
        // nothing was cut off
        assert!(!recover_once(&mut HashSet::new(), Some(&cache()), ACC));
    }

    #[test]
    fn a_read_or_flag_is_not_written() {
        let s = cache();
        let batch = [Change::new("a", PendingOp::Read(true)), Change::new("b", PendingOp::Flag(true))];
        assert!(write_down(&s, ACC, &batch).is_empty());
        assert_eq!(recovered(&s), 0);
    }

    /// the change goes then without it, no panic
    #[test]
    fn a_bad_id_or_a_broken_cache_does_not_stop_the_batch() {
        let s = cache();
        assert!(write_down(&s, ACC, &[Change::new("", PendingOp::Move(Place::Junk))]).is_empty());
        std::thread::scope(|t| {
            let _ = t.spawn(|| {
                let _l = s.lock().unwrap();
                panic!("break it");
            }).join();
        });
        assert!(write_down(&s, ACC, &[Change::new("a", PendingOp::Move(Place::Junk))]).is_empty());
        take_off(&s, &[1]);
    }
}
