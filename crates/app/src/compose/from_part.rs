// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The From of a mail being written: an account or one of its other addresses
//! (Settings > Account, Send from). A reply starts from the address the mail came to,
//! like Thunderbird does with its identities.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Side, Sizable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};

use super::ComposeView;
use super::switch_account::SendAccount;

/// The other address of the account the original mail was sent to, for its reply.
pub(super) fn sender_for_reply(senders: &[String], to: &[String], cc: &[String]) -> Option<String> {
    let got: Vec<String> = to.iter().chain(cc).map(|r| settings::sender_address(r)).collect();
    senders
        .iter()
        .find(|s| got.contains(&settings::sender_address(s)))
        .cloned()
}

/// A From of a saved mail, only when it is still one of the addresses of the account:
/// one taken out of the settings goes back to the account itself.
pub(super) fn known_sender(senders: &[String], from: Option<&str>) -> Option<String> {
    let f = settings::sender_address(from?);
    senders.iter().find(|s| settings::sender_address(s) == f).cloned()
}

/// The menu of the From button: every account with its other addresses under it, the
/// icons in the colour of the account.
fn from_menu(
    menu: PopupMenu,
    this: &WeakEntity<ComposeView>,
    accounts: &[SendAccount],
    account: &str,
    now: Option<&str>,
) -> PopupMenu {
    // the tick at the right, left it would take the place of the icon
    let mut menu = menu.check_side(Side::Right);
    let pick = |a: &SendAccount, label: &str, value: Option<String>, on: bool| {
        let (this, id) = (this.clone(), a.id.clone());
        let icon = if value.is_some() { IconName::AtSign } else { IconName::Mail };
        let icon = Icon::new(icon).text_color(a.color);
        PopupMenuItem::new(label.to_owned()).icon(icon).checked(on).on_click(move |_, _, cx| {
            let _ = this.update(cx, |v, cx| v.switch_account(id.clone(), value.clone(), cx));
        })
    };
    for a in accounts {
        let here = a.id == account;
        menu = menu.item(pick(a, &a.me, None, here && now.is_none()));
        for s in &a.senders {
            let on = here && now.is_some_and(|n| settings::sender_address(n) == settings::sender_address(s));
            menu = menu.item(pick(a, s, Some(s.clone()), on));
        }
    }
    menu
}

impl ComposeView {
    /// "From: ..." next to Send: a menu with the accounts, plain text when there is only
    /// one address.
    pub(super) fn sender_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.from.clone().unwrap_or_else(|| self.from_label.clone());
        let accounts = self.shell.upgrade().map(|s| s.read(cx).accounts_to_send_from()).unwrap_or_default();
        let choices: usize = accounts.iter().map(|a| 1 + a.senders.len()).sum();
        if shown.is_empty() && choices < 2 {
            return None;
        }
        let label = SharedString::from(tr!("From: {shown}", shown = shown));
        if choices < 2 {
            return Some(div().pl_3().text_sm().child(label).into_any_element());
        }
        let this = cx.entity().downgrade();
        let (account, now) = (self.account.clone(), self.from.clone());
        let icon = if now.is_some() { IconName::AtSign } else { IconName::Mail };
        let color = accounts.iter().find(|a| a.id == account).map(|a| a.color);
        let icon = color.map(|c| Icon::new(icon).text_color(c));
        Some(
            div()
                .pl_1()
                .child(
                    Button::new("compose-from")
                        .when_some(icon, |b, i| b.icon(i))
                        .label(label)
                        .small()
                        .ghost()
                        .dropdown_caret(true)
                        .tooltip(tr!("Choose the account or address this mail goes from"))
                        .dropdown_menu(move |menu, _, _| from_menu(menu, &this, &accounts, &account, now.as_deref())),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_goes_from_the_address_it_came_to() {
        let senders = vec!["Info <info@example.com>".to_owned(), "sales@example.com".to_owned()];
        let to = vec!["Bart <bart@example.com>".to_owned()];
        let cc = vec!["SALES@example.com".to_owned()];
        assert_eq!(sender_for_reply(&senders, &to, &cc).as_deref(), Some("sales@example.com"));
        assert_eq!(sender_for_reply(&senders, &to, &[]), None);
    }

    #[test]
    fn a_saved_from_must_still_be_known() {
        let senders = vec!["Info <info@example.com>".to_owned()];
        assert_eq!(
            known_sender(&senders, Some("info@EXAMPLE.com")).as_deref(),
            Some("Info <info@example.com>")
        );
        assert_eq!(known_sender(&senders, Some("old@example.com")), None);
        assert_eq!(known_sender(&senders, None), None);
    }
}
