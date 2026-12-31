// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The title line of a mailbox, its tip and the counts behind a folder.

use lang::tr;
use super::*;

impl Shell {
    /// A header with an arrow that folds its part of the pane.
    pub(super) fn section_header(
        &self,
        id: &'static str,
        title: String,
        open: bool,
        toggle: fn(&mut Shell),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = p.raised;
        h_flex()
            .id(id)
            .flex_1()
            .min_w_0()
            .gap_1()
            .px_2()
            .py_0p5()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                cx.notify();
            }))
            .child(div().text_color(p.muted).child(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(
                div()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
    }

    /// The account header: the fold arrow, and on a right click the facts of the
    /// mailbox like outlook shows them.
    /// The account name over the folders: the signed in address, else the one stored
    /// from the last time, so it shows at start already like the cached folders do.
    pub(crate) fn mailbox_title(&self) -> String {
        if let Some(l) = self.custom_label(&self.active_id) {
            return l;
        }
        if let Some((n, a)) = self.account.as_ref().filter(|(_, a)| !a.is_empty()) {
            // the inside address of a personal account: the name instead
            if mail::is_internal_alias(a) {
                return format!("{n} (Outlook.com)");
            }
            return a.clone();
        }
        let stored = if self.active_id == crate::accounts::PRIMARY {
            self.settings.general.account.clone()
        } else {
            self.settings
                .accounts
                .iter()
                .find(|a| a.id == self.active_id)
                .map(|a| a.address.clone())
        };
        stored
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| tr!("Folders").into())
    }

    pub(super) fn mailbox_header(
        &self,
        id: &'static str,
        title: String,
        open: bool,
        toggle: fn(&mut Shell),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::component::menu::PopupMenuItem;
        // no "me" yet (signing in, or the plain demo): the own label of the account, so
        // the head of the menu is never only a empty circle
        let (name, addr) = match self.account.clone() {
            Some(a) => a,
            None if self.demo => ("Alex Morgan".into(), "you@example.com".into()),
            None => (
                self.custom_label(&self.active_id).unwrap_or_default(),
                String::new(),
            ),
        };
        let unread: u64 = self.folders.iter().map(|f| u64::from(f.unread)).sum();
        let counted = self.storage_stats;
        let store = self.store.clone();
        let folder_count = self.folders.len();
        // one word: the whole sync report (or error text) was noise in this small block
        let sync = match &self.sync {
            crate::sync::SyncStatus::Idle => tr!("not yet"),
            crate::sync::SyncStatus::Running => tr!("running"),
            crate::sync::SyncStatus::Done(_) => tr!("done"),
            crate::sync::SyncStatus::Failed(_) => tr!("failed"),
        };
        let photo = self.account_photo.clone();
        let scale = self.scale;
        let colors = super::super::menu_stats::Colors::of(p);
        let (text, muted) = (p.text, p.muted);
        // who the account is: avatar, name and address. The right click menu shows only
        // this, the numbers are under "Statistics" (the user did not want them on top)
        let who = move || {
            let shown = if name.is_empty() {
                addr.clone()
            } else {
                name.clone()
            };
            h_flex()
                .w_full()
                .min_w(crate::theme::spx(260.))
                .gap_3()
                .items_center()
                .child(crate::views::avatar::avatar(
                    &shown,
                    photo.clone(),
                    40.,
                    scale,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(crate::theme::spx(120.))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(text)
                                .truncate()
                                .child(shown.clone()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .truncate()
                                .child(addr.clone()),
                        ),
                )
        };
        let menu_who = who.clone();
        let head = move |_: &mut gpui::Window, _: &mut gpui::App| {
            // not counted yet (a fresh start): ask the cache now, only while the card
            // shows, and not when a sync holds it
            let stats = counted.or_else(|| store.try_lock().ok().and_then(|s| s.stats().ok()));
            // the head of the menu: who, then the numbers as label and value
            let rows: Vec<(&'static str, String)> = [
                Some((tr!("Folders"), folder_count.to_string())),
                Some((tr!("Unread"), unread.to_string())),
                stats.map(|s| (tr!("Cached mails"), s.messages.to_string())),
                stats.map(|s| (tr!("Full texts"), s.bodies.to_string())),
                Some((tr!("Last sync"), sync.to_owned())),
            ]
            .into_iter()
            .flatten()
            .collect();
            let grid = super::super::menu_stats::block(&rows, stats.map(|s| s.bytes), colors);
            v_flex()
                .min_w(crate::theme::spx(300.))
                .max_w(crate::theme::spx(TIP_MAX_W))
                .py_1()
                .gap_2()
                .child(who())
                .child(grid)
        };
        let this = cx.entity().downgrade();
        let add_this = this.clone();
        let active = self.active_id.clone();
        let (color_this, color_id) = (cx.entity().downgrade(), self.active_id.clone());
        let color_now = self.account_color_index(&self.active_id);
        let mute_now = self
            .settings
            .general
            .is_muted(&self.active_id, chrono::Utc::now().timestamp());
        let removable = !self.hidden_account(&active);
        let no_account = self.no_account();
        let offline_now = self.account_offline(&self.active_id);
        let view_page = super::super::shell::account_page(&self.kind_of(&self.active_id));
        let hidden_now = self.hidden_folder_names(&self.active_id);
        div()
            .id("mailbox-head")
            .flex_1()
            .min_w_0()
            .child(self.section_header(id, title, open, toggle, p, cx))
            // the same facts as on the right click, already on hover (not over that menu)
            .when(!no_account && !super::super::menu_guard::menu_open(), |d| {
                let head = head.clone();
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(head.clone()).build(window, cx)
                })
                // a big card: only when the mouse stays, not when it passes over the tree
                .tooltip_show_delay(INFO_CARD_DELAY)
            })
            .context_menu(move |menu, window, cx| {
                super::super::menu_guard::opened(window, cx);
                let mut menu = menu;
                // nothing to rename or to sync yet
                if no_account {
                    let add = this.clone();
                    return menu.item(
                        PopupMenuItem::new(tr!("Add an account")).icon(IconName::Plus).on_click(
                            move |_, _, cx| {
                                let _ = add.update(cx, |s, cx| {
                                    s.onboarding = true;
                                    cx.notify();
                                });
                            },
                        ),
                    );
                }
                let who = menu_who.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_: &mut gpui::Window, _: &mut gpui::App| who())
                        .disabled(true),
                );
                let (a, b) = (this.clone(), this.clone());
                let st = this.clone();
                let (r1, r2) = (this.clone(), this.clone());
                menu.separator()
                    .item(
                        PopupMenuItem::new(tr!("Rename..."))
                            .icon(IconName::Pencil)
                            .on_click(move |_, window, cx| {
                                let _ = r1.update(cx, |s, cx| {
                                    let id = s.active_id.clone();
                                    s.ask_rename_account(id, window, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(tr!("Reset name"))
                            .icon(IconName::RotateCcw)
                            .on_click(move |_, _, cx| {
                                let _ = r2.update(cx, |s, cx| {
                                    let id = s.active_id.clone();
                                    s.set_account_label(id, None, cx)
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr!("Sync now"))
                            .icon(IconName::RefreshCw)
                            .on_click(move |_, _, cx| {
                                let _ = a.update(cx, |s, cx| {
                                    s.start_sync(std::time::Duration::ZERO, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(tr!("Statistics"))
                            .icon(IconName::Info)
                            .on_click(move |_, _, cx| {
                                let _ = st.update(cx, |s, cx| s.show_account_stats(cx));
                            }),
                    )
                    .item({
                        let t = this.clone();
                        PopupMenuItem::new(tr!("Export account to .mbox..."))
                            .icon(IconName::Download)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    let id = s.active_id.clone();
                                    s.ask_mbox_account(id, cx)
                                });
                            })
                    })
                    .item(crate::offline::account_offline_item(
                        this.clone(),
                        active.clone(),
                        offline_now,
                    ))
                    .item(
                        PopupMenuItem::new(tr!("Storage and cache"))
                            .icon(IconName::Settings)
                            .on_click(move |_, window, cx| {
                                let _ = b.update(cx, |s, cx| {
                                    s.open_section(crate::settings::Section::Storage, window, cx)
                                });
                            }),
                    )
                    // adding an account is in settings, not on the menu of an other account
                    .when(removable, |m| {
                        let t = add_this.clone();
                        let id = active.clone();
                        m.item(
                            PopupMenuItem::new(tr!("Remove this account"))
                                .icon(IconName::Trash)
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    let _ = t.update(cx, |s, cx| {
                                        let text = s.remove_account_question(&id, cx);
                                        s.ask(
                                            tr!("Remove this account?"),
                                            text,
                                            tr!("Remove"),
                                            true,
                                            move |s, cx| s.remove_account(id, cx),
                                            cx,
                                        )
                                    });
                                }),
                        )
                    })
                    // the page of this mailbox its own account, no item for imap
                    .when_some(view_page, |m, url| {
                        m.item(
                            PopupMenuItem::new(tr!("View account"))
                                .icon(IconName::ExternalLink)
                                .on_click(move |_, _, cx| cx.open_url(url)),
                        )
                    })
                    .separator()
                    .account_submenus(
                        &color_this,
                        &color_id,
                        mute_now,
                        color_now,
                        hidden_now.clone(),
                        window,
                        cx,
                    )
            })
    }

    /// The hover card of an account that is not open: who, and what its cache has.
    /// The numbers are asked from its cache when the card shows.
    pub(super) fn account_tip(
        &self,
        o: &crate::accounts::AccountRt,
        p: &Palette,
    ) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
        let store = o.store.clone();
        let (label, address, photo, scale) = (
            self.custom_label(&o.id).unwrap_or_else(|| o.label()),
            o.address.clone(),
            o.photo.clone(),
            self.scale,
        );
        let (folders, unread) = (
            o.folders.len(),
            o.folders.iter().map(|f| u64::from(f.unread)).sum::<u64>(),
        );
        let colors = super::super::menu_stats::Colors::of(p);
        let (text, muted) = (p.text, p.muted);
        move |window, cx| {
            // a sync may hold the cache, the card then shows without the cache numbers
            let stats = store.try_lock().ok().and_then(|s| s.stats().ok());
            let mut rows: Vec<(&'static str, String)> = vec![
                (tr!("Folders"), folders.to_string()),
                (tr!("Unread"), unread.to_string()),
            ];
            if let Some(s) = stats {
                rows.push((tr!("Cached mails"), s.messages.to_string()));
                rows.push((tr!("Full texts"), s.bodies.to_string()));
            }
            let local = stats.map(|s| s.bytes);
            let (label, address, photo) = (label.clone(), address.clone(), photo.clone());
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                let grid = super::super::menu_stats::block(&rows, local, colors);
                v_flex()
                    .min_w(crate::theme::spx(300.))
                    .max_w(crate::theme::spx(TIP_MAX_W))
                    .py_1()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_center()
                            .child(crate::views::avatar::avatar(
                                &label,
                                photo.clone(),
                                40.,
                                scale,
                            ))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(crate::theme::spx(120.))
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text)
                                            .truncate()
                                            .child(label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(muted)
                                            .truncate()
                                            .child(address.clone()),
                                    ),
                            ),
                    )
                    .child(grid)
            })
            .build(window, cx)
        }
    }

    /// The number next to a folder, like outlook: Drafts shows all its mails as [n]
    /// in grey, the other folders their unread ones in the accent colour.
    pub(crate) fn folder_count(&self, account: &str, f: &Folder, p: &Palette) -> Option<gpui::Div> {
        let count = self.folder_count_busy(account, f, p);
        match self.offline_badge(account, &f.id, p) {
            Some(badge) => Some(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(badge)
                    .children(count),
            ),
            None => count,
        }
    }

    fn folder_count_busy(&self, account: &str, f: &Folder, p: &Palette) -> Option<gpui::Div> {
        let count = self.folder_count_only(account, f, p);
        // emptied, marked read or moved right now: a spinner next to the count
        if self.bulk_busy.contains(&f.id) {
            return Some(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        gpui_kit::component::spinner::Spinner::new()
                            .color(p.accent)
                            .xsmall(),
                    )
                    .children(count),
            );
        }
        count
    }

    fn folder_count_only(&self, account: &str, f: &Folder, p: &Palette) -> Option<gpui::Div> {
        let ranks = if account == self.active_id {
            &self.folder_ranks
        } else {
            &self.others.iter().find(|o| o.id == account)?.ranks
        };
        let total = |n: u32| div().text_sm().text_color(p.muted).child(format!("[{n}]"));
        // the choice of "Change folder count", drafts show the total when there is none
        let count = self
            .settings
            .general
            .folder_look(account, &f.id)
            .map(|l| l.count)
            .unwrap_or_default();
        match count {
            settings::FolderCount::None => return None,
            settings::FolderCount::Total => return (f.total > 0).then(|| total(f.total)),
            settings::FolderCount::Unread => {}
            settings::FolderCount::Auto => {
                if ranks.get(&f.id) == Some(&1) && f.total > 0 {
                    return Some(total(f.total));
                }
            }
        }
        (f.unread > 0).then(|| {
            div()
                .text_sm()
                .text_color(p.accent)
                .child(f.unread.to_string())
        })
    }
}
