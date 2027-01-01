// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Account: the account groups ("Work", "Home"). Make, rename, order and
//! delete them, if their new mail notifies, and per account the group it is in.

use lang::{tr, trn};
use gpui::{Context, Div, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the group button on a account line, wide enough for most names
const PICK_W: f32 = 130.;
const ARROW_W: f32 = 28.;

impl Shell {
    /// The group of an account as a small list button; None without groups.
    pub(super) fn group_pick(
        &self,
        account: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let groups = &self.settings.account_groups;
        if groups.is_empty() {
            return None;
        }
        let now = groups.group_of(account).map(|g| g.id.clone());
        let label = groups
            .group_of(account)
            .map_or_else(|| tr!("No group").to_owned(), |g| g.name.clone());
        let picks: Vec<(Option<String>, String)> = std::iter::once((None, tr!("No group").to_owned()))
            .chain(
                groups
                    .groups
                    .iter()
                    .map(|g| (Some(g.id.clone()), g.name.clone())),
            )
            .collect();
        let this = cx.entity().downgrade();
        let account = account.to_owned();
        Some(
            Button::new(SharedString::from(format!("acct-group-{account}")))
                .label(label)
                .small()
                .outline()
                .w(crate::theme::spx(PICK_W))
                .dropdown_caret(true)
                .tooltip(tr!("The group this account is in"))
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = crate::ui::long_menu(menu);
                    for (id, name) in &picks {
                        let (t, id2, acct) = (this.clone(), id.clone(), account.clone());
                        menu = menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(*id == now)
                                .on_click(move |_, _, cx| {
                                    let (a, g) = (acct.clone(), id2.clone());
                                    let _ = t.update(cx, |s, cx| s.set_account_group(a, g, cx));
                                }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    /// The list of groups under the accounts, with New group at the end.
    pub(super) fn groups_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let groups = &self.settings.account_groups.groups;
        let mut list = div()
            .flex()
            .flex_col()
            .pb_4()
            .child(ui::section_title(tr!("Account groups"), p))
            .child(div().text_sm().text_color(p.muted).pb_2().child(
                tr!("Groups like Work and Home put accounts together in the folder pane. \
                         Pick one at the top of the pane to see only its accounts. An account \
                         in no group shows under Other accounts."),
            ));
        let last = groups.len().saturating_sub(1);
        for (k, g) in groups.iter().enumerate() {
            let count = g.accounts.len();
            let state = match count {
                0 => tr!("No accounts yet").to_owned(),
                n => trn!(n, "{n} account", "{n} accounts"),
            };
            list = list.child(self.group_line(k, last, &g.id, &g.name, state, g.notify, p, cx));
        }
        list.child(
            gpui_kit::component::h_flex().pt_3().child(
                Button::new("group-new")
                    .icon(IconName::Plus)
                    .label(tr!("New group"))
                    .small()
                    .outline()
                    .disabled(groups.len() >= settings::MAX_GROUPS)
                    .tooltip(tr!("A group like Work or Home"))
                    .on_click(cx.listener(|this, _, window, cx| this.ask_new_group(window, cx))),
            ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn group_line(
        &self,
        k: usize,
        last: usize,
        id: &str,
        name: &str,
        state: String,
        notify: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let ids = [
            id.to_owned(),
            id.to_owned(),
            id.to_owned(),
            id.to_owned(),
            id.to_owned(),
        ];
        let [n_id, r_id, d_id, up_id, down_id] = ids;
        let arrow = |up: bool, gid: String, cx: &mut Context<Self>| {
            let show = if up { k > 0 } else { k < last };
            if !show {
                // an empty place keeps the arrows in line
                return div().w(px(ARROW_W)).flex_none().into_any_element();
            }
            Button::new(if up {
                ("group-up", k)
            } else {
                ("group-down", k)
            })
            .icon(if up {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .xsmall()
            .ghost()
            .w(px(ARROW_W))
            .tooltip(if up { tr!("Move up") } else { tr!("Move down") })
            .on_click(cx.listener(move |this, _, _, cx| this.move_group(gid.clone(), up, cx)))
            .into_any_element()
        };
        let up = arrow(true, up_id, cx);
        let down = arrow(false, down_id, cx);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .child(div().text_color(p.muted).child(IconName::Users))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(crate::theme::spx(120.))
                    .child(div().truncate().child(name.to_owned()))
                    .child(div().text_sm().text_color(p.muted).child(state)),
            )
            .child(
                Checkbox::new(("group-notify", k))
                    .label(tr!("Notify for new mail"))
                    .checked(notify)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.toggle_group_notify(n_id.clone(), cx)
                    })),
            )
            .child(
                Button::new(("group-rename", k))
                    .label(tr!("Rename"))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_rename_group(r_id.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(("group-delete", k))
                    .label(tr!("Delete"))
                    .small()
                    .danger().outline()
                    .tooltip(tr!("Delete the group, its accounts stay"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.ask_delete_group(d_id.clone(), cx)),
                    ),
            )
            .child(up)
            .child(down)
    }
}
