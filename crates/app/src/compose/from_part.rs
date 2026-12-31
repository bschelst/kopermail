// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The From of a mail being written: the account itself or one of its other addresses
//! (Settings > Account, Send from). A reply starts from the address the mail came to,
//! like Thunderbird does with its identities.

use lang::tr;
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, div};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};

use super::ComposeView;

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

/// The menu of the From button: the account first, then its other addresses.
fn from_menu(
    menu: PopupMenu,
    this: &WeakEntity<ComposeView>,
    me: &str,
    senders: &[String],
    now: Option<&str>,
) -> PopupMenu {
    let pick = |label: &str, value: Option<String>, on: bool| {
        let this = this.clone();
        PopupMenuItem::new(label.to_owned()).checked(on).on_click(move |_, _, cx| {
            let _ = this.update(cx, |v, cx| {
                v.from = value.clone();
                cx.notify();
            });
        })
    };
    let mut menu = menu.item(pick(me, None, now.is_none()));
    for s in senders {
        let on = now.is_some_and(|n| settings::sender_address(n) == settings::sender_address(s));
        menu = menu.item(pick(s, Some(s.clone()), on));
    }
    menu
}

impl ComposeView {
    /// "From: ..." next to Send: plain text, or a menu when the account has other addresses.
    pub(super) fn sender_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.from.clone().unwrap_or_else(|| self.from_label.clone());
        if shown.is_empty() {
            return None;
        }
        let label = SharedString::from(tr!("From: {shown}", shown = shown));
        if self.senders.is_empty() {
            return Some(div().pl_3().text_sm().child(label).into_any_element());
        }
        let this = cx.entity().downgrade();
        let (me, senders, now) = (self.from_label.clone(), self.senders.clone(), self.from.clone());
        Some(
            div()
                .pl_1()
                .child(
                    Button::new("compose-from")
                        .label(label)
                        .small()
                        .ghost()
                        .dropdown_caret(true)
                        .tooltip(tr!("Send from an other address of this account"))
                        .dropdown_menu(move |menu, _, _| from_menu(menu, &this, &me, &senders, now.as_deref())),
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
