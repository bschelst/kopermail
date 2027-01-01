// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The header row of the column view, like outlook desktop: a click sorts on the
//! column (again turns it around), a drag on a border resizes, right click has
//! Arrange By, Field Chooser and the rest.

use lang::{tr, trc, trn};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Div, DragMoveEvent, MouseButton, MouseDownEvent, SharedString, Styled,
    WeakEntity, Window, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use settings::{ListColumn, ListLayout};

use super::list_columns::{ColResize, ROW_LEFT, ROW_RIGHT, ascending, header_click, sort_of};
use crate::list_view::SortBy;
use crate::state::Shell;
use crate::theme::Palette;

const HEAD_H: f32 = 24.;
/// the title row above the list shows everything from this width, the labels of its
/// buttons from the second (by eye: a long folder name next to the three buttons)
const TITLE_FULL_W: f32 = 400.;
const TITLE_LABELS_W: f32 = 330.;
const GRIP_W: f32 = 5.;
/// about the width of "From: " and 18 characters on the Filter button
const FILTER_LABEL_W: f32 = 190.;
/// letters of a folder name that fit next to the buttons, and the width of one more
const TITLE_SHORT: usize = 6;
const TITLE_CHAR_W: f32 = 10.;
/// one letter on a button of that row
const LABEL_CHAR_W: f32 = 10.;
/// a click right after a border drag is the end of that drag, not a sort
const AFTER_DRAG: Duration = Duration::from_millis(300);

/// The Arrange By choices, in the order outlook lists them.
const ARRANGE: [SortBy; 8] = [
    SortBy::Date,
    SortBy::From,
    SortBy::Categories,
    SortBy::Flag,
    SortBy::Size,
    SortBy::Subject,
    SortBy::Files,
    SortBy::Importance,
];

