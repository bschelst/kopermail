// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! New senders apart (Settings > Mail, off by default): mail of somebody who never mailed
//! before waits behind a line on top of the inbox, till you let the sender in or block
//! them. Only the list here changes, on the server the mail stays in the inbox.

use lang::tr;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use outlook_core::MessageSummary;
use store::NewSender;

use crate::state::Shell;
use crate::theme::Palette;

/// So long a sender is new. After it their mail comes in the inbox by itself, nothing
/// stays out of sight for ever because nobody looked
const NEW_FOR_SECS: i64 = 30 * 86_400;
/// names on the line
const NAMES: usize = 3;

#[derive(Debug, Default)]
pub struct NewSenders {
    /// who waits in the inbox that is open
    waiting: Vec<NewSender>,
    /// the list shows their mails now, not the inbox
    open: bool,
    /// mails that this read of the list left out
    left_out: usize,
}

impl NewSenders {
    /// A new read of the list. Nobody left to choose about: back to the inbox.
    pub(crate) fn show(&mut self, waiting: Vec<NewSender>, open: bool) {
        self.open = open && !waiting.is_empty();
        self.waiting = waiting;
        self.left_out = 0;
    }

    /// Only the mails that belong in the list that is open.
    pub(crate) fn split(&mut self, mut rows: Vec<MessageSummary>) -> Vec<MessageSummary> {
        if !self.waiting.is_empty() {
            let all = rows.len();
            rows.retain(|m| is_from(&self.waiting, m) == self.open);
            self.left_out = all - rows.len();
        }
        rows
    }
}

/// From when on a first mail is of a new sender.
fn new_since(put_on: i64, now: i64) -> i64 {
    put_on.max(now - NEW_FOR_SECS)
}

fn is_from(waiting: &[NewSender], m: &MessageSummary) -> bool {
    waiting.iter().any(|n| n.address.eq_ignore_ascii_case(m.from_address.trim()))
}

fn line_text(waiting: &[NewSender]) -> (String, String) {
    let mails: u32 = waiting.iter().map(|n| n.mails).sum();
    let names: Vec<&str> = waiting
        .iter()
        .take(NAMES)
        .map(|n| if n.name.is_empty() { n.address.as_str() } else { n.name.as_str() })
        .collect();
    (tr!("New senders ({mails})", mails = mails), names.join(", "))
}

impl Shell {
    /// Who waits in the open folder, asked again at every read of the list.
    pub(crate) fn find_new_senders(&self, store: &store::Store) -> Vec<NewSender> {
        let m = &self.settings.mail;
        let inbox = match &self.inbox_id {
            Some(id) if m.hold_new_senders && self.selected_folder.as_ref() == Some(id) => id,
            _ => return Vec::new(),
        };
        let since = new_since(m.hold_since, chrono::Utc::now().timestamp());
        let own = self.own_addresses(&self.active_id);
        let lists = [&own, &m.let_in, &m.trusted_senders, &m.verified_senders];
        // a address the settings do not keep can not be let in, so it never waits
        let known = |a: &str| {
            !settings::is_sender_address(a) || lists.iter().any(|l| l.iter().any(|x| x == a))
        };
        store.new_senders(inbox, since, known).unwrap_or_else(|e| {
            // better all mail in the list than a mail that nobody sees
            tracing::warn!("new senders not read: {e}");
            Vec::new()
        })
    }

    /// The inbox is open. A archive or pst folder comes in the list without a read of the
    /// cache, what was found for the inbox says nothing there.
    fn at_the_inbox(&self) -> bool {
        self.inbox_id.is_some() && self.selected_folder == self.inbox_id
    }

    pub(crate) fn new_senders_open(&self) -> bool {
        self.new_senders.open && self.at_the_inbox()
    }

    pub(crate) fn has_new_senders(&self) -> bool {
        !self.new_senders.waiting.is_empty() && self.at_the_inbox()
    }

    /// Has this mail its place in the list that is open: the inbox or the new senders.
    pub(crate) fn in_this_list(&self, m: &MessageSummary) -> bool {
        !self.has_new_senders()
            || is_from(&self.new_senders.waiting, m) == self.new_senders.open
    }

    /// The rows the cache gave for this list, also the ones that wait: for "is there more".
    pub(crate) fn rows_read(&self) -> usize {
        self.messages.len() + if self.at_the_inbox() { self.new_senders.left_out } else { 0 }
    }

    /// The line of Other without the mails that wait, they are not on that tab.
    pub(crate) fn other_line_of(&self, store: &store::Store, inbox: &str) -> Option<(u32, Vec<String>)> {
        let skip: Vec<&str> = self.new_senders.waiting.iter().map(|n| n.address.as_str()).collect();
        store.other_unread_without(inbox, &skip).ok().filter(|(n, _)| *n > 0)
    }

