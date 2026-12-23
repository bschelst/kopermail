// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Conversations in the combined inbox, like in a normal inbox: the count and arrow on
//! a row, and a opened thread with its mails under it. Every thread is of one account,
//! its other mails come from the cache of that account. Here a thread is keyed on
//! account and conversation, the same conversation id can be in two accounts.

use std::borrow::Cow;
use std::collections::HashMap;

use outlook_core::MessageSummary;

use super::Shell;
use crate::views::conv;

impl Shell {
    /// The key of the thread of a row for `thread_counts` and `expanded_convs`. In the
    /// combined inbox with the account in it, else the conversation id. Runs for every
    /// row on every frame: outside the combined inbox it only borrows
    pub(crate) fn conv_key<'a>(&self, m: &'a MessageSummary) -> Cow<'a, str> {
        if m.conversation_id.is_empty()
            || self.selected_folder.as_deref() != Some(crate::accounts::ALL_INBOXES)
        {
            return Cow::Borrowed(&m.conversation_id);
        }
        let account = crate::row_owner::owner(&m.id).unwrap_or(&self.active_id);
        Cow::Owned(conv::thread_key(account, &m.conversation_id))
    }

    /// Fold the rows of All inboxes per thread. The count also takes the mails in Sent
    /// and other folders of the own account along.
    pub(super) fn group_all_inboxes(&mut self) {
        let rows = std::mem::take(&mut self.messages);
        let folded = conv::group_per_account(rows, |id| self.account_of_mail(id));
        let mut everywhere: HashMap<String, usize> = HashMap::new();
        for (account, convs) in &folded.per_account {
            let Some(store) = self.store_for(account) else { continue };
            let Ok(s) = store.lock() else { continue };
            for (c, n) in s.conversation_counts(convs).unwrap_or_default() {
                everywhere.insert(conv::thread_key(account, &c), n);
            }
        }
        self.messages = folded.list;
        self.thread_counts = conv::merge_counts(&folded.counts, &everywhere);
        // a thread of a account that is not in the list anymore (removed, other group)
        // does not stay open, it would open again when that account comes back
        let counts = &self.thread_counts;
        self.expanded_convs.retain(|k| counts.contains_key(k));
    }

    /// Put the mails of the opened threads under their row, each from its own account.
    pub(super) fn expand_all_inboxes(&mut self) {
        let rows = std::mem::take(&mut self.messages);
        let open = self.active_id.clone();
        let (list, children) = conv::expand_by(
            rows,
            &self.expanded_convs,
            |m| self.conv_key(m).into_owned(),
            |head| self.thread_of(&self.account_of_mail(&head.id), &head.conversation_id, &open),
        );
        self.messages = list;
        self.conv_children = children;
    }

    /// The mails of a thread in the cache of `account`, as rows of the list.
    fn thread_of(&self, account: &str, conv: &str, open: &str) -> Vec<MessageSummary> {
        let Some(store) = self.store_for(account) else { return Vec::new() };
        let Ok(s) = store.lock() else { return Vec::new() };
        s.conversation_newest(conv)
            .unwrap_or_default()
            .into_iter()
            .map(|m| crate::row_owner::row_of(account, open, m))
            .collect()
    }
}
