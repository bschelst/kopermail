// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The favorites on top of the folder pane.

use lang::tr;
use super::*;

impl Shell {
    /// Favorites: the chosen folders, of whatever account they are; none chosen: the
    /// inbox, sent and drafts of the first account. A switch of account does not change
    /// them, like outlook.
    pub(crate) fn favorite_ids(&self) -> Vec<String> {
        if let Some(list) = &self.settings.mail.favorites {
            let here: Vec<String> = list
                .iter()
                .filter(|id| self.favorite_folder(id).is_some())
                .cloned()
                .collect();
            if !here.is_empty() {
                return here;
            }
        }
        let ranks = if self.active_id == crate::accounts::PRIMARY {
            &self.folder_ranks
        } else {
            match self
                .others
                .iter()
                .find(|o| o.id == crate::accounts::PRIMARY)
            {
                Some(o) => &o.ranks,
                None => &self.folder_ranks,
            }
        };
        let by_rank = |r: u32| {
            ranks
                .iter()
                .find(|(_, n)| **n == r)
                .map(|(id, _)| id.clone())
        };
        [0, 2, 1].into_iter().filter_map(by_rank).collect()
    }

    /// The icon of a favorite: by the well-known ranks of its own account.
    fn favorite_icon(&self, owner: &str, f: &outlook_core::Folder) -> IconName {
        if owner == self.active_id {
            return self.folder_icon(&f.id, &f.name);
        }
        match self
            .others
            .iter()
            .find(|o| o.id == owner)
            .and_then(|o| o.ranks.get(&f.id))
        {
            Some(0) => IconName::Inbox,
            Some(1) => IconName::Pencil,
            Some(2) => IconName::Send,
            Some(3) => IconName::Trash,
            Some(4) => IconName::ShieldAlert,
            Some(5) => IconName::Archive,
            _ => icon_by_name(&f.name),
        }
    }

    /// A favorite folder and its account: the open one first, then the others.
    pub(crate) fn favorite_folder(&self, id: &str) -> Option<(String, outlook_core::Folder)> {
        if let Some(f) = self.folders.iter().find(|f| f.id == id) {
            return Some((self.active_id.clone(), f.clone()));
        }
        self.others.iter().find_map(|o| {
            o.folders
                .iter()
                .find(|f| f.id == id)
                .map(|f| (o.id.clone(), f.clone()))
        })
    }

    /// Is this folder id in one account only? Favorites look an id up in the open
    /// account first, so an id two accounts have (INBOX on imap) can not be told apart.
    pub(crate) fn favorite_id_unique(&self, id: &str) -> bool {
        let here = usize::from(self.folders.iter().any(|f| f.id == id));
        let there = self
            .others
            .iter()
            .filter(|o| o.folders.iter().any(|f| f.id == id))
            .count();
        here + there == 1
    }

