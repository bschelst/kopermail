// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The column view of the message list, like the classic table of outlook desktop:
//! ! | icon | clip | From | Subject | Received | Size | Categories | flag, with the
//! preview in grey under From and Subject.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, Div, FontWeight, SharedString, Styled, div, prelude::*, px};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use outlook_core::MessageSummary;
use settings::ListColumn;

use crate::list_view::SortBy;
use crate::state::Shell;
use crate::theme::Palette;

/// the unread bar on the left of a row, and on the right the slot of the delete
/// button that shows on hover (outlook has it there, right of the flag)
pub(super) const ROW_LEFT: f32 = super::list::UNREAD_BAR;
const DELETE_W: f32 = 22.;
/// the scrollbar lies over the right end of the list, nothing to click goes there
pub(super) const SCROLL_GAP: f32 = 16.;
pub(super) const ROW_RIGHT: f32 = DELETE_W + SCROLL_GAP;
/// the height of the first line of a row, the hover buttons are as high
const LINE_H: f32 = 20.;
/// the sender picture before the name, it fits in one line so no row gets higher
const FACE: f32 = 18.;
/// a From column with less room then this has no picture, the name needs it. For the
/// normal text size, bigger text needs more
const FACE_FROM: f32 = 110.;
/// the list width before the first paint measured it
const GUESS_RIGHT: f32 = 430.;
const GUESS_WIDE: f32 = 900.;
/// these go first when the row is too narrow, like outlook does
const DROP_FIRST: [ListColumn; 2] = [ListColumn::Categories, ListColumn::Size];
/// these give up width before anything is dropped further
const SHRINKS: [ListColumn; 2] = [ListColumn::From, ListColumn::Received];

/// What the column view keeps between frames: the width of the list (measured on
/// paint) and a column border being dragged.
#[derive(Default)]
pub(crate) struct ColumnUi {
    pub width: Rc<Cell<f32>>,
    /// column, mouse x and its width when the drag started
    pub drag: Option<(ListColumn, f32, f32)>,
    /// when the last drag ended, a click right after it is no sort
    pub drag_end: Option<std::time::Instant>,
}

/// The value of a border drag, gpui wants a view to draw under the mouse.
#[derive(Clone, Copy)]
pub(super) struct ColResize(pub ListColumn);

impl gpui::Render for ColResize {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The sort a header click gives, None for the icon column (outlook sorts that on
/// the kind of item, we have no such sort).
pub(crate) fn sort_of(c: ListColumn) -> Option<SortBy> {
    match c {
        ListColumn::Importance => Some(SortBy::Importance),
        ListColumn::Kind => None,
        ListColumn::Attachment => Some(SortBy::Files),
        ListColumn::From => Some(SortBy::From),
        ListColumn::Subject => Some(SortBy::Subject),
        ListColumn::Received => Some(SortBy::Date),
        ListColumn::Size => Some(SortBy::Size),
        ListColumn::Categories => Some(SortBy::Categories),
        ListColumn::Flag => Some(SortBy::Flag),
    }
}

/// Click on a header: a new column sorts its normal way, the same one turns around.
pub(crate) fn header_click(current: SortBy, desc: bool, clicked: SortBy) -> (SortBy, bool) {
    if current == clicked {
        (clicked, !desc)
    } else {
        (clicked, true)
    }
}

/// The arrow in the header points up for A to Z and oldest first.
pub(crate) fn ascending(sort: SortBy, desc: bool) -> bool {
    match sort {
        // the normal way of text is A first
        SortBy::From | SortBy::Subject | SortBy::Categories => desc,
        _ => !desc,
    }
}

/// The widths the columns get on a row of `avail` pixels. Subject takes the rest;
/// when it gets too small Categories and Size go, then From and Received shrink.
pub(crate) fn fit(cols: &[(ListColumn, f32)], avail: f32) -> Vec<(ListColumn, f32)> {
    let subject_min = ListColumn::Subject.width_range().0;
    let others = |l: &[(ListColumn, f32)]| -> f32 {
        l.iter()
            .filter(|(c, _)| *c != ListColumn::Subject)
            .map(|(_, w)| *w)
            .sum()
    };
    let mut list: Vec<(ListColumn, f32)> = cols.to_vec();
    for drop in DROP_FIRST {
        if avail - others(&list) >= subject_min {
            break;
        }
        list.retain(|(c, _)| *c != drop);
    }
    let short = subject_min - (avail - others(&list));
    if short > 0. {
        let slack: f32 = list
            .iter()
            .filter(|(c, _)| SHRINKS.contains(c))
            .map(|(c, w)| (w - c.width_range().0).max(0.))
            .sum();
        if slack > 0. {
            let part = (short / slack).min(1.);
            list = list
                .into_iter()
                .map(|(c, w)| {
                    if SHRINKS.contains(&c) {
                        (c, w - (w - c.width_range().0).max(0.) * part)
                    } else {
                        (c, w)
                    }
                })
                .collect();
        }
    }
    let rest = (avail - others(&list)).max(subject_min);
    list.into_iter()
        .map(|(c, w)| {
            if c == ListColumn::Subject {
                (c, rest)
            } else {
                (c, w)
            }
        })
        .collect()
}

/// Size like outlook writes it: always KB below a MB, empty when unknown.
pub(crate) fn size_label(bytes: u64) -> String {
    const KB: u64 = 1024;
    match bytes {
        0 => String::new(),
        b if b < KB * KB => format!("{} KB", b.div_ceil(KB)),
        b => format!("{:.1} MB", b as f64 / (KB * KB) as f64),
    }
}

/// The icon of the kind of item. Plain mail has none, like outlook: only a invite,
/// a draft or a mail that was answered or forwarded gets one.
fn kind_icon(m: &MessageSummary) -> Option<IconName> {
    match () {
        _ if m.invite => Some(IconName::Calendar),
        _ if m.is_draft => Some(IconName::Pencil),
        _ if m.verb == 1 => Some(IconName::Reply),
        _ if m.verb == 2 => Some(IconName::Forward),
        _ => None,
    }
}

/// Is there room for the picture: a mail in a opened conversation goes in, so it has less
fn has_face(width: f32, child: bool, text_scale: f32) -> bool {
    let indent = if child { super::list::CHILD_INDENT } else { 0. };
    width - indent >= FACE_FROM * text_scale
}

/// The address the picture of a row is of. In Sent the row shows who it went to, the
/// photo of the sender (yourself) does not belong there: None, then the initials
fn face_address<'a>(m: &'a MessageSummary, shown: &str) -> Option<&'a str> {
    (shown == m.from.trim()).then_some(m.from_address.as_str())
}

