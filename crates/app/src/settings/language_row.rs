// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Regional: the language of the texts on the screen.

use gpui::{Context, IntoElement};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use lang::tr;

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    pub(super) fn language_row(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ui::row(
            tr!("Language"),
            Some(tr!("What is not translated yet shows in English")),
            self.language_pick(cx),
            p,
        )
    }

    /// The languages by their own name, so you find yours back in a language you can't read.
    fn language_pick(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let now = self.settings.general.language.clone();
        let name = |code: &str| lang::languages().iter().find(|l| l.code == code).map(|l| l.name);
        let label = now.as_deref().and_then(name).unwrap_or(tr!("Same as the computer"));
        let this = cx.entity().downgrade();
        Button::new("language")
            .outline()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let own = std::iter::once((None, tr!("Same as the computer")));
                let all = lang::languages().iter().map(|l| (Some(l.code), l.name));
                own.chain(all).fold(menu, |menu, (code, name)| {
                    let this = this.clone();
                    menu.item(PopupMenuItem::new(name).checked(now.as_deref() == code).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |s, cx| {
                            s.update_settings(|st| st.general.language = code.map(str::to_owned), cx);
                        });
                    }))
                })
            })
    }
}
