// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Account, Send from: the other From addresses of the open account, one
//! per line. The From button of a new mail offers them. Only for accounts that send
//! over smtp (imap, pop3, Gmail), outlook sends from the mailbox itself.

use lang::{tr, trn};
use gpui::{
    AppContext as _, Context, Div, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// The box of the open account, filled with what is saved.
    pub(crate) fn open_send_from(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let saved = self
            .settings
            .mail
            .send_from
            .get(&self.active_id)
            .map(|l| settings::senders_text(l))
            .unwrap_or_default();
        let area = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder(tr!("Info desk <info@example.com>"))
        });
        area.update(cx, |st, cx| st.set_value(saved, window, cx));
        self.send_from_area = Some((self.active_id.clone(), area));
    }

    fn save_send_from(&mut self, cx: &mut Context<Self>) {
        let Some((id, area)) = &self.send_from_area else {
            return;
        };
        let (list, bad) = settings::parse_senders(&area.read(cx).value());
        let n = list.len();
        let id = id.clone();
        self.update_settings(
            move |st| {
                if list.is_empty() {
                    st.mail.send_from.remove(&id);
                } else {
                    st.mail.send_from.insert(id, list);
                }
            },
            cx,
        );
        let saved = match n {
            0 => tr!("No other From addresses").to_owned(),
            n => trn!(n, "{n} From address saved", "{n} From addresses saved"),
        };
        let note = match bad {
            0 => saved,
            b => tr!(
                "{saved}, {n} left out: one good address per line, each one time, at most {max}",
                saved = saved, n = b, max = settings::MAX_SENDERS
            ),
        };
        self.senders_note = Some(note.clone());
        self.notice = Some(note);
        cx.notify();
    }

    pub(super) fn send_from_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((id, area)) = &self.send_from_area else {
            return div();
        };
        // a Microsoft account sends from its mailbox, an other From only works over smtp
        if !self.is_local_account(id) {
            return div();
        }
        let who = self
            .own_addresses(id)
            .into_iter()
            .next()
            // the main account also before its session is there
            .or_else(|| {
                (id == crate::accounts::PRIMARY)
                    .then(|| self.settings.general.account.clone())
                    .flatten()
            })
            .unwrap_or_else(|| tr!("the open account").to_owned());
        v_flex()
            .gap_2()
            .child(ui::section_title(tr!("Send from"), p))
            .child(ui::caption(
                tr!(
                    "Other From addresses of {who}, one per line, like an alias of your mail box. \
                     A new mail has them under its From button, a reply starts from the address \
                     the mail came to. The mail server must allow the address, \
                     Gmail needs it under Send mail as.", who = who
                ),
                p,
            ))
            .child(gpui_kit::component::input::Textarea::new(area))
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    .when_some(
                        self.notice.clone().filter(|n| self.senders_note.as_ref() == Some(n)),
                        |d, n| {
                            d.child(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(SharedString::from(n)),
                            )
                        },
                    )
                    .child(
                        Button::new("send-from-save")
                            .label(tr!("Save addresses"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_send_from(cx))),
                    ),
            )
    }
}