    /// To the list where this mail is, for a click on its notification.
    pub(crate) fn go_to_list_of(&mut self, m: &MessageSummary) {
        if !self.in_this_list(m) {
            self.new_senders.open = !self.new_senders.open;
            self.reload_from_store();
        }
    }

    pub(crate) fn show_new_senders(&mut self, open: bool, cx: &mut Context<Self>) {
        self.new_senders.open = open;
        self.selected_message = None;
        self.selection.clear();
        self.reload_from_store();
        cx.notify();
    }

    pub(crate) fn close_new_senders(&mut self) {
        self.new_senders.open = false;
    }

    /// The open mail is of somebody who waits: their address.
    pub(crate) fn picked_new_sender(&self) -> Option<String> {
        let m = self
            .selected()
            .filter(|m| self.has_new_senders() && !self.bulk() && is_from(&self.new_senders.waiting, m))?;
        Some(m.from_address.trim().to_ascii_lowercase())
    }

    /// "Let in": all mail of this sender in the inbox from now on.
    pub(crate) fn let_sender_in(&mut self, cx: &mut Context<Self>) {
        let Some(address) = self.picked_new_sender() else {
            self.notice = Some(tr!("Open a mail of a new sender first").into());
            return;
        };
        let add = address.clone();
        // in front: a full list drops the oldest, those are known by their mail already
        self.update_settings(move |s| s.mail.let_in.insert(0, add), cx);
        self.show_new_senders(self.new_senders.open, cx);
        self.notice = Some(tr!("Mail from {address} comes in the inbox now", address = address));
    }

    /// The line on top: how many wait and who. Open: the way back and the two choices.
    pub(crate) fn new_senders_line(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (title, who) = line_text(&self.new_senders.waiting);
        let open = self.new_senders.open;
        let hover = p.raised;
        let row = h_flex()
            .id("new-senders")
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.show_new_senders(!open, cx)))
            .child(div().flex_none().text_color(p.accent).child(if open {
                IconName::ArrowLeft
            } else {
                IconName::User
            }))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.accent)
                    .child(if open { tr!("Back to the inbox").to_owned() } else { title }),
            );
        if !open {
            return div().child(row.child(
                div().flex_1().min_w_0().truncate().text_sm().text_color(p.muted).child(who),
            ));
        }
        let none = self.picked_new_sender().is_none();
        div().child(
            row.child(div().flex_1())
                .child(
                    Button::new("new-sender-in")
                        .label(tr!("Let in"))
                        .small()
                        .primary()
                        .disabled(none)
                        .tooltip(tr!("Mail of this sender comes in the inbox from now on"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.let_sender_in(cx);
                        })),
                )
                .child(
                    Button::new("new-sender-block")
                        .label(tr!("Block"))
                        .small()
                        .outline()
                        .disabled(none)
                        .tooltip(tr!("Mail of this sender goes to Junk from now on"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.block_sender(cx);
                            cx.notify();
                        })),
                ),
        )
    }

    /// Settings > Mail: on or off.
    pub(crate) fn toggle_new_senders(&mut self, cx: &mut Context<Self>) {
        self.update_settings(
            |s| {
                s.mail.hold_new_senders = !s.mail.hold_new_senders;
                s.mail.hold_since = chrono::Utc::now().timestamp();
            },
            cx,
        );
        self.close_new_senders();
        self.reload_from_store();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waits(address: &str, name: &str, mails: u32) -> NewSender {
        NewSender { address: address.into(), name: name.into(), mails }
    }

    #[test]
    fn nobody_is_new_for_longer_than_a_month() {
        let day = 86_400;
        assert_eq!(new_since(100 * day, 101 * day), 100 * day);
        assert_eq!(new_since(100 * day, 200 * day), 170 * day);
        // a settings file without the date
        assert_eq!(new_since(0, 200 * day), 170 * day);
    }

    #[test]
    fn a_mail_is_in_one_of_the_two_lists() {
        let mail = |a: &str| MessageSummary { from_address: a.into(), ..Default::default() };
        let rows = vec![mail("Ann@x.example"), mail("bob@x.example"), mail("bob@x.example")];
        let mut n = NewSenders::default();
        assert_eq!(n.split(rows.clone()).len(), 3);
        n.show(vec![waits("ann@x.example", "Ann", 1)], false);
        assert_eq!((n.split(rows.clone()).len(), n.left_out), (2, 1));
        n.show(vec![waits("ann@x.example", "Ann", 1)], true);
        assert_eq!((n.split(rows).len(), n.left_out), (1, 2));
        // the last one is let in: the inbox again
        n.show(Vec::new(), true);
        assert!(!n.open);
    }

    #[test]
    fn the_line_counts_mails_and_names_three() {
        let w = [
            waits("a@x.example", "Ann", 2),
            waits("b@x.example", "", 1),
            waits("c@x.example", "Cas", 1),
            waits("d@x.example", "Dan", 1),
        ];
        assert_eq!(line_text(&w), ("New senders (5)".into(), "Ann, b@x.example, Cas".into()));
    }
}
