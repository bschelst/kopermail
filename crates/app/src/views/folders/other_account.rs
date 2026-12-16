// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The folders of a account that is not the open one.

use super::*;

impl Shell {
    /// The lines of the other accounts above (`before`) or under the open one; a click
    /// makes that one the open account.
    /// search in the folders of an account that is not open: it opens it, then the box
    fn other_filter_button(&self, i: usize, account: &str, cx: &mut Context<Self>) -> Button {
        let id = account.to_owned();
        Button::new(("other-filter", i))
            .icon(IconName::Funnel)
            .xsmall()
            .ghost()
            .tooltip("Filter folders")
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.switch_account(&id, cx);
                this.tree_open = true;
                this.folder_filter_open = true;
                this.folder_filter.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            }))
    }

    /// a new folder in an account that is not open: it opens it, then the name field
    fn other_new_folder_button(&self, i: usize, account: &str, cx: &mut Context<Self>) -> Button {
        let id = account.to_owned();
        Button::new(("other-new-folder", i))
            .icon(IconName::Plus)
            .xsmall()
            .ghost()
            .tooltip("New folder")
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.switch_account(&id, cx);
                this.tree_open = true;
                this.begin_folder_edit(FolderEditTarget::New { parent: None }, window, cx);
            }))
    }

    pub(super) fn other_account_rows(
        &self,
        account: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut rows = Vec::new();
        // `i` is the index in others, for the element ids
        let Some((i, o)) = self
            .others
            .iter()
            .enumerate()
            .find(|(_, o)| o.id == account)
        else {
            return rows;
        };
        {
            let open = self.others_open.contains(&o.id);
            let muted_line = self
                .settings
                .general
                .is_muted(&o.id, chrono::Utc::now().timestamp());
            let id = o.id.clone();
            let unread = o.unread_count;
            let hover = p.raised;
            let state = match &o.session {
                outlook_core::SessionState::NeedsSignIn => " (sign in)",
                outlook_core::SessionState::Starting => " (starting)",
                outlook_core::SessionState::OpeningSignIn => " (opening sign-in)",
                outlook_core::SessionState::Failed(_) => " (stopped)",
                _ => "",
            };
            // busy: starting, waiting for the sign-in or syncing, a spinner says so
            let busy = o.syncing
                || matches!(
                    o.session,
                    outlook_core::SessionState::Starting
                        | outlook_core::SessionState::OpeningSignIn
                        | outlook_core::SessionState::NeedsSignIn
                );
            rows.push(
                h_flex()
                    .id(("other-account", i))
                    // its facts on hover, like the open account has
                    .tooltip(self.account_tip(o, p))
                    .tooltip_show_delay(INFO_CARD_DELAY)
                    // the same place as the line of the open account
                    .pl_4()
                    .pr_2()
                    .pt_2()
                    .pb_1()
                    .gap_2()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    // the line folds its tree, like outlook; a folder in it opens that account
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.others_open.remove(&id) {
                            this.others_open.insert(id.clone());
                        }
                        cx.notify();
                    }))
                    .context_menu({
                        let this = cx.entity().downgrade();
                        let (again, rm, label) = (
                            o.id.clone(),
                            o.id.clone(),
                            self.custom_label(&o.id).unwrap_or_else(|| o.label()),
                        );
                        let current = self.account_color_index(&o.id);
                        let muted = self
                            .settings
                            .general
                            .is_muted(&o.id, chrono::Utc::now().timestamp());
                        let offline_now = self.account_offline(&o.id);
                        let hidden = self.hidden_folder_names(&o.id);
                        move |menu, window, cx| {
                            let offline_item = crate::offline::account_offline_item(
                                this.clone(),
                                again.clone(),
                                offline_now,
                            );
                            let (a, b) = (this.clone(), this.clone());
                            let (again, rm, label) = (again.clone(), rm.clone(), label.clone());
                            let colored = rm.clone();
                            let (r1, r2) = (this.clone(), this.clone());
                            let (n1, n2) = (again.clone(), again.clone());
                            menu.item(
                                gpui_kit::component::menu::PopupMenuItem::new("Rename...")
                                    .icon(IconName::Pencil)
                                    .on_click(move |_, window, cx| {
                                        let id = n1.clone();
                                        let _ = r1.update(cx, |s, cx| {
                                            s.ask_rename_account(id, window, cx)
                                        });
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new("Reset name")
                                    .icon(IconName::RotateCcw)
                                    .on_click(move |_, _, cx| {
                                        let id = n2.clone();
                                        let _ = r2
                                            .update(cx, |s, cx| s.set_account_label(id, None, cx));
                                    }),
                            )
                            .separator()
                            .item({
                                let (t, id) = (this.clone(), again.clone());
                                gpui_kit::component::menu::PopupMenuItem::new(
                                    "Export account to .mbox...",
                                )
                                .icon(IconName::Download)
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    let _ = t.update(cx, |s, cx| s.ask_mbox_account(id, cx));
                                })
                            })
                            .item(offline_item)
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new("Sign in again")
                                    .icon(IconName::User)
                                    .on_click(move |_, _, cx| {
                                        let _ = a.update(cx, |s, cx| s.sign_in_again(&again, cx));
                                    }),
                            )
                            .item(
                                gpui_kit::component::menu::PopupMenuItem::new("Remove account")
                                    .icon(IconName::Trash)
                                    .on_click(move |_, _, cx| {
                                        let (id, label) = (rm.clone(), label.clone());
                                        let _ = b.update(cx, |s, cx| {
                                            let text = s.remove_account_question(&id);
                                            s.ask(
                                                format!("Remove {label}?"),
                                                text,
                                                "Remove",
                                                true,
                                                move |s, cx| s.remove_account(id, cx),
                                                cx,
                                            );
                                            cx.notify();
                                        });
                                    }),
                            )
                            .separator()
                            .account_submenus(
                                &this,
                                &colored,
                                muted,
                                current,
                                hidden.clone(),
                                window,
                                cx,
                            )
                        }
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .child(div().text_color(p.muted).child(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            }))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "{}{state}",
                                        self.custom_label(&o.id).unwrap_or_else(|| o.label())
                                    )),
                            )
                            .children(super::super::status_accounts::signed_out_icon(&o.session, p))
                            .when(muted_line, |d| d.children(self.mute_badge(&o.id, p)))
                            .when(busy, |d| {
                                d.child(
                                    gpui_kit::component::spinner::Spinner::new()
                                        .color(p.accent)
                                        .xsmall(),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .when(unread > 0, |d| {
                                d.child(
                                    div()
                                        .text_sm()
                                        .text_color(p.accent)
                                        .child(unread.to_string()),
                                )
                            })
                            // the same buttons as the open account has, they open this one first
                            .child(self.other_filter_button(i, &o.id, cx))
                            .child(self.other_new_folder_button(i, &o.id, cx)),
                    )
                    .into_any_element(),
            );
            if open {
                rows.extend(self.other_tree(o, p, cx));
            }
        }
        rows
    }

    /// The folder tree of an account that is not the open one: the same look, folding
    /// with the same arrows; a click switches to that account and opens the folder.
    fn other_tree(
        &self,
        o: &crate::accounts::AccountRt,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        // without the hidden folders of this account
        let shown = self.shown_folders(&o.id);
        let rows = tree_ordered(&shown, self.settings.general.folder_order_of(&o.id));
        let mut out = Vec::new();
        let mut hidden_below: Option<usize> = None;
        for (i, (depth, f)) in rows.iter().enumerate() {
            if let Some(d) = hidden_below {
                if *depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let collapsed = self.collapsed.contains(&f.id);
            if collapsed {
                hidden_below = Some(*depth);
            }
            let has_kids = rows.get(i + 1).is_some_and(|(d, _)| d > depth);
            let icon = match o.ranks.get(&f.id) {
                Some(0) => IconName::Inbox,
                Some(1) => IconName::Pencil,
                Some(2) => IconName::Send,
                Some(3) => IconName::Trash,
                Some(4) => IconName::ShieldAlert,
                Some(5) => IconName::Archive,
                _ => icon_by_name(self.real_folder_name(&o.id, &f.id).unwrap_or(&f.name)),
            };
            let (acct, folder, toggle_id) = (o.id.clone(), f.id.clone(), f.id.clone());
            let hover = p.raised;
            let slot = div()
                .w(px(18.))
                .h(px(18.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            let arrow = if has_kids {
                slot.id(SharedString::from(format!("ofold-{}-{i}", o.id)))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(move |s| s.bg(hover))
                    .child(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.collapsed.remove(&toggle_id) {
                            this.collapsed.insert(toggle_id.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                slot.into_any_element()
            };
            let tip = self.folder_row_tip(&o.id, f, 24. + INDENT * *depth as f32 + ROW_PARTS_W);
            let local = (
                self.is_offline(&o.id, &f.id),
                self.has_folder_label(&o.id, &f.id),
                self.can_hide_folder(&o.id, &f.id),
            );
            let (menu_acct, menu_id, menu_this) =
                (o.id.clone(), f.id.clone(), cx.entity().downgrade());
            // favorites keep a bare folder id, only one that no other account has
            // points to this folder for sure
            let fav = self.favorite_id_unique(&f.id).then(|| {
                let on = self.favorite_ids().contains(&f.id);
                (on, f.id.clone(), cx.entity().downgrade())
            });
            out.push(
                name_tooltip(
                    div()
                        .id(SharedString::from(format!("ofolder-{}-{i}", o.id)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .pl(px(24. + INDENT * *depth as f32))
                        .pr_4()
                        .py_0p5()
                        .border_l_2()
                        .border_color(gpui::transparent_black())
                        .text_color(if f.unread > 0 { p.text } else { p.muted })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_folder_of(&acct, folder.clone(), cx);
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .min_w_0()
                                .child(arrow)
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(self.folder_tint(&o.id, &f.id, p))
                                        .child(icon),
                                )
                                .child(div().truncate().child(SharedString::from(f.name.clone()))),
                        )
                        .children(self.folder_count(&o.id, f, p)),
                    tip,
                )
                .context_menu(move |menu, _, _| {
                    let menu = Shell::folder_local_items(
                        menu,
                        menu_acct.clone(),
                        menu_id.clone(),
                        menu_this.clone(),
                        local,
                    );
                    match fav.clone() {
                        Some((on, id, this)) => menu.separator().item(
                            PopupMenuItem::new(if on {
                                "Remove from Favorites"
                            } else {
                                "Add to Favorites"
                            })
                            .icon(IconName::Star)
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                let _ = this.update(cx, |s, cx| s.toggle_favorite(id, cx));
                            }),
                        ),
                        None => menu,
                    }
                })
                .into_any_element(),
            );
        }
        out.push(self.search_folders_section(&o.id, p, cx));
        out
    }

    /// A folder of any account: that account becomes the open one first (in the
    /// background, the pane stays as it is), then the folder opens.
    pub(crate) fn open_folder_of(&mut self, account: &str, folder: String, cx: &mut Context<Self>) {
        if account != self.active_id {
            self.switch_account(account, cx);
        }
        self.select_folder(folder);
        self.fill_short_list(cx);
        cx.notify();
    }
}
