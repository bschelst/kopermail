// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The buttons on the desktop notification of new mail: Archive, Mark as read and
//! Delete for one mail, only Mark as read for more of them. A click on the text opens
//! the mail. Linux only, there the answer of the notification comes back to us.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::Context;
use mail::MoveTarget;

use crate::bell::BellTarget;
use crate::pending::Change;
use crate::state::Shell;
use store::PendingOp;

/// Every shown notification has a thread that waits for its click. Over this many the
/// next ones come without buttons.
const MAX_WAITING: usize = 20;
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// The mails a notification is about, (account, mail).
#[derive(Debug, Clone, Default)]
pub(crate) struct NoteMails {
    /// a replaced notification keeps its id: an answer to the old one must not count
    turn: u64,
    pub mails: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Open,
    Read,
    Archive,
    Delete,
}

impl Click {
    fn of(key: &str) -> Option<Self> {
        Some(match key {
            "default" => Self::Open,
            "read" => Self::Read,
            "archive" => Self::Archive,
            "delete" => Self::Delete,
            _ => return None,
        })
    }
}

/// The buttons, as (key, label). One mail gets all, a pile only what can't go wrong.
pub(crate) fn buttons(mails: usize, locked: bool) -> &'static [(&'static str, &'static str)] {
    match mails {
        // locked: nobody may touch the mail from the desktop
        _ if locked => &[],
        0 => &[],
        1 => &[
            ("default", "Open"),
            ("archive", "Archive"),
            ("read", "Mark as read"),
            ("delete", "Delete"),
        ],
        _ => &[("default", "Open"), ("read", "Mark as read")],
    }
}

pub(crate) fn room_for_buttons() -> bool {
    WAITING.load(Ordering::Relaxed) < MAX_WAITING
}

impl Shell {
    /// Wait for a click on this notification.
    #[cfg(target_os = "linux")]
    pub(crate) fn watch_note(
        &mut self,
        note: crate::note_bus::ButtonNote,
        mails: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let id = note.id;
        self.note_turn += 1;
        let turn = self.note_turn;
        self.note_mails.insert(id, NoteMails { turn, mails });
        let (tx, rx) = tokio::sync::oneshot::channel();
        WAITING.fetch_add(1, Ordering::Relaxed);
        let started = std::thread::Builder::new().name("notification".into()).spawn(move || {
            // closed or gone daemon: no key, the receiver sees that as closed
            if let Some(key) = note.wait() {
                let _ = tx.send(key);
            }
            WAITING.fetch_sub(1, Ordering::Relaxed);
        });
        if let Err(e) = started {
            WAITING.fetch_sub(1, Ordering::Relaxed);
            tracing::warn!("no thread for the notification buttons: {e}");
            return;
        }
        cx.spawn(async move |this, cx| {
            // no answer is closed too
            let key = rx.await.unwrap_or_else(|_| "__closed".into());
            let _ = this.update(cx, |s, cx| s.note_click(id, turn, &key, cx));
        })
        .detach();
    }

    fn note_click(&mut self, id: u32, turn: u64, key: &str, cx: &mut Context<Self>) {
        if self.note_mails.get(&id).is_none_or(|n| n.turn != turn) {
            return;
        }
        let Some(note) = self.note_mails.remove(&id) else {
            return;
        };
        // it is gone from the screen: the next new mail is a new notification
        self.note_gone(id);
        let Some(click) = Click::of(key) else {
            return;
        };
        if click == Click::Open || self.lock.locked {
            let shell = cx.entity();
            cx.defer(move |cx| crate::show_main_window(&shell, cx));
            if !self.lock.locked
                && let [(_, mail)] = note.mails.as_slice()
            {
                self.bell_open(BellTarget::Mail(mail.clone()), cx);
            }
            return;
        }
        let mut per_account: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (account, mail) in note.mails {
            per_account.entry(account).or_default().push(mail);
        }
        for (account, ids) in per_account {
            self.note_change(&account, &ids, click, cx);
        }
    }

    /// The change in the cache of that account and on its server.
    fn note_change(&mut self, account: &str, ids: &[String], click: Click, cx: &mut Context<Self>) {
        // the mail open in the reader goes the way of its own buttons, so the reader
        // closes it or goes to the next one
        if account == self.active_id
            && let [id] = ids
            && self.selected_message.as_ref() == Some(id)
            && click != Click::Read
        {
            let target = (click == Click::Archive).then_some(MoveTarget::Archive);
            self.remove_message_id(id.clone(), target, cx);
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        if let Ok(mut s) = store.lock() {
            for id in ids {
                let done = match click {
                    Click::Read => s.set_read(id, true),
                    _ => s.remove_message(id),
                };
                if let Err(e) = done {
                    self.notice = Some(format!("Cache: {e}"));
                }
            }
        }
        if let Some(o) = self.others.iter_mut().find(|o| o.id == account) {
            o.unread_count = o.unread();
        }
        self.refresh_lists(cx);
        let (what, op) = match click {
            Click::Archive => ("Archiving", PendingOp::Move(crate::pending::place_of(&MoveTarget::Archive))),
            Click::Delete => ("Deleting", PendingOp::Delete { permanent: false }),
            Click::Read | Click::Open => ("Marking read", PendingOp::Read(true)),
        };
        let changes = ids.iter().map(|id| Change::new(id, op.clone())).collect();
        self.send_changes_for(account.to_owned(), what, changes, |_, _, _| {}, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_mail_has_all_buttons() {
        let keys: Vec<_> = buttons(1, false).iter().map(|b| b.0).collect();
        assert_eq!(keys, ["default", "archive", "read", "delete"]);
        assert!(keys.iter().all(|k| Click::of(k).is_some()));
    }

    #[test]
    fn a_pile_can_not_be_thrown_away() {
        assert!(buttons(3, false).iter().all(|b| b.0 != "delete" && b.0 != "archive"));
    }

    #[test]
    fn locked_has_none() {
        assert!(buttons(1, true).is_empty());
        assert!(buttons(0, false).is_empty());
        assert_eq!(Click::of("__closed"), None);
    }
}
