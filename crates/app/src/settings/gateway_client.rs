// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Gateways: the name of this computer, the gateway shows it with the account.

use lang::{tk, tr};
use gpui::{Context, Div, ParentElement as _, Styled as _, div};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use settings::{MAX_CLIENT_NAME, clean_client_name};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const CAPTION: &str = tk!("The gateway shows this name with the account, so you can see which computer signs in. Empty: the name of the computer");

impl Shell {
    pub(super) fn client_name_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let own = self.settings.general.client_name.clone();
        // empty setting: show what goes to the gateway now, the host name
        let shown = if own.is_empty() {
            tr!("{name} (computer name)", name = self.settings.general.computer_name())
        } else {
            own
        };
        let control = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().text_sm().text_color(p.muted).child(shown))
            .child(
                Button::new("gateway-client-name")
                    .label(tr!("Change..."))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.ask_client_name(window, cx))),
            );
        ui::row(tr!("Name of this computer"), Some(lang::text(CAPTION)), control, p)
    }

    fn ask_client_name(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let now = self.settings.general.client_name.clone();
        let host = self.settings.general.computer_name();
        self.ask_text(
            tr!("Name of this computer"),
            lang::text(CAPTION),
            &host,
            tr!("Save"),
            |s, text, cx| {
                let name = clean_client_name(&text);
                s.update_settings(move |st| st.general.client_name = name, cx);
                s.notice = Some(tr!("Saved, the gateway shows it from the next connection").into());
            },
            window,
            cx,
        );
        self.check_dialog(|t| {
            if t.chars().count() > MAX_CLIENT_NAME {
                Err(tr!("At most {n} characters", n = MAX_CLIENT_NAME))
            } else {
                Ok(())
            }
        });
        if !now.is_empty() {
            self.prefill_dialog(now, window, cx);
        }
    }
}