impl Shell {
    /// The row above the list: folder name, how many shown, filter, sort and layout.
    /// Narrow it gives way in steps: first the count goes, then the button labels (the
    /// icons stay), the folder name is cut with "..." last.
    pub(super) fn list_title_row(
        &self,
        loading: bool,
        shown: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let (width, _) = self.list_title_size.get();
        // not measured yet counts as wide
        let wide = |min: f32| width <= 0. || width >= min * crate::theme::text_scale();
        // a sender or subject filter puts a long label on Filter: the other buttons then
        // need more room for their words, else By date and Columns were cut at the edge
        let extra = if self.list_text_filter.is_some() { FILTER_LABEL_W } else { 0. };
        // the limits are made for a short name like Inbox, a longer one needs its own room
        let long = self.list_title().chars().count().saturating_sub(TITLE_SHORT) as f32;
        let extra = extra + (long * TITLE_CHAR_W).min(FILTER_LABEL_W);
        // also made for the english words, other languages have longer ones
        let longer = |text: &str, english: &str| {
            text.chars().count().saturating_sub(english.chars().count()) as f32 * LABEL_CHAR_W
        };
        let extra = extra
            + longer(tr!("Filter"), "Filter")
            + longer(trc!("list|Columns"), "Columns")
            + longer(&tr!("By {what}", what = tr!("Date")), "By Date");
        let more = extra + longer(&trn!(shown, "{n} shown", "{n} shown"), &format!("{shown} shown"));
        let (count, labels) = (wide(TITLE_FULL_W + more), wide(TITLE_LABELS_W + extra));
        h_flex()
            .relative()
            .gap_2()
            .px_4()
            .py_2()
            .items_center()
            .border_b_1()
            .border_color(p.border)
            .child(crate::ui::size_probe(
                self.list_title_size.clone(),
                cx.entity().downgrade(),
            ))
            .child(
                gpui_kit::component::v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.list_title()),
                    )
                    // in search the hint under the title, it may wrap but is never cut
                    .children(self.list_subtitle(cx).map(|t| {
                        use crate::views::search_box::Subtitle;
                        match t {
                            // the spinner turns by itself, the status bar can be taken by the sync
                            Subtitle::Busy(t) => crate::ui::busy(t, p).into_any_element(),
                            Subtitle::Failed(t) => div()
                                .text_xs()
                                .text_color(p.danger)
                                .child(t)
                                .into_any_element(),
                            Subtitle::Plain(t) => div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(t)
                                .into_any_element(),
                        }
                    })),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .items_center()
                    // no "0 shown" while the folder still loads
                    .children((count && !loading && self.search_results.is_none()).then(|| {
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .mr_2()
                            .child(trn!(shown, "{n} shown", "{n} shown"))
                    }))
                    .child(self.list_filter_button(labels, cx))
                    .child(self.list_sort_button(labels, cx))
                    .child(self.list_layout_button(labels, cx)),
            )
    }

    /// Filter above the list, like outlook: all, unread, flagged, to me...
    pub(super) fn list_filter_button(&self, labels: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::list_view::ListFilter;
        use gpui_kit::component::button::ButtonVariants as _;
        use gpui_kit::component::menu::DropdownMenu as _;
        let current = self.list_filter;
        let text = self.list_text_filter.as_ref().map(|t| t.label());
        let on = current != ListFilter::All || text.is_some();
        let this = cx.entity().downgrade();
        Button::new("list-filter")
            .icon(IconName::ListFilter)
            // a narrow title row: only the icon, but a filter that is on keeps its name
            .when(labels || on, |b| {
                b.label(match (&text, current) {
                    (Some(t), _) => t.clone(),
                    (None, ListFilter::All) => tr!("Filter").to_owned(),
                    (None, f) => f.label().to_owned(),
                })
            })
            .small()
            .when(on, |b| b.outline())
            .when(!on, |b| b.ghost())
            .tooltip(tr!("Show only some of the mails in this list: unread, from a sender, a subject..."))
            .dropdown_menu(move |menu, _, cx| {
                let menu = filter_items(menu, &this, current).separator();
                super::row_menu::text_filter_items(menu, &this, cx)
            })
    }

    /// Only the mails of one sender or subject, None: all again. It reads the whole
    /// folder from the cache then, not only the first page.
    pub(crate) fn set_text_filter(
        &mut self,
        f: Option<crate::list_view::TextFilter>,
        cx: &mut Context<Self>,
    ) {
        self.list_text_filter = f;
        self.list_limit = crate::state::PAGE;
        self.collapsed_groups.clear();
        self.reload_from_store();
        cx.notify();
    }

    /// Sort above the list: on what, and which way round.
    /// One click between the compact list and the columns of outlook desktop, right in
    /// the list title: hidden in the View tab nobody found it.
    pub(super) fn list_layout_button(&self, labels: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::button::ButtonVariants as _;
        let columns = self.settings.list_columns.layout == settings::ListLayout::Columns;
        Button::new("list-layout")
            .icon(if columns {
                IconName::List
            } else {
                IconName::Table
            })
            .when(labels, |b| b.label(if columns { tr!("Compact") } else { trc!("list|Columns") }))
            .small()
            .ghost()
            .tooltip(if columns {
                tr!("Show the mails as a compact list")
            } else {
                tr!("Show the mails in columns, like Outlook: From, Subject, Received, Size")
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.update_settings(
                    move |s| {
                        s.list_columns.layout = if columns {
                            settings::ListLayout::Compact
                        } else {
                            settings::ListLayout::Columns
                        }
                    },
                    cx,
                );
            }))
    }

    pub(super) fn list_sort_button(&self, labels: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::list_view::SortBy;
        use gpui_kit::component::button::ButtonVariants as _;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let (current, desc) = (self.list_sort, self.list_desc);
        let this = cx.entity().downgrade();
        let set = move |t: gpui::WeakEntity<Self>, by: Option<SortBy>, d: Option<bool>| {
            move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                let _ = t.update(cx, |s, cx| {
                    if let Some(by) = by {
                        s.list_sort = by;
                    }
                    if let Some(d) = d {
                        s.list_desc = d;
                    }
                    s.collapsed_groups.clear();
                    s.reload_from_store();
                    s.want_oldest(cx);
                    cx.notify();
                });
            }
        };
        let (first, last) = match current {
            SortBy::Date => (tr!("Newest on top"), tr!("Oldest on top")),
            SortBy::From | SortBy::Subject | SortBy::Categories => (tr!("A on top"), tr!("Z on top")),
            SortBy::Size => (tr!("Largest on top"), tr!("Smallest on top")),
            _ => (tr!("Marked on top"), tr!("Marked at the bottom")),
        };
        Button::new("list-sort")
            .icon(IconName::ArrowUpDown)
            .when(labels, |b| b.label(tr!("By {what}", what = lang::inside(current.label()))))
            .small()
            .ghost()
            .tooltip(tr!("Sort this list"))
            .dropdown_menu(move |mut menu, _, _| {
                for by in SortBy::ALL {
                    menu = menu.item(
                        PopupMenuItem::new(by.label())
                            .checked(by == current)
                            .on_click(set(this.clone(), Some(by), None)),
                    );
                }
                menu.separator()
                    .item(PopupMenuItem::new(first).checked(desc).on_click(set(
                        this.clone(),
                        None,
                        Some(true),
                    )))
                    .item(PopupMenuItem::new(last).checked(!desc).on_click(set(
                        this.clone(),
                        None,
                        Some(false),
                    )))
            })
    }

    /// The header row above the table, its cells as wide as the cells of the rows.
    pub(super) fn column_header(
        &self,
        fit: &[(ListColumn, f32)],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        // measure the list each paint; a new width draws the rows again
        let width = self.list_cols.width.clone();
        let this = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |b, _, cx| {
                let w = f32::from(b.size.width);
                if (width.get() - w).abs() > 0.5 {
                    width.set(w);
                    let this = this.clone();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let subject_at = fit.iter().position(|(c, _)| *c == ListColumn::Subject);
        let mut row = h_flex()
            .relative()
            .flex_none()
            .overflow_hidden()
            .pl(px(ROW_LEFT))
            .pr(px(ROW_RIGHT))
            .border_b_1()
            .border_color(p.border)
            .text_xs()
            .text_color(p.muted)
            .child(measure);
        for (idx, (col, w)) in fit.iter().enumerate() {
            // right of Subject the border to drag is the left one
            let left_grip = subject_at.is_some_and(|s| idx > s);
            row = row.child(self.header_cell(idx, *col, *w, left_grip, p, cx));
        }
        row
    }

    fn header_cell(
        &self,
        idx: usize,
        col: ListColumn,
        w: f32,
        left_grip: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let show_to = self.list_shows_to();
        // the far right header is the filter of outlook, not a sort
        let filter_head = col == ListColumn::Flag;
        let sort = if filter_head { None } else { sort_of(col) };
        let arrow = (sort == Some(self.list_sort))
            .then(|| sort_triangle(ascending(self.list_sort, self.list_desc)));
        let icon_col = !col.resizable() && col != ListColumn::Subject;
        let label: AnyElement = match col {
            ListColumn::Importance => div()
                .font_weight(gpui::FontWeight::BOLD)
                .child("!")
                .into_any_element(),
            ListColumn::Kind => head_icon(IconName::File),
            ListColumn::Attachment => head_icon(IconName::Paperclip),
            ListColumn::Flag => self.filter_head(cx).into_any_element(),
            c => {
                let text = match c {
                    ListColumn::From if show_to => tr!("To"),
                    ListColumn::Received if show_to => trc!("date|Sent"),
                    c => c.label(),
                };
                div().truncate().child(text).into_any_element()
            }
        };
        let hover = p.raised;
        let this = cx.entity().downgrade();
        let (drop_line, ghost_bg, ghost_border, ghost_text) = (p.accent, p.surface, p.accent, p.text);
        let ghost_label: SharedString = match col {
            ListColumn::From if show_to => tr!("To").into(),
            ListColumn::Received if show_to => trc!("date|Sent").into(),
            c => c.label().into(),
        };
        h_flex()
            .id(("col-head", idx))
            .relative()
            .flex_none()
            .w(px(w))
            .h(crate::theme::spx(HEAD_H))
            .px_1()
            .gap_1()
            .items_center()
            .when(icon_col, |d| d.justify_center().px_0())
            .border_r_1()
            .border_color(p.border)
            .when(sort.is_some(), |d| {
                d.cursor_pointer().hover(move |s| s.bg(hover))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(by) = sort else {
                    return;
                };
                let after_drag = this.list_cols.drag.is_some()
                    || this
                        .list_cols
                        .drag_end
                        .is_some_and(|t| t.elapsed() < AFTER_DRAG);
                if after_drag {
                    return;
                }
                let (by, desc) = header_click(this.list_sort, this.list_desc, by);
                set_sort(this, by, desc, cx);
                cx.notify();
            }))
            // drag a header onto a other one to move the column there, like outlook;
            // the border grip starts its own drag first, that one stays a resize
            .on_drag(ColMove(col), move |_, _, _, cx| {
                let label = ghost_label.clone();
                cx.new(|_| ColMoveGhost {
                    label,
                    bg: ghost_bg,
                    border: ghost_border,
                    text: ghost_text,
                })
            })
            .drag_over::<ColMove>(move |s, d: &ColMove, _, _| {
                if d.0 == col {
                    s
                } else {
                    // the cell it lands on lights up, it goes before (or after) that one
                    s.bg(drop_line.opacity(0.25))
                }
            })
            .on_drop(cx.listener(move |this, d: &ColMove, _, cx| {
                this.drop_column(d.0, col, cx);
            }))
            .child(label)
            // the icon columns are to narrow for an arrow, outlook leaves it out there too
            .when(!icon_col, |d| {
                d.children(arrow.map(|a| div().flex_none().text_color(p.muted).child(a)))
            })
            .when(col.resizable(), |d| {
                d.child(grip(idx, col, left_grip, p, cx))
            })
            .context_menu(move |menu, window, cx| header_menu(menu, &this, col, window, cx))
    }

    /// The funnel at the far right of the header, like outlook: the list filter.
    fn filter_head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::list_view::ListFilter;
        use gpui_kit::component::Selectable as _;
        use gpui_kit::component::button::ButtonVariants as _;
        use gpui_kit::component::menu::DropdownMenu as _;
        let current = self.list_filter;
        let this = cx.entity().downgrade();
        Button::new("col-filter")
            .icon(gpui_kit::component::Icon::new(IconName::Funnel).size(px(13.)))
            .ghost()
            .xsmall()
            .when(current != ListFilter::All, |b| b.selected(true))
            .tooltip(tr!("Filter"))
            .dropdown_menu(move |menu, _, _| filter_items(menu, &this, current))
    }

    /// A header dropped on the header of `target`. To the left: it goes before that
    /// one, to the right: after it. Saved like the Field Chooser.
    fn drop_column(&mut self, moved: ListColumn, target: ListColumn, cx: &mut Context<Self>) {
        if moved == target {
            return;
        }
        let shown = self.settings.list_columns.visible();
        let (Some(from), Some(to)) = (
            shown.iter().position(|c| *c == moved),
            shown.iter().position(|c| *c == target),
        ) else {
            return;
        };
        // moving right lands after the target: before the one after it (or at the end)
        let before = if from < to {
            shown.get(to + 1).copied()
        } else {
            Some(target)
        };
        // no sort from the click that ends this drag
        self.list_cols.drag_end = Some(Instant::now());
        self.update_settings(
            |st| st.list_columns = st.list_columns.with_moved(moved, before),
            cx,
        );
        cx.notify();
    }

    /// A border drag let go: keep the widths.
    fn end_column_drag(&mut self, cx: &mut Context<Self>) {
        if self.list_cols.drag.take().is_none() {
            return;
        }
        self.list_cols.drag_end = Some(Instant::now());
        // the widths go along, a settings.json changed outside has the old ones
        let columns = self.settings.list_columns.clone();
        self.update_settings(move |st| st.list_columns = columns, cx);
        cx.notify();
    }
}

