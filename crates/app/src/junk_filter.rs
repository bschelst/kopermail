// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The learning junk filter for imap and pop (Settings > Mail, off by default). It runs
//! with the rules on new mail of the Inbox, after them. What it learned is in the cache
//! of the account (store junk_learned), the counting itself in outlook_core::junk.

use std::collections::HashSet;
use std::sync::Mutex;

use outlook_core::MessageSummary;
use outlook_core::clock::unix_now as now;
use outlook_core::junk::{Filter, key, words};
use store::{PendingOp, Place, Store};

use crate::pending::Change;
use crate::state::Shell;

/// All the filter needs for one pass.
pub(crate) struct JunkPass {
    /// the Junk folder of the account
    pub(crate) folder: String,
    /// senders that never go to Junk: people I know, let in, or with a choice of their own
    pub(crate) known: HashSet<String>,
    /// conversations I wrote in
    pub(crate) threads: HashSet<String>,
    filter: Filter,
    /// mails that were seen before, like one that was taken out of Junk
    seen: HashSet<i64>,
}

impl JunkPass {
    pub(crate) fn new(folder: String, known: HashSet<String>, threads: HashSet<String>) -> Self {
        Self { folder, known, threads, filter: Filter::default(), seen: HashSet::new() }
    }

    /// Learn what is new and read everything back. Off the UI thread. When it does not
    /// work the filter is empty and moves nothing.
    pub(crate) fn taught(mut self, store: &Mutex<Store>) -> Self {
        // two times the lock, the list on screen can read in between
        let learned = store.lock().ok().map(|mut s| s.learn_junk(now()));
        if let Some(Err(e)) = learned {
            tracing::warn!("junk filter: nothing new learned: {e}");
        }
        match store.lock().ok().map(|s| s.junk_filter()) {
            Some(Ok((filter, seen))) => {
                self.filter = filter;
                self.seen = seen;
            }
            Some(Err(e)) => tracing::warn!("junk filter: it stays out of this pass: {e}"),
            None => {}
        }
        self
    }

    pub(crate) fn is_junk(&self, m: &MessageSummary) -> bool {
        // a faked From is nobody I know
        let faked = m.sender_auth == outlook_core::sender_auth::FAILED;
        let person = !faked
            && (self.known.contains(&m.from_address.trim().to_lowercase())
                || (!m.conversation_id.is_empty() && self.threads.contains(&m.conversation_id)));
        !person
            && m.folder_id != self.folder
            && !self.seen.contains(&key(m))
            && self.filter.is_junk(&words(m))
    }
}

pub(crate) fn junk_notice(n: usize) -> String {
    match n {
        1 => "Junk filter: 1 mail moved to Junk".to_owned(),
        n => format!("Junk filter: {n} mails moved to Junk"),
    }
}

/// What the user said with these moves: (reported as junk, taken out of Junk). A mail that
/// is dragged has the id of the folder and not Place::Inbox.
fn choices(changes: &[Change], inbox: Option<&str>, spam: Option<&str>) -> (Vec<String>, Vec<String>) {
    let to = |place: &Place, id: Option<&str>| {
        changes
            .iter()
            .filter(|c| match &c.op {
                PendingOp::Move(Place::Folder(f)) => Some(f.as_str()) == id,
                PendingOp::Move(p) => p == place,
                _ => false,
            })
            .map(|c| c.id.clone())
            .collect()
    };
    (to(&Place::Junk, spam), to(&Place::Inbox, inbox))
}

impl Shell {
    pub(crate) fn junk_filter_on(&self, account: &str) -> bool {
        self.settings.mail.junk_filter && self.is_local_account(account)
    }

    /// None when it is off or the account has no Junk folder.
    pub(crate) fn junk_pass(&self, account: &str, store: &Mutex<Store>) -> Option<JunkPass> {
        if !self.junk_filter_on(account) {
            return None;
        }
        let folder = store.lock().ok()?.folder_by_rank(4).ok().flatten()?;
        let (mut known, threads) = self.known_people(account, store);
        let mail = &self.settings.mail;
        let lists = [&mail.let_in, &mail.trusted_senders, &mail.verified_senders];
        known.extend(lists.into_iter().flatten().map(|a| a.trim().to_lowercase()));
        if let Some(chosen) = self.settings.local_mail.focus_senders.get(account) {
            known.extend(chosen.keys().cloned());
        }
        Some(JunkPass::new(folder, known, threads))
    }

    /// Report junk and "It's not junk" count at once, not only when the folders are read
    /// again. The mails left the cache already here.
    pub(crate) fn learn_from_moves(&self, account: &str, changes: &[Change]) {
        if !self.junk_filter_on(account) {
            return;
        }
        if !changes.iter().any(|c| matches!(c.op, PendingOp::Move(_))) {
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        let Ok(mut s) = store.lock() else {
            return;
        };
        let id = |rank| s.folder_by_rank(rank).ok().flatten();
        let (junk, good) = choices(changes, id(0).as_deref(), id(4).as_deref());
        for (ids, is_junk) in [(junk, true), (good, false)] {
            if let Err(e) = s.learn_choice(&ids, is_junk, now()) {
                tracing::warn!("junk filter: a choice is not kept: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_junk_and_inbox_moves_are_a_choice() {
        let list = [
            Change::new("a", PendingOp::Move(Place::Junk)),
            Change::new("b", PendingOp::Move(Place::Inbox)),
            Change::new("c", PendingOp::Move(Place::Archive)),
            Change::new("d", PendingOp::Delete { permanent: false }),
            Change::new("e", PendingOp::Move(Place::Folder("in".into()))),
            Change::new("f", PendingOp::Move(Place::Folder("spam".into()))),
            Change::new("g", PendingOp::Move(Place::Folder("other".into()))),
        ];
        let own = |ids: [&str; 2]| ids.map(str::to_owned).to_vec();
        assert_eq!(choices(&list, Some("in"), Some("spam")), (own(["a", "f"]), own(["b", "e"])));
        // folders not known yet
        assert_eq!(choices(&list, None, None), (vec!["a".to_owned()], vec!["b".to_owned()]));
    }
}
