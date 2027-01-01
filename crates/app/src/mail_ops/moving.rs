// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Archive, move and delete, one mail or many.

use lang::{tr, trn};
use gpui::AnyWindowHandle;

use super::*;
use crate::row_owner::Target;

/// More than one mail, or gone for good: ask first. One mail to Deleted Items not.
/// The question was about the mail that is open now, that one goes the way of the Delete key
/// (the next mail opens).
fn only_the_open_one(asked: &[Target], open: Option<&Target>) -> bool {
    matches!(asked, [one] if Some(one) == open)
}

pub(super) fn needs_delete_question(n: usize, permanent: bool) -> bool {
    permanent || n > 1
}

pub(super) fn delete_question(n: usize, permanent: bool) -> (String, &'static str) {
    match (n, permanent) {
        (1, true) => (
            tr!("Delete this message for good?").into(),
            tr!("It does not go to Deleted Items and can not be brought back."),
        ),
        (_, true) => (
            trn!(n, "Delete {n} message for good?", "Delete {n} messages for good?"),
            tr!("They do not go to Deleted Items and can not be brought back."),
        ),
        (_, false) => (trn!(n, "Delete {n} message?", "Delete {n} messages?"), tr!("They go to Deleted Items.")),
    }
}

/// the place of Deleted Items in the well-known folders
const DELETED_RANK: u32 = 3;

/// Is this mail in Deleted Items, says the cache of its own account.
fn in_deleted_items(store: &store::Store, id: &str) -> bool {
    let Ok(Some(mail)) = store.message(id) else {
        return false;
    };
    store
        .folder_ranks()
        .is_ok_and(|ranks| ranks.iter().any(|(f, rank)| *rank == DELETED_RANK && *f == mail.folder_id))
}

/// Not at once: the click that asks for it can still be busy with that window.
fn close_later(window: AnyWindowHandle, cx: &mut Context<Shell>) {
    cx.defer(move |cx| {
        // closed by hand in the mean time is fine too
        let _ = window.update(cx, |_, window, _| window.remove_window());
    });
}

impl Shell {
    /// This notification is closed or answered, a next one must not replace it.
    pub(crate) fn note_gone(&mut self, id: u32) {
        if self.mail_note.as_ref().is_some_and(|n| n.id == id) {
            self.mail_note = None;
        }
    }

    pub fn move_targets(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        if self.archive_read_only() || !self.fits_folder(&self.targets(), &target) {
            return;
        }
        let n = self.selection.len();
        // one ticked mail goes at once, like the open one
        if n == 1 && self.bulk() {
            self.move_many(self.picked(), target, cx);
        } else if n > 1 {
            // the ones that were asked about: a sync can drop ticks while the question is open
            let on = self.picked();
            let (title, yes) = match &target {
                MoveTarget::Archive => {
                    (trn!(n, "Archive {n} message?", "Archive {n} messages?"), tr!("Archive"))
                }
                _ => (trn!(n, "Move {n} message?", "Move {n} messages?"), tr!("Move")),
            };
            self.ask(
                title,
                tr!("All selected messages go, not only the one that is open."),
                yes,
                false,
                move |s, cx| s.move_many(on, target, cx),
                cx,
            );
        } else if matches!(target, MoveTarget::Archive) {
            self.archive_selected(cx);
        } else {
            self.move_selected(target, cx);
        }
    }