impl Shell {
    /// The columns that show and their widths on the list as wide as it is now.
    pub(super) fn column_fit(&self) -> Vec<(ListColumn, f32)> {
        let c = &self.settings.list_columns;
        // no size known for any mail here (the server did not give it): no empty column
        let sizes = self.visible_messages().iter().any(|m| m.size > 0);
        let wanted: Vec<(ListColumn, f32)> = c
            .visible()
            .into_iter()
            .filter(|col| sizes || *col != ListColumn::Size)
            .map(|col| (col, c.width(col)))
            .collect();
        let measured = self.list_cols.width.get();
        let width = if measured > 0. {
            measured
        } else if self.settings.mail.reading_pane == settings::ReadingPane::Right {
            GUESS_RIGHT
        } else {
            GUESS_WIDE
        };
        fit(&wanted, (width - ROW_LEFT - ROW_RIGHT).max(0.))
    }

    /// One mail as a table row, the preview line under From and Subject.
    pub(super) fn column_row(
        &self,
        i: usize,
        m: &MessageSummary,
        selected: bool,
        fit: &[(ListColumn, f32)],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = self.settings.appearance.compact;
        // a mail under a opened conversation: smaller, no preview
        let child = self.conv_children.contains_key(&m.id);
        let mut line = h_flex().h(crate::theme::spx(LINE_H)).items_center().overflow_hidden();
        for (col, w) in fit {
            line = line.child(
                self.column_cell(i, m, (*col, *w), selected, p, cx)
                    .w(px(*w))
                    .flex_none(),
            );
        }
        let line = line.child(delete_slot(i, m, p, cx));
        let preview = self.settings.mail.list_preview
            && !compact
            && !child
            && !m.preview.trim().is_empty();
        // the preview starts where From starts, like outlook
        let lead: f32 = fit
            .iter()
            .take_while(|(c, _)| !matches!(c, ListColumn::From | ListColumn::Subject))
            .map(|(_, w)| *w)
            .sum();
        // the unread bar of the frame is the room on the left (ROW_LEFT), the delete
        // slot the room on the right (ROW_RIGHT)
        let row = v_flex()
            .py(px(if compact || child { 1. } else { 2. }))
            .when(child, |d| d.text_xs())
            .when(!child, |d| d.text_sm())
            .child(line)
            .when(preview, |d| {
                d.child(
                    div()
                        .pl(px(lead + 4.))
                        .pr(px(ROW_RIGHT))
                        .truncate()
                        .text_color(p.muted)
                        .child(super::list::list_preview(&m.preview)),
                )
            });
        super::list::row_frame(
            i,
            m,
            selected,
            super::list::Frame::Columns,
            self.drag_ids(&m.id),
            row,
            p,
            cx,
        )
    }

