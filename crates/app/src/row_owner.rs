// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Which account a row is of, in a list with mails of more accounts (All inboxes, search).
//! Mail ids are only unique in one account: every pop account starts counting at 1. So
//! the id of a row says it itself: a plain id is a mail of the open account, a row of an
//! other account has that account in its id. No list on the side that can get old.

use lang::{tk, tr};
use gpui::Context;
use outlook_core::MessageSummary;
use store::PendingOp;

use crate::pending::Change;
use crate::state::Shell;

/// starts with the control char: no mail server gives a id like that, so a id of the
/// server can never look like a row of a other account
const OTHER: &str = "\u{1f}other:";
/// between the account and the real id, it is in neither of them
const SEP: char = '\u{1f}';

/// The account (None for the open one) and the id the mail has there.
fn split(row: &str) -> (Option<&str>, &str) {
    row.strip_prefix(OTHER)
        .and_then(|rest| rest.split_once(SEP))
        .map_or((None, row), |(account, id)| (Some(account), id))
}

/// The account in the id of a row, None for a mail of the open account.
pub(crate) fn owner(row: &str) -> Option<&str> {
    split(row).0
}

/// The id of a row as its own account knows it.
pub(crate) fn real_id(row: &str) -> &str {
    split(row).1
}

/// A mail of `account` as a row in a list, while `open` is the open account.
pub(crate) fn row_of(account: &str, open: &str, m: MessageSummary) -> MessageSummary {
    // a id that starts like ours anyway gets the open account in it too, then it can
    // never be read as a mail of a other account
    if account == open && !m.id.starts_with(SEP) {
        return m;
    }
    MessageSummary { id: format!("{OTHER}{account}{SEP}{}", m.id), ..m }
}

/// Rows made while `was` was the open account, for now that `open` is it.
pub(crate) fn rows_after_switch(
    rows: Vec<MessageSummary>,
    was: &str,
    open: &str,
) -> Vec<MessageSummary> {
    if was == open {
        return rows;
    }
    rows.into_iter()
        .map(|m| {
            let (account, id) = split(&m.id);
            let (account, id) = (account.unwrap_or(was).to_owned(), id.to_owned());
            row_of(&account, open, MessageSummary { id, ..m })
        })
        .collect()
}

/// One mail an action is for. Made before anything changes: the open account can be an
/// other one by the time the server is asked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    pub account: String,
    pub id: String,
}

/// The same change for all of them.
pub(crate) fn changes_for(targets: &[Target], op: &PendingOp) -> Vec<(String, Change)> {
    targets
        .iter()
        .map(|t| (t.account.clone(), Change::new(t.id.clone(), op.clone())))
        .collect()
}

pub(crate) const ACCOUNT_GONE: &str = tk!("The account of this mail is not in Kopermail anymore");

impl Shell {
    /// The account of a row, the open one for a plain id.
    pub(crate) fn account_of_mail(&self, row: &str) -> String {
        split(row).0.unwrap_or(&self.active_id).to_owned()
    }

    /// The account of a row when that is not the open one (All inboxes, search over all
    /// accounts), None for a mail of the open account.
    pub(crate) fn other_owner(&self, row: &str) -> Option<String> {
        split(row)
            .0
            .filter(|a| *a != self.active_id && self.others.iter().any(|o| o.id == *a))
            .map(str::to_owned)
    }

    pub(crate) fn target_of(&self, row: &str) -> Target {
        Target { account: self.account_of_mail(row), id: real_id(row).to_owned() }
    }

    /// `targets` with their accounts.
    pub(crate) fn picked(&self) -> Vec<Target> {
        self.targets().iter().map(|id| self.target_of(id)).collect()
    }

    /// A change in the cache, for each mail in the one of its own account. An account that
    /// is gone is skipped, its mails are never looked for in an other one.
    pub(crate) fn local_each(
        &mut self,
        targets: &[Target],
        f: impl Fn(&mut store::Store, &str) -> store::Result<()>,
    ) {
        for t in targets {
            let Some(store) = self.store_for(&t.account) else { continue };
            let Ok(mut s) = store.lock() else { continue };
            if let Err(e) = f(&mut s, &t.id) {
                self.notice = Some(tr!("Cache: {e}", e = e));
            }
        }
        // the number next to a account that is not open only followed with the next sync
        let accounts: std::collections::BTreeSet<&str> =
            targets.iter().map(|t| t.account.as_str()).collect();
        for account in accounts {
            self.recount_other(account);
        }
    }