    pub fn toggle_favorite(&mut self, id: String, cx: &mut Context<Self>) {
        // the favorites of the other accounts stay in the list, only this one changes
        let shown = self.favorite_ids();
        let mut list: Vec<String> = self
            .settings
            .mail
            .favorites
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| !shown.contains(f))
            .chain(shown.clone())
            .collect();
        if let Some(i) = list.iter().position(|f| *f == id) {
            list.remove(i);
        } else {
            list.push(id);
        }
        self.update_settings(|s| s.mail.favorites = Some(list), cx);
        cx.notify();
    }

    pub(super) fn favorites_section(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = v_flex().child(div().child(self.section_header(
            "fav-head",
            tr!("Favorites").into(),
            self.favorites_open,
            |s| s.favorites_open = !s.favorites_open,
            p,
            cx,
        )));
        if !self.favorites_open {
            return col;
        }
        if self.has_more_accounts() && self.settings.general.combined_inbox {
            // all accounts in one list, like outlook's "All inboxes"
            let on = self.selected_folder.as_deref() == Some(crate::accounts::ALL_INBOXES);
            let hover = p.raised;
            let row = h_flex()
                .id("all-inboxes")
                .gap_2()
                .pl(px(FAV_INSET - 2.))
                .pr_4()
                .py_0p5()
                .cursor_pointer()
                .map(|d| super::super::folder_pick::row_look(d, on, p))
                // the picked one keeps its colour under the mouse too
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_folder(crate::accounts::ALL_INBOXES.to_owned());
                    this.reload_from_store();
                    cx.notify();
                }))
                .child(div().text_color(p.muted).child(IconName::Inbox))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(self.combined_title()),
                );
            // with groups: a right click picks which group it shows, or all of them
            col = if self.settings.account_groups.is_empty() {
                col.child(row)
            } else {
                let this = cx.entity().downgrade();
                let picks: Vec<(Option<String>, String)> =
                    std::iter::once((None, tr!("All groups").to_owned()))
                        .chain(
                            self.settings
                                .account_groups
                                .groups
                                .iter()
                                .map(|g| (Some(g.id.clone()), g.name.clone())),
                        )
                        .collect();
                let now = self
                    .settings
                    .account_groups
                    .combined_group()
                    .map(|g| g.id.clone());
                // a visible picker on the row, like the calendar's "Groups" button; the
                // same menu still opens on a right click
                let (this2, picks2, now2) = (this.clone(), picks.clone(), now.clone());
                let picker = Button::new("all-inboxes-group")
                    .icon(IconName::Users)
                    .xsmall()
                    .ghost()
                    .tooltip(tr!("Which account group All inboxes shows"))
                    .dropdown_menu(move |menu, _, _| {
                        picks2.iter().fold(menu, |menu, (id, name)| {
                            let (t, pick) = (this2.clone(), id.clone());
                            menu.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(*id == now2)
                                    .on_click(move |_, _, cx| {
                                        let pick = pick.clone();
                                        let _ = t.update(cx, |s, cx| s.combine_group(pick, cx));
                                    }),
                            )
                        })
                    });
                // on the right, where the counts of the other rows are
                col.child(row.child(div().flex_1()).child(picker).context_menu(
                    move |menu, _, _| {
                        picks.iter().fold(menu, |menu, (id, name)| {
                            let (t, pick) = (this.clone(), id.clone());
                            menu.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(*id == now)
                                    .on_click(move |_, _, cx| {
                                        let pick = pick.clone();
                                        let _ = t.update(cx, |s, cx| s.combine_group(pick, cx));
                                    }),
                            )
                        })
                    },
                ))
            };
        }
        for (i, id) in self.favorite_ids().into_iter().enumerate() {
            let Some((owner, f)) = self.favorite_folder(&id) else {
                continue;
            };
            // a picked group: only the favorites of its accounts
            if !self.in_group_scope(&owner) {
                continue;
            }
            // a hidden folder (or one under a hidden parent) is out of the favorites too
            if !self.is_folder_shown(&owner, &f.id) {
                continue;
            }
            let f = &f;
            let selected = super::super::folder_pick::row_selected(
                self.selected_folder.as_deref(),
                self.folder_from_fav,
                self.search_results.is_some(),
                &f.id,
                super::super::folder_pick::RowPlace::Favorite,
            );
            let hover = p.raised;
            let open_id = f.id.clone();
            let drop_id = f.id.clone();
            let menu_id = f.id.clone();
            let this = cx.entity().downgrade();
            let accent = p.accent;
            let tip = self.folder_row_tip(&owner, f, FAV_INSET + ROW_PARTS_W);
            let fav_owner = owner.clone();
            let local = (
                self.is_offline(&owner, &f.id),
                self.has_folder_label(&owner, &f.id),
                self.can_hide_folder(&owner, &f.id),
            );
            // a favorite here, so its menu offers the remove
            let menu_info = FolderMenuInfo { favorite: true };
            col = col.child(
                h_flex()
                    .id(("fav", i))
                    .justify_between()
                    .gap_2()
                    // full width like the tree rows, the section has no side padding
                    // for its rows; the 2 px bar takes part of the left inset
                    .pl(px(FAV_INSET - 2.))
                    .pr_4()
                    .py_0p5()
                    .cursor_pointer()
                    .map(|d| super::super::folder_pick::row_look(d, selected, p))
                    // the picked one keeps its colour under the mouse too
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .drag_over::<super::super::drag::DraggedMails>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.25))
                    })
                    .on_drop({
                        let owner = owner.clone();
                        cx.listener(move |this, d: &super::super::drag::DraggedMails, _, cx| {
                            // mail moves within one mailbox only
                            if owner == this.active_id {
                                this.drop_mails(d, drop_id.clone(), cx);
                            } else {
                                this.notice = Some(
                                    tr!("Mail can only move to a folder of the same account").into(),
                                );
                                cx.notify();
                            }
                        })
                    })
                    .on_click({
                        let owner = owner.clone();
                        cx.listener(move |this, _, _, cx| {
                            this.open_folder_of(&owner, open_id.clone(), cx);
                            this.folder_from_fav = true;
                        })
                    })
                    // the same menu as in the tree, remove from favorites is in it
                    .map(|d| name_tooltip(d, tip))
                    .context_menu(move |menu, window, cx| {
                        Shell::folder_menu(
                            menu,
                            menu_id.clone(),
                            this.clone(),
                            fav_owner.clone(),
                            local,
                            &menu_info,
                            window,
                            cx,
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(self.folder_tint(&owner, &f.id, p))
                                    .child(self.favorite_icon(&owner, f)),
                            )
                            .child(div().truncate().child(f.name.clone())),
                    )
                    .children(self.folder_count(&owner, f, p)),
            );
        }
        col
    }
}