    fn column_cell(
        &self,
        i: usize,
        m: &MessageSummary,
        (col, width): (ListColumn, f32),
        selected: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let unread = !m.is_read;
        // unread like outlook: sender, subject, date and size bold in the accent colour
        let ink = self
            .rule_ink(m, p)
            .unwrap_or(if unread { p.accent } else { p.text });
        let cell = || {
            h_flex()
                .items_center()
                .min_w_0()
                .px_1()
                .overflow_hidden()
                .text_color(ink)
                .when(unread, |d| d.font_weight(FontWeight::BOLD))
        };
        let icon = |on: bool, i: IconName, c: gpui::Hsla| {
            cell()
                .justify_center()
                .text_color(c)
                .when(on, |d| d.child(Icon::new(i).size(px(14.))))
        };
        match col {
            ListColumn::Importance => cell().justify_center().when(m.high_importance, |d| {
                d.text_color(p.danger)
                    .font_weight(FontWeight::BOLD)
                    .child("!")
            }),
            ListColumn::Kind => self.kind_cell(i, m, p, cx),
            ListColumn::Attachment => icon(m.has_attachments, IconName::Paperclip, p.muted),
            ListColumn::From => {
                let who = crate::list_view::row_name(m, self.list_shows_to());
                let key = self.conv_key(m);
                let key: &str = &key;
                let count = self.thread_counts.get(key).copied();
                let child = self.conv_children.contains_key(&m.id);
                let slot = if self.thread_counts.values().any(|&n| n > 1) { super::list::ARROW_SLOT } else { 0. };
                cell()
                    .gap_1()
                    // under a opened conversation the sender goes in a bit
                    .when(child, |d| d.pl(px(super::list::CHILD_INDENT + slot)))
                    .map(|d| {
                        if !child && count.is_some_and(|n| n > 1) {
                            let open = self.expanded_convs.contains(key);
                            d.child(super::list::conv_chevron(i, key, open, p, cx))
                        } else if !child && slot > 0. {
                            // a empty arrow room, so this name stands under the others
                            d.child(div().flex_none().w(px(16.)))
                        } else {
                            d
                        }
                    })
                    .when(has_face(width, child, crate::theme::text_scale()), |d| {
                        let photo = face_address(m, &who).and_then(|a| self.photos.get(a));
                        d.child(super::avatar::avatar(&who, photo, FACE, self.scale))
                    })
                    .child(div().min_w_0().truncate().child(SharedString::from(who)))
            }
            // a opened mail shows its folder there when it is a other one, in grey
            ListColumn::Subject if self.conv_children.contains_key(&m.id) => cell()
                .text_color(p.muted)
                .font_weight(FontWeight::NORMAL)
                .children(
                    self.other_folder_name(m)
                        .map(|f| div().truncate().child(SharedString::from(f))),
                ),
            ListColumn::Subject => self.subject_cell(i, m, p, cx),
            // the full date and time, outlook does not shorten it to the time for today
            ListColumn::Received => cell().child(div().truncate().child(super::list::full_date(
                m.received,
                self.settings.regional.time_format,
                self.settings.regional.date_style,
            ))),
            // left aligned like outlook, under the header text
            ListColumn::Size => cell().child(div().truncate().child(size_label(m.size))),
            ListColumn::Categories => self.categories_cell(i, m, selected, p, cx),
            ListColumn::Flag => self.flag_cell(i, m, p, cx),
        }
    }

