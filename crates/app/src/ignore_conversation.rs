// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Ignore a conversation, like Outlook: its mails go to Deleted Items, and new mail of
//! it that comes in after goes there too. Kept in the settings per account, so it works
//! for Microsoft 365 the same as for imap, pop3 and Gmail. "Stop ignoring" on a mail
//! of it takes it off the list (the mails stay where they are).

use lang::{tr, trn};
use gpui::Context;
use outlook_core::MessageSummary;
use store::{PendingOp, Place};

use crate::row_owner::Target;
use crate::pending::Change;
use crate::state::Shell;

/// the ranks of the well known folders that keep their mail: drafts, sent, deleted,
/// junk and archive. What is filed away stays where it is
const KEEP_RANKS: [u32; 5] = [1, 2, 3, 4, 5];

/// The mails of a conversation that go to Deleted Items: not the ones that are there
/// already, and not your own drafts and sent mail.
/// The mails are (id, folder) pairs, the ids that go are given back.
fn to_delete(mails: &[MessageSummary], keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    pick(mails.iter().map(|m| (m.id.as_str(), m.folder_id.as_str())), keep)
}

fn pick<'a>(mails: impl Iterator<Item = (&'a str, &'a str)>, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    mails.filter(|(_, f)| !keep(f)).map(|(id, _)| id.to_owned()).collect()
}

/// Is the open mail one of these? With its account: imap and pop count their mails, the same
/// id can be an other mail there.
fn went(open: &Target, account: &str, changes: &[Change]) -> bool {
    open.account == account && changes.iter().any(|c| c.id == open.id)
}

impl Shell {
    /// The conversation of the open mail is ignored.
    pub(crate) fn selected_is_ignored(&self) -> bool {
        self.selected().is_some_and(|m| {
            !m.conversation_id.is_empty()
                && self
                    .settings
                    .local_mail
                    .ignored_of(&self.active_id)
                    .contains(&m.conversation_id)
        })
    }

    /// "Ignore conversation" on the open mail, or "Stop ignoring" when it is already.
    pub(crate) fn toggle_ignore_conversation(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            self.notice = Some(tr!("Open a mail of the conversation first").into());
            return;
        };
        let conv = m.conversation_id.clone();
        if conv.is_empty() {
            self.notice = Some(tr!("This mail is not part of a conversation").into());
            return;
        }
        let account = self.active_id.clone();
        if self.selected_is_ignored() {
            self.update_settings(
                move |st| {
                    if let Some(list) = st.local_mail.ignored.get_mut(&account) {
                        list.retain(|c| *c != conv);
                    }
                },
                cx,
            );
            self.notice = Some(tr!("No longer ignored, new mail of it stays in the Inbox").into());
            return;
        }
        let subject = crate::list_view::subject_without_prefixes(&m.subject).to_owned();
        self.ask(
            tr!("Ignore this conversation?"),
            tr!(
                "Every mail of \"{subject}\" goes to Deleted Items, and new ones that come in \
                 go there too. Your sent mail, drafts and what is in Archive or Junk stay. To undo it, open a mail of it in \
                 Deleted Items and pick Stop ignoring.", subject = subject
            ),
            tr!("Ignore"),
            true,
            move |s, cx| s.ignore_conversation_now(account, conv, cx),
            cx,
        );
    }

    fn ignore_conversation_now(&mut self, account: String, conv: String, cx: &mut Context<Self>) {
        let key = account.clone();
        let id = conv.clone();
        self.update_settings(
            move |st| {
                let list = st.local_mail.ignored.entry(key).or_default();
                if !list.contains(&id) {
                    list.push(id);
                }
                // the oldest go when there are too many
                let extra = list.len().saturating_sub(settings::MAX_IGNORED);
                list.drain(..extra);
            },
            cx,
        );
        let ranks = self.folder_ranks.clone();
        let keep = move |folder: &str| ranks.get(folder).is_some_and(|r| KEEP_RANKS.contains(r));
        let n = self.delete_conversation(&account, &conv, &keep, cx);
        self.notice = Some(match n {
            0 => tr!("Conversation ignored, new mail of it goes to Deleted Items").to_owned(),
            n => trn!(n, "Conversation ignored, {n} mail moved to Deleted Items", "Conversation ignored, {n} mails moved to Deleted Items"),
        });
    }

    /// Move the mails of `conv` that `keep` does not keep to Deleted Items, the count.
    fn delete_conversation(
        &mut self,
        account: &str,
        conv: &str,
        keep: &dyn Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(store) = self.store_for(account) else {
            return 0;
        };
        let mut changes = Vec::new();
        if let Ok(mut s) = store.lock() {
            let mails = s.conversation(conv).unwrap_or_default();
            for id in to_delete(&mails, keep) {
                if s.remove_message(&id).is_ok() {
                    changes.push(Change::new(&id, PendingOp::Move(Place::DeletedItems)));
                }
            }
        }
        let n = changes.len();
        // the open mail went too: empty reading pane, not a mail that is not there anymore
        if self.selected_message.as_ref().is_some_and(|row| went(&self.target_of(row), account, &changes)) {
            self.body = None;
            self.drop_rich();
            self.selected_message = None;
        }
        if n > 0 {
            // after a sync the number was taken before these went
            self.recount_other(account);
            self.refresh_lists(cx);
            self.send_changes_for(account.to_owned(), tr!("Ignoring a conversation"), changes, |_, _, _| {}, cx);
        }
        n
    }

    /// After a sync: new mail of an ignored conversation in the Inbox goes to Deleted
    /// Items. Only the Inbox, that is where new mail comes in.
    pub(crate) fn ignore_after_sync(&mut self, account: &str, cx: &mut Context<Self>) {
        let ignored = self.settings.local_mail.ignored_of(account).to_vec();
        if ignored.is_empty() || self.demo {
            return;
        }
        let Some(inbox) = self.inbox_of(account) else {
            return;
        };
        let keep = move |folder: &str| folder != inbox;
        for conv in ignored {
            self.delete_conversation(account, &conv, &keep, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_drafts_and_deleted_stay() {
        let mails = [("a", "inbox"), ("b", "sent"), ("c", "deleted"), ("d", "work")];
        let keep = |f: &str| matches!(f, "sent" | "deleted");
        assert_eq!(pick(mails.into_iter(), &keep), ["a", "d"]);
    }

    #[test]
    fn the_same_id_of_an_other_account_stays_open() {
        let open = Target { account: "a".into(), id: "m.5".into() };
        let gone = [Change::new("m.5", PendingOp::Move(Place::DeletedItems))];
        assert!(went(&open, "a", &gone));
        assert!(!went(&open, "b", &gone));
        assert!(!went(&open, "a", &[]));
    }

    #[test]
    fn after_a_sync_only_the_inbox() {
        let mails = [("a", "inbox"), ("b", "work")];
        let keep = |f: &str| f != "inbox";
        assert_eq!(pick(mails.into_iter(), &keep), ["a"]);
    }
}
