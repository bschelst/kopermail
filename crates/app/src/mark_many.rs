// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Read/unread and flag for a ctrl/shift selection. The cache changes at once, the
//! server calls go one after the other in the bulk lane, so the normal requests
//! (opening a mail) do not wait behind them.

use gpui::Context;
use store::PendingOp;

use crate::row_owner::changes_for;
use crate::state::Shell;

/// Like outlook: when one of them is not on yet (unread, not flagged), all go on.
/// Only when all are on already, all go off.
fn new_state(current: &[bool]) -> bool {
    current.iter().any(|on| !on)
}

impl Shell {
    /// Ctrl+Q and the Read button: the whole selection, or the open mail.
    pub fn toggle_read_targets(&mut self, cx: &mut Context<Self>) {
        if self.bulk() {
            self.mark_many(Mark::Read, cx)
        } else {
            self.toggle_read(cx)
        }
    }

    /// Is one of the picked mails unread? Then the button marks them all as read.
    pub(crate) fn any_unread_picked(&self) -> bool {
        let ids = self.targets();
        self.visible_messages().iter().any(|m| !m.is_read && ids.contains(&m.id))
    }

    /// Ctrl+U, like outlook: unread, also when it is unread already (no toggle).
    pub fn mark_unread_targets(&mut self, cx: &mut Context<Self>) {
        if self.bulk() {
            self.mark_many_to(Mark::Read, Some(false), cx)
        } else if let Some(id) = self.selected().filter(|m| m.is_read).map(|m| m.id.clone()) {
            // the same way as Ctrl+Q on one mail, so the open mail stays unread
            self.set_read(&id, false, cx);
        }
    }

    /// Insert and the Flag button: the whole selection, or the open mail.
    pub fn toggle_flag_targets(&mut self, cx: &mut Context<Self>) {
        if self.bulk() {
            self.mark_many(Mark::Flag, cx)
        } else {
            self.toggle_flag(cx)
        }
    }

    fn mark_many(&mut self, what: Mark, cx: &mut Context<Self>) {
        self.mark_many_to(what, None, cx)
    }

    /// `to`: that state for all, None: like outlook (see new_state)
    fn mark_many_to(&mut self, what: Mark, to: Option<bool>, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
        let on_mails = self.picked();
        let current: Vec<bool> = self
            .visible_messages()
            .iter()
            .filter(|m| ids.contains(&m.id))
            .map(|m| match what {
                Mark::Read => m.is_read,
                Mark::Flag => m.flagged,
            })
            .collect();
        if current.is_empty() {
            return;
        }
        let on = to.unwrap_or_else(|| new_state(&current));
        // all are so already: no calls to the server for nothing
        if current.iter().all(|c| *c == on) {
            return;
        }
        // each one in the cache of its own account
        self.local_each(&on_mails, |s, id| match what {
            Mark::Read => s.set_read(id, on),
            Mark::Flag => s.set_flagged(id, on),
        });
        self.refresh_lists(cx);
        let label = match what {
            Mark::Read => "Marking read",
            Mark::Flag => "Flagging",
        };
        let op = match what {
            Mark::Read => PendingOp::Read(on),
            Mark::Flag => PendingOp::Flag(on),
        };
        let changes = changes_for(&on_mails, &op);
        self.send_changes(label, changes, |_, _, _| {}, cx);
        if matches!(what, Mark::Read)
            && let Some(f) = self.selected_folder.clone()
        {
            // the unread count once the server has them all
            self.recount_later(f, cx);
        }
    }
}

#[derive(Clone, Copy)]
enum Mark {
    Read,
    Flag,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unread_makes_all_read_all_read_makes_all_unread() {
        assert!(new_state(&[true, false, true]));
        assert!(!new_state(&[true, true]));
        assert!(new_state(&[false, false]));
    }
}
