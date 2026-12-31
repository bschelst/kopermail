// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The right click menu of a folder and of a account.

use lang::tr;
use super::*;

/// Quiet an account in a menu: for a while, until tomorrow, for good, or not anymore.
pub(crate) trait PipeMute {
    fn pipe_mute(self, this: gpui::WeakEntity<Shell>, account: String, muted: bool) -> Self;
}

impl PipeMute for PopupMenu {
    fn pipe_mute(self, this: gpui::WeakEntity<Shell>, account: String, muted: bool) -> Self {
        use gpui_kit::component::menu::PopupMenuItem;
        let item = |label: &str, until: Option<fn() -> i64>| {
            let (t, a) = (this.clone(), account.clone());
            PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
                let a = a.clone();
                let until = until.map(|f| f());
                let _ = t.update(cx, |s, cx| s.set_account_mute(a, until, cx));
            })
        };
        if muted {
            return self.item(item(tr!("Notifications on again"), None).icon(IconName::Bell));
        }
        self.item(
            item(
                tr!("Quiet for 1 hour"),
                Some(|| chrono::Utc::now().timestamp() + 3600),
            )
            .icon(IconName::BellOff),
        )
        .item(
            item(
                tr!("Quiet for 8 hours"),
                Some(|| chrono::Utc::now().timestamp() + 8 * 3600),
            )
            .icon(IconName::BellOff),
        )
        .item(item(tr!("Quiet until tomorrow"), Some(tomorrow_morning)).icon(IconName::BellOff))
        .item(item(tr!("Quiet for good"), Some(|| 0)).icon(IconName::BellOff))
    }
}

