// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The account menu in the top right corner.

use lang::tr;
use super::*;

/// What the menu needs to draw the avatar again, the menu builds lazily.
#[derive(Clone)]
pub(super) struct BigAvatar {
    pub(super) name: String,
    pub(super) photo: Option<Arc<super::super::avatar::Pic>>,
    pub(super) scale: f32,
}

/// Like the account card of outlook web: photo, name, address, account page, sign out
/// and another account.
pub(super) fn account_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    name: &str,
    addr: &str,
    others: &[(String, String)],
    big: BigAvatar,
    page: Option<&'static str>,
    this: gpui::WeakEntity<Shell>,
) -> gpui_kit::component::menu::PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    let (n, a) = (name.to_owned(), addr.to_owned());
    let header = PopupMenuItem::element(move |_, _| {
        let pic = super::super::avatar::avatar(&big.name, big.photo.clone(), 64., big.scale);
        h_flex().gap_3().py_2().items_center().child(pic).child(
            v_flex()
                .max_w(crate::theme::spx(220.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate()
                        .child(n.clone()),
                )
                .child(div().text_xs().truncate().child(a.clone())),
        )
    });
    let sign_out = this.clone();
    let manage = this.clone();
    let add = this.clone();
    let mut menu = crate::ui::long_menu(menu).min_w(crate::theme::spx(300.)).item(header).separator();
    if !others.is_empty() {
        menu = menu.label(tr!("Other accounts"));
        // only the name, no unread count: those big numbers said nothing usefull
        for (id, label) in others {
            let (t, id) = (this.clone(), id.clone());
            menu = menu.item(
                PopupMenuItem::new(label.clone())
                    .icon(gpui_kit::assets::IconName::User)
                    .on_click(move |_, _, cx| {
                        let _ = t.update(cx, |s, cx| {
                            s.switch_account(&id, cx);
                            // the calendar has no account box of his own anymore: load the new one here
                            if s.view == crate::state::View::Calendar {
                                s.open_calendar(cx);
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        menu = menu.separator();
    }
    menu.when_some(page, |m, url| {
        m.item(
            PopupMenuItem::new(tr!("View account"))
                .icon(gpui_kit::assets::IconName::ExternalLink)
                .on_click(move |_, _, cx| cx.open_url(url)),
        )
    })
    .item(
        PopupMenuItem::new(tr!("Add account"))
            .icon(gpui_kit::assets::IconName::Plus)
            .on_click(move |_, _, cx| {
                let _ = add.update(cx, |s, cx| s.add_account_asking(cx));
            }),
    )
    .item(
        PopupMenuItem::new(tr!("Manage accounts"))
            .icon(gpui_kit::assets::IconName::Settings)
            .on_click(move |_, window, cx| {
                let _ = manage.update(cx, |s, cx| {
                    s.open_section(crate::settings::Section::Account, window, cx);
                    cx.notify();
                });
            }),
    )
    .separator()
    .item(
        PopupMenuItem::new(tr!("Sign out"))
            .icon(gpui_kit::assets::IconName::LogOut)
            .on_click(move |_, _, cx| {
                let _ = sign_out.update(cx, |s, cx| {
                    s.sign_out();
                    cx.notify();
                });
            }),
    )
}

/// The web page "View account" opens. None for imap: there is no such page.
pub(crate) fn account_page(kind: &settings::AccountKind) -> Option<&'static str> {
    match kind {
        settings::AccountKind::Microsoft => Some(WORK_ACCOUNT_URL),
        // a shared mailbox has no sign-in, its page is the one of the work account
        settings::AccountKind::Shared { .. } => Some(WORK_ACCOUNT_URL),
        settings::AccountKind::Personal => Some(PERSONAL_ACCOUNT_URL),
        settings::AccountKind::Imap { .. } | settings::AccountKind::Pop { .. } => None,
    }
}