    /// Backspace archives, easy by accident: "Archived" with an Undo that moves it back.
    fn archive_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(_)) = (self.selected_folder.clone(), &self.selected_message) else {
            return;
        };
        let account = self.active_id.clone();
        let since = self.undo.last();
        self.remove_selected(
            tr!("Archiving"),
            PendingOp::Move(Place::Archive),
            cx,
            move |s, new_ids, cx| s.archived(account, new_ids, folder, 1, since, cx),
        );
    }

    /// The card after an archive. Without the new ids (the server did not tell) there
    /// is nothing to move back, then it only says what happened.
    fn archived(
        &mut self,
        account: String,
        ids: Vec<String>,
        folder: String,
        n: usize,
        since: u64,
        cx: &mut Context<Self>,
    ) {
        // a slow answer without a undo does not take the undo of a newer archive away
        if ids.is_empty() && self.undo.newer_undo(since) {
            return;
        }
        let text = if n == 1 {
            tr!("Archived").to_owned()
        } else {
            trn!(n, "{n} message archived", "{n} messages archived")
        };
        let action = (!ids.is_empty()).then_some(crate::undo::UndoAction::Unarchive {
            account,
            ids,
            folder,
        });
        self.offer_undo(text, action, cx);
    }

    fn move_many(&mut self, on: Vec<Target>, target: MoveTarget, cx: &mut Context<Self>) {
        if matches!(target, MoveTarget::Archive) {
            self.archive_many(on, cx);
            return;
        }
        {
            self.selection.clear();
            self.local_each(&on, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let place = crate::pending::place_of(&target);
            let changes = changes_for(&on, &PendingOp::Move(place));
            self.send_changes(tr!("Moving"), changes, |_, _, _| {}, cx);
            // the count follows once the server is done with the last one
            if let Some(f) = self.selected_folder.clone() {
                self.recount_later(f, cx);
            }
        }
    }

    pub fn delete_targets(&mut self, permanent: bool, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let on = self.picked();
        let n = on.len();
        if n == 0 {
            return;
        }
        let permanent = permanent || self.all_in_deleted_items(&on);
        // for good can not be undone: always ask, also for one mail
        if !needs_delete_question(n, permanent) {
            if self.bulk() {
                self.delete_many(self.picked(), false, cx);
            } else {
                self.delete_selected(false, cx);
            }
            return;
        }
        let (title, text) = delete_question(n, permanent);
        // the ones that were asked about go, also when a sync dropped the ticks or an other
        // mail is open by the time of the yes
        self.ask(
            title,
            text,
            if permanent {
                tr!("Delete permanently")
            } else {
                tr!("Delete")
            },
            true,
            move |s, cx| {
                let open = s.selected_message.as_ref().map(|id| s.target_of(id));
                if only_the_open_one(&on, open.as_ref()) {
                    s.delete_selected(permanent, cx)
                } else {
                    s.delete_many(on, permanent, cx)
                }
            },
            cx,
        );
    }

    fn archive_many(&mut self, on: Vec<Target>, cx: &mut Context<Self>) {
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        let account = self.active_id.clone();
        // the answer and the undo are only about the open account, so the card counts those.
        // All of other accounts: those answer together, without a undo
        let n = match on.iter().filter(|t| t.account == account).count() {
            0 => on.len(),
            own => own,
        };
        self.selection.clear();
        self.local_each(&on, |s, id| s.remove_message(id));
        self.selected_message = None;
        self.body = None;
        self.refresh_lists(cx);
        let back = folder.clone();
        let since = self.undo.last();
        let changes = changes_for(&on, &PendingOp::Move(Place::Archive));
        // the ones that did move can still come back, the undo takes those
        self.send_changes(
            tr!("Archiving"),
            changes,
            move |s, sent, cx| {
                let n = n.saturating_sub(sent.refused.len());
                if n > 0 {
                    s.archived(account, sent.moved, back, n, since, cx);
                }
            },
            cx,
        );
        self.recount_later(folder, cx);
    }

    fn delete_many(&mut self, on: Vec<Target>, permanent: bool, cx: &mut Context<Self>) {
        {
            self.selection.clear();
            self.local_each(&on, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let changes = changes_for(&on, &PendingOp::Delete { permanent });
            self.send_changes(tr!("Deleting"), changes, |_, _, _| {}, cx);
            // the count follows once the server is done with the last one
            if let Some(f) = self.selected_folder.clone() {
                self.recount_later(f, cx);
            }
        }
    }

    /// A normal delete is a move to Deleted Items. For a mail that is there already that did
    /// nothing, it came back with the next sync. So there a delete is for good.
    fn all_in_deleted_items(&self, on: &[Target]) -> bool {
        !on.is_empty()
            && on.iter().all(|t| {
                self.store_for(&t.account)
                    .is_some_and(|s| s.lock().is_ok_and(|s| in_deleted_items(&s, &t.id)))
            })
    }

    /// The question for one mail by id, the main window comes to the front for it (made
    /// again when it was closed to the tray). `reader` is the own window of the mail, that
    /// one closes on the yes and stays on a no.
    fn ask_delete_for_good(
        &mut self,
        on: Target,
        reader: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        let (title, text) = delete_question(1, true);
        self.ask(
            title,
            text,
            tr!("Delete permanently"),
            true,
            move |s, cx| {
                let open = s.selected_message.as_ref().map(|id| s.target_of(id));
                if open.as_ref() == Some(&on) {
                    s.delete_selected(true, cx)
                } else {
                    s.remove_one(on, tr!("Deleting"), PendingOp::Delete { permanent: true }, cx)
                }
                if let Some(reader) = reader {
                    close_later(reader, cx);
                }
            },
            cx,
        );
        let shell = cx.entity();
        cx.defer(move |cx| crate::show_main_window(&shell, cx));
    }

    /// Delete from the own window of a mail.
    pub(crate) fn delete_from_window(
        &mut self,
        id: String,
        reader: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let on = self.target_of(&id);
        if !self.archive_read_only() && self.all_in_deleted_items(std::slice::from_ref(&on)) {
            self.ask_delete_for_good(on, Some(reader), cx);
            return;
        }
        self.remove_message_id(id, None, cx);
        close_later(reader, cx);
    }

    /// One mail out of the list and the change to its server, the open mail stays open.
    fn remove_one(&mut self, on: Target, what: &'static str, op: PendingOp, cx: &mut Context<Self>) {
        let on = [on];
        self.local_each(&on, |s, id| s.remove_message(id));
        self.refresh_lists(cx);
        self.send_changes(what, changes_for(&on, &op), |_, _, _| {}, cx);
    }

    /// Delete or move one message by id (from a mail window), the main list follows.
    pub fn remove_message_id(
        &mut self,
        id: String,
        target: Option<MoveTarget>,
        cx: &mut Context<Self>,
    ) {
        if self.archive_read_only() {
            return;
        }
        let on = self.target_of(&id);
        if target.is_none() && self.all_in_deleted_items(std::slice::from_ref(&on)) {
            self.ask_delete_for_good(on, None, cx);
            return;
        }
        if self.selected_message.as_deref() == Some(id.as_str()) {
            match target {
                Some(t) => self.move_selected(t, cx),
                None => self.delete_selected(false, cx),
            }
            return;
        }
        let (what, op) = match &target {
            Some(t) => (tr!("Moving"), PendingOp::Move(crate::pending::place_of(t))),
            None => (tr!("Deleting"), PendingOp::Delete { permanent: false }),
        };
        self.remove_one(on, what, op, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_for_good_always_asks() {
        assert!(needs_delete_question(1, true));
        assert!(needs_delete_question(3, true));
        assert!(needs_delete_question(2, false));
        assert!(!needs_delete_question(1, false));
    }

    #[test]
    fn the_yes_is_for_the_mails_of_the_question() {
        let t = |id: &str| Target { account: "a".into(), id: id.into() };
        assert!(only_the_open_one(&[t("x")], Some(&t("x"))));
        // an other mail is open by now, or the ticks went: never that one
        assert!(!only_the_open_one(&[t("x")], Some(&t("y"))));
        assert!(!only_the_open_one(&[t("x"), t("y")], Some(&t("x"))));
        assert!(!only_the_open_one(&[t("x")], None));
    }

    #[test]
    fn the_question_says_for_good_and_how_many() {
        assert!(delete_question(1, true).0.contains("this message for good"));
        assert!(delete_question(4, true).0.starts_with("Delete 4"));
        assert_eq!(delete_question(2, false).1, "They go to Deleted Items.");
    }

    #[test]
    fn a_mail_in_deleted_items_is_known() {
        let mut s = store::Store::open_in_memory().unwrap();
        let folder =
            |id: &str| outlook_core::Folder { id: id.into(), name: id.into(), ..Default::default() };
        s.upsert_folders(&[folder("in"), folder("bin"), folder("own")]).unwrap();
        s.set_folder_ranks(&[("in".into(), 0), ("bin".into(), 3)]).unwrap();
        let mail = |id: &str, folder: &str| outlook_core::MessageSummary {
            id: id.into(),
            folder_id: folder.into(),
            ..Default::default()
        };
        s.upsert_messages(&[mail("a", "in"), mail("b", "bin"), mail("c", "own")]).unwrap();
        assert!(in_deleted_items(&s, "b"));
        for id in ["a", "c", "not-there"] {
            assert!(!in_deleted_items(&s, id), "{id}");
        }
    }
}
