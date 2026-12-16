// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Folder pane as a tree. Inbox, drafts, sent... first (rank from the sync), subfolders
//! under their parent. Right click (or the ... button) for new, rename, delete, empty.

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use outlook_core::Folder;

use crate::state::{FolderEdit, FolderEditTarget, Shell};
use crate::theme::Palette;

const INDENT: f32 = 14.;
/// left inset of a favorite row: its icon sits where the tree arrows are
const FAV_INSET: f32 = 26.;
const MAX_DEPTH: usize = 8;
/// the info cards on hover wait this long, else they cover the tree while moving over it
const INFO_CARD_DELAY: std::time::Duration = std::time::Duration::from_millis(1200);
/// a stats tooltip grows with a long value (a date range) up to this
const TIP_MAX_W: f32 = 440.;

/// What the menu of a folder needs besides its id: if it is a favorite now.
#[derive(Clone)]
pub(crate) struct FolderMenuInfo {
    pub favorite: bool,
}

/// Folders in tree order with their depth. Orphans (parent not synced) go to the top.
pub(crate) fn tree(folders: &[Folder]) -> Vec<(usize, &Folder)> {
    tree_ordered(folders, &[])
}

/// The tree with the brothers in the order of the user (Move up / Move down), the
/// ones not in `order` after, as always.
pub(crate) fn tree_ordered<'a>(
    folders: &'a [Folder],
    order: &[String],
) -> Vec<(usize, &'a Folder)> {
    let known = |id: &str| folders.iter().any(|f| f.id == id);
    let mut out = Vec::with_capacity(folders.len());
    fn walk<'a>(
        f: &'a Folder,
        depth: usize,
        all: &'a [Folder],
        order: &[String],
        out: &mut Vec<(usize, &'a Folder)>,
    ) {
        out.push((depth, f));
        if depth >= MAX_DEPTH {
            return;
        }
        let mut kids: Vec<&Folder> = all
            .iter()
            .filter(|c| c.parent_id.as_deref() == Some(f.id.as_str()))
            .collect();
        kids.sort_by_key(|c| c.name.to_lowercase());
        settings::sort_by_order(&mut kids, order, |c| c.id.as_str());
        for k in kids {
            walk(k, depth + 1, all, order, out);
        }
    }
    let mut roots: Vec<&Folder> = folders
        .iter()
        .filter(|f| f.parent_id.as_deref().is_none_or(|p| !known(p)))
        .collect();
    settings::sort_by_order(&mut roots, order, |f| f.id.as_str());
    for f in roots {
        walk(f, 0, folders, order, &mut out);
    }
    out
}

/// The brothers of a folder (it self too) in the order the pane shows them.
pub(crate) fn siblings_in_pane(folders: &[Folder], order: &[String], id: &str) -> Vec<String> {
    let known = |x: &str| folders.iter().any(|f| f.id == x);
    // a parent that is not synced counts as top, like tree() does
    let parent_of = |f: &Folder| f.parent_id.clone().filter(|p| known(p));
    let Some(me) = folders.iter().find(|f| f.id == id) else {
        return Vec::new();
    };
    let parent = parent_of(me);
    tree_ordered(folders, order)
        .into_iter()
        .filter(|(_, f)| parent_of(f) == parent)
        .map(|(_, f)| f.id.clone())
        .collect()
}

