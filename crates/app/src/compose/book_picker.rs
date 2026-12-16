// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The list behind the To, Cc and Bcc buttons: the contacts with a search above them.
//! A click adds a person and the list stays open, a second click takes them off again.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window, div, prelude::FluentBuilder as _,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{self as kinput, Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::people::group_line;
use super::recip_field::{BOOK_H, BOOK_W, field_label, person_row};
use super::recips::{self, address_of, is_valid, key_of, shown_name};
use super::{AddressField, ComposeView, GROUP_MARK};

const WIDTH: f32 = 400.;
const ROW_H: f32 = 48.;
/// rows on screen before the list scrolls
const ROWS: usize = 7;

/// One line of the list.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// what goes in the field: "Name <address>" or the line of a group
    entry: String,
    name: String,
    /// the address, or who is in the group
    under: String,
    /// the keys of the people it stands for, more than one for a group
    keys: Vec<String>,
}

impl Row {
    fn person(entry: &str) -> Self {
        Self {
            entry: entry.to_owned(),
            name: shown_name(entry),
            under: address_of(entry),
            keys: vec![key_of(entry)],
        }
    }

    fn group(g: &settings::ContactGroup) -> Self {
        Self {
            entry: format!("{GROUP_MARK}{} ({})", g.name, g.members.len()),
            name: g.name.clone(),
            under: group_line(&g.members),
            keys: g.members.iter().map(|m| key_of(m)).collect(),
        }
    }

    fn picked(&self, have: &HashSet<String>) -> bool {
        !self.keys.is_empty() && self.keys.iter().all(|k| have.contains(k))
    }
}

pub(super) struct BookPicker {
    search: Entity<InputState>,
    /// the field the list is open for
    open: Option<AddressField>,
    rows: Rc<Vec<Row>>,
    /// the row the arrow keys are on, Enter takes it
    at: usize,
    /// what the server found for the text that is typed now
    found: Vec<String>,
    looking: bool,
    /// how many contacts the rows were made of, they can come in while it is open
    contacts: usize,
    scroll: gpui::UniformListScrollHandle,
    _lookup: Option<Task<()>>,
    _watch: Option<Subscription>,
}

impl BookPicker {
    pub(super) fn new(search: Entity<InputState>) -> Self {
        Self {
            search,
            open: None,
            rows: Rc::default(),
            at: 0,
            found: Vec::new(),
            looking: false,
            contacts: 0,
            scroll: gpui::UniformListScrollHandle::new(),
            _lookup: None,
            _watch: None,
        }
    }
}

/// Every word of the search is somewhere in the name or the address.
fn fits(text: &str, words: &[String]) -> bool {
    let t = text.to_lowercase();
    words.iter().all(|w| t.contains(w.as_str()))
}

/// The groups first, then the people by name, nobody two times. `more` are people that
/// are no contact: from earlier mail and from the server, they fit already.
fn make_rows(
    groups: &[settings::ContactGroup],
    contacts: &[String],
    more: &[String],
    query: &str,
) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut out: Vec<Row> = groups
        .iter()
        .filter(|g| !g.members.is_empty() && fits(&g.name, &words))
        .map(Row::group)
        .collect();
    let mut seen = HashSet::new();
    let mut take = |list: &mut dyn Iterator<Item = &String>| {
        let mut rows: Vec<Row> =
            list.filter(|c| seen.insert(key_of(c))).map(|c| Row::person(c)).collect();
        rows.sort_by_cached_key(|r| r.name.to_lowercase());
        rows
    };
    let own = take(&mut contacts.iter().filter(|c| fits(c, &words)));
    let others = take(&mut more.iter());
    out.extend(own);
    out.extend(others);
    // a whole address that nobody has yet can be added as it is
    let typed = query.trim();
    if out.is_empty() && is_valid(typed) {
        out.push(Row::person(typed));
    }
    out
}

