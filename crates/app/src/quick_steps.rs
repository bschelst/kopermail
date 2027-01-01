// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Quick steps on the Home ribbon, like outlook web: more actions on the picked mails in
//! one click. A fixed set for now, the ones outlook starts with.

use lang::tr;
use gpui::Context;
use mail::MoveTarget;

use crate::state::Shell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickStep {
    /// mark read and archive
    Done,
    /// flag and mark read
    FlagRead,
    /// mark read and delete
    ReadDelete,
}

impl QuickStep {
    pub const ALL: [QuickStep; 3] = [Self::Done, Self::FlagRead, Self::ReadDelete];

    pub fn label(self) -> &'static str {
        match self {
            Self::Done => tr!("Done: mark read and archive"),
            Self::FlagRead => tr!("Flag and mark read"),
            Self::ReadDelete => tr!("Mark read and delete"),
        }
    }
}

/// `shown_unread`: the row on the screen says unread. A search on the server can know that
/// earlier than the cache, then the cache is the old one.
fn is_read(store: &store::Store, id: &str, shown_unread: bool) -> bool {
    !shown_unread && store.message(id).ok().flatten().is_some_and(|m| m.is_read)
}

impl Shell {
    pub fn quick_step(&mut self, step: QuickStep, cx: &mut Context<Self>) {
        let ids = self.targets();
        let on = self.picked();
        if ids.is_empty() {
            return;
        }
        // first read (and flag), then the move: a moved mail has an other id after it
        // not the ones that are read already: when that is refused they became unread
        for (id, t) in ids.iter().zip(&on) {
            let unread = self.visible_messages().iter().any(|m| m.id == *id && !m.is_read);
            let read = self
                .store_for(&t.account)
                .is_some_and(|s| s.lock().is_ok_and(|s| is_read(&s, &t.id, unread)));
            if !read {
                self.set_read(id, true, cx);
            }
        }
        match step {
            QuickStep::Done => self.move_targets(MoveTarget::Archive, cx),
            QuickStep::FlagRead => {
                self.local_each(&on, |s, id| s.set_flagged(id, true));
                let changes = crate::row_owner::changes_for(&on, &store::PendingOp::Flag(true));
                self.refresh_lists(cx);
                self.send_changes(tr!("Flagging"), changes, |_, _, _| {}, cx);
            }
            QuickStep::ReadDelete => self.delete_targets(false, cx),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::is_read;

    #[test]
    fn only_a_mail_that_is_known_as_read_is_skipped() {
        let mut s = store::Store::open_in_memory().unwrap();
        let mail = |id: &str, is_read| outlook_core::MessageSummary { id: id.into(), is_read, ..Default::default() };
        s.upsert_messages(&[mail("a", true), mail("b", false)]).unwrap();
        assert!(is_read(&s, "a", false));
        assert!(!is_read(&s, "b", false) && !is_read(&s, "unknown", false));
        assert!(!is_read(&s, "a", true), "the server said unread, the cache is older");
    }
}