/// A header being dragged to an other place.
#[derive(Clone, Copy)]
struct ColMove(ListColumn);

/// What hangs under the pointer while a header is dragged: its name in a small box.
struct ColMoveGhost {
    label: SharedString,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    text: gpui::Hsla,
}

impl gpui::Render for ColMoveGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_0p5()
            .text_xs()
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .rounded_sm()
            .text_color(self.text)
            .opacity(0.9)
            .child(self.label.clone())
    }
}

/// The band on a column border that drags its width.
fn grip(
    idx: usize,
    col: ListColumn,
    left: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let sign = if left { -1. } else { 1. };
    let line = p.accent;
    div()
        .id(("col-grip", idx))
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(GRIP_W))
        .when(left, |d| d.left_0())
        .when(!left, |d| d.right_0())
        .cursor_col_resize()
        .hover(move |s| s.bg(line))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                let w = this.settings.list_columns.width(col);
                this.list_cols.drag = Some((col, f32::from(ev.position.x), w));
            }),
        )
        // a click on the border is no sort
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_drag(ColResize(col), |d, _, _, cx| cx.new(|_| *d))
        .on_drag_move(
            cx.listener(move |this, e: &DragMoveEvent<ColResize>, _, cx| {
                if e.drag(cx).0 != col {
                    return;
                }
                let Some((c, start_x, start_w)) = this.list_cols.drag.filter(|d| d.0 == col) else {
                    return;
                };
                let x = f32::from(e.event.position.x);
                this.settings.list_columns = this
                    .settings
                    .list_columns
                    .with_width(c, start_w + sign * (x - start_x));
                cx.notify();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.end_column_drag(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.end_column_drag(cx)),
        )
}

/// The choices of the list filter, above the list and in the header.
fn filter_items(
    menu: PopupMenu,
    this: &WeakEntity<Shell>,
    current: crate::list_view::ListFilter,
) -> PopupMenu {
    crate::list_view::ListFilter::ALL
        .into_iter()
        .fold(menu, |menu, f| {
            let t = this.clone();
            menu.item(
                PopupMenuItem::new(f.label())
                    .icon(f.icon())
                    .checked(f == current)
                    .on_click(move |_, _, cx| {
                        let _ = t.update(cx, |s, cx| {
                            s.list_filter = f;
                            s.reload_from_store();
                            cx.notify();
                        });
                    }),
            )
        })
}

/// A icon in the header, small like the text there.
fn head_icon(icon: IconName) -> AnyElement {
    gpui_kit::component::Icon::new(icon)
        .size(px(13.))
        .into_any_element()
}

/// The filled triangle of the sorted column, up for A to Z and oldest first.
fn sort_triangle(up: bool) -> impl IntoElement {
    const UP: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M1 7 L5 2.5 L9 7 Z" fill="currentColor"/></svg>"#;
    const DOWN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M1 3 L5 7.5 L9 3 Z" fill="currentColor"/></svg>"#;
    gpui_kit::component::Icon::default()
        .data(if up { UP } else { DOWN })
        .size(px(10.))
}

/// Sort the list like the sort menu does it.
fn set_sort(s: &mut Shell, by: SortBy, desc: bool, cx: &mut Context<Shell>) {
    s.list_sort = by;
    s.list_desc = desc;
    s.collapsed_groups.clear();
    s.reload_from_store();
    s.want_oldest(cx);
}

fn act(
    this: &WeakEntity<Shell>,
    label: impl Into<SharedString>,
    f: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        let _ = this.update(cx, |s, cx| {
            f(s, cx);
            cx.notify();
        });
    })
}

