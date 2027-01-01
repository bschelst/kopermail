// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contact table: A-Z letter groups like outlook, columns that fit the room, and
//! only the rows on screen are built (smooth with thousands of contacts).

use lang::tr;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::contacts::{Contact, PhoneKind};

use super::layout::{self, Cols, Row};
use crate::state::Shell;
use crate::theme::Palette;

/// the rail on the far left
const RAIL_W: f32 = 68.;
/// the contacts column on the left, see people_nav
pub(crate) const NAV_W: f32 = 220.;
/// the details card at the right, smaller in a narrow window
const CARD_W: f32 = 360.;
const CARD_W_NARROW: f32 = 300.;
/// below this window width the left column goes (the hamburger brings it back on a
/// wide window), like the folders on the mail page
const NARROW_BELOW: f32 = 1300.;

fn window_w() -> f32 {
    let w = crate::ribbon::width();
    if w > 0. { w } else { 1600. }
}

/// The window is narrow for the People page: no left column, a smaller card.
pub(crate) fn narrow() -> bool {
    window_w() < NARROW_BELOW * crate::theme::text_scale()
}

pub(crate) fn card_w() -> f32 {
    crate::theme::text_scale() * if narrow() { CARD_W_NARROW } else { CARD_W }
}

/// The list of rows, kept between frames: it remembers the measured heights.
pub struct RowsState {
    pub state: gpui::ListState,
    /// what the rows were made of last time, a change measures them again
    shape: std::cell::Cell<u64>,
}

impl Default for RowsState {
    fn default() -> Self {
        Self {
            state: gpui::ListState::new(0, gpui::ListAlignment::Top, px(600.)),
            shape: std::cell::Cell::new(0),
        }
    }
}

/// What a row needs to be drawn, made once per frame.
struct Shown {
    contacts: Vec<Contact>,
    rows: Vec<Row>,
}

/// The first phone to show in the list: mobile, else work, else any.
pub(crate) fn main_phone(c: &Contact) -> Option<&str> {
    [PhoneKind::Mobile, PhoneKind::Business, PhoneKind::Home]
        .iter()
        .find_map(|k| c.phones.iter().find(|p| p.kind == *k))
        .map(|p| p.number.as_str())
}

impl Shell {
    /// The contacts the list shows, searched and sorted, with the letter rows.
    pub(crate) fn people_rows(&self, cx: &gpui::App) -> (Vec<&Contact>, Vec<Row>) {
        let q = self
            .people
            .search
            .as_ref()
            .map(|s| s.read(cx).value().to_string())
            .unwrap_or_default();
        let list: Vec<&Contact> = self
            .people_shown()
            .into_iter()
            .filter(|c| super::matches(c, &q))
            .collect();
        layout::grouped(list, self.people.by_last)
    }