    /// What is kept per mail id goes before `next` opens, when one of the two counts its
    /// mails itself (imap, pop): the same id is a other mail there. With microsoft ids it
    /// can stay, they are never the same.
    pub(crate) fn forget_per_mail(&mut self, next: &str) {
        self.thumbs.forget_queue();
        if !self.is_local_account(&self.active_id) && !self.is_local_account(next) {
            return;
        }
        self.thumbs.forget();
        self.invites.clear();
        self.receipts_done.clear();
        self.mail_view.forget_unfolded();
        self.forget_drawn();
    }

    /// Only mails of the open account can go in a folder of it, the server of an other one
    /// does not know that folder. False says it in the status line.
    pub(crate) fn fits_folder(&mut self, rows: &[String], to: &mail::MoveTarget) -> bool {
        let fits = !matches!(to, mail::MoveTarget::Folder(_))
            || rows.iter().all(|r| self.account_of_mail(r) == self.active_id);
        if !fits {
            self.notice = Some(tr!("Not moved: a mail can only go to a folder of its own account").into());
        }
        fits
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
    pub(crate) fn back_to_account(&mut self, account: &str, cx: &mut Context<Self>) -> bool {
        self.switch_account(account, cx);
        let there = self.active_id == account;
        if !there {
            self.notice = Some(lang::text(ACCOUNT_GONE).into());
        }
        there
    }

    /// Store and session for the files of a mail. The main window stays where it is, only
    /// the account of the mail is asked. Files that come not from a server (.eml, .pst, a
    /// mail being written) work with any account.
    pub(crate) fn file_parts(&self, account: &str, mid: &str) -> Option<crate::offline::AccountParts> {
        let local = crate::eml_open::is_eml(mid)
            || mid.starts_with(pstmail::FOLDER_PREFIX)
            || crate::compose::att_open::is_held(mid);
        self.account_parts(if local { &self.active_id } else { account })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(id: &str) -> MessageSummary {
        MessageSummary { id: id.into(), ..Default::default() }
    }

    #[test]
    fn the_same_id_in_two_accounts_is_two_rows() {
        let a = row_of("acc1", "acc1", mail("m.cG9w.1.5"));
        let b = row_of("acc2", "acc1", mail("m.cG9w.1.5"));
        let c = row_of("acc3", "acc1", mail("m.cG9w.1.5"));
        assert_eq!(split(&a.id), (None, "m.cG9w.1.5"));
        assert_eq!(split(&b.id), (Some("acc2"), "m.cG9w.1.5"));
        assert_eq!(split(&c.id), (Some("acc3"), "m.cG9w.1.5"));
    }

    #[test]
    fn a_server_id_that_looks_like_a_row_stays_of_the_open_account() {
        let sneaky = format!("{OTHER}acc2{SEP}5");
        let row = row_of("acc1", "acc1", mail(&sneaky));
        assert_eq!(split(&row.id), (Some("acc1"), sneaky.as_str()));
        // and the action goes to the real id of the open account
        assert_eq!(real_id(&row.id), sneaky);
    }

    #[test]
    fn a_normal_id_is_its_own_real_id() {
        for id in ["", "AAMk=", "m.cG9w.1.5", "other:", "other:no-separator", "other:acc2\u{1f}5"] {
            assert_eq!(split(id), (None, id));
        }
    }

    #[test]
    fn rows_keep_their_account_when_an_other_one_opens() {
        let rows = vec![
            row_of("acc1", "acc1", mail("5")),
            row_of("acc2", "acc1", mail("5")),
            row_of("acc3", "acc1", mail("5")),
        ];
        let now = rows_after_switch(rows.clone(), "acc1", "acc2");
        let who: Vec<_> = now.iter().map(|m| split(&m.id)).collect();
        assert_eq!(who, [(Some("acc1"), "5"), (None, "5"), (Some("acc3"), "5")]);
        // and back again gives the same rows
        let back = rows_after_switch(now, "acc2", "acc1");
        let ids = |l: &[MessageSummary]| l.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&back), ids(&rows));
    }

    #[test]
    fn a_change_keeps_the_account_of_its_mail() {
        let t = |a: &str| Target { account: a.into(), id: "5".into() };
        let out = changes_for(&[t("acc1"), t("acc2")], &PendingOp::Delete { permanent: false });
        let who: Vec<_> = out.iter().map(|(a, c)| (a.as_str(), c.id.as_str())).collect();
        assert_eq!(who, [("acc1", "5"), ("acc2", "5")]);
    }
}