/// Right click on a header, the menu of outlook as far as the list can do it.
fn header_menu(
    menu: PopupMenu,
    this: &WeakEntity<Shell>,
    col: ListColumn,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(shell) = this.upgrade() else {
        return menu;
    };
    let (sort, show_to, cols, conversations) = {
        let s = shell.read(cx);
        (
            s.list_sort,
            s.list_shows_to(),
            s.settings.list_columns.clone(),
            s.settings.mail.conversation_view,
        )
    };
    let arrange_this = this.clone();
    let chooser_this = this.clone();
    let chooser_cols = cols.clone();
    menu.submenu(tr!("Arrange By"), window, cx, move |m, _, _| {
        ARRANGE.into_iter().fold(m, |m, by| {
            let label = match by {
                SortBy::From if show_to => tr!("To"),
                b => b.label(),
            };
            m.item(act(&arrange_this, label, move |s, cx| set_sort(s, by, true, cx)).checked(by == sort))
        })
    })
    .item(act(this, tr!("Reverse Sort"), |s, cx| {
        let (by, desc) = (s.list_sort, !s.list_desc);
        set_sort(s, by, desc, cx);
    }))
    .separator()
    .submenu(tr!("Field Chooser"), window, cx, move |m, _, _| {
        ListColumn::ALL.into_iter().fold(m, |m, c| {
            let on = chooser_cols.is_shown(c);
            m.item(
                act(&chooser_this, c.label(), move |s, cx| {
                    s.update_settings(
                        |st| st.list_columns = st.list_columns.with_shown(c, !on),
                        cx,
                    )
                })
                .checked(on)
                .disabled(c == ListColumn::Subject),
            )
        })
    })
    .item(
        act(this, tr!("Remove This Column"), move |s, cx| {
            s.update_settings(
                |st| st.list_columns = st.list_columns.with_shown(col, false),
                cx,
            )
        })
        .disabled(col == ListColumn::Subject),
    )
    .separator()
    .item(
        act(this, tr!("Show in Groups"), |s, cx| {
            s.update_settings(
                |st| st.list_columns.in_groups = !st.list_columns.in_groups,
                cx,
            )
        })
        .checked(cols.in_groups),
    )
    .item(
        act(this, tr!("Show as Conversations"), |s, cx| {
            s.update_settings(
                |st| st.mail.conversation_view = !st.mail.conversation_view,
                cx,
            );
            s.reload_from_store();
        })
        .checked(conversations),
    )
    .separator()
    .item(act(this, tr!("Compact List"), |s, cx| {
        s.update_settings(|st| st.list_columns.layout = ListLayout::Compact, cx)
    }))
}