/// The colour choices of an account in a menu, the current one checked.
/// Notifications and Colour of an account as two submenus, so the menu stays short.
pub(crate) trait AccountSubmenus {
    #[allow(clippy::too_many_arguments)]
    fn account_submenus(
        self,
        this: &gpui::WeakEntity<Shell>,
        account: &str,
        muted: bool,
        color: Option<u8>,
        hidden: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> Self;
}

impl AccountSubmenus for PopupMenu {
    fn account_submenus(
        self,
        this: &gpui::WeakEntity<Shell>,
        account: &str,
        muted: bool,
        color: Option<u8>,
        hidden: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> Self {
        let (t1, a1) = (this.clone(), account.to_owned());
        let (t2, a2) = (this.clone(), account.to_owned());
        let (t3, a3) = (this.clone(), account.to_owned());
        // only when something is hidden, else it is a empty submenu
        let menu = if hidden.is_empty() {
            self
        } else {
            self.submenu_with_icon(
                Some(IconName::EyeOff.into()),
                tr!("Hidden folders ({n})", n = hidden.len()),
                window,
                cx,
                move |m, _, _| m.pipe_hidden(t3.clone(), a3.clone(), &hidden),
            )
        };
        menu.submenu_with_icon(
            Some(IconName::BellOff.into()),
            tr!("Notifications"),
            window,
            cx,
            move |m, _, _| m.pipe_mute(t1.clone(), a1.clone(), muted),
        )
        .submenu_with_icon(
            Some(IconName::Paintbrush.into()),
            tr!("Color"),
            window,
            cx,
            move |m, _, _| m.pipe_colors(t2.clone(), a2.clone(), color),
        )
    }
}

/// The hidden folders of a account, a click shows one again.
trait PipeHidden {
    fn pipe_hidden(
        self,
        this: gpui::WeakEntity<Shell>,
        account: String,
        hidden: &[(String, String)],
    ) -> Self;
}

impl PipeHidden for PopupMenu {
    fn pipe_hidden(
        self,
        this: gpui::WeakEntity<Shell>,
        account: String,
        hidden: &[(String, String)],
    ) -> Self {
        use gpui_kit::component::menu::PopupMenuItem;
        let mut menu = self;
        for (id, name) in hidden {
            let (t, a, f) = (this.clone(), account.clone(), id.clone());
            menu = menu.item(
                PopupMenuItem::new(name.clone())
                    .icon(IconName::Eye)
                    .on_click(move |_, _, cx| {
                        let (a, f) = (a.clone(), f.clone());
                        let _ = t.update(cx, |s, cx| s.set_folder_hidden(a, f, false, cx));
                    }),
            );
        }
        if hidden.len() < 2 {
            return menu;
        }
        let (t, a) = (this, account);
        menu.separator()
            .item(PopupMenuItem::new(tr!("Show all")).on_click(move |_, _, cx| {
                let a = a.clone();
                let _ = t.update(cx, |s, cx| s.show_all_folders(a, cx));
            }))
    }
}

pub(crate) trait PipeColors {
    fn pipe_colors(
        self,
        this: gpui::WeakEntity<Shell>,
        account: String,
        current: Option<u8>,
    ) -> Self;
}

impl PipeColors for PopupMenu {
    fn pipe_colors(
        self,
        this: gpui::WeakEntity<Shell>,
        account: String,
        current: Option<u8>,
    ) -> Self {
        use gpui_kit::component::menu::PopupMenuItem;
        let item = |label: &str, color: Option<u8>| {
            let (t, a) = (this.clone(), account.clone());
            // a small box in the colour itself before the name, "No color" gets an
            // empty one with only its border
            let fill = color
                .and_then(|i| ACCOUNT_PALETTE.get(i as usize))
                .map(|(_, h, s, l)| gpui::hsla(*h, *s, *l, 1.));
            let text = SharedString::from(label.to_owned());
            PopupMenuItem::element(move |_, cx| {
                let border = crate::theme::palette(cx).border;
                gpui_kit::component::h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_sm()
                            .border_1()
                            .border_color(border)
                            .when_some(fill, |d, c| d.bg(c).border_color(c)),
                    )
                    .child(text.clone())
            })
            .checked(current == color)
            .on_click(move |_, _, cx| {
                let a = a.clone();
                let _ = t.update(cx, |s, cx| s.set_account_color(a, color, cx));
            })
        };
        let mut m = self.item(item(tr!("No color"), None));
        for (i, (name, ..)) in ACCOUNT_PALETTE.iter().enumerate() {
            m = m.item(item(lang::text(name), Some(i as u8)));
        }
        m
    }
}

impl Shell {
    /// The items that are only about this computer: offline and the own label. In the
    /// menu of every folder, also of an account in the background.
    pub(super) fn folder_local_items(
        menu: PopupMenu,
        account: String,
        id: String,
        this: gpui::WeakEntity<Shell>,
        (offline, labeled, hidable): (bool, bool, bool),
    ) -> PopupMenu {
        let (a1, i1, t1) = (account.clone(), id.clone(), this.clone());
        let (a2, i2, t2) = (account.clone(), id.clone(), this.clone());
        let (a3, i3, t3) = (account.clone(), id.clone(), this.clone());
        let menu = menu
            .item(
                {
                    // the menu draws the check only when there is no icon: off showed an
                    // empty spot, so a download icon when off and the check when on
                    let item = PopupMenuItem::new(tr!("Available offline"));
                    if offline {
                        item
                    } else {
                        item.icon(IconName::CloudDownload)
                    }
                }
                .checked(offline)
                .on_click(move |_, _, cx| {
                    let _ = t1.update(cx, |s, cx| {
                        s.toggle_offline(a1.clone(), i1.clone(), cx);
                        cx.notify();
                    });
                }),
            )
            .item(
                PopupMenuItem::new(tr!("Relabel..."))
                    .icon(IconName::Tag)
                    .on_click(move |_, window, cx| {
                        let _ = t2.update(cx, |s, cx| {
                            s.ask_relabel_folder(a2.clone(), i2.clone(), window, cx)
                        });
                    }),
            )
            // not for inbox, sent and the other well-known ones
            .when(hidable, |m| {
                m.item(
                    PopupMenuItem::new(tr!("Hide folder"))
                        .icon(IconName::EyeOff)
                        .on_click(move |_, _, cx| {
                            let _ = t3.update(cx, |s, cx| {
                                s.set_folder_hidden(a3.clone(), i3.clone(), true, cx)
                            });
                        }),
                )
            });
        if !labeled {
            return menu;
        }
        menu.item(
            PopupMenuItem::new(tr!("Reset label"))
                .icon(IconName::TagX)
                .on_click(move |_, _, cx| {
                    let _ = this.update(cx, |s, cx| {
                        s.set_folder_label(account.clone(), id.clone(), None, cx)
                    });
                }),
        )
    }

