// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The "Search Folders" node under each account in the folder pane, with a + for a new
//! one and the saved ones under it. Right click on one to delete it.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

const INDENT: f32 = 14.;
const ARROW: f32 = 18.;

fn arrow_slot() -> gpui::Div {
    div()
        .w(px(ARROW))
        .h(px(ARROW))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
}

impl Shell {
    /// The node of one account and, when open, its search folders.
    pub(crate) fn search_folders_section(
        &self,
        account: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.search_folders.open.contains(account);
        let hover = p.raised;
        let (toggle_acct, new_acct) = (account.to_owned(), account.to_owned());
        let head = h_flex()
            .id(SharedString::from(format!("sf-head-{account}")))
            .justify_between()
            .gap_1()
            .pl(px(24.))
            .pr_2()
            .mt_1()
            .cursor_pointer()
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.search_folders.open.remove(&toggle_acct) {
                    this.search_folders.open.insert(toggle_acct.clone());
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .child(arrow_slot().text_color(p.muted).child(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.muted)
                            .child(IconName::Search),
                    )
                    .child(div().truncate().child("Search Folders")),
            )
            .child(
                Button::new(SharedString::from(format!("sf-new-{account}")))
                    .icon(IconName::Plus)
                    .xsmall()
                    .ghost()
                    .tooltip("New search folder")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_search_folder_dialog(&new_acct, window, cx);
                    })),
            );
        let mut col = v_flex().child(head);
        if !open {
            return col.into_any_element();
        }
        let list = self.search_folders_of(account);
        if list.is_empty() {
            col = col.child(
                div()
                    .pl(px(24. + INDENT + ARROW))
                    .pr_4()
                    .py_0p5()
                    .text_xs()
                    .text_color(p.muted)
                    .child("None yet, + makes one"),
            );
        }
        let this = cx.entity().downgrade();
        for (i, f) in list.into_iter().enumerate() {
            let selected = self.search_results.is_none()
                && account == self.active_id
                && self.shown_search_folder().is_some_and(|s| s.id == f.id);
            let (acct, id, menu_id) = (account.to_owned(), f.id.clone(), f.id.clone());
            let this = this.clone();
            let mut row = div()
                .id(SharedString::from(format!("sf-{account}-{i}")))
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .pl(px(24. + INDENT))
                .pr_4()
                .py_0p5()
                .border_l_2()
                .border_color(if selected {
                    p.accent
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |d| d.bg(p.selected))
                .text_color(if selected { p.text } else { p.muted })
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_search_folder(&acct, &id, cx);
                }))
                .context_menu(move |menu, _, _| {
                    let (id, this) = (menu_id.clone(), this.clone());
                    menu.item(
                        PopupMenuItem::new("Delete search folder")
                            .icon(IconName::Trash)
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                let _ = this.update(cx, |s, cx| s.ask_delete_search_folder(id, cx));
                            }),
                    )
                })
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(arrow_slot())
                        .child(div().flex_none().child(IconName::Search))
                        .child(div().truncate().child(SharedString::from(f.name.clone()))),
                );
            // a local one says so, the rest is also in outlook
            if f.server_id.is_none() {
                row = row.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.muted)
                        .child("local"),
                );
            }
            col = col.child(row);
        }
        col.into_any_element()
    }
}
