// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! How To Do looks, like to do on the web: important and planned on top of the lists
//! with their count, "New list", then a card to add a task and the tasks as a table
//! (title, due date, importance) with the done ones folded away.

use lang::tr;
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use chrono::Datelike as _;
use gpui_kit::component::date_picker::DatePicker;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::todo::{ListKind, Task};

use crate::ribbon::{self, PageGroup};
use crate::state::Shell;
use crate::theme::Palette;
use crate::todo::TodoSel;

const NAV_W: f32 = 280.;
const DUE_W: f32 = 150.;
const STAR_W: f32 = 90.;

impl Shell {
    pub fn todo_body(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let main = if self.todo.unavailable {
            self.todo_unavailable(p, cx)
        } else if let Some(e) = &self.todo.error {
            // a empty state, not an alarm: muted and in the middle like Org
            crate::ui::empty_state(IconName::SquareCheck, e.clone(), p)
        } else if self.todo.loading && self.todo.lists.is_empty() {
            crate::ui::page_busy(tr!("Loading your tasks..."), p)
        } else {
            self.todo_main(p, cx)
        };
        let page = h_flex()
            .flex_1()
            .min_h_0()
            .when(self.settings.appearance.folder_pane, |d| {
                d.child(self.todo_nav(p, cx))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.todo_head(p))
                    .child(
                        div()
                            .id("todo-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(main.px_8().pb_6()),
                    ),
            );
        v_flex()
            .size_full()
            .child(self.page_top(true, Self::todo_home, Self::todo_view, p, cx))
            .child(page)
    }

    /// A task can be typed in: not in flagged email, those come from the mails.
    fn todo_can_add(&self) -> bool {
        self.todo.sel != Some(TodoSel::Flagged)
            && self
                .todo
                .open_list()
                .is_none_or(|l| l.kind != ListKind::Flagged)
    }

    /// Home of the to do ribbon.
    fn todo_home(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let web = self.todo_web();
        let can_add = self.todo_can_add() && self.todo.input.is_some();
        let new_task = ribbon::sized("todo-new-task", IconName::Plus, tr!("New task"), true)
            .disabled(!can_add)
            .tooltip(tr!("Type a new task in the open list"))
            .on_click(cx.listener(|this, _, window, cx| {
                // the field on top of the list gets the cursor
                if let Some(i) = this.todo.input.clone() {
                    i.update(cx, |s, cx| s.focus(window, cx));
                }
            }))
            .into_any_element();
        let new_list = ribbon::sized("todo-new-list-rb", IconName::List, tr!("New list"), true)
            .on_click(cx.listener(|this, _, window, cx| this.new_todo_list(window, cx)))
            .into_any_element();
        let refresh = ribbon::sized("todo-refresh", IconName::RefreshCw, tr!("Refresh"), true)
            .tooltip(tr!("Load the lists and tasks from the server again"))
            .on_click(cx.listener(|this, _, _, cx| this.load_todo(cx)))
            .into_any_element();
        let open_web = ribbon::sized("todo-web", IconName::ExternalLink, tr!("To Do on the web"), true)
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(web)))
            .into_any_element();
        vec![
            (tr!("New"), vec![new_task, new_list], vec![]),
            (tr!("Refresh"), vec![refresh], vec![]),
            (tr!("Web"), vec![open_web], vec![]),
        ]
    }

    /// View of the to do ribbon: which lists show, the completed ones, its settings.
    fn todo_view(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let t = &self.settings.todo;
        let settings = ribbon::sized("todo-settings", IconName::Settings, tr!("To Do settings"), true)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_section(crate::settings::Section::Todo, window, cx)
            }))
            .into_any_element();
        // a check box per list: on shows it in the list pane
        let list_toggle = |id: &'static str, label: &'static str, on: bool| {
            ribbon::sized(
                id,
                if on {
                    IconName::SquareCheck
                } else {
                    IconName::Square
                },
                label,
                true,
            )
            .tooltip(if on {
                tr!("Shown in the list pane, click to hide it")
            } else {
                tr!("Hidden, click to show it in the list pane")
            })
        };
        let important = list_toggle("todo-show-important", tr!("Important"), t.show_important)
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.todo.show_important = !s.todo.show_important, cx);
                cx.notify();
            }))
            .into_any_element();
        let planned = list_toggle("todo-show-planned", tr!("Planned"), t.show_planned)
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.todo.show_planned = !s.todo.show_planned, cx);
                cx.notify();
            }))
            .into_any_element();
        let show = self.todo.show_done;
        let done = ribbon::sized(
            "todo-show-done",
            IconName::CircleCheckBig,
            tr!("Completed"),
            true,
        )
        .when(show, |b| b.outline())
        .tooltip(if show {
            tr!("Fold the completed tasks away")
        } else {
            tr!("Show the completed tasks")
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.todo.show_done = !this.todo.show_done;
            cx.notify();
        }))
        .into_any_element();
        vec![
            (tr!("Settings"), vec![settings], vec![]),
            (tr!("Show lists"), vec![important, planned], vec![]),
            (tr!("Show tasks"), vec![done], vec![]),
        ]
    }

    fn todo_nav_item(
        &self,
        i: usize,
        sel: TodoSel,
        icon: IconName,
        label: String,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on = self.todo.sel.as_ref() == Some(&sel);
        let n = self.todo.count(&sel);
        let hover = p.raised;
        h_flex()
            .id(("todo-nav", i))
            .relative()
            .gap_3()
            .px_4()
            .py_2()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(on, |d| d.bg(p.raised))
            .text_color(p.text)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_todo(sel.clone(), cx)))
            // the bar at the edge of the open one, like the web
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(p.accent),
                )
            })
            .child(div().text_color(p.accent).child(icon))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when(n > 0, |d| {
                d.child(div().text_sm().text_color(p.muted).child(n.to_string()))
            })
    }

    fn todo_nav(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut nav = v_flex()
            .id("todo-lists")
            .w(crate::theme::spx(NAV_W))
            .flex_none()
            .h_full()
            .py_3()
            .border_r_1()
            .border_color(p.border)
            .bg(p.surface)
            .overflow_y_scroll();
        if self.settings.todo.show_important {
            nav = nav.child(self.todo_nav_item(
                0,
                TodoSel::Important,
                IconName::Star,
                tr!("Important").into(),
                p,
                cx,
            ));
        }
        if self.settings.todo.show_planned {
            nav = nav.child(self.todo_nav_item(
                1,
                TodoSel::Planned,
                IconName::CalendarDays,
                tr!("Planned").into(),
                p,
                cx,
            ));
        }
        // graph has its own "Flagged mail" list, the outlook route not: then the mails
        let real_flagged = self.todo.lists.iter().any(|l| l.kind == ListKind::Flagged);
        if !real_flagged {
            nav = nav.child(self.todo_nav_item(
                2,
                TodoSel::Flagged,
                IconName::Flag,
                tr!("Flagged mail").into(),
                p,
                cx,
            ));
        }
        for (i, l) in self.todo.lists.iter().enumerate() {
            let icon = match l.kind {
                ListKind::Tasks => IconName::House,
                ListKind::Flagged => IconName::Flag,
                ListKind::Own if l.shared => IconName::Users,
                ListKind::Own => IconName::List,
            };
            nav = nav.child(self.todo_nav_item(
                i + 3,
                TodoSel::List(l.id.clone()),
                icon,
                l.name.clone(),
                p,
                cx,
            ));
        }
        let hover = p.raised;
        nav.child(div().mx_4().my_2().h(px(1.)).bg(p.border)).child(
            h_flex()
                .id("todo-new-list")
                .gap_3()
                .px_4()
                .py_2()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .text_color(p.accent)
                .on_click(cx.listener(|this, _, window, cx| this.new_todo_list(window, cx)))
                .child(IconName::Plus)
                .child(tr!("New list")),
        )
    }

    fn todo_head(&self, p: &Palette) -> gpui::Div {
        let (icon, name) = match &self.todo.sel {
            Some(TodoSel::Important) => (IconName::Star, tr!("Important").to_owned()),
            Some(TodoSel::Planned) => (IconName::CalendarDays, tr!("Planned").to_owned()),
            Some(TodoSel::Flagged) => (IconName::Flag, tr!("Flagged mail").to_owned()),
            _ => (
                IconName::House,
                self.todo
                    .open_list()
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| tr!("To Do").into()),
            ),
        };
        h_flex()
            .gap_3()
            .px_8()
            .py_4()
            .items_center()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.accent)
                    .child(icon)
                    .child(name),
            )
            .when(self.todo.loading && !self.todo.lists.is_empty(), |d| {
                d.child(div().text_sm().text_color(p.muted).child(tr!("Loading...")))
            })
    }

    fn todo_unavailable(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let web = self.todo_web();
        v_flex()
            .items_center()
            .gap_3()
            .pt_10()
            .child(
                div()
                    .text_lg()
                    .child(tr!("To Do can not be reached from this session")),
            )
            .child(div().text_sm().text_color(p.muted).max_w(crate::theme::spx(560.)).child(
                tr!("Microsoft did not give this session the right to read your tasks. \
                         They are still there, on the web."),
            ))
            .child(
                Button::new("todo-web-big")
                    .label(tr!("Open To Do in the browser"))
                    .primary()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(web))),
            )
    }

    /// The flagged mails: the circle completes the flag, a click opens the mail.
    fn todo_flagged(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let fmt = self.settings.regional.day_and_time();
        // the mail window reads the store of the open account
        let can_open = self.todo.shown.as_deref() == Some(self.active_id.as_str());
        let mut table = v_flex()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .bg(p.bg);
        if self.todo.flagged.is_empty() {
            table = table.child(
                div()
                    .px_4()
                    .py_4()
                    .text_color(p.muted)
                    .child(tr!("No flagged mail in this account")),
            );
        }
        for (i, m) in self.todo.flagged.iter().enumerate() {
            let (done_id, open_id) = (m.id.clone(), m.id.clone());
            let hover = p.raised;
            table = table.child(
                h_flex()
                    .id(("todo-flag", i))
                    .gap_3()
                    .px_4()
                    .py_2()
                    .items_center()
                    .when(i > 0, |d| d.border_t_1().border_color(p.border))
                    .hover(move |s| s.bg(hover))
                    .when(can_open, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_mail_window(open_id.clone(), cx)
                            }))
                    })
                    .child(
                        Button::new(("todo-flag-done", i))
                            .icon(IconName::Circle)
                            .xsmall()
                            .ghost()
                            .text_color(p.accent)
                            .tooltip(tr!("Mark the flag as complete"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.complete_flagged(done_id.clone(), cx)
                            })),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(m.subject.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(m.from.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w(crate::theme::spx(DUE_W))
                            .text_sm()
                            .text_color(p.muted)
                            .child(crate::views::list::short_date(m.received, fmt)),
                    ),
            );
        }
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("The flagged mails Kopermail has in its cache")),
            )
            .child(table)
    }

    fn todo_main(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        if self.todo.sel == Some(TodoSel::Flagged) {
            return self.todo_flagged(p, cx);
        }
        // flagged email gets its tasks from flagged mails, not from typing
        let can_add = self.todo_can_add();
        let mut out = v_flex().gap_4();
        if let (true, Some(input)) = (can_add, &self.todo.input) {
            out = out.child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border)
                    .bg(p.bg)
                    .child(div().text_color(p.accent).child(IconName::Circle))
                    .child(div().flex_1().child(Input::new(input).appearance(false)))
                    .children(self.todo.due_new.as_ref().map(|d| {
                        div().w(crate::theme::spx(DUE_W)).child(
                            DatePicker::new(d).placeholder(tr!("Due date")).cleanable(true).small(),
                        )
                    }))
                    .child(
                        Button::new("todo-add")
                            .label(tr!("Add"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.add_todo(window, cx))),
                    ),
            );
        }
        let tasks = self.todo.shown_tasks(&self.settings.todo);
        let (open, done): (Vec<&Task>, Vec<&Task>) = tasks.iter().partition(|t| !t.done);
        let col = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        let mut table = v_flex()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .bg(p.bg)
            .child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().w(px(28.)))
                    .child(col(tr!("Title")).flex_1())
                    .child(col(tr!("Due date")).w(crate::theme::spx(DUE_W)))
                    .child(col(tr!("Importance")).w(crate::theme::spx(STAR_W))),
            );
        if open.is_empty() && !self.todo.loading {
            table = table.child(
                div()
                    .px_4()
                    .py_4()
                    .text_color(p.muted)
                    .child(tr!("Nothing to do here")),
            );
        }
        let today = chrono::Local::now().date_naive();
        for (i, t) in open.iter().enumerate() {
            table = table.child(self.todo_row(i, t, today, p, cx));
        }
        if !done.is_empty() {
            let show = self.todo.show_done;
            table = table.child(
                h_flex()
                    .id("todo-done-toggle")
                    .gap_2()
                    .px_4()
                    .py_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.todo.show_done = !this.todo.show_done;
                        cx.notify();
                    }))
                    .child(if show {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr!("Completed")),
                    )
                    .child(div().text_color(p.muted).child(done.len().to_string())),
            );
            if show {
                for (i, t) in done.iter().enumerate() {
                    table = table.child(self.todo_row(open.len() + i, t, today, p, cx));
                }
            }
        }
        out.child(table)
    }

    /// The due day of a row. Open tasks get a menu to set it, like to do.
    fn todo_due_cell(
        &self,
        i: usize,
        t: &Task,
        due: Option<(String, bool)>,
        today: chrono::NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cell = div().w(crate::theme::spx(DUE_W)).text_sm();
        if t.done {
            return cell.when_some(due, |d, (label, _)| d.text_color(p.muted).child(label));
        }
        // "Pick a date" was chosen for this row: the picker stands here
        if self.todo.due_task.as_deref() == Some(t.id.as_str())
            && let Some(row) = &self.todo.due_row
        {
            // the x goes back to the menu without a change, also after esc or a click away
            return cell.child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child(DatePicker::new(row).placeholder(tr!("Pick a date")).small()))
                    .child(
                        Button::new(("todo-due-cancel", i))
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("Cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.todo.due_task = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let (label, late) = due.unwrap_or_else(|| (tr!("Add date").to_owned(), false));
        let has_due = t.due.is_some();
        let (id, current) = (t.id.clone(), t.due);
        let this = cx.entity().downgrade();
        let next_week = today + chrono::Duration::days(7 - i64::from(today.weekday().num_days_from_monday()));
        cell.child(
            Button::new(("todo-due", i))
                .label(label)
                .xsmall()
                .ghost()
                .when(late, |b| b.text_color(p.danger))
                .when(!has_due, |b| b.text_color(p.muted))
                .dropdown_menu(move |menu, _, _| {
                    let set = |name: &'static str, day: Option<chrono::NaiveDate>| {
                        let (t, id) = (this.clone(), id.clone());
                        PopupMenuItem::new(name).on_click(move |_, _, cx| {
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| s.change_todo(id, None, None, Some(day), cx));
                        })
                    };
                    let mut menu = menu
                        .item(set(tr!("Today"), Some(today)))
                        .item(set(tr!("Tomorrow"), today.succ_opt()))
                        .item(set(tr!("Next week"), Some(next_week)));
                    let (t, id) = (this.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(tr!("Pick a date")).on_click(move |_, window, cx| {
                        let id = id.clone();
                        let _ = t.update(cx, |s, cx| {
                            if let Some(row) = s.todo.due_row.clone() {
                                let start = current.unwrap_or(today);
                                row.update(cx, |r, cx| {
                                    r.set_date(start, window, cx);
                                    r.open_popup(window, cx);
                                });
                            }
                            s.todo.due_task = Some(id);
                            cx.notify();
                        });
                    }));
                    if has_due {
                        menu = menu.separator().item(set(tr!("Remove due date"), None));
                    }
                    menu
                }),
        )
    }

    fn todo_row(
        &self,
        i: usize,
        t: &Task,
        today: chrono::NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (done_id, star_id, del_id) = (t.id.clone(), t.id.clone(), t.id.clone());
        let (done, important) = (t.done, t.important);
        let due = t.due.map(|d| {
            let late = !done && d < today;
            let label = match (d - today).num_days() {
                0 => tr!("Today").to_owned(),
                1 => tr!("Tomorrow").to_owned(),
                -1 => tr!("Yesterday").to_owned(),
                _ => d.format_localized(lang::date("%a %-d %b"), lang::locale()).to_string(),
            };
            (label, late)
        });
        let hover = p.raised;
        h_flex()
            .id(("todo-task", i))
            .group("todo-row")
            .gap_3()
            .px_4()
            .py_2()
            .items_center()
            .border_t_1()
            .border_color(p.border)
            .hover(move |s| s.bg(hover))
            .child(
                Button::new(("todo-done", i))
                    .icon(if done {
                        IconName::CircleCheckBig
                    } else {
                        IconName::Circle
                    })
                    .xsmall()
                    .ghost()
                    .text_color(p.accent)
                    .tooltip(if done {
                        tr!("Mark as not done")
                    } else {
                        tr!("Mark as done")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_todo(done_id.clone(), Some(!done), None, None, cx)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if done { p.muted } else { p.text })
                    .child(t.title.clone()),
            )
            .child(self.todo_due_cell(i, t, due, today, p, cx))
            .child(
                h_flex()
                    .w(crate::theme::spx(STAR_W))
                    .gap_1()
                    .child(
                        Button::new(("todo-star", i))
                            .icon(IconName::Star)
                            .xsmall()
                            .ghost()
                            .text_color(p.accent)
                            .when(important, |b| b.primary())
                            .tooltip(if important {
                                tr!("Not important")
                            } else {
                                tr!("Mark as important")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_todo(star_id.clone(), None, Some(!important), None, cx)
                            })),
                    )
                    .child(
                        Button::new(("todo-del", i))
                            .icon(IconName::Trash)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("Delete task"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ask_delete_todo(del_id.clone(), cx)
                            })),
                    ),
            )
    }
}