    // the menu builder of gpui gives menu, window and cx, the rest is what we know of the folder
    #[allow(clippy::too_many_arguments)]
    pub(super) fn folder_menu(
        menu: PopupMenu,
        id: String,
        this: gpui::WeakEntity<Shell>,
        account: String,
        local: (bool, bool, bool),
        info: &FolderMenuInfo,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        // no numbers on top: the Statistics item below shows them, twice was too much
        let local_id = id.clone();
        let local_this = this.clone();
        // inbox, sent and the other well-known ones: no rename, move or delete, like outlook
        // imap and pop can not rename, move or delete a folder yet: the server answered
        // "not available" and the user only saw an error, now the items are greyed
        let server_account = this
            .upgrade()
            .is_some_and(|s| s.read(cx).kind_of(&account).is_mail_server());
        let fixed = !local.2 || server_account;
        let (look_id, look_this, look_acct) = (id.clone(), this.clone(), account.clone());
        let (tab_id, tab_this, tab_acct) = (id.clone(), this.clone(), account.clone());
        let (right_id, right_this, right_acct) = (id.clone(), this.clone(), account.clone());
        let rights = this.upgrade().is_some_and(|s| s.read(cx).can_show_rights(&account));
        let item =
            |label: &'static str,
             icon: IconName,
             f: fn(&mut Shell, String, &mut Window, &mut Context<Shell>)| {
                let (id, this) = (id.clone(), this.clone());
                PopupMenuItem::new(label)
                    .icon(icon)
                    .on_click(move |_, window, cx| {
                        let id = id.clone();
                        let _ = this.update(cx, |s, cx| {
                            f(s, id, window, cx);
                            cx.notify();
                        });
                    })
            };
        menu.item(item(tr!("Sync now"), IconName::RefreshCw, |s, id, _, cx| {
            s.sync_one_folder(id, cx)
        }))
        .item(PopupMenuItem::new(tr!("Open in new tab")).icon(IconName::PanelTop).on_click(
            move |_, _, cx| {
                let _ = tab_this.update(cx, |s, cx| {
                    s.open_folder_tab(&tab_acct, tab_id.clone(), cx);
                    cx.notify();
                });
            },
        ))
        .separator()
        .item(item(
            tr!("New subfolder"),
            IconName::FolderPlus,
            |s, id, w, cx| s.begin_folder_edit(FolderEditTarget::New { parent: Some(id) }, w, cx),
        ))
        .item(
            item(tr!("Rename"), IconName::Pencil, |s, id, w, cx| {
                s.begin_folder_edit(FolderEditTarget::Rename { id }, w, cx)
            })
            .disabled(fixed),
        )
        .map(|m| Shell::folder_look_items(m, look_this, look_acct, look_id, fixed, window, cx))
        .separator()
        .map(|m| Shell::folder_local_items(m, account, local_id, local_this, local))
        .separator()
        // only the one that applies
        .item(item(
            if info.favorite {
                tr!("Remove from Favorites")
            } else {
                tr!("Add to Favorites")
            },
            IconName::Star,
            |s, id, _, cx| s.toggle_favorite(id, cx),
        ))
        .item(item(tr!("Statistics"), IconName::Info, |s, id, _, cx| {
            s.show_folder_stats(id, cx)
        }))
        .when(rights, |m| {
            m.item(PopupMenuItem::new(tr!("Permissions")).icon(IconName::Users).on_click(
                move |_, _, cx| {
                    let _ = right_this.update(cx, |s, cx| {
                        s.show_folder_rights(&right_acct, right_id.clone(), cx);
                        cx.notify();
                    });
                },
            ))
        })
        .item(item(
            tr!("Export to .mbox..."),
            IconName::Download,
            |s, id, _, cx| s.ask_mbox_folder(id, cx),
        ))
        .item(item(
            tr!("Mark all as read"),
            IconName::CheckCheck,
            |s, id, _, cx| s.mark_folder_read(id, cx),
        ))
        .item(item(tr!("Empty folder"), IconName::Eraser, |s, id, _, cx| {
            s.empty_folder(id, cx)
        }))
        .separator()
        .item(
            item(tr!("Delete folder"), IconName::Trash, |s, id, _, cx| {
                s.delete_folder(id, cx)
            })
            .disabled(fixed),
        )
    }

    /// "Statistics" of the folder menu: the numbers in a small window.
    pub(crate) fn show_folder_stats(&mut self, id: String, cx: &mut Context<Self>) {
        let found = match self.folders.iter().find(|f| f.id == id) {
            Some(f) => Some((self.store.clone(), self.folders.clone(), f.clone())),
            None => self.others.iter().find_map(|o| {
                o.folders
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| (o.store.clone(), o.folders.clone(), f.clone()))
            }),
        };
        let Some((store, folders, f)) = found else {
            return;
        };
        let card = self.folder_card_of(&store, &folders, &f);
        self.inform_card(card, cx);
    }
}
