// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only
//! one "Account" button on top of pages that work per account, so you dont
//! have to leave settings to change the account first

use lang::tr;
use gpui::{Context, IntoElement as _, ParentElement as _, Styled as _};
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Sizable as _, h_flex};

use super::Section;
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// the row with the picker. `servers_only` leaves the imap/pop accounts out,
    /// for pages that only a Microsoft server can do
    pub(super) fn account_picker_row(
        &self,
        section: Section,
        servers_only: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let shown = self.active_id.clone();
        let accounts: Vec<(String, String)> = self
            .ordered_accounts()
            .into_iter()
            .filter(|id| id == &self.active_id || self.others.iter().any(|o| &o.id == id))
            .filter(|id| !servers_only || !self.is_local_account(id) || id == &shown)
            .map(|id| {
                let name = self.account_name_short(&id);
                (id, name)
            })
            .collect();
        // one account only: no choice, so no button either
        if accounts.len() < 2 {
            return gpui::div().into_any_element();
        }
        let this = cx.entity().downgrade();
        let button = Button::new(gpui::SharedString::from(format!("acct-pick-{section:?}")))
            .label(self.account_name_short(&shown))
            .icon(IconName::User)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = crate::ui::long_menu(menu);
                for (id, name) in &accounts {
                    let (t, id) = (this.clone(), id.clone());
                    let picked = id == shown;
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(picked).on_click(
                        move |_, window, cx| {
                            if picked {
                                return;
                            }
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| {
                                s.switch_account(&id, cx);
                                // the page loads its data again for the new account
                                s.open_section(section, window, cx);
                            });
                        },
                    ));
                }
                menu
            });
        h_flex()
            .items_center()
            .gap_2()
            .child(ui::caption(tr!("Account"), p))
            .child(button)
            .into_any_element()
    }
}