impl ComposeView {
    /// Follows the search line of the list. Called once when the window is made.
    pub(super) fn watch_book_search(
        search: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(search, window, |v, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change if v.book.open.is_some() => v.book_typed(cx),
            InputEvent::PressEnter { .. } => v.book_toggle(v.book.at, cx),
            _ => {}
        })
    }

    pub(super) fn book_open(&mut self, f: AddressField, window: &mut Window, cx: &mut Context<Self>) {
        self.book.open = Some(f);
        let search = self.book.search.clone();
        search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        // the contacts can still be loading, the list fills when they are there
        self.book._watch = self.shell.upgrade().map(|shell| {
            cx.observe(&shell, |v, shell, cx| {
                let s = shell.read(cx);
                if v.book.open.is_some() && s.people.list.len() != v.book.contacts {
                    v.book_rows(cx);
                }
            })
        });
        self.book_typed(cx);
    }

    /// For the demo screen of the list.
    pub(crate) fn demo_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.book_open(AddressField::To, window, cx);
    }

    fn book_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.book.open.take() else {
            return;
        };
        self.book._watch = None;
        self.book._lookup = None;
        self.book.looking = false;
        self.field_input(f).update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn book_query(&self, cx: &App) -> String {
        self.book.search.read(cx).value().trim().to_owned()
    }

    /// An other text: the own people at once, the address book of the server after it.
    fn book_typed(&mut self, cx: &mut Context<Self>) {
        self.book.found.clear();
        self.book.looking = false;
        self.book._lookup = None;
        self.book_rows(cx);
        self.book_jump(0, cx);
        let query = self.book_query(cx);
        let (Some(h), false) = (self.handle.clone(), self.demo) else {
            return;
        };
        if query.chars().count() < 2 {
            return;
        }
        self.book.looking = true;
        let rt = self.rt.clone();
        self.book._lookup = Some(cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().clone();
            let found = super::server_suggestions(timer, rt, h, query).await;
            let _ = this.update(cx, |v, cx| {
                v.book.looking = false;
                v.book.found = found.unwrap_or_default();
                v.book_rows(cx);
            });
        }));
    }

    fn book_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.book_query(cx);
        let contacts = self.address_book(cx);
        let mut more = if query.is_empty() {
            Vec::new()
        } else {
            super::cached_suggestions(&self.store, &query)
        };
        more.extend(super::demo_matches(self.demo, &query));
        more.extend(self.book.found.iter().cloned());
        let shell = self.shell.upgrade();
        let rows = match &shell {
            Some(s) => {
                make_rows(&s.read(cx).settings.mail.contact_groups, &contacts, &more, &query)
            }
            None => make_rows(&[], &contacts, &more, &query),
        };
        self.book.contacts = shell.map_or(0, |s| s.read(cx).people.list.len());
        // the keys stay on the same person when more come in
        let on = self.book.rows.get(self.book.at).map(|r| r.entry.clone());
        self.book.at = on.and_then(|e| rows.iter().position(|r| r.entry == e)).unwrap_or(0);
        self.book.rows = Rc::new(rows);
        cx.notify();
    }

    fn book_jump(&mut self, to: usize, cx: &mut Context<Self>) {
        self.book.at = to.min(self.book.rows.len().saturating_sub(1));
        self.book.scroll.scroll_to_item(self.book.at, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Add the people of this row, or take them off when they are all there.
    fn book_toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        let (Some(f), Some(row)) = (self.book.open, self.book.rows.get(i).cloned()) else {
            return;
        };
        let have: HashSet<String> = self.recips.list(f).iter().map(|r| key_of(r)).collect();
        if row.picked(&have) {
            while let Some(n) =
                self.recips.list(f).iter().position(|r| row.keys.contains(&recips::key_of(r)))
            {
                self.recips.remove(f, n);
            }
        } else {
            self.add_picked(f, &row.entry, cx);
        }
        self.book.at = i;
        self.recipients_changed(cx);
        cx.notify();
    }

    /// What stands at the bottom: is it still looking, how many there are.
    fn book_status(&self, cx: &App) -> String {
        let loading = self.shell.upgrade().is_some_and(|s| s.read(cx).people.loading);
        if self.book.looking {
            "Looking in the address book...".into()
        } else if loading {
            "Loading your contacts...".into()
        } else {
            match self.book.rows.len() {
                1 => "1 found".into(),
                n => format!("{n} found"),
            }
        }
    }

    fn book_list(&self, f: AddressField, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette(cx);
        let height = crate::theme::spx(ROW_H * ROWS as f32);
        if self.book.rows.is_empty() {
            let query = self.book_query(cx);
            let text = if self.book.looking {
                "Looking...".to_owned()
            } else if query.is_empty() {
                "No contacts yet. Type a name or an address".to_owned()
            } else {
                format!("Nobody found for \"{query}\"")
            };
            return div()
                .h(height)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(p.muted)
                .child(SharedString::from(text))
                .into_any_element();
        }
        let rows = self.book.rows.clone();
        let have: HashSet<String> = self.recips.list(f).iter().map(|r| key_of(r)).collect();
        let view = cx.entity().downgrade();
        let (at, scale) = (self.book.at, self.scale);
        let list = gpui::uniform_list("book-list", rows.len(), move |range, _, cx| {
            let p = crate::theme::palette(cx);
            let (on, hover) = (p.selected, p.raised);
            range
                .filter_map(|i| rows.get(i).map(|r| (i, r)))
                .map(|(i, r)| {
                    let photo = view.upgrade().and_then(|v| v.read(cx).photo_of(&r.under, cx));
                    let click = view.clone();
                    h_flex()
                        .id(("book-row", i))
                        .w_full()
                        .h(crate::theme::spx(ROW_H))
                        .pr_4()
                        .items_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .when(i == at, |d| d.bg(on))
                        .when(i != at, |d| d.hover(move |s| s.bg(hover)))
                        .on_click(move |_, _, cx| {
                            let _ = click.update(cx, |v, cx| v.book_toggle(i, cx));
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(person_row(&r.name, &r.under, photo, scale, false, &p)),
                        )
                        .when(r.picked(&have), |d| {
                            d.child(div().flex_none().text_color(p.accent).child(IconName::Check))
                        })
                        .into_any_element()
                })
                .collect()
        })
        .track_scroll(&self.book.scroll)
        .h(height);
        div()
            .relative()
            .child(list)
            .vertical_scrollbar(&self.book.scroll)
            .into_any_element()
    }

    fn book_panel(&self, f: AddressField, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette(cx);
        v_flex()
            .w(crate::theme::spx(WIDTH))
            .gap_2()
            .p_1()
            .capture_action(cx.listener(|v, _: &kinput::MoveDown, _, cx| {
                v.book_jump(v.book.at + 1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|v, _: &kinput::MoveUp, _, cx| {
                v.book_jump(v.book.at.saturating_sub(1), cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|v, _: &kinput::Escape, window, cx| {
                v.book_close(window, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&self.book.search).prefix(IconName::Search).small())
            .child(self.book_list(f, cx))
            .child(
                h_flex()
                    .pt_2()
                    .px_1()
                    .border_t_1()
                    .border_color(p.border)
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(SharedString::from(self.book_status(cx))),
                    )
                    .child(
                        Button::new("book-done")
                            .label("Done")
                            .small()
                            .primary()
                            .on_click(cx.listener(|v, _, window, cx| v.book_close(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The To / Cc / Bcc button: opens the contacts to pick from, like outlook.
    pub(super) fn book_button(&self, f: AddressField, cx: &mut Context<Self>) -> AnyElement {
        let (id, pop) = match f {
            AddressField::To => ("book-to", "book-to-pop"),
            AddressField::Cc => ("book-cc", "book-cc-pop"),
            AddressField::Bcc => ("book-bcc", "book-bcc-pop"),
        };
        let (view, change) = (cx.entity().downgrade(), cx.entity().downgrade());
        let focus = self.book.search.focus_handle(cx);
        Popover::new(pop)
            .open(self.book.open == Some(f))
            .track_focus(&focus)
            .on_open_change(move |open, window, cx| {
                let _ = change.update(cx, |v, cx| match *open {
                    true => v.book_open(f, window, cx),
                    // an other button can have opened its own list already
                    false if v.book.open == Some(f) => v.book_close(window, cx),
                    false => {}
                });
            })
            .trigger(
                Button::new(id)
                    .label(field_label(f))
                    .small()
                    .outline()
                    .w(crate::theme::spx(BOOK_W))
                    .h(crate::theme::spx(BOOK_H))
                    // not in the Tab order, Tab hops between the fields like outlook
                    .tab_stop(false)
                    .tooltip("Pick people from your contacts"),
            )
            .content(move |_, _, cx| match view.upgrade() {
                Some(v) => v.update(cx, |v, cx| v.book_panel(f, cx)),
                None => div().into_any_element(),
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn contacts_are_sorted_and_nobody_is_there_twice() {
        let mine = list(&["Zoe <zoe@x.com>", "anna <anna@x.com>"]);
        let more = list(&["Anna P <ANNA@x.com>", "Bob <bob@y.com>"]);
        assert_eq!(names(&make_rows(&[], &mine, &more, "")), ["anna", "Zoe", "Bob"]);
    }

    #[test]
    fn every_word_of_the_search_has_to_fit() {
        let mine = list(&["Anna Peeters <anna@x.com>", "Anna Smit <smit@y.com>"]);
        assert_eq!(names(&make_rows(&[], &mine, &[], "anna y.com")), ["Anna Smit"]);
        assert_eq!(names(&make_rows(&[], &mine, &[], "PEET ann")), ["Anna Peeters"]);
        assert!(make_rows(&[], &mine, &[], "nobody").is_empty());
    }

    #[test]
    fn a_whole_address_can_be_added() {
        let rows = make_rows(&[], &[], &[], " new@x.com ");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry, "new@x.com");
    }

    #[test]
    fn a_row_is_picked_when_all_its_people_are_there() {
        let mut r = Row::person("Ann <Ann@x.com>");
        let have = HashSet::from(["ann@x.com".to_owned()]);
        assert!(r.picked(&have));
        r.keys.push("bob@x.com".into());
        assert!(!r.picked(&have));
        r.keys.clear();
        assert!(!r.picked(&have));
    }
}
