// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Archive, move and delete, one mail or many.

use super::*;

/// More than one mail, or gone for good: ask first. One mail to Deleted Items not.
pub(super) fn needs_delete_question(n: usize, permanent: bool) -> bool {
    permanent || n > 1
}

pub(super) fn delete_question(n: usize, permanent: bool) -> (String, &'static str) {
    match (n, permanent) {
        (1, true) => (
            "Delete this message for good?".into(),
            "It does not go to Deleted Items and can not be brought back.",
        ),
        (_, true) => (
            format!("Delete {n} messages for good?"),
            "They do not go to Deleted Items and can not be brought back.",
        ),
        (_, false) => (format!("Delete {n} messages?"), "They go to Deleted Items."),
    }
}

impl Shell {
    /// This notification is closed or answered, a next one must not replace it.
    pub(crate) fn note_gone(&mut self, id: u32) {
        if self.mail_note.as_ref().is_some_and(|n| n.id == id) {
            self.mail_note = None;
        }
    }

    pub fn move_targets(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        if self.selection.len() > 1 {
            let n = self.selection.len();
            let (what, yes) = match &target {
                MoveTarget::Archive => ("Archive", "Archive"),
                _ => ("Move", "Move"),
            };
            self.ask(
                format!("{what} {n} messages?"),
                "All selected messages go, not only the one that is open.",
                yes,
                false,
                move |s, cx| s.move_many(target, cx),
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
        self.remove_selected(
            "Archiving",
            PendingOp::Move(Place::Archive),
            cx,
            move |s, new_ids, cx| s.archived(account, new_ids, folder, 1, cx),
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
        cx: &mut Context<Self>,
    ) {
        let text = if n == 1 {
            "Archived".to_owned()
        } else {
            format!("{n} messages archived")
        };
        let action = (!ids.is_empty()).then_some(crate::undo::UndoAction::Unarchive {
            account,
            ids,
            folder,
        });
        self.offer_undo(text, action, cx);
    }

    fn move_many(&mut self, target: MoveTarget, cx: &mut Context<Self>) {
        if matches!(target, MoveTarget::Archive) {
            self.archive_many(cx);
            return;
        }
        {
            let ids = self.targets();
            self.selection.clear();
            self.local_each(&ids, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let place = crate::pending::place_of(&target);
            let changes = ids
                .into_iter()
                .map(|id| Change::new(id, PendingOp::Move(place.clone())))
                .collect();
            self.send_changes("Moving", changes, |_, _, _| {}, cx);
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
        let n = self.targets().len();
        if n == 0 {
            return;
        }
        // for good can not be undone: always ask, also for one mail
        if !needs_delete_question(n, permanent) {
            self.delete_selected(false, cx);
            return;
        }
        let (title, text) = delete_question(n, permanent);
        self.ask(
            title,
            text,
            if permanent {
                "Delete for good"
            } else {
                "Delete"
            },
            true,
            move |s, cx| {
                if n > 1 {
                    s.delete_many(permanent, cx)
                } else {
                    s.delete_selected(permanent, cx)
                }
            },
            cx,
        );
    }

    fn archive_many(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.selected_folder.clone() else {
            return;
        };
        let ids = self.targets();
        let n = ids.len();
        let account = self.active_id.clone();
        self.selection.clear();
        self.local_each(&ids, |s, id| s.remove_message(id));
        self.selected_message = None;
        self.body = None;
        self.refresh_lists(cx);
        let back = folder.clone();
        let changes = ids
            .into_iter()
            .map(|id| Change::new(id, PendingOp::Move(Place::Archive)))
            .collect();
        // the ones that did move can still come back, the undo takes those
        self.send_changes(
            "Archiving",
            changes,
            move |s, sent, cx| s.archived(account, sent.moved, back, n, cx),
            cx,
        );
        self.recount_later(folder, cx);
    }

    fn delete_many(&mut self, permanent: bool, cx: &mut Context<Self>) {
        {
            let ids = self.targets();
            self.selection.clear();
            self.local_each(&ids, |s, id| s.remove_message(id));
            self.selected_message = None;
            self.body = None;
            self.refresh_lists(cx);
            // two at a time in one job: all at once makes microsoft throttle (429)
            let changes = ids
                .into_iter()
                .map(|id| Change::new(id, PendingOp::Delete { permanent }))
                .collect();
            self.send_changes("Deleting", changes, |_, _, _| {}, cx);
            // the count follows once the server is done with the last one
            if let Some(f) = self.selected_folder.clone() {
                self.recount_later(f, cx);
            }
        }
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
        if self.selected_message.as_deref() == Some(id.as_str()) {
            match target {
                Some(t) => self.move_selected(t, cx),
                None => self.delete_selected(false, cx),
            }
            return;
        }
        self.local_each(std::slice::from_ref(&id), |s, id| s.remove_message(id));
        self.refresh_lists(cx);
        let (what, op) = match &target {
            Some(t) => ("Moving", PendingOp::Move(crate::pending::place_of(t))),
            None => ("Deleting", PendingOp::Delete { permanent: false }),
        };
        self.send_changes(what, vec![Change::new(id, op)], |_, _, _| {}, cx);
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
    fn the_question_says_for_good_and_how_many() {
        assert!(delete_question(1, true).0.contains("this message for good"));
        assert!(delete_question(4, true).0.starts_with("Delete 4"));
        assert_eq!(delete_question(2, false).1, "They go to Deleted Items.");
    }
}
