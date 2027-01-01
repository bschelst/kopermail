// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! No account at all yet (onboarding closed with Later): one clear page in the mail
//! list with the logo and a big button to add an account, not a row of loose hints.

use lang::tr;
use gpui::{Context, IntoElement as _, ParentElement, Styled, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

const LOGO: f32 = 72.;

impl Shell {
    /// Nothing to show mail of: the first account never used and none added.
    pub(crate) fn no_account(&self) -> bool {
        self.primary_unused() && self.settings.accounts.is_empty()
    }

    /// The middle of the mail list when there is no account.
    pub(crate) fn no_account_state(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        v_flex()
            .size_full()
            .min_h(px(360.))
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(gpui::img(crate::ui::app_logo()).size(px(LOGO)))
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(tr!("No account yet")),
            )
            .child(
                div()
                    .max_w(crate::theme::spx(320.))
                    .text_sm()
                    .text_center()
                    .text_color(p.muted)
                    .child(tr!("Add a Microsoft 365, Outlook.com or IMAP account to see your mail here.")),
            )
            .child(
                Button::new("no-account-add")
                    .icon(IconName::Plus)
                    .label(tr!("Add an account"))
                    .large()
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.onboarding = true;
                        cx.notify();
                    }))
                    .into_any_element(),
            )
    }
}
