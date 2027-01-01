// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Archived. Undo": a small card for a few seconds after something that is easy to do
//! by accident (Backspace archives, one click clears the notifications).

use lang::tr;
use std::collections::VecDeque;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};
use mail::MoveTarget;

use crate::bell::BellItem;
use crate::state::Shell;

/// the card stays this long, then the undo is gone
const UNDO_SECS: u64 = 8;

pub(crate) enum UndoAction {
    /// archived mails: their ids in the archive now, the folder they came from, and the
    /// account (an other account open by then can not move them back)
    Unarchive {
        account: String,
        ids: Vec<String>,
        folder: String,
    },
    /// the cleared notifications and how many of them were not seen yet
    Notifications {
        items: VecDeque<BellItem>,
        unseen: usize,
    },
}

pub(crate) struct UndoToast {
    id: u64,
    text: String,
    action: Option<UndoAction>,
}

#[derive(Default)]
pub struct UndoState {
    toast: Option<UndoToast>,
    next: u64,
}

impl UndoState {
    /// A new card replaces the one before, its undo is gone then.
    fn show(&mut self, text: String, action: Option<UndoAction>) -> u64 {
        self.next += 1;
        self.toast = Some(UndoToast {
            id: self.next,
            text,
            action,
        });
        self.next
    }

    /// The number of the last card, for `newer_undo`.
    pub(crate) fn last(&self) -> u64 {
        self.next
    }

    /// A card with a undo came after `since` and is on screen now.
    pub(crate) fn newer_undo(&self, since: u64) -> bool {
        self.toast.as_ref().is_some_and(|t| t.id > since && t.action.is_some())
    }

    /// Gone after its time, but only when it is still the same card.
    fn expire(&mut self, id: u64) -> bool {
        if self.toast.as_ref().is_some_and(|t| t.id == id) {
            self.toast = None;
            return true;
        }
        false
    }

    fn take_action(&mut self) -> Option<UndoAction> {
        self.toast.take().and_then(|t| t.action)
    }
}

impl Shell {
    /// Show the card; without an action it only tells what happened.
    pub(crate) fn offer_undo(
        &mut self,
        text: impl Into<String>,
        action: Option<UndoAction>,
        cx: &mut Context<Self>,
    ) {
        let id = self.undo.show(text.into(), action);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(UNDO_SECS))
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.undo.expire(id) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn run_undo(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.undo.take_action() else {
            cx.notify();
            return;
        };
        match action {
            UndoAction::Notifications { items, unseen } => {
                // what came in since then stays on top
                let mut back = std::mem::take(&mut self.bell.items);
                back.extend(items);
                back.truncate(crate::bell::MAX_ITEMS);
                self.bell.unseen = (self.bell.unseen + unseen).min(back.len());
                self.bell.items = back;
            }
            UndoAction::Unarchive {
                account,
                ids,
                folder,
            } => {
                if account != self.active_id {
                    self.notice =
                        Some(tr!("Not moved back: open the account they were archived from").into());
                    cx.notify();
                    return;
                }
                let n = ids.len();
                let to = MoveTarget::Folder(folder.clone());
                self.server(
                    tr!("Moving back"),
                    move |h| async move {
                        let (_, failed) = move_all(&h, &ids, &to).await;
                        if failed > 0 {
                            anyhow::bail!("{failed} of {n} mails were not moved back");
                        }
                        Ok(())
                    },
                    move |s, _, cx| {
                        // the list gets them again from the server
                        s.recount(folder, cx);
                        s.start_sync(Duration::ZERO, cx);
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// The card, at the bottom in the middle like outlook. None when there is none.
    pub(crate) fn undo_card(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.undo.toast.as_ref()?;
        let card = h_flex()
            .id("undo-card")
            .gap_3()
            .pl_4()
            .pr_2()
            .py_2()
            .items_center()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .shadow_sm()
            .child(div().text_sm().text_color(p.text).child(t.text.clone()))
            .when_some(t.action.as_ref(), |c, _| {
                c.child(
                    Button::new("undo-run")
                        .label(tr!("Undo"))
                        .xsmall()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.run_undo(cx))),
                )
            })
            .child(
                Button::new("undo-close")
                    .icon(gpui_kit::assets::IconName::Close)
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.undo.toast = None;
                        cx.notify();
                    })),
            );
        Some(
            h_flex()
                .absolute()
                .bottom(px(44.))
                .left_0()
                .right_0()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }
}

/// Move mails two at a time (more makes microsoft throttle). The new ids come back,
/// a mail whose new id the server did not tell is left out, and the number that failed.
pub(crate) async fn move_all(
    h: &session::SessionHandle,
    ids: &[String],
    to: &MoveTarget,
) -> (Vec<String>, usize) {
    let mut moved = Vec::with_capacity(ids.len());
    let mut failed = 0usize;
    let mut count = |r: anyhow::Result<Option<String>>, old: &str| match r {
        Ok(Some(id)) => moved.push(id),
        Ok(None) => tracing::debug!("moved {old}, no new id"),
        Err(e) => {
            tracing::warn!("move failed: {e:#}");
            failed += 1;
        }
    };
    for pair in ids.chunks(2) {
        match pair {
            [a, b] => {
                let (ra, rb) = tokio::join!(mail::move_to(h, a, to), mail::move_to(h, b, to));
                count(ra, a);
                count(rb, b);
            }
            [a] => count(mail::move_to(h, a, to).await, a),
            _ => {}
        }
    }
    (moved, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_card_takes_the_place_and_only_its_own_timer_ends_it() {
        let mut u = UndoState::default();
        let first = u.show("Archived".into(), None);
        let second = u.show("Notifications cleared".into(), None);
        assert!(!u.expire(first));
        assert!(u.toast.is_some());
        assert!(u.expire(second));
        assert!(u.toast.is_none());
    }

    #[test]
    fn undo_runs_once() {
        let mut u = UndoState::default();
        u.show(
            "Cleared".into(),
            Some(UndoAction::Notifications {
                items: VecDeque::new(),
                unseen: 0,
            }),
        );
        assert!(u.take_action().is_some());
        assert!(u.take_action().is_none());
    }

    #[test]
    fn a_late_card_knows_of_a_newer_undo() {
        let undo = || UndoAction::Notifications { items: VecDeque::new(), unseen: 0 };
        let mut u = UndoState::default();
        u.show("one".into(), Some(undo()));
        let since = u.last();
        // that one was there already when the late one started
        assert!(!u.newer_undo(since));
        u.show("two".into(), Some(undo()));
        assert!(u.newer_undo(since));
        u.show("three".into(), None);
        assert!(!u.newer_undo(since));
    }
}
