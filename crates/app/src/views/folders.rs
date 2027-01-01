// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Folder pane as a tree. Inbox, drafts, sent... first (rank from the sync), subfolders
//! under their parent. Right click (or the ... button) for new, rename, delete, empty.

mod edit;
mod favorites;
mod menu;
mod head;
mod other_account;

pub(crate) use menu::AccountSubmenus;

use lang::{tk, tr};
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
/// a .pst can nest deep (old archives), 8 levels cut real folders off. Past this the
/// depth number stops growing, the folders are still shown. Loops are stopt by a seen set
const MAX_DEPTH: usize = 64;
// past this many levels the rows dont shift further, else a deep tree runs out of the pane
pub(crate) const INDENT_LEVELS: usize = 12;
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
    let ids: std::collections::HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
    // the kids of every parent once, not a scan of all folders per folder
    let mut kids: std::collections::HashMap<&str, Vec<&'a Folder>> = std::collections::HashMap::new();
    let mut roots: Vec<&'a Folder> = Vec::new();
    for f in folders {
        match f.parent_id.as_deref().filter(|p| ids.contains(p) && *p != f.id) {
            Some(p) => kids.entry(p).or_default().push(f),
            None => roots.push(f),
        }
    }
    for list in kids.values_mut() {
        list.sort_by_key(|c| c.name.to_lowercase());
        settings::sort_by_order(list, order, |c| c.id.as_str());
    }
    settings::sort_by_order(&mut roots, order, |f| f.id.as_str());
    let mut out = Vec::with_capacity(folders.len());
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    // a stack in reverse, so the first brother comes out first. Seen stops a loop, the
    // depth only stops growing, so a very deep folder is still there
    let mut walk = |start: Vec<&'a Folder>, out: &mut Vec<(usize, &'a Folder)>| {
        let mut stack: Vec<(usize, &'a Folder)> = start.into_iter().rev().map(|f| (0, f)).collect();
        while let Some((depth, f)) = stack.pop() {
            if !seen.insert(f.id.as_str()) {
                continue;
            }
            out.push((depth, f));
            if let Some(list) = kids.get(f.id.as_str()) {
                let next = (depth + 1).min(MAX_DEPTH);
                stack.extend(list.iter().rev().map(|k| (next, *k)));
            }
        }
    };
    walk(roots, &mut out);
    // folders that are each others parent have no way in from the top: they go at the
    // end as top folders, else they would be gone
    for f in folders {
        if out.len() == folders.len() {
            break;
        }
        walk(vec![f], &mut out);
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

    /// "On this computer" under all accounts: the Local outbox and Local drafts. They
    /// are of all accounts, under one account or in Favorites they looked wrong
    fn local_section(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let col = v_flex().pt_2().child(div().child(self.section_header(
            "local-head",
            tr!("On this computer").into(),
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
        (n > 0).then(|| div().ml_1().text_sm().text_color(p.accent).child(n.to_string()))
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
            None => tr!("Notifications are on again").into(),
            Some(0) => tr!("This account is quiet until you turn it on again").into(),
            Some(_) => tr!("This account is quiet for a while").into(),
        });
        cx.notify();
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
            .child(tr!("Fix this in storage settings."))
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
                    .child(tr!("Your mailbox is {pc}% full.", pc = pc)),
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
                } => {
                    // the heading for the accounts without a group is ours, the others are of the user
                    let name = if group.is_none() { tr!("Other accounts").to_owned() } else { name };
                    col.child(self.group_heading(group, name, folded, p, cx))
                }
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
                // right as wide as a folder row (pr_4), the count last: the unread number
                // stands in the same column as the numbers of the folders under it
                .pl_2()
                .pr_4()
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
                .when(!self.folders.is_empty(), |d| {
                    d.child(self.folder_filter_button(cx))
                })
                .child(
                    Button::new("new-folder")
                        .icon(IconName::Plus)
                        .xsmall()
                        .ghost()
                        .tooltip(tr!("New folder"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.begin_folder_edit(
                                FolderEditTarget::New { parent: None },
                                window,
                                cx,
                            )
                        })),
                )
                .children(self.active_inbox_unread(p)),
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
                    .child(tr!("Nothing cached yet")),
            );
        }
        // the name field with a close button, escape closes it too
        let edit_row = |edit: &FolderEdit, depth: usize, cx: &mut Context<Self>| {
            h_flex()
                .pl(px(16. + INDENT * depth.min(INDENT_LEVELS) as f32))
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
                        .tooltip(tr!("Cancel"))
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
                    .child(tr!("No folder with that name")),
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
            let collapsed = !self.settings.mail.open_folders.contains(&f.id);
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
                        this.toggle_folder_open(&toggle_id, cx);
                    }))
                    .into_any_element()
            };
            let tip = self.folder_row_tip(
                &self.active_id,
                f,
                24. + INDENT * (*depth).min(INDENT_LEVELS) as f32 + ROW_PARTS_W,
            );
            col = col.child(
                div()
                    .id(("folder", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    // the top folders under the account name, like outlook
                    .pl(px(24. + INDENT * (*depth).min(INDENT_LEVELS) as f32))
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
    (tk!("Blue"), 0.58, 0.70, 0.55),
    (tk!("Green"), 0.36, 0.55, 0.45),
    (tk!("Orange"), 0.07, 0.80, 0.55),
    (tk!("Red"), 0.99, 0.65, 0.55),
    (tk!("Purple"), 0.77, 0.50, 0.60),
    (tk!("Teal"), 0.48, 0.60, 0.45),
    (tk!("Pink"), 0.92, 0.60, 0.62),
    (tk!("Gold"), 0.12, 0.75, 0.50),
];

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

    #[test]
    fn a_deep_tree_shows_past_eight_levels() {
        let list: Vec<Folder> = (0..20)
            .map(|i| Folder {
                id: format!("f{i}"),
                name: format!("f{i}"),
                parent_id: (i > 0).then(|| format!("f{}", i - 1)),
                ..Folder::default()
            })
            .collect();
        let t = tree(&list);
        assert_eq!(t.len(), 20);
        assert_eq!(t.last().map(|(d, f)| (*d, f.id.as_str())), Some((19, "f19")));
    }

    #[test]
    fn a_folder_that_is_its_own_parent_still_shows() {
        let list = [Folder {
            id: "me".into(),
            name: "me".into(),
            parent_id: Some("me".into()),
            ..Folder::default()
        }];
        assert_eq!(tree(&list).len(), 1);
    }

    #[test]
    fn two_folders_that_are_each_others_parent_still_show() {
        let f = |id: &str, parent: &str| Folder {
            id: id.into(),
            name: id.into(),
            parent_id: Some(parent.into()),
            ..Folder::default()
        };
        let list = [f("a", "b"), f("b", "a")];
        let t = tree(&list);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].0, 0);
    }
}
