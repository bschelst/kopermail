// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One button to pick an account: its colour dot, its name and a chevron. The list
//! opens under it and scrolls, with more then MENU_SEARCH_FROM accounts it gets a search
//! field on top. With one account there is nothing to pick, then it is not shown.

use lang::tr;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

/// with more accounts then this the list gets a search field
pub(crate) const MENU_SEARCH_FROM: usize = 8;
/// the list grows to this, then it scrolls
const LIST_MAX_H: f32 = 320.;
/// the button stays this wide at most, a long name is cut
const BUTTON_MAX_W: f32 = 320.;

/// What happens with the picked account id.
pub(crate) type OnPick = Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)>;

/// One account in the list.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    id: String,
    name: String,
    color: Hsla,
}

/// The entries whose name or id has `q` in it, case does not matter. Empty `q`: all.
fn filter<'a>(list: &'a [Entry], q: &str) -> Vec<&'a Entry> {
    let q = q.trim().to_lowercase();
    list.iter()
        .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q) || e.id.to_lowercase().contains(&q))
        .collect()
}

fn dot(color: Hsla) -> gpui::Div {
    div().size(px(10.)).flex_none().rounded_full().bg(color)
}

fn entry_line(e: &Entry, p: &Palette) -> gpui::Div {
    h_flex()
        .gap_2()
        .items_center()
        .min_w_0()
        .child(dot(e.color))
        .child(div().min_w_0().truncate().text_color(p.text).child(e.name.clone()))
}

impl Shell {
    /// The account picker. `ids` are the accounts to choose from in their order,
    /// `selected` the one shown on the button. None when there is only one (or none).
    pub(crate) fn account_menu(
        &self,
        key: &'static str,
        ids: &[String],
        selected: &str,
        pick: OnPick,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if ids.len() < 2 {
            return None;
        }
        let list: Vec<Entry> = ids
            .iter()
            .map(|id| Entry {
                id: id.clone(),
                name: self.account_name(id),
                color: self.icon_tint(id, p),
            })
            .collect();
        let shown = list
            .iter()
            .find(|e| e.id == selected)
            .cloned()
            .or_else(|| list.first().cloned())?;
        let pal = *p;
        let button = Button::new(key)
            .outline()
            .small()
            .max_w(crate::theme::spx(BUTTON_MAX_W))
            .child(entry_line(&shown, &pal))
            .dropdown_caret(true)
            .tooltip(SharedString::from(shown.name.clone()));
        let selected = shown.id.clone();
        if list.len() <= MENU_SEARCH_FROM {
            let this = cx.entity().downgrade();
            return Some(
                button
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = menu.scrollable(true).max_h(px(LIST_MAX_H));
                        for e in &list {
                            let (t, f, id) = (this.clone(), pick.clone(), e.id.clone());
                            let line = e.clone();
                            menu = menu.item(
                                PopupMenuItem::element(move |_, _| entry_line(&line, &pal))
                                    .checked(e.id == selected)
                                    .on_click(move |_, _, cx| {
                                        let id = id.clone();
                                        let _ = t.update(cx, |s, cx| f(s, id, cx));
                                    }),
                            );
                        }
                        menu
                    })
                    .into_any_element(),
            );
        }
        Some(self.account_search_menu(key, button, list, selected, pick, pal, cx))
    }

    /// Many accounts: a popover with a search field and the list under it.
    #[allow(clippy::too_many_arguments)]
    fn account_search_menu(
        &self,
        key: &'static str,
        button: Button,
        list: Vec<Entry>,
        selected: String,
        pick: OnPick,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let this = cx.entity().downgrade();
        let input = self.account_menu_search.clone();
        let opened = input.clone();
        Popover::new(SharedString::from(format!("{key}-pop")))
            .trigger(button)
            // fresh and with the cursor in it every time it opens
            .on_open_change(move |open, window, cx| {
                if *open {
                    opened.update(cx, |s, cx| {
                        s.set_value("", window, cx);
                        s.focus(window, cx);
                    });
                }
            })
            .content(move |_, _, cx| {
                let pop = cx.entity().downgrade();
                let q = input.read(cx).value().to_string();
                let found = filter(&list, &q);
                let hover = p.raised;
                let mut rows = v_flex()
                    .id(SharedString::from(format!("{key}-list")))
                    .max_h(px(LIST_MAX_H))
                    .overflow_y_scroll();
                if found.is_empty() {
                    rows = rows.child(div().p_2().text_sm().text_color(p.muted).child(tr!("No account with that name")));
                }
                for (i, e) in found.into_iter().enumerate() {
                    let (t, f, id, pop) = (this.clone(), pick.clone(), e.id.clone(), pop.clone());
                    let on = e.id == selected;
                    rows = rows.child(
                        h_flex()
                            .id((key, i))
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .when(on, |d| d.bg(p.selected))
                            .hover(move |s| s.bg(hover))
                            .child(div().flex_1().min_w_0().child(entry_line(e, &p)))
                            .on_click(move |_, window, cx| {
                                let id = id.clone();
                                let _ = pop.update(cx, |s, cx| s.dismiss(window, cx));
                                let _ = t.update(cx, |s, cx| f(s, id, cx));
                            }),
                    );
                }
                v_flex()
                    .w(crate::theme::spx(280.))
                    .gap_2()
                    .child(Input::new(&input).small())
                    .child(rows)
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, name: &str) -> Entry {
        Entry {
            id: id.into(),
            name: name.into(),
            color: gpui::hsla(0., 0., 0., 1.),
        }
    }

    #[test]
    fn search_finds_on_name_and_id_any_case() {
        let list = [e("a1", "Work Mail"), e("g1", "Gmail"), e("x9", "Private")];
        assert_eq!(filter(&list, "").len(), 3, "empty finds all");
        let names: Vec<&str> = filter(&list, "MAIL").iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Work Mail", "Gmail"]);
        assert_eq!(filter(&list, " x9 ").len(), 1, "on the id, spaces around go");
        assert!(filter(&list, "nothing").is_empty());
    }
}
