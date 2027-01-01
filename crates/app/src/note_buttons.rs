// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The buttons on the desktop notification of new mail: Archive, Mark as read and
//! Delete for one mail, only Mark as read for more of them. A click on the text opens
//! the mail. Linux over our own bus code, windows and macOS over notify-rust, there a
//! thread waits for the answer of the notification.

use lang::{tk, tr};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::Context;
use mail::MoveTarget;

use crate::bell::BellTarget;
use crate::pending::Change;
use crate::row_owner::Target;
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
            "default" | "open" => Self::Open,
            "read" => Self::Read,
            "archive" => Self::Archive,
            "delete" => Self::Delete,
            _ => return None,
        })
    }
}

/// The buttons, as (key, label). One mail gets all, a pile only what can't go wrong.
/// "open" is the button, "default" the click on the text: a linux desktop shows
/// "default" never as a button, so Open was missing there. Windows and macOS give the
/// text click without asking it, there "default" would be a second Open. The labels are in
/// the language of the app, a click is compared with the same ones later.
pub(crate) fn buttons(mails: usize, locked: bool) -> Vec<(&'static str, &'static str)> {
    #[cfg(target_os = "linux")]
    const ONE: &[(&str, &str)] =
        &[("open", tk!("Open")), ("archive", tk!("Archive")), ("read", tk!("Mark as read")), ("delete", tk!("Delete")), ("default", tk!("Open"))];
    #[cfg(not(target_os = "linux"))]
    const ONE: &[(&str, &str)] = &[("open", tk!("Open")), ("archive", tk!("Archive")), ("read", tk!("Mark as read")), ("delete", tk!("Delete"))];
    #[cfg(target_os = "linux")]
    const PILE: &[(&str, &str)] = &[("open", tk!("Open")), ("read", tk!("Mark as read")), ("default", tk!("Open"))];
    #[cfg(not(target_os = "linux"))]
    const PILE: &[(&str, &str)] = &[("open", tk!("Open")), ("read", tk!("Mark as read"))];
    let list = match mails {
        // locked: nobody may touch the mail from the desktop
        _ if locked => &[],
        0 => &[],
        1 => ONE,
        _ => PILE,
    };
    list.iter().map(|(key, label)| (*key, lang::text(label))).collect()
}

pub(crate) fn room_for_buttons() -> bool {
    WAITING.load(Ordering::Relaxed) < MAX_WAITING
}

/// Windows and macOS have no id of the notification, the clicks are kept apart by this
#[cfg(not(target_os = "linux"))]
pub(crate) fn next_note_id() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The key of our button for a answer: the body is "default", a button comes back by
/// its key (windows) or its label (macOS).
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn key_of(r: &notify_rust::NotificationResponse, list: &[(&str, &str)]) -> Option<String> {
    match r {
        notify_rust::NotificationResponse::Default => Some("default".into()),
        notify_rust::NotificationResponse::Action(a) => {
            list.iter().find(|(k, l)| k == a || l == a).map(|(k, _)| (*k).to_owned())
        }
        _ => None,
    }
}

/// Windows and macOS: the notification with its buttons. Gives what waits for the
/// click (blocking, for a thread), None when it could not be shown.
#[cfg(not(target_os = "linux"))]
pub(crate) fn show_with_buttons(
    note: &mut notify_rust::Notification,
    list: Vec<(&'static str, &'static str)>,
) -> Option<impl FnOnce() -> Option<String> + Send + 'static> {
    for (key, label) in &list {
        note.action(key, label);
    }
    // windows shows it now and gives the answers on a channel
    #[cfg(windows)]
    let handle = note.show().inspect_err(|e| tracing::debug!("notification: {e}")).ok()?;
    // macOS shows it when the wait starts (a show first would give it twice)
    #[cfg(target_os = "macos")]
    let handle = notify_rust::NotificationHandle::new(note.clone());
    Some(move || {
        let mut key = None;
        let _ = handle.wait_for_response(|r: &notify_rust::NotificationResponse| key = key_of(r, &list));
        key
    })
}

impl Shell {
    /// Wait for a click on this notification, `wait` blocks till the answer.
    pub(crate) fn watch_note(
        &mut self,
        id: u32,
        wait: impl FnOnce() -> Option<String> + Send + 'static,
        mails: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.note_turn += 1;
        let turn = self.note_turn;
        self.note_mails.insert(id, NoteMails { turn, mails });
        let (tx, rx) = tokio::sync::oneshot::channel();
        WAITING.fetch_add(1, Ordering::Relaxed);
        let started = std::thread::Builder::new().name("notification".into()).spawn(move || {
            // closed or gone daemon: no key, the receiver sees that as closed
            if let Some(key) = wait() {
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
        if click == Click::Read {
            let on: Vec<_> =
                ids.iter().map(|id| Target { account: account.to_owned(), id: id.clone() }).collect();
            self.mark_read_on(&on, true, cx);
            cx.notify();
            return;
        }
        let Some(store) = self.store_for(account) else {
            return;
        };
        if let Ok(mut s) = store.lock() {
            for id in ids {
                if let Err(e) = s.remove_message(id) {
                    self.notice = Some(tr!("Cache: {e}", e = e));
                }
            }
        }
        if let Some(o) = self.others.iter_mut().find(|o| o.id == account) {
            o.unread_count = o.unread();
        }
        self.refresh_lists(cx);
        let (what, op) = match click {
            Click::Archive => (tr!("Archiving"), PendingOp::Move(crate::pending::place_of(&MoveTarget::Archive))),
            Click::Delete => (tr!("Deleting"), PendingOp::Delete { permanent: false }),
            Click::Read | Click::Open => (tr!("Marking read"), PendingOp::Read(true)),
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
        // Open is the first button
        assert_eq!(keys[..4], ["open", "archive", "read", "delete"]);
        assert!(keys.iter().all(|k| Click::of(k).is_some()));
    }

    #[test]
    fn a_pile_can_not_be_thrown_away() {
        assert!(buttons(3, false).iter().all(|b| b.0 != "delete" && b.0 != "archive"));
    }

    #[test]
    fn an_answer_gives_our_key() {
        use notify_rust::NotificationResponse as R;
        let list = buttons(1, false);
        assert_eq!(key_of(&R::Default, &list).as_deref(), Some("default"));
        assert_eq!(Click::of("default"), Some(Click::Open));
        assert_eq!(key_of(&R::Action("Open".into()), &list).as_deref(), Some("open"));
        assert_eq!(key_of(&R::Action("archive".into()), &list).as_deref(), Some("archive"));
        // macOS gives the label back
        assert_eq!(key_of(&R::Action("Mark as read".into()), &list).as_deref(), Some("read"));
        assert_eq!(key_of(&R::Action("other".into()), &list), None);
    }

    /// "Archiveren" was looked up as the english "Archiving", then the click did nothing
    #[test]
    fn a_translated_label_gives_its_own_key() {
        use notify_rust::NotificationResponse as R;
        let list = [("open", "Openen"), ("archive", "Archiveren"), ("read", "Als gelezen markeren"), ("delete", "Verwijderen")];
        for (key, label) in list {
            assert_eq!(key_of(&R::Action(label.into()), &list).as_deref(), Some(key));
        }
    }

    #[test]
    fn locked_has_none() {
        assert!(buttons(1, true).is_empty());
        assert!(buttons(0, false).is_empty());
        assert_eq!(Click::of("__closed"), None);
    }
}