    /// Up / down: the next contact on the People page, the next mail when its list is there.
    pub(crate) fn step_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        if matches!(self.view, crate::state::View::People) {
            self.people_step(delta, cx);
        } else if self.view == crate::state::View::Mail && !self.list_has_keys() {
            // a mail being written lies over the list: a other mail did open behind it
            cx.propagate();
        } else if self.key_pane == crate::views::key_pane::KeyPane::Ai {
            self.ai_line_scroll(delta, cx);
        } else if self.thread_has_keys() {
            self.thread_step(delta, cx);
        } else if self.list_has_keys() {
            self.step(delta, cx);
        } else {
            // the calendar and the other pages: no mail list there
            cx.propagate();
        }
    }

    /// Up / down on the People page: the next or the one before opens, the list
    /// scrolls along.
    pub(crate) fn people_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let (list, rows) = self.people_rows(cx);
        let at = self
            .people
            .open
            .as_ref()
            .and_then(|id| list.iter().position(|c| &c.id == id));
        let Some(next) = layout::step_index(list.len(), at, delta) else {
            return;
        };
        let id = list[next].id.clone();
        let row = rows.iter().position(|r| *r == Row::Contact(next));
        self.people.form = None;
        self.people.open = Some(id);
        if let Some(r) = row {
            self.people.rows.state.scroll_to_reveal_item(r);
        }
        cx.notify();
    }

    /// The left column: on unless hidden, and not in a narrow window.
    pub(crate) fn people_nav_shown(&self) -> bool {
        self.settings.appearance.folder_pane && !narrow()
    }

    /// The room the table has, from the window width less the side columns.
    /// Counted in normal size pixels, cell() makes them bigger again.
    fn people_table_width(&self, side: bool) -> f32 {
        let scale = crate::theme::text_scale();
        let w = window_w() / scale;
        let nav = if self.people_nav_shown() { NAV_W } else { 0. };
        let card = if side { card_w() / scale } else { 0. };
        // the spacer gap at the end of a row and the scrollbar
        (w - RAIL_W - nav - card - 2. * layout::GAP).max(300.)
    }

    pub(super) fn people_table(
        &self,
        list: Vec<&Contact>,
        rows: Vec<Row>,
        side: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cols = layout::columns(self.people_table_width(side));
        // the same left edge and the same end spacer as a row, so the columns line up
        let head = h_flex()
            .pl(px(18.))
            .pr_5()
            .py_2()
            .gap(px(layout::GAP))
            .text_xs()
            .text_color(p.muted)
            .border_b_1()
            .border_color(p.border)
            .child(div().w(px(18. + 18. + 32. + 2. * layout::GAP)).flex_none())
            .child(cell(cols.name).child(tr!("Name")))
            .child(cell(cols.mail).child(tr!("Email")))
            .when(cols.phone > 0., |d| d.child(cell(cols.phone).child(tr!("Phone"))))
            .when(cols.company > 0., |d| d.child(cell(cols.company).child(tr!("Company"))))
            .when(cols.title > 0., |d| d.child(cell(cols.title).child(tr!("Job title"))))
            .child(div().flex_1());
        if list.is_empty() {
            let note = if self.people.loading {
                crate::ui::page_busy(tr!("Loading contacts..."), p).into_any_element()
            } else {
                let text = self.people.error.clone().unwrap_or_else(|| {
                    let searching = self
                        .people
                        .search
                        .as_ref()
                        .is_some_and(|s| !s.read(cx).value().trim().is_empty());
                    if searching { tr!("No contacts match the search") } else { tr!("No contacts") }.into()
                });
                div().p_5().text_color(p.muted).child(text).into_any_element()
            };
            return v_flex().flex_1().min_h_0().child(head).child(note);
        }
        let shown = Rc::new(Shown {
            contacts: list.into_iter().cloned().collect(),
            rows,
        });
        self.sync_people_rows(&shown);
        let pal = *p;
        let data = shown.clone();
        let render = cx.processor(move |this: &mut Shell, ix: usize, _, cx| {
            match data.rows.get(ix) {
                Some(Row::Letter(l)) => letter_row(*l, &pal).into_any_element(),
                Some(Row::Contact(i)) => match data.contacts.get(*i) {
                    Some(c) => this.contact_row(*i, c, cols, &pal, cx),
                    None => div().into_any_element(),
                },
                None => div().into_any_element(),
            }
        });
        let state = self.people.rows.state.clone();
        v_flex().flex_1().min_h_0().child(head).child(
            div()
                .id("contacts-scroll")
                .flex_1()
                .min_h_0()
                .relative()
                .child(gpui::list(state.clone(), render).size_full())
                .vertical_scrollbar(&state),
        )
    }

    /// Measure again when the rows changed; a new search or sort starts at the top.
    fn sync_people_rows(&self, shown: &Shown) {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for r in &shown.rows {
            match r {
                Row::Letter(l) => l.hash(&mut h),
                Row::Contact(i) => shown.contacts[*i].id.hash(&mut h),
            }
        }
        let now = h.finish();
        let st = &self.people.rows;
        if st.shape.replace(now) != now || st.state.item_count() != shown.rows.len() {
            st.state.reset(shown.rows.len());
        }
    }

    fn contact_row(
        &self,
        i: usize,
        c: &Contact,
        cols: Cols,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id = c.id.clone();
        let dragged = self.dragged_contacts(&c.id, &c.display_name);
        let row_group = gpui::SharedString::from(format!("contact-row-{i}"));
        let back_id = c.id.clone();
        let open = self.people.open.as_deref() == Some(c.id.as_str());
        let mail = c.emails.first().cloned().unwrap_or_default();
        let hover = p.raised;
        let in_folder = matches!(self.people.filter, super::PeopleFilter::Folder(_));
        h_flex()
            .id(("contact", i))
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .group(row_group.clone())
            // drag onto a contact folder at the left to move it there
            .on_drag(dragged, |d, _, _, cx| {
                let text = d.label.clone();
                cx.new(|_| crate::views::drag::DragLabel(text))
            })
            // the 2 px bar takes its part of the left padding, like the folder pane
            .pl(px(18.))
            .pr_5()
            .py_1p5()
            .gap(px(layout::GAP))
            .items_center()
            .border_b_1()
            .border_color(p.border.opacity(0.5))
            .cursor_pointer()
            .map(|d| crate::views::folder_pick::row_look(d, open, p))
            .when(!open, |d| d.hover(move |s| s.bg(hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.people.form = None;
                this.people.open = Some(id.clone());
                cx.notify();
            }))
            .child(self.people_check(i, &c.id, p, cx))
            .child(self.people_star(i, &c.id, row_group.clone(), p, cx))
            .child(crate::views::avatar::avatar(
                &c.display_name,
                self.photos.get(&mail),
                32.,
                self.scale,
            ))
            .child(
                cell(cols.name)
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(c.display_name.is_empty(), |d| d.text_color(p.muted))
                    .child(super::shown_name(c).to_owned()),
            )
            .child(cell(cols.mail).child(mail))
            .when(cols.phone > 0., |d| {
                d.child(
                    cell(cols.phone)
                        .text_color(p.muted)
                        .child(main_phone(c).unwrap_or_default().to_owned()),
                )
            })
            .when(cols.company > 0., |d| {
                d.child(tip_cell(("contact-company", i), cols.company, &c.company).text_color(p.muted))
            })
            .when(cols.title > 0., |d| {
                d.child(tip_cell(("contact-title", i), cols.title, &c.job_title).text_color(p.muted))
            })
            .child(div().flex_1())
            // in a folder: out of it again, back to the main contacts
            .when(in_folder, |d| {
                d.child(
                    div()
                        .opacity(0.)
                        .group_hover(row_group, |s| s.opacity(1.))
                        .child(
                            Button::new(("contact-out", i))
                                .icon(IconName::FolderInput)
                                .xsmall()
                                .ghost()
                                .tooltip(tr!("Remove from this folder (back to Your contacts)"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.move_contacts(vec![back_id.clone()], None, cx)
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}

/// A column cell of a set width that cuts its text with an ellipsis. It may shrink a
/// little when the measure of the room was off, never spill over the next column.
fn cell(w: f32) -> gpui::Div {
    div().w(crate::theme::spx(w)).flex_shrink_1().min_w_0().truncate()
}

/// A cell that can be cut: the whole text in a tooltip on hover.
fn tip_cell(id: (&'static str, usize), w: f32, text: &str) -> gpui::Stateful<gpui::Div> {
    let t = gpui::SharedString::from(text.to_owned());
    let el = cell(w).id(id).child(t.clone());
    if t.trim().is_empty() {
        return el;
    }
    el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx))
}

/// The letter over a group, like outlook's A, B, C in the people list.
fn letter_row(l: char, p: &Palette) -> gpui::Div {
    h_flex()
        .px_5()
        .pt_3()
        .pb_1()
        .gap_3()
        .items_center()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .child(l.to_string()),
        )
        .child(div().flex_1().h(px(1.)).bg(p.border))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail::contacts::Phone;

    #[test]
    fn the_list_phone_is_mobile_first() {
        let mut c = Contact::default();
        assert_eq!(main_phone(&c), None);
        c.phones.push(Phone { kind: PhoneKind::Business, number: "1".into() });
        assert_eq!(main_phone(&c), Some("1"));
        c.phones.push(Phone { kind: PhoneKind::Mobile, number: "2".into() });
        assert_eq!(main_phone(&c), Some("2"));
    }
}
