// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Quick steps on the Home ribbon, like outlook web: more actions on the picked mails in
//! one click. A fixed set for now, the ones outlook starts with.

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
            Self::Done => "Done: mark read and archive",
            Self::FlagRead => "Flag and mark read",
            Self::ReadDelete => "Mark read and delete",
        }
    }
}

impl Shell {
    pub fn quick_step(&mut self, step: QuickStep, cx: &mut Context<Self>) {
        let ids = self.targets();
        if ids.is_empty() {
            return;
        }
        // first read (and flag), then the move: a moved mail has an other id after it
        for id in &ids {
            self.set_read(id, true, cx);
        }
        match step {
            QuickStep::Done => self.move_targets(MoveTarget::Archive, cx),
            QuickStep::FlagRead => {
                let mut changes = Vec::with_capacity(ids.len());
                for id in ids {
                    self.local_each(std::slice::from_ref(&id), |s, id| s.set_flagged(id, true));
                    changes.push(crate::pending::Change::new(id, store::PendingOp::Flag(true)));
                }
                self.refresh_lists(cx);
                self.send_changes("Flagging", changes, |_, _, _| {}, cx);
            }
            QuickStep::ReadDelete => self.delete_targets(false, cx),
        }
        cx.notify();
    }
}
