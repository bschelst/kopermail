// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Read/unread and flag for a ctrl/shift selection. The cache changes at once, the
//! server calls go one after the other in the bulk lane, so the normal requests
//! (opening a mail) do not wait behind them.

use gpui::Context;
use store::PendingOp;

use crate::pending::Change;
use crate::state::Shell;

/// Like outlook: when one of them is not on yet (unread, not flagged), all go on.
/// Only when all are on already, all go off.
fn new_state(current: &[bool]) -> bool {
    current.iter().any(|on| !on)
}

impl Shell {
    /// Ctrl+Q and the Read button: the whole selection, or the open mail.
    pub fn toggle_read_targets(&mut self, cx: &mut Context<Self>) {
        if self.selection.len() > 1 {
            self.mark_many(Mark::Read, cx)
        } else {
            self.toggle_read(cx)
        }
    }

    /// Insert and the Flag button: the whole selection, or the open mail.
    pub fn toggle_flag_targets(&mut self, cx: &mut Context<Self>) {
        if self.selection.len() > 1 {
            self.mark_many(Mark::Flag, cx)
        } else {
            self.toggle_flag(cx)
        }
    }

    fn mark_many(&mut self, what: Mark, cx: &mut Context<Self>) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.targets();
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
        let on = new_state(&current);
        if let Ok(mut s) = self.store.lock() {
            for id in &ids {
                let done = match what {
                    Mark::Read => s.set_read(id, on),
                    Mark::Flag => s.set_flagged(id, on),
                };
                if let Err(e) = done {
                    self.notice = Some(format!("Cache: {e}"));
                }
            }
        }
        self.refresh_lists(cx);
        let label = match what {
            Mark::Read => "Marking read",
            Mark::Flag => "Flagging",
        };
        let changes = ids
            .into_iter()
            .map(|id| {
                let op = match what {
                    Mark::Read => PendingOp::Read(on),
                    Mark::Flag => PendingOp::Flag(on),
                };
                Change::new(id, op)
            })
            .collect();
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