    /// Subject in accent when unread, with the small marks the compact list has too.
    fn subject_cell(
        &self,
        i: usize,
        m: &MessageSummary,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let unread = !m.is_read;
        let key = self.conv_key(m);
        let key: &str = &key;
        let count = self.thread_counts.get(key).copied().unwrap_or(1);
        let subject = if m.subject.is_empty() {
            "(no subject)".to_owned()
        } else {
            m.subject.clone()
        };
        h_flex()
            .items_center()
            .min_w_0()
            // some air between the conversation count and Received
            .pl_1()
            .pr_3()
            .gap_2()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if unread { p.accent } else { p.text })
                    .when(unread, |d| d.font_weight(FontWeight::BOLD))
                    .child(SharedString::from(subject)),
            )
            .when(count > 1, |d| {
                d.child(super::list::conv_count(i, key, count, p, cx))
            })
            .when(m.mentioned, |d| {
                d.child(div().flex_none().text_color(p.accent).child("@"))
            })
            .when(m.is_draft, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.danger)
                        .child("[Draft]"),
                )
            })
            .when(m.pinned, |d| {
                d.child(div().flex_none().text_color(p.accent).child(IconName::Pin))
            })
    }

    /// The kind icon, the check box over it on hover or while picking mails.
    fn kind_cell(&self, i: usize, m: &MessageSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let checking = !self.selection.is_empty();
        let checked = self.selection.contains(&m.id);
        let group = SharedString::from(format!("row-{i}"));
        div()
            .relative()
            .h(crate::theme::spx(LINE_H))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.muted)
                    .when(checking, |d| d.opacity(0.))
                    .group_hover(group.clone(), |s| s.opacity(0.))
                    .children(kind_icon(m).map(|k| Icon::new(k).size(px(14.)))),
            )
            .child(
                super::list::check_cell(i, m.id.clone(), checked, p, cx)
                    .absolute()
                    .inset_0()
                    .when(!checking, |d| d.opacity(0.))
                    .group_hover(group, |s| s.opacity(1.)),
            )
    }

    /// The flag, a click sets or clears it like in outlook. A faint one on hover.
    fn flag_cell(&self, i: usize, m: &MessageSummary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let id = m.id.clone();
        let group = SharedString::from(format!("row-{i}"));
        let flagged = m.flagged;
        h_flex().justify_center().child(
            div()
                .id(("flag", i))
                .cursor_pointer()
                .text_color(p.flag)
                .when(!flagged, |d| {
                    d.text_color(p.muted)
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    // the flag works on the open mail, so pick this one first
                    if this.selected_message.as_deref() != Some(id.as_str()) {
                        this.selection.clear();
                        this.click_message(id.clone(), false, false, cx);
                    }
                    this.toggle_flag(cx);
                    cx.notify();
                }))
                .child(Icon::new(IconName::Flag).size(px(14.))),
        )
    }

    /// Category squares and names. On hover a empty square at the start like outlook,
    /// a click on it gives the categories to pick from for this mail.
    fn categories_cell(
        &self,
        i: usize,
        m: &MessageSummary,
        selected: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        use gpui_kit::component::menu::DropdownMenu as _;
        let group = SharedString::from(format!("row-{i}"));
        let first = m
            .categories
            .first()
            .map(|n| super::reader::category_color(n, &self.categories, p));
        let square = div()
            .size(px(10.))
            .when_some(first, |d, c| d.bg(c))
            .when(first.is_none(), |d| d.border_1().border_color(p.muted));
        let this = cx.entity().downgrade();
        let id = m.id.clone();
        let pick = Button::new(("cat-pick", i))
            .ghost()
            .xsmall()
            .tooltip("Categorize")
            .child(square)
            .dropdown_menu(move |menu, _, cx| {
                // the categories work on the open mail, so pick this one first
                let Some(shell) = this.upgrade() else {
                    return menu;
                };
                let open = shell.read(cx).selected_message.as_deref() == Some(id.as_str());
                if !open {
                    let id = id.clone();
                    shell.update(cx, |s, cx| {
                        s.selection.clear();
                        s.click_message(id, false, false, cx);
                    });
                }
                let (cats, chosen) = {
                    let s = shell.read(cx);
                    (
                        s.categories.clone(),
                        s.selected()
                            .map(|m| m.categories.clone())
                            .unwrap_or_default(),
                    )
                };
                super::row_menu::category_items(menu, &this, &cats, &chosen)
            });
        // a open menu needs its button drawn, so on the open mail it stays
        let pick = div()
            .flex_none()
            .when(first.is_none() && !selected, |d| {
                d.invisible().group_hover(group, |s| s.visible())
            })
            .child(pick);
        let mut c = h_flex()
            .items_center()
            .min_w_0()
            .gap_1()
            .overflow_hidden()
            .child(pick);
        for name in m.categories.iter().skip(1).take(2) {
            let color = super::reader::category_color(name, &self.categories, p);
            c = c.child(div().flex_none().size(px(10.)).bg(color));
        }
        c.child(
            div()
                .truncate()
                .text_color(p.muted)
                .child(m.categories.join(", ")),
        )
    }
}

