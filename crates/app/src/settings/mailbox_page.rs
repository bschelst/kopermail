// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Mailbox on the server: the Storage page of outlook. The use against the
//! quota with a bar per folder, and the biggest folders with Empty.

use lang::tr;
use gpui::{
    Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement as _, ParentElement, Styled,
    StatefulInteractiveElement as _, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use super::storage_page::human_size;
use crate::mailbox_storage::{Load, PAGE_ROWS, SortBy, Usage, bar_parts, percent, table_rows};
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

const SIZE_W: f32 = 110.;
const COUNT_W: f32 = 120.;
const MANAGE_W: f32 = 110.;

/// the colours of the bar parts in order, the last for "Other"
fn part_colour(i: usize, other: bool, p: &Palette) -> Hsla {
    if other {
        return p.muted.opacity(0.7);
    }
    [p.accent, p.warning, p.success][i % 3]
}

fn bar(u: &Usage, p: &Palette) -> Div {
    // against the quota, else against what is used: then the bar is full
    let whole = u.limit.unwrap_or(u.used).max(1);
    let parts = bar_parts(u);
    h_flex()
        .h(px(10.))
        .w_full()
        .rounded_md()
        .overflow_hidden()
        .bg(p.border)
        .children(parts.iter().enumerate().map(|(i, (name, bytes))| {
            div()
                .h_full()
                .w(relative((*bytes as f64 / whole as f64).clamp(0., 1.) as f32))
                .bg(part_colour(i, name.is_none(), p))
        }))
}

fn legend(u: &Usage, p: &Palette) -> Div {
    h_flex()
        .gap_4()
        .flex_wrap()
        .pt_2()
        .children(bar_parts(u).into_iter().enumerate().map(|(i, (name, _))| {
            let other = name.is_none();
            h_flex()
                .gap_1p5()
                .items_center()
                .text_sm()
                .text_color(p.text)
                .child(div().w(px(5.)).h(px(12.)).rounded_sm().bg(part_colour(i, other, p)))
                .child(name.unwrap_or_else(|| tr!("Other").into()))
        }))
}

fn cell(w: f32, p: &Palette) -> Div {
    div().w(px(w)).flex_none().text_sm().text_color(p.text)
}

impl Shell {
    /// the account the page shows, the open one when nothing was picked yet
    fn storage_account(&self) -> String {
        let a = &self.mailbox_storage.account;
        if a.is_empty() { self.active_id.clone() } else { a.clone() }
    }

    /// the account on top, a click gives every account to pick from
    fn storage_account_picker(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let shown = self.storage_account();
        let accounts: Vec<(String, String)> = self
            .ordered_accounts()
            .into_iter()
            .filter(|id| id == &self.active_id || self.others.iter().any(|o| &o.id == id))
            .map(|id| {
                let name = self.account_name_short(&id);
                (id, name)
            })
            .collect();
        let this = cx.entity().downgrade();
        Button::new("mailbox-storage-account")
            .label(self.account_name_short(&shown))
            .icon(IconName::User)
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = crate::ui::long_menu(menu);
                for (id, name) in &accounts {
                    let (t, id) = (this.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(id == shown).on_click(
                        move |_, _, cx| {
                            let id = id.clone();
                            let _ = t.update(cx, |s, cx| s.show_mailbox_storage(id, cx));
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn page_mailbox_storage(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.no_account() {
            return v_flex()
                .child(ui::heading(tr!("Mailbox on the server"), p))
                .child(div().pt_4().text_sm().text_color(p.muted).child(tr!("No account yet. Add one in Settings > Accounts.")));
        }
        let account = self.storage_account();
        let refresh = Button::new("mailbox-storage-refresh")
            .label(tr!("Refresh"))
            .small()
            .outline()
            .on_click(cx.listener(move |s, _, _, cx| s.load_mailbox_storage(account.clone(), cx)));
        let head = h_flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(ui::heading(tr!("Mailbox on the server"), p)))
            .child(self.storage_account_picker(cx))
            .child(refresh);
        let body = match &self.mailbox_storage.load {
            Some(Load::Ready(u)) => self.mailbox_usage(u, p, cx),
            Some(Load::Failed(why)) => div()
                .pt_4()
                .text_sm()
                .text_color(p.danger)
                .child(why.clone()),
            _ => div().pt_4().child(ui::busy(
                tr!("Counting the folders on the server, a big mailbox takes a minute..."),
                p,
            )),
        };
        v_flex().child(head).child(body)
    }

    fn mailbox_usage(&self, u: &Usage, p: &Palette, cx: &mut Context<Self>) -> Div {
        let intro = match u.limit {
            Some(l) => tr!(
                "You have {size} of mail storage with this account, which includes attachments and messages across all folders.",
                size = human_size(l)
            ),
            None => tr!("The server tells what this mailbox uses, but not its limit.").to_owned(),
        };
        let used_line = match percent(u.used, u.limit) {
            Some(pc) => h_flex()
                .gap_1()
                .child(tr!("{used} used of {total}", used = human_size(u.used), total = human_size(u.limit.unwrap_or(0))))
                .child(div().font_weight(FontWeight::BOLD).child(format!("({pc}%)"))),
            None => h_flex().child(tr!("{used} used", used = human_size(u.used))),
        };
        v_flex()
            .pt_4()
            .child(div().text_sm().text_color(p.text).child(intro))
            .child(div().pt_4().pb_2().text_sm().text_color(p.text).child(used_line))
            .child(bar(u, p))
            .child(legend(u, p))
            .child(ui::section_title(tr!("Manage storage"), p))
            .child(
                div()
                    .pt_2()
                    .pb_3()
                    .text_sm()
                    .text_color(p.text)
                    .child(tr!("Emptying a folder frees up space. The mails in it are deleted for good.")),
            )
            .child(self.folder_table(u, p, cx))
    }

    /// a column head, a click sorts on it (again: the other way)
    fn sort_head(&self, by: SortBy, label: &'static str, w: Option<f32>, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let view = self.mailbox_storage.view;
        let arrow = (view.by == by).then(|| {
            gpui_kit::component::Icon::new(if view.down { IconName::ArrowDown } else { IconName::ArrowUp })
                .size(px(12.))
                .text_color(p.text)
        });
        let cellbox = match w {
            Some(w) => h_flex().w(px(w)).flex_none(),
            None => h_flex().flex_1().pl_2(),
        };
        cellbox
            .id(label)
            .gap_1()
            .items_center()
            .cursor_pointer()
            .text_color(if view.by == by { p.text } else { p.muted })
            .hover(|s| s.text_color(p.text))
            .child(label)
            .children(arrow)
            .on_click(cx.listener(move |s, _, _, cx| {
                s.mailbox_storage.view = s.mailbox_storage.view.sorted_on(by);
                cx.notify();
            }))
            .into_any_element()
    }

    fn folder_table(&self, u: &Usage, p: &Palette, cx: &mut Context<Self>) -> Div {
        if u.folders.is_empty() {
            return div()
                .text_sm()
                .text_color(p.muted)
                .child(tr!("This server gives no size per folder."));
        }
        let filter = self.storage_filter.read(cx).value().to_string();
        let view = self.mailbox_storage.view;
        let (rows, total) = table_rows(&u.folders, &filter, view);
        let filter_box = h_flex().pb_2().child(
            div().w(crate::theme::spx(260.)).child(
                Input::new(&self.storage_filter)
                    .small()
                    .prefix(div().text_color(p.muted).child(IconName::Search))
                    .cleanable(true),
            ),
        );
        let head = h_flex()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .text_sm()
            .child(self.sort_head(SortBy::Name, tr!("Folder"), None, p, cx))
            .child(self.sort_head(SortBy::Size, tr!("Size"), Some(SIZE_W), p, cx))
            .child(self.sort_head(SortBy::Count, tr!("Message count"), Some(COUNT_W), p, cx))
            .child(cell(MANAGE_W, p).text_color(p.muted).child(tr!("Manage")));
        // Empty works on the open account, an other one is greyed with the why
        let mine = self.storage_account() == self.active_id;
        let lines = rows.iter().enumerate().map(|(i, f)| {
            let icon = self.folder_icon(&f.id, &f.name);
            let id = f.id.clone();
            let empty = (f.count > 0).then(|| {
                let b = Button::new(("mailbox-empty", i))
                    .label(tr!("Empty"))
                    .icon(IconName::Trash)
                    .small()
                    .ghost();
                if mine {
                    b.on_click(cx.listener(move |s, _, _, cx| s.empty_folder(id.clone(), cx)))
                } else {
                    b.disabled(true).tooltip(tr!("Open this account in the folder pane to empty its folders"))
                }
            });
            h_flex()
                .py_2()
                .items_center()
                .border_b_1()
                .border_color(p.border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .pl_2()
                        .items_center()
                        .child(gpui_kit::component::Icon::new(icon).size(px(16.)).text_color(p.text))
                        .child(
                            // the parents grey in front, so two "new" folders are not the
                            // same; when it is to long the path gives way, not the name
                            h_flex()
                                .min_w_0()
                                .text_sm()
                                .when(!f.path.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.muted)
                                            .child(format!("{} /", f.path)),
                                    )
                                    .child(div().flex_none().w(px(4.)))
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(crate::theme::spx(320.))
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text)
                                        .child(f.name.clone()),
                                ),
                        ),
                )
                .child(cell(SIZE_W, p).child(human_size(f.bytes)))
                .child(cell(COUNT_W, p).child(f.count.to_string()))
                .child(cell(MANAGE_W, p).children(empty))
        });
        let table = v_flex().child(filter_box).child(head).children(lines);
        if total == 0 {
            return table.child(div().py_3().pl_2().text_sm().text_color(p.muted).child(tr!("No folder matches the filter.")));
        }
        table.child(self.table_pager(total, view.page, p, cx))
    }

    /// "1-25 of 80" with Previous and Next, only when there is more than one page
    fn table_pager(&self, total: usize, page: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let pages = total.div_ceil(PAGE_ROWS);
        let page = page.min(pages.saturating_sub(1));
        let from = page * PAGE_ROWS + 1;
        let to = (from + PAGE_ROWS - 1).min(total);
        let line = h_flex()
            .pt_3()
            .gap_2()
            .items_center()
            .child(div().flex_1().text_sm().text_color(p.muted).child(tr!("{from}-{to} of {total} folders", from = from, to = to, total = total)));
        if pages < 2 {
            return line;
        }
        let step = move |back: bool| {
            move |s: &mut Shell, _: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut Context<Shell>| {
                let v = &mut s.mailbox_storage.view;
                v.page = if back { page.saturating_sub(1) } else { (page + 1).min(pages - 1) };
                cx.notify();
            }
        };
        line.child(
            Button::new("mailbox-page-back")
                .icon(IconName::ChevronLeft)
                .label(tr!("Previous"))
                .small()
                .ghost()
                .disabled(page == 0)
                .on_click(cx.listener(step(true))),
        )
        .child(div().text_sm().text_color(p.text).child(tr!("Page {n} of {pages}", n = page + 1, pages = pages)))
        .child(
            Button::new("mailbox-page-next")
                .label(tr!("Next"))
                .icon(IconName::ChevronRight)
                .small()
                .ghost()
                .disabled(page + 1 >= pages)
                .on_click(cx.listener(step(false))),
        )
    }
}
