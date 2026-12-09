// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Mailbox on the server: the Storage page of outlook. The use against the
//! quota with a bar per folder, and the biggest folders with Empty.

use gpui::{Context, Div, FontWeight, Hsla, ParentElement, Styled, div, px, relative};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::storage_page::human_size;
use crate::mailbox_storage::{Load, MAX_ROWS, Usage, bar_parts, percent};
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
                .child(name.unwrap_or_else(|| "Other".into()))
        }))
}

fn cell(w: f32, p: &Palette) -> Div {
    div().w(px(w)).flex_none().text_sm().text_color(p.text)
}

impl Shell {
    pub(super) fn page_mailbox_storage(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let account = self.active_id.clone();
        let refresh = Button::new("mailbox-storage-refresh")
            .label("Refresh")
            .small()
            .outline()
            .on_click(cx.listener(move |s, _, _, cx| s.load_mailbox_storage(account.clone(), cx)));
        let head = h_flex()
            .items_center()
            .child(div().flex_1().child(ui::heading("Mailbox on the server", p)))
            .child(refresh);
        let name = self.account_name_short(&self.active_id);
        let body = match &self.mailbox_storage.load {
            Some(Load::Ready(u)) if self.mailbox_storage.account == self.active_id => {
                self.mailbox_usage(u, p, cx)
            }
            Some(Load::Failed(why)) if self.mailbox_storage.account == self.active_id => div()
                .pt_4()
                .text_sm()
                .text_color(p.danger)
                .child(why.clone()),
            _ => div().pt_4().child(ui::busy(
                "Counting the folders on the server, a big mailbox takes a minute...",
                p,
            )),
        };
        v_flex()
            .child(head)
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(format!("{name}. The open account, pick another one in the folder pane to see its mailbox.")),
            )
            .child(body)
    }

    fn mailbox_usage(&self, u: &Usage, p: &Palette, cx: &mut Context<Self>) -> Div {
        let intro = match u.limit {
            Some(l) => format!(
                "You have {} of mail storage with this account, which includes attachments and messages across all folders.",
                human_size(l)
            ),
            None => "The server tells what this mailbox uses, but not its limit.".to_owned(),
        };
        let used_line = match percent(u.used, u.limit) {
            Some(pc) => h_flex()
                .gap_1()
                .child(format!("{} used of {}", human_size(u.used), human_size(u.limit.unwrap_or(0))))
                .child(div().font_weight(FontWeight::BOLD).child(format!("({pc}%)"))),
            None => h_flex().child(format!("{} used", human_size(u.used))),
        };
        v_flex()
            .pt_4()
            .child(div().text_sm().text_color(p.text).child(intro))
            .child(div().pt_4().pb_2().text_sm().text_color(p.text).child(used_line))
            .child(bar(u, p))
            .child(legend(u, p))
            .child(div().mt_6().border_t_1().border_color(p.border))
            .child(
                div()
                    .pt_6()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("Manage storage"),
            )
            .child(
                div()
                    .pt_2()
                    .pb_3()
                    .text_sm()
                    .text_color(p.text)
                    .child("Emptying a folder frees up space. The mails in it are deleted for good."),
            )
            .child(self.folder_table(u, p, cx))
    }

    fn folder_table(&self, u: &Usage, p: &Palette, cx: &mut Context<Self>) -> Div {
        if u.folders.is_empty() {
            return div()
                .text_sm()
                .text_color(p.muted)
                .child("This server gives no size per folder.");
        }
        let head = h_flex()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .text_sm()
            .text_color(p.muted)
            .child(div().flex_1().pl_2().child("Folder"))
            .child(cell(SIZE_W, p).text_color(p.muted).child("Size"))
            .child(cell(COUNT_W, p).text_color(p.muted).child("Message count"))
            .child(cell(MANAGE_W, p).text_color(p.muted).child("Manage"));
        // Empty works on the open account, the page only shows that one
        let mine = self.mailbox_storage.account == self.active_id;
        let rows = u.folders.iter().take(MAX_ROWS).enumerate().map(|(i, f)| {
            let icon = self.folder_icon(&f.id, &f.name);
            let id = f.id.clone();
            let empty = (mine && f.count > 0).then(|| {
                Button::new(("mailbox-empty", i))
                    .label("Empty")
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |s, _, _, cx| s.empty_folder(id.clone(), cx)))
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
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(f.name.clone()),
                        ),
                )
                .child(cell(SIZE_W, p).child(human_size(f.bytes)))
                .child(cell(COUNT_W, p).child(f.count.to_string()))
                .child(cell(MANAGE_W, p).children(empty))
        });
        v_flex().child(head).children(rows)
    }
}