impl Shell {
    pub fn begin_folder_edit(
        &mut self,
        target: FolderEditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = match &target {
            FolderEditTarget::Rename { id } => self
                .real_folder_name(&self.active_id, id)
                .map(str::to_owned)
                .or_else(|| {
                    self.folders
                        .iter()
                        .find(|f| &f.id == id)
                        .map(|f| f.name.clone())
                })
                .unwrap_or_default(),
            FolderEditTarget::New { .. } => String::new(),
        };
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Folder name, Enter to save");
            s.set_value(value, window, cx);
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.commit_folder_edit(cx);
            }
        });
        // the subscription lives as long as the edit, stored with the rest
        self.folder_edit_sub = Some(sub);
        self.folder_edit = Some(FolderEdit { target, input });
        cx.notify();
    }

    pub fn cancel_folder_edit(&mut self, cx: &mut Context<Self>) {
        self.folder_edit = None;
        self.folder_edit_sub = None;
        cx.notify();
    }

    pub fn commit_folder_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.folder_edit.take() else {
            return;
        };
        self.folder_edit_sub = None;
        let name = edit.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        if self.demo {
            self.notice = Some("Demo mode: folders are not changed".into());
            cx.notify();
            return;
        }
        match edit.target {
            FolderEditTarget::New { parent } => {
                self.server(
                    "Making the folder",
                    move |h| async move {
                        mail::folders::create_folder(&h, parent.as_deref(), &name).await
                    },
                    |shell, _, cx| {
                        shell.notice = Some("Folder made".into());
                        shell.start_sync(std::time::Duration::ZERO, cx);
                    },
                    cx,
                )
            }
            FolderEditTarget::Rename { id } => {
                let local = (id.clone(), name.clone());
                self.server(
                    "Renaming the folder",
                    move |h| async move { mail::folders::rename_folder(&h, &id, &name).await },
                    move |shell, _, _| {
                        if let Ok(mut s) = shell.store.lock() {
                            let _ = s.rename_folder(&local.0, &local.1);
                        }
                        shell.reload_from_store();
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn delete_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self
            .folders
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.ask(
            format!("Delete the folder \"{name}\"?"),
            "The folder and its mail go to Deleted Items.",
            "Delete",
            true,
            move |s, cx| s.delete_folder_now(id, cx),
            cx,
        );
    }

    fn delete_folder_now(&mut self, id: String, cx: &mut Context<Self>) {
        self.server(
            "Deleting the folder",
            move |h| async move { mail::folders::delete_folder(&h, &id).await },
            |shell, _, cx| {
                shell.notice = Some("Folder moved to Deleted Items".into());
                shell.start_sync(std::time::Duration::ZERO, cx);
            },
            cx,
        );
    }

    /// The items that are only about this computer: offline and the own label. In the
    /// menu of every folder, also of an account in the background.
    fn folder_local_items(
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
                    let item = PopupMenuItem::new("Available offline");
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
                PopupMenuItem::new("Relabel...")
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
                    PopupMenuItem::new("Hide folder")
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
            PopupMenuItem::new("Reset label")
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
    fn folder_menu(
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
        menu.item(item("Sync now", IconName::RefreshCw, |s, id, _, cx| {
            s.sync_one_folder(id, cx)
        }))
        .item(PopupMenuItem::new("Open in new tab").icon(IconName::PanelTop).on_click(
            move |_, _, cx| {
                let _ = tab_this.update(cx, |s, cx| {
                    s.open_folder_tab(&tab_acct, tab_id.clone(), cx);
                    cx.notify();
                });
            },
        ))
        .separator()
        .item(item(
            "New subfolder",
            IconName::FolderPlus,
            |s, id, w, cx| s.begin_folder_edit(FolderEditTarget::New { parent: Some(id) }, w, cx),
        ))
        .item(
            item("Rename", IconName::Pencil, |s, id, w, cx| {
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
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            },
            IconName::Star,
            |s, id, _, cx| s.toggle_favorite(id, cx),
        ))
        .item(item("Statistics", IconName::Info, |s, id, _, cx| {
            s.show_folder_stats(id, cx)
        }))
        .when(rights, |m| {
            m.item(PopupMenuItem::new("Permissions").icon(IconName::Users).on_click(
                move |_, _, cx| {
                    let _ = right_this.update(cx, |s, cx| {
                        s.show_folder_rights(&right_acct, right_id.clone(), cx);
                        cx.notify();
                    });
                },
            ))
        })
        .item(item(
            "Export to .mbox...",
            IconName::Download,
            |s, id, _, cx| s.ask_mbox_folder(id, cx),
        ))
        .item(item(
            "Mark all as read",
            IconName::CheckCheck,
            |s, id, _, cx| s.mark_folder_read(id, cx),
        ))
        .item(item("Empty folder", IconName::Eraser, |s, id, _, cx| {
            s.empty_folder(id, cx)
        }))
        .separator()
        .item(
            item("Delete folder", IconName::Trash, |s, id, _, cx| {
                s.delete_folder(id, cx)
            })
            .disabled(fixed),
        )
    }

    /// The icon of a folder, the well-known ones like outlook.
    pub(crate) fn folder_icon(&self, id: &str, name: &str) -> IconName {
        match self.folder_ranks.get(id) {
            Some(0) => IconName::Inbox,
            Some(1) => IconName::Pencil,
            Some(2) => IconName::Send,
            Some(3) => IconName::Trash,
            Some(4) => IconName::ShieldAlert,
            Some(5) => IconName::Archive,
            _ => icon_by_name(name),
        }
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

    /// A header with an arrow that folds its part of the pane.
    fn section_header(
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
            .unwrap_or_else(|| "Folders".into())
    }

    fn mailbox_header(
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
            crate::sync::SyncStatus::Idle => "not yet",
            crate::sync::SyncStatus::Running => "running",
            crate::sync::SyncStatus::Done(_) => "done",
            crate::sync::SyncStatus::Failed(_) => "failed",
        };
        let photo = self.account_photo.clone();
        let scale = self.scale;
        let colors = super::menu_stats::Colors::of(p);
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
                Some(("Folders", folder_count.to_string())),
                Some(("Unread", unread.to_string())),
                stats.map(|s| ("Cached mails", s.messages.to_string())),
                stats.map(|s| ("Full texts", s.bodies.to_string())),
                Some(("Last sync", sync.to_owned())),
            ]
            .into_iter()
            .flatten()
            .collect();
            let grid = super::menu_stats::block(&rows, stats.map(|s| s.bytes), colors);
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
        let removable = active != crate::accounts::PRIMARY;
        let offline_now = self.account_offline(&self.active_id);
        let view_page = super::shell::account_page(&self.kind_of(&self.active_id));
        let hidden_now = self.hidden_folder_names(&self.active_id);
        div()
            .id("mailbox-head")
            .flex_1()
            .min_w_0()
            .child(self.section_header(id, title, open, toggle, p, cx))
            // the same facts as on the right click, already on hover (not over that menu)
            .when(!super::menu_guard::menu_open(), |d| {
                let head = head.clone();
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(head.clone()).build(window, cx)
                })
                // a big card: only when the mouse stays, not when it passes over the tree
                .tooltip_show_delay(INFO_CARD_DELAY)
            })
            .context_menu(move |menu, window, cx| {
                super::menu_guard::opened(window, cx);
                let mut menu = menu;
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
                        PopupMenuItem::new("Rename...")
                            .icon(IconName::Pencil)
                            .on_click(move |_, window, cx| {
                                let _ = r1.update(cx, |s, cx| {
                                    let id = s.active_id.clone();
                                    s.ask_rename_account(id, window, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Reset name")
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
                        PopupMenuItem::new("Sync now")
                            .icon(IconName::RefreshCw)
                            .on_click(move |_, _, cx| {
                                let _ = a.update(cx, |s, cx| {
                                    s.start_sync(std::time::Duration::ZERO, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Statistics")
                            .icon(IconName::Info)
                            .on_click(move |_, _, cx| {
                                let _ = st.update(cx, |s, cx| s.show_account_stats(cx));
                            }),
                    )
                    .item({
                        let t = this.clone();
                        PopupMenuItem::new("Export account to .mbox...")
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
                        PopupMenuItem::new("Storage and cache")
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
                            PopupMenuItem::new("Remove this account")
                                .icon(IconName::Trash)
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    let _ = t.update(cx, |s, cx| {
                                        let text = s.remove_account_question(&id);
                                        s.ask(
                                            "Remove this account?",
                                            text,
                                            "Remove",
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
                            PopupMenuItem::new("View account")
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

    fn favorites_section(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = v_flex().child(div().child(self.section_header(
            "fav-head",
            "Favorites".into(),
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
                .map(|d| super::folder_pick::row_look(d, on, p))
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
                    std::iter::once((None, "All groups".to_owned()))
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
                    .tooltip("Which account group All inboxes shows")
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
            let selected = super::folder_pick::row_selected(
                self.selected_folder.as_deref(),
                self.folder_from_fav,
                self.search_results.is_some(),
                &f.id,
                super::folder_pick::RowPlace::Favorite,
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
                    .map(|d| super::folder_pick::row_look(d, selected, p))
                    // the picked one keeps its colour under the mouse too
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .drag_over::<super::drag::DraggedMails>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.25))
                    })
                    .on_drop({
                        let owner = owner.clone();
                        cx.listener(move |this, d: &super::drag::DraggedMails, _, cx| {
                            // mail moves within one mailbox only
                            if owner == this.active_id {
                                this.drop_mails(d, drop_id.clone(), cx);
                            } else {
                                this.notice = Some(
                                    "Mail can only move to a folder of the same account".into(),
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

    /// "On this computer" under all accounts: the Local outbox and Local drafts. They
    /// are of all accounts, under one account or in Favorites they looked wrong
    fn local_section(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let col = v_flex().pt_2().child(div().child(self.section_header(
            "local-head",
            "On this computer".into(),
            self.local_open,
            |s| s.local_open = !s.local_open,
            p,
            cx,
        )));
        if !self.local_open {
            return col;
        }
        col.children(self.outbox_folder_row(p, cx))
            .children(self.local_drafts_folder_row(p, cx))
    }

    /// The unread count of the inbox of the open account, on its line like the others.
    fn active_inbox_unread(&self, p: &Palette) -> Option<gpui::Div> {
        let id = self.inbox_id.as_ref()?;
        let n = self.folders.iter().find(|f| &f.id == id)?.unread;
        (n > 0).then(|| div().text_sm().text_color(p.accent).child(n.to_string()))
    }

    /// The colour set for an account, as its place in ACCOUNT_PALETTE.
    pub(crate) fn account_color_index(&self, account: &str) -> Option<u8> {
        self.settings
            .general
            .account_colors
            .iter()
            .find(|c| c.account == account)
            .map(|c| c.color)
    }

    /// The colour set for an account in its menu, None when it has none.
    pub(crate) fn account_own_color(&self, account: &str) -> Option<gpui::Hsla> {
        self.account_color_index(account)
            .and_then(|i| ACCOUNT_PALETTE.get(i as usize))
            .map(|(_, h, s, l)| gpui::hsla(*h, *s, *l, 1.))
    }

    /// The folder icons of an account: its own colour, else the quiet grey.
    pub(crate) fn icon_tint(&self, account: &str, p: &Palette) -> gpui::Hsla {
        self.account_color_index(account)
            .and_then(|i| ACCOUNT_PALETTE.get(i as usize))
            .map_or(p.muted, |(_, h, s, l)| gpui::hsla(*h, *s, *l, 1.))
    }

    /// Quiet an account until a time (0: for good), or loud again (None).
    pub(crate) fn set_account_mute(
        &mut self,
        account: String,
        until: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings(
            move |s| {
                let list = &mut s.general.muted;
                list.retain(|m| m.account != account);
                if let Some(until) = until {
                    list.push(settings::AccountMute { account, until });
                }
            },
            cx,
        );
        self.notice = Some(match until {
            None => "Notifications are on again".into(),
            Some(0) => "This account is quiet until you turn it on again".into(),
            Some(_) => "This account is quiet for a while".into(),
        });
        cx.notify();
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

    /// Give an account a colour, or none (None).
    pub(crate) fn set_account_color(
        &mut self,
        account: String,
        color: Option<u8>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings(
            move |s| {
                let list = &mut s.general.account_colors;
                list.retain(|c| c.account != account);
                if let Some(color) = color {
                    list.push(settings::AccountColor { account, color });
                }
            },
            cx,
        );
        cx.notify();
    }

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

    fn other_account_rows(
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
                outlook_core::SessionState::Failed(_) => " (stopped)",
                _ => "",
            };
            // busy: starting, waiting for the sign-in or syncing, a spinner says so
            let busy = o.syncing
                || matches!(
                    o.session,
                    outlook_core::SessionState::Starting | outlook_core::SessionState::NeedsSignIn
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
                            .children(super::status_accounts::signed_out_icon(&o.session, p))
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

    /// The hover card of an account that is not open: who, and what its cache has.
    /// The numbers are asked from its cache when the card shows.
    fn account_tip(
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
        let colors = super::menu_stats::Colors::of(p);
        let (text, muted) = (p.text, p.muted);
        move |window, cx| {
            // a sync may hold the cache, the card then shows without the cache numbers
            let stats = store.try_lock().ok().and_then(|s| s.stats().ok());
            let mut rows: Vec<(&'static str, String)> = vec![
                ("Folders", folders.to_string()),
                ("Unread", unread.to_string()),
            ];
            if let Some(s) = stats {
                rows.push(("Cached mails", s.messages.to_string()));
                rows.push(("Full texts", s.bodies.to_string()));
            }
            let local = stats.map(|s| s.bytes);
            let (label, address, photo) = (label.clone(), address.clone(), photo.clone());
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                let grid = super::menu_stats::block(&rows, local, colors);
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

    /// The folder pane, with under it the "mailbox is n% full" bar like outlook when the
    /// mailbox of the open account is nearly full. Fixed at the bottom, not scrolled.
    pub(super) fn folder_pane_with_quota(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // the colours of a theme for the folder pane, if it has own ones
        let p = &p.area(::settings::ThemeArea::Folders);
        let Some(pc) = self.mailbox_full_percent() else {
            return self.folder_pane(p, cx).into_any_element();
        };
        let fix = div()
            .id("quota-fix")
            .pt_2()
            .text_sm()
            .text_color(p.accent)
            .underline()
            .cursor_pointer()
            .hover(|d| d.opacity(0.8))
            .child("Fix this in storage settings.")
            .on_click(cx.listener(|s, _, window, cx| {
                s.open_section(crate::settings::Section::MailboxStorage, window, cx)
            }));
        let warning = v_flex()
            .flex_none()
            .px_4()
            .py_3()
            .bg(p.surface)
            .border_t_1()
            .border_color(p.border)
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(p.text)
                    .child(format!("Your mailbox is {pc}% full.")),
            )
            .child(
                div().mt_2().h(px(6.)).w_full().bg(p.border).child(
                    div()
                        .h_full()
                        .w(gpui::relative(f32::from(pc) / 100.))
                        .bg(p.accent),
                ),
            )
            .child(fix);
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(self.folder_pane(p, cx)))
            .child(warning)
            .into_any_element()
    }

    pub(super) fn folder_pane(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = v_flex()
            .py_3()
            .children(self.group_switcher(p, cx))
            .child(self.favorites_section(p, cx));
        // the accounts in the order set in settings (also after a switch), under their
        // group when there are groups
        for item in self.pane_layout() {
            col = match item {
                settings::PaneItem::Heading {
                    group,
                    name,
                    folded,
                } => col.child(self.group_heading(group, name, folded, p, cx)),
                settings::PaneItem::Account(id) if id == self.active_id => {
                    col.child(self.active_account_block(p, cx))
                }
                settings::PaneItem::Account(id) => {
                    col.children(self.other_account_rows(&id, p, cx))
                }
            };
        }
        col = col.child(self.local_section(p, cx));
        // opened .pst files, not of any account
        col = col.children(self.pst_sections(p, cx));
        let pane = div().id("folder-pane").relative().size_full().bg(p.surface);
        crate::theme::backdrop(pane, ::settings::ThemeArea::Folders, p, cx)
            // its width for the tooltips of cut names (folder_name_tip)
            .child(crate::ui::size_probe(
                self.folder_pane_size.clone(),
                cx.entity().downgrade(),
            ))
            // room at the right for the scrollbar, it lies over the rows and hid the
            // last digits of the counts
            .child(div().pr(px(SCROLLBAR_ROOM)).child(col))
            .overflow_y_scrollbar()
    }

    /// The open account in the pane: its line, outbox, filter and the folder tree.
    fn active_account_block(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let this = cx.entity().downgrade();
        let mut col = v_flex().child(
            h_flex()
                .justify_between()
                .px_2()
                // 2 px less than the line of a other account: section_header has py_0p5
                // itself. Else the tree jumped 4 px when All inboxes switched account
                .pt(px(6.))
                .pb(px(2.))
                .child(self.mailbox_header(
                    "tree-head",
                    self.mailbox_title(),
                    self.tree_open,
                    |s| s.tree_open = !s.tree_open,
                    p,
                    cx,
                ))
                .children(
                    // no account at all: nothing to sign in to, the empty pane says so
                    (!self.demo && !self.no_account())
                        .then(|| super::status_accounts::signed_out_icon(&self.session, p))
                        .flatten(),
                )
                .children(self.mute_badge(&self.active_id, p))
                .children(self.active_inbox_unread(p))
                .when(!self.folders.is_empty(), |d| {
                    d.child(self.folder_filter_button(cx))
                })
                .child(
                    Button::new("new-folder")
                        .icon(IconName::Plus)
                        .xsmall()
                        .ghost()
                        .tooltip("New folder")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.begin_folder_edit(
                                FolderEditTarget::New { parent: None },
                                window,
                                cx,
                            )
                        })),
                ),
        );
        // the filter box, only when asked for with the search button
        if !self.folders.is_empty() && self.folder_filter_shown(cx) {
            col = col.child(self.folder_filter_row(p, cx));
        }
        if self.folders.is_empty() && !self.no_account() {
            col = col.child(
                div()
                    .px_4()
                    .text_sm()
                    .text_color(p.muted)
                    .child("Nothing cached yet"),
            );
        }
        // the name field with a close button, escape closes it too
        let edit_row = |edit: &FolderEdit, depth: usize, cx: &mut Context<Self>| {
            h_flex()
                .pl(px(16. + INDENT * depth as f32))
                .pr_2()
                .py_1()
                .gap_1()
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.cancel_folder_edit(cx);
                    }
                }))
                .child(div().flex_1().child(Input::new(&edit.input).xsmall()))
                .child(
                    Button::new("folder-edit-close")
                        .icon(IconName::Close)
                        .xsmall()
                        .ghost()
                        .tooltip("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_folder_edit(cx))),
                )
        };
        if let Some(edit) = &self.folder_edit
            && edit.target == (FolderEditTarget::New { parent: None })
        {
            col = col.child(edit_row(edit, 0, cx));
        }
        let filter = self.folder_filter_text(cx);
        let filtering = !filter.trim().is_empty();
        // a filter shows the tree also when it was closed
        let shown = self.shown_folders(&self.active_id);
        let rows = if self.tree_open || filtering {
            tree_ordered(
                &shown,
                self.settings.general.folder_order_of(&self.active_id),
            )
        } else {
            Vec::new()
        };
        let kept = super::folder_filter::keep(&rows, &filter);
        if kept.as_ref().is_some_and(|k| !k.contains(&true)) {
            col = col.child(
                div()
                    .px_4()
                    .py_1()
                    .text_sm()
                    .text_color(p.muted)
                    .child("No folder with that name"),
            );
        }
        let mut hidden_below: Option<usize> = None;
        // which folders are favorites now, for the one right item in their menu
        let favs = self.favorite_ids();
        for (i, (depth, f)) in rows.iter().enumerate() {
            if let Some(k) = &kept {
                // filtering: only the matches and their parents, closed or not
                if !k[i] {
                    continue;
                }
            } else if let Some(d) = hidden_below {
                if *depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let collapsed = self.collapsed.contains(&f.id);
            if collapsed {
                hidden_below = Some(*depth);
            }
            let renaming = self
                .folder_edit
                .as_ref()
                .filter(|e| e.target == FolderEditTarget::Rename { id: f.id.clone() });
            if let Some(edit) = renaming {
                col = col.child(edit_row(edit, *depth, cx));
                continue;
            }
            let has_kids = rows.get(i + 1).is_some_and(|(d, _)| d > depth);
            let selected = super::folder_pick::row_selected(
                self.selected_folder.as_deref(),
                self.folder_from_fav,
                self.search_results.is_some(),
                &f.id,
                super::folder_pick::RowPlace::Tree,
            );
            let id = f.id.clone();
            let toggle_id = f.id.clone();
            let menu_id = f.id.clone();
            let menu_acct = self.active_id.clone();
            let local = (
                self.is_offline(&self.active_id, &f.id),
                self.has_folder_label(&self.active_id, &f.id),
                self.can_hide_folder(&self.active_id, &f.id),
            );
            let menu_info = FolderMenuInfo {
                favorite: favs.contains(&f.id),
            };
            let (drop_id, drop_folder_id) = (f.id.clone(), f.id.clone());
            let dragged = super::drag::DraggedFolder {
                id: f.id.clone(),
                name: f.name.clone(),
            };
            let accent = p.accent;
            let hover = p.raised;
            let this = this.clone();
            // one fixed slot for the arrow, with or without children, so names line up
            const ARROW: f32 = 18.;
            let slot = div()
                .w(px(ARROW))
                .h(px(ARROW))
                .flex_none()
                .flex()
                .items_center()
                .justify_center();
            let arrow = if !has_kids {
                slot.into_any_element()
            } else {
                let hover = p.raised;
                slot.id(("fold", i))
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
                        // the arrow only folds, it does not open the folder
                        cx.stop_propagation();
                        if !this.collapsed.remove(&toggle_id) {
                            this.collapsed.insert(toggle_id.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };
            let tip = self.folder_row_tip(
                &self.active_id,
                f,
                24. + INDENT * *depth as f32 + ROW_PARTS_W,
            );
            col = col.child(
                div()
                    .id(("folder", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    // the top folders under the account name, like outlook
                    .pl(px(24. + INDENT * *depth as f32))
                    .pr_4()
                    .py_0p5()
                    .map(|d| super::folder_pick::row_look(d, selected, p))
                    .text_color(if selected || f.unread > 0 {
                        p.text
                    } else {
                        p.muted
                    })
                    .cursor_pointer()
                    // the picked one keeps its fill under the mouse, like a favorite
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_folder(id.clone());
                        this.fill_short_list(cx);
                        cx.notify();
                    }))
                    // a folder can be dragged onto another one
                    .on_drag(dragged, |d, _, _, cx| {
                        cx.new(|_| super::drag::DragLabel(d.name.clone()))
                    })
                    .drag_over::<super::drag::DraggedMails>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.25))
                    })
                    .drag_over::<super::drag::DraggedFolder>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.25))
                    })
                    .on_drop(
                        cx.listener(move |this, d: &super::drag::DraggedMails, _, cx| {
                            this.drop_mails(d, drop_id.clone(), cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, d: &super::drag::DraggedFolder, _, cx| {
                            this.drop_folder(d, drop_folder_id.clone(), cx);
                        }),
                    )
                    .map(|d| name_tooltip(d, tip))
                    .context_menu(move |menu, window, cx| {
                        Shell::folder_menu(
                            menu,
                            menu_id.clone(),
                            this.clone(),
                            menu_acct.clone(),
                            local,
                            &menu_info,
                            window,
                            cx,
                        )
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .child(arrow)
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(self.folder_tint(&self.active_id, &f.id, p))
                                    .child(
                                        self.folder_icon(
                                            &f.id,
                                            self.real_folder_name(&self.active_id, &f.id)
                                                .unwrap_or(&f.name),
                                        ),
                                    ),
                            )
                            .child(div().truncate().child(SharedString::from(f.name.clone()))),
                    )
                    .children(self.folder_count(&self.active_id, f, p)),
            );
            if let Some(edit) = &self.folder_edit
                && edit.target
                    == (FolderEditTarget::New {
                        parent: Some(f.id.clone()),
                    })
            {
                col = col.child(edit_row(edit, depth + 1, cx));
            }
        }
        if self.tree_open {
            col = col.children(self.archive_section(p, cx));
            col = col.child(self.search_folders_section(&self.active_id, p, cx));
        }
        col
    }

    /// The whole name as tooltip when it does not fit on its row (then the row shows
    /// "Sent Ite..."). `used` is what the row takes besides the name: indent, arrow,
    /// icon and count. A estimate on the letters, no text layout here.
    pub(crate) fn folder_name_tip(&self, name: &str, used: f32) -> Option<SharedString> {
        let pane = self.folder_pane_size.get().0;
        if pane <= 0. {
            return None;
        }
        let letter = self.settings.appearance.font_size * NAME_LETTER_W;
        let room = pane - SCROLLBAR_ROOM - used;
        (name.chars().count() as f32 * letter > room).then(|| SharedString::from(name.to_owned()))
    }
}

/// a average letter of a folder name, times the font size (a bit wide on purpose: a
/// tooltip to much is better than a cut name without one)
const NAME_LETTER_W: f32 = 0.56;
/// arrow slot, icon, gaps, the count and the right padding of a folder row
const ROW_PARTS_W: f32 = 18. + 20. + 8. + 34. + 16.;

/// A tooltip with the whole folder name, for a row that cuts it.
fn name_tooltip<E: gpui::StatefulInteractiveElement>(row: E, tip: Option<SharedString>) -> E {
    match tip {
        Some(t) => row.tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx)
        }),
        None => row,
    }
}

/// the width the scrollbar of the folder pane takes over the rows
const SCROLLBAR_ROOM: f32 = 12.;

/// The colours an account can have: name, hue, saturation, lightness. Bright enough
/// for the dark theme and dark enough for the light one.
pub(crate) const ACCOUNT_PALETTE: [(&str, f32, f32, f32); settings::ACCOUNT_COLORS as usize] = [
    ("Blue", 0.58, 0.70, 0.55),
    ("Green", 0.36, 0.55, 0.45),
    ("Orange", 0.07, 0.80, 0.55),
    ("Red", 0.99, 0.65, 0.55),
    ("Purple", 0.77, 0.50, 0.60),
    ("Teal", 0.48, 0.60, 0.45),
    ("Pink", 0.92, 0.60, 0.62),
    ("Gold", 0.12, 0.75, 0.50),
];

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
            return self.item(item("Notifications on again", None).icon(IconName::Bell));
        }
        self.item(
            item(
                "Quiet for 1 hour",
                Some(|| chrono::Utc::now().timestamp() + 3600),
            )
            .icon(IconName::BellOff),
        )
        .item(
            item(
                "Quiet for 8 hours",
                Some(|| chrono::Utc::now().timestamp() + 8 * 3600),
            )
            .icon(IconName::BellOff),
        )
        .item(item("Quiet until tomorrow", Some(tomorrow_morning)).icon(IconName::BellOff))
        .item(item("Quiet for good", Some(|| 0)).icon(IconName::BellOff))
    }
}

/// Tomorrow 08:00 local time, as unix seconds.
fn tomorrow_morning() -> i64 {
    use chrono::TimeZone as _;
    let day = chrono::Local::now().date_naive() + chrono::Duration::days(1);
    day.and_hms_opt(8, 0, 0)
        .and_then(|t| chrono::Local.from_local_datetime(&t).earliest())
        .map_or_else(
            || chrono::Utc::now().timestamp() + 86_400,
            |t| t.timestamp(),
        )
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
                format!("Hidden folders ({})", hidden.len()),
                window,
                cx,
                move |m, _, _| m.pipe_hidden(t3.clone(), a3.clone(), &hidden),
            )
        };
        menu.submenu_with_icon(
            Some(IconName::BellOff.into()),
            "Notifications",
            window,
            cx,
            move |m, _, _| m.pipe_mute(t1.clone(), a1.clone(), muted),
        )
        .submenu_with_icon(
            Some(IconName::Paintbrush.into()),
            "Color",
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
            .item(PopupMenuItem::new("Show all").on_click(move |_, _, cx| {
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
        let mut m = self.item(item("No color", None));
        for (i, (name, ..)) in ACCOUNT_PALETTE.iter().enumerate() {
            m = m.item(item(name, Some(i as u8)));
        }
        m
    }
}

/// "Inbox / Projects / 2026": the names from the top down to this folder.
pub(crate) fn path_in(folders: &[Folder], id: &str) -> String {
    let mut parts = Vec::new();
    let mut cur = folders.iter().find(|f| f.id == id);
    while let Some(f) = cur {
        parts.push(f.name.as_str());
        if parts.len() > 8 {
            break;
        }
        cur = f
            .parent_id
            .as_deref()
            .and_then(|p| folders.iter().find(|x| x.id == p));
    }
    parts.reverse();
    parts.join(" / ")
}

/// The other folders outlook makes, by their name (the api gives them no well-known
/// name): english, dutch, german, french. Anything else is a plain folder.
fn icon_by_name(name: &str) -> IconName {
    let n = name.trim().to_lowercase();
    let is = |list: &[&str]| list.contains(&n.as_str());
    if is(&[
        "conversation history",
        "gesprekgeschiedenis",
        "unterhaltungsverlauf",
        "historique des conversations",
    ]) {
        IconName::MessagesSquare
    } else if is(&["notes", "notities", "notizen"]) {
        IconName::StickyNote
    } else if is(&[
        "rss feeds",
        "rss-feeds",
        "rss subscriptions",
        "rss-abonnementen",
        "flux rss",
    ]) {
        IconName::Rss
    } else if is(&[
        "search folders",
        "zoekmappen",
        "suchordner",
        "dossiers de recherche",
    ]) {
        IconName::FolderSearch
    } else if is(&["outbox", "postvak uit", "postausgang", "boîte d'envoi"]) {
        IconName::Mailbox
    } else if is(&["calendar", "agenda", "kalender", "calendrier"]) {
        IconName::Calendar
    } else {
        IconName::Folder
    }
}

impl Shell {
    /// The bell with a line through it next to a quiet account, the tooltip says until when.
    pub(crate) fn mute_badge(&self, id: &str, p: &Palette) -> Option<gpui::AnyElement> {
        let note = self.mute_note(id)?;
        Some(
            div()
                .id(SharedString::from(format!("mute-{id}")))
                .flex_none()
                .text_color(p.muted)
                .child(IconName::BellOff)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(SharedString::from(note.clone()))
                        .build(window, cx)
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_puts_children_under_parents() {
        let f = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(Into::into),
            ..Folder::default()
        };
        let list = [
            f("inbox", None),
            f("b", Some("inbox")),
            f("a", Some("inbox")),
            f("x", Some("gone")),
            f("aa", Some("a")),
        ];
        let t: Vec<_> = tree(&list)
            .into_iter()
            .map(|(d, f)| (d, f.id.as_str()))
            .collect();
        assert_eq!(t, [(0, "inbox"), (1, "a"), (2, "aa"), (1, "b"), (0, "x")]);
    }
}
