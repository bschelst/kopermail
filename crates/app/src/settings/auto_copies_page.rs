// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Account, Automatic Cc and Bcc: addresses put on every new mail, reply and
//! forward of the open account when the compose opens. One per line, for all kinds of
//! accounts.

use lang::{tr, trn};
use gpui::{
    AppContext as _, Context, Div, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// The two boxes of the open account, filled with what is saved.
    pub(crate) fn open_auto_copies(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let saved = self
            .settings
            .mail
            .auto_copies
            .get(&self.active_id)
            .cloned()
            .unwrap_or_default();
        let make = |text: String,
                    hint: &'static str,
                    window: &mut gpui::Window,
                    cx: &mut Context<Self>| {
            let area = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder(hint)
            });
            area.update(cx, |st, cx| st.set_value(text, window, cx));
            area
        };
        let cc = make(saved.cc.join("\n"), tr!("Team <team@example.com>"), window, cx);
        let bcc = make(saved.bcc.join("\n"), "archive@example.com", window, cx);
        self.auto_copy_areas = Some((self.active_id.clone(), cc, bcc));
    }

    fn save_auto_copies(&mut self, cx: &mut Context<Self>) {
        let Some((id, cc, bcc)) = &self.auto_copy_areas else {
            return;
        };
        let (copies, bad) =
            settings::parse_auto_copies(&cc.read(cx).value(), &bcc.read(cx).value());
        let n = copies.cc.len() + copies.bcc.len();
        let id = id.clone();
        self.update_settings(
            move |st| {
                if copies.is_empty() {
                    st.mail.auto_copies.remove(&id);
                } else {
                    st.mail.auto_copies.insert(id, copies);
                }
            },
            cx,
        );
        let saved = match n {
            0 => tr!("No automatic copies").to_owned(),
            n => trn!(n, "{n} automatic copy saved", "{n} automatic copies saved"),
        };
        let note = match bad {
            0 => saved,
            b => tr!(
                "{saved}, {n} left out: one good address per line, each one time, at most {max} per box",
                saved = saved,
                n = b,
                max = settings::MAX_AUTO_COPIES
            ),
        };
        self.copies_note = Some(note.clone());
        self.notice = Some(note);
        cx.notify();
    }

    pub(super) fn auto_copies_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((account, cc, bcc)) = &self.auto_copy_areas else {
            return div();
        };
        let account = self.account_name(account);
        let label = |t: &'static str| div().text_sm().text_color(p.muted).child(t);
        v_flex()
            .gap_2()
            .child(ui::section_title(tr!("Automatic Cc and Bcc"), p))
            .child(ui::caption(
                tr!(
                    "Addresses that go on every new mail, reply and forward of {account}, one \
                     per line. They show in Cc and Bcc when the mail opens, take one out there \
                     for a single mail. Read receipts and answers on invitations get none.", account = account
                ),
                p,
            ))
            .child(label(tr!("Cc")))
            .child(Textarea::new(cc))
            .child(label(tr!("Bcc")))
            .child(Textarea::new(bcc))
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    .when_some(
                        self.notice
                            .clone()
                            .filter(|n| self.copies_note.as_ref() == Some(n)),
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
                        Button::new("auto-copies-save")
                            .label(tr!("Save copies"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_auto_copies(cx))),
                    ),
            )
    }
}
