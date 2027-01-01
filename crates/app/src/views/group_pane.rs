// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The account groups in the folder pane: the switcher on top ("All accounts", "Work"
//! ...) and the group headings that fold. Nothing of this shows without groups.

use lang::tr;
use gpui::{Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// the hover card of a heading waits like the one of an account
const CARD_DELAY: std::time::Duration = std::time::Duration::from_millis(1200);

impl Shell {
    /// The switcher at the top of the pane, only with groups.
    pub(super) fn group_switcher(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let groups = &self.settings.account_groups;
        if groups.is_empty() {
            return None;
        }
        let picks: Vec<(Option<String>, String)> = std::iter::once((None, tr!("All accounts").into()))
            .chain(groups.groups.iter().map(|g| (Some(g.id.clone()), g.name.clone())))
            .collect();
        let chosen = groups.chosen_group().map(|g| g.id.clone());
        let this = cx.entity().downgrade();
        Some(
            v_flex()
                .px_2()
                .pb_2()
                .mb_1()
                .border_b_1()
                .border_color(p.border)
                .child(
                    h_flex().child(
                        Button::new("group-switcher")
                            .icon(IconName::Users)
                            .label(self.chosen_group_name())
                            .small()
                            .ghost()
                            .dropdown_caret(true)
                            .tooltip(tr!("Show all accounts or one group"))
                            .dropdown_menu(move |menu, _, _| {
                                switcher_menu(menu, &picks, chosen.as_deref(), &this)
                            }),
                    ),
                )
                .children(self.empty_group_line(p, cx))
                .into_any_element(),
        )
    }

    /// A picked group without any account that can show: say so, with the way back.
    fn empty_group_line(&self, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.chosen_group_empty() {
            return None;
        }
        Some(
            h_flex()
                .px_1()
                .gap_1()
                .flex_wrap()
                .text_xs()
                .text_color(p.muted)
                .child(tr!("No accounts in this group."))
                .child(
                    Button::new("group-empty-all")
                        .label(tr!("All accounts"))
                        .link()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.choose_group(None, cx))),
                ),
        )
    }

    /// A group heading: the fold arrow, the name, its unread; the numbers per account
    /// on hover, a menu on a right click. `group` None is "Other accounts".
    pub(super) fn group_heading(
        &self,
        group: Option<String>,
        name: String,
        folded: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let members = self.group_members(group.as_deref());
        let unread: u32 = members.iter().map(|(_, n)| *n).sum();
        let quiet = group
            .as_deref()
            .and_then(|g| self.settings.account_groups.find(g))
            .is_some_and(|g| !g.notify);
        let hover = p.raised;
        let toggle = group.clone();
        let el_id = SharedString::from(format!(
            "group-head-{}",
            group.as_deref().unwrap_or("other")
        ));
        let card = heading_card(name.clone(), members, p);
        let row = h_flex()
            .id(el_id)
            .px_2()
            .pt_3()
            .pb_1()
            .gap_1()
            .justify_between()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .tooltip(card)
            .tooltip_show_delay(CARD_DELAY)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_group_fold(toggle.clone(), cx)
            }))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if folded {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name.to_uppercase()),
                    )
                    .when(quiet, |d| d.child(IconName::BellOff)),
            )
            // folded the count is the only sign of new mail in it
            .when(unread > 0, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(if folded { p.accent } else { p.muted })
                        .child(unread.to_string()),
                )
            });
        // "Other accounts" has no menu, there is nothing to set on it
        match group {
            Some(id) => {
                let this = cx.entity().downgrade();
                row.context_menu(move |menu, _, _| heading_menu(menu, &id, quiet, &this))
                    .into_any_element()
            }
            None => row.into_any_element(),
        }
    }
}

fn switcher_menu(
    menu: PopupMenu,
    picks: &[(Option<String>, String)],
    chosen: Option<&str>,
    this: &gpui::WeakEntity<Shell>,
) -> PopupMenu {
    let mut menu = crate::ui::long_menu(menu);
    for (i, (id, name)) in picks.iter().enumerate() {
        let (t, id2) = (this.clone(), id.clone());
        menu = menu.item(
            PopupMenuItem::new(name.clone())
                .checked(id.as_deref() == chosen)
                .on_click(move |_, _, cx| {
                    let id = id2.clone();
                    let _ = t.update(cx, |s, cx| s.choose_group(id, cx));
                }),
        );
        // all accounts first, then the groups
        if i == 0 {
            menu = menu.separator();
        }
    }
    let t = this.clone();
    menu.separator().item(
        PopupMenuItem::new(tr!("Manage groups"))
            .icon(IconName::Settings)
            .on_click(move |_, window, cx| {
                let _ = t.update(cx, |s, cx| {
                    s.open_section(crate::settings::Section::Account, window, cx);
                    cx.notify();
                });
            }),
    )
}

fn heading_menu(
    menu: PopupMenu,
    id: &str,
    quiet: bool,
    this: &gpui::WeakEntity<Shell>,
) -> PopupMenu {
    let (a, b, c, d) = (this.clone(), this.clone(), this.clone(), this.clone());
    let (i1, i2, i3) = (id.to_owned(), id.to_owned(), id.to_owned());
    menu.item(
        PopupMenuItem::new(tr!("Show only this group"))
            .icon(IconName::Users)
            .on_click(move |_, _, cx| {
                let id = i1.clone();
                let _ = a.update(cx, |s, cx| s.choose_group(Some(id), cx));
            }),
    )
    .item(
        PopupMenuItem::new(tr!("Rename..."))
            .icon(IconName::Pencil)
            .on_click(move |_, window, cx| {
                let id = i2.clone();
                let _ = b.update(cx, |s, cx| s.ask_rename_group(id, window, cx));
            }),
    )
    .item(
        PopupMenuItem::new(tr!("Notify for new mail"))
            .checked(!quiet)
            .on_click(move |_, _, cx| {
                let id = i3.clone();
                let _ = c.update(cx, |s, cx| s.toggle_group_notify(id, cx));
            }),
    )
    .separator()
    .item(
        PopupMenuItem::new(tr!("Manage groups"))
            .icon(IconName::Settings)
            .on_click(move |_, window, cx| {
                let _ = d.update(cx, |s, cx| {
                    s.open_section(crate::settings::Section::Account, window, cx);
                    cx.notify();
                });
            }),
    )
}

/// The hover card of a heading: the unread per account and in all.
fn heading_card(
    name: String,
    members: Vec<(String, u32)>,
    p: &Palette,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let (text, muted, border) = (p.text, p.muted, p.border);
    move |window, cx| {
        let (name, members) = (name.clone(), members.clone());
        gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
            let total: u32 = members.iter().map(|(_, n)| *n).sum();
            let mut list = v_flex()
                .gap_1()
                .pt_2()
                .mt_1()
                .border_t_1()
                .border_color(border);
            for (who, n) in &members {
                list = list.child(line(who, *n, muted, text));
            }
            v_flex()
                .min_w(crate::theme::spx(260.))
                .max_w(crate::theme::spx(420.))
                .py_1()
                .child(
                    h_flex()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(text)
                                .truncate()
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(tr!("{total} unread", total = total)),
                        ),
                )
                .child(list)
        })
        .build(window, cx)
    }
}

fn line(who: &str, n: u32, muted: gpui::Hsla, text: gpui::Hsla) -> gpui::Div {
    h_flex()
        .gap_6()
        .justify_between()
        .child(div().text_xs().text_color(muted).truncate().child(who.to_owned()))
        .child(div().flex_none().text_sm().text_color(text).child(n.to_string()))
}