/// The delete button right of the last column, only on hover like outlook.
fn delete_slot(
    i: usize,
    m: &MessageSummary,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let group = SharedString::from(format!("row-{i}"));
    let id = m.id.clone();
    let (muted, hover) = (p.muted, p.danger);
    div()
        .id(("col-delete", i))
        .flex_none()
        .w(crate::theme::spx(DELETE_W))
        .mr(px(SCROLL_GAP))
        .h(crate::theme::spx(LINE_H))
        .flex()
        .items_center()
        .justify_center()
        .text_color(muted)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover))
        // hidden, not only see-through: else it takes clicks meant for the row
        .invisible()
        .group_hover(group, |s| s.visible())
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Delete").build(window, cx)
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.remove_message_id(id.clone(), None, cx);
            cx.notify();
        }))
        .child(Icon::new(IconName::Trash).size(px(14.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(ListColumn, f32)> {
        let c = settings::ListColumns::default();
        c.visible()
            .into_iter()
            .map(|col| (col, c.width(col)))
            .collect()
    }

    fn cols(l: &[(ListColumn, f32)]) -> Vec<ListColumn> {
        l.iter().map(|(c, _)| *c).collect()
    }

    fn width_of(l: &[(ListColumn, f32)], c: ListColumn) -> f32 {
        l.iter().find(|(x, _)| *x == c).map_or(0., |(_, w)| *w)
    }

    #[test]
    fn wide_row_keeps_all_and_subject_takes_the_rest() {
        let out = fit(&all(), 1200.);
        assert_eq!(cols(&out), ListColumn::ALL);
        let total: f32 = out.iter().map(|(_, w)| w).sum();
        assert!((total - 1200.).abs() < 0.01);
        assert_eq!(width_of(&out, ListColumn::From), 180.);
    }

    #[test]
    fn narrow_row_drops_categories_then_size() {
        // everything but subject is 180+165+70+110+4*22 = 613
        let out = fit(&all(), 600.);
        assert!(!cols(&out).contains(&ListColumn::Categories));
        assert!(cols(&out).contains(&ListColumn::Size));
        let out = fit(&all(), 520.);
        assert!(!cols(&out).contains(&ListColumn::Categories));
        assert!(!cols(&out).contains(&ListColumn::Size));
        assert!(width_of(&out, ListColumn::Subject) >= 80.);
    }

    #[test]
    fn very_narrow_row_shrinks_from_and_received() {
        let out = fit(&all(), 330.);
        let from = width_of(&out, ListColumn::From);
        let recv = width_of(&out, ListColumn::Received);
        assert!((60. ..180.).contains(&from));
        assert!((60. ..120.).contains(&recv));
        assert!((width_of(&out, ListColumn::Subject) - 80.).abs() < 0.01);
        // smaller than the minimums: all at their minimum, nothing negative
        let out = fit(&all(), 10.);
        assert_eq!(width_of(&out, ListColumn::From), 60.);
        assert_eq!(width_of(&out, ListColumn::Subject), 80.);
    }

    #[test]
    fn the_picture_is_of_the_name_on_the_row() {
        let m = MessageSummary {
            from: " Ann ".into(),
            from_address: "ann@example.com".into(),
            to: "Bob <bob@example.com>".into(),
            ..Default::default()
        };
        let shown = |to| crate::list_view::row_name(&m, to);
        assert_eq!(face_address(&m, &shown(false)), Some("ann@example.com"));
        // Sent shows Bob: not the photo of Ann next to it
        assert_eq!(face_address(&m, &shown(true)), None);
        // the normal column has room for it, the smallest one not
        let normal = ListColumn::From.default_width();
        assert!(has_face(normal, false, 1.) && has_face(normal, true, 1.));
        assert!(!has_face(ListColumn::From.width_range().0, false, 1.));
        // a mail in a conversation goes in, and big text needs more: the name goes first
        assert!(has_face(FACE_FROM, false, 1.) && !has_face(FACE_FROM, true, 1.));
        assert!(!has_face(FACE_FROM, false, 1.5));
    }

    #[test]
    fn header_click_toggles() {
        assert_eq!(
            header_click(SortBy::Date, true, SortBy::Date),
            (SortBy::Date, false)
        );
        assert_eq!(
            header_click(SortBy::Date, false, SortBy::Date),
            (SortBy::Date, true)
        );
        assert_eq!(
            header_click(SortBy::Date, false, SortBy::From),
            (SortBy::From, true)
        );
        assert_eq!(sort_of(ListColumn::Received), Some(SortBy::Date));
        assert_eq!(sort_of(ListColumn::Kind), None);
        assert!(!ascending(SortBy::Date, true), "newest first points down");
        assert!(ascending(SortBy::From, true), "A first points up");
    }

    #[test]
    fn sizes() {
        assert_eq!(size_label(0), "");
        assert_eq!(size_label(1), "1 KB");
        assert_eq!(size_label(10 * 1024 + 1), "11 KB");
        assert_eq!(size_label(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
