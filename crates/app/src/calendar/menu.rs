// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Right click on an event, the menu of outlook web as far as there is an api.

use lang::tr;
use gpui::{ClipboardItem, Context, WeakEntity, Window, prelude::FluentBuilder as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use mail::calendar::{Event, Response};

use crate::state::Shell;

fn item(
    this: &WeakEntity<Shell>,
    label: &'static str,
    icon: IconName,
    f: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    PopupMenuItem::new(label)
        .icon(icon)
        .on_click(move |_, window, cx| {
            let _ = this.update(cx, |s, cx| {
                f(s, window, cx);
                cx.notify();
            });
        })
}

pub(super) fn event_menu(
    menu: PopupMenu,
    e: &Event,
    this: &WeakEntity<Shell>,
    _window: &mut Window,
    _cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu;
    if let Some(url) = e.online_meeting_url.clone() {
        let copy = url.clone();
        let calendar_id = e.calendar_id.clone();
        menu = menu
            .item(item(
                this,
                tr!("Join Teams meeting"),
                IconName::ExternalLink,
                move |s, _, cx| {
                    let account = s.account_of_calendar(&calendar_id);
                    s.open_link_of(&url, &account, cx)
                },
            ))
            .item(
                PopupMenuItem::new(tr!("Copy meeting link"))
                    .icon(IconName::Link)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            )
            .separator();
    }
    let id = e.id.clone();
    menu = menu.item(item(this, tr!("Open"), IconName::Eye, move |s, _, _| {
        s.cal.form = None;
        s.cal.open = Some(id.clone());
    }));
    // a meeting of another account is answered trough that account
    if e.can_answer() {
        let answer = |label: &'static str, icon: IconName, r: Response| {
            let ev = e.clone();
            item(this, label, icon, move |s, _, cx| s.cal_answer(&ev, r, cx))
                .checked(e.response == r)
        };
        menu = menu
            .separator()
            .item(answer(tr!("Accept"), IconName::Check, Response::Accepted))
            .item(answer(
                tr!("Tentative"),
                IconName::CircleQuestionMark,
                Response::TentativelyAccepted,
            ))
            .item(answer(tr!("Decline"), IconName::Close, Response::Declined));
    }
    let dup = e.clone();
    let ics = e.clone();
    let del = e.clone();
    // your own meeting with people: cancelling tells them, like the panel says
    let del_label = super::RemoveKind::of(e).label();
    let organizer = e.is_organizer && !e.can_answer();
    let edit = e.clone();
    menu.separator()
        // only an own meeting can be changed, an invite is the organizer's
        .when(organizer && !e.is_cancelled, |m| {
            m.item(item(
                this,
                tr!("Edit event"),
                IconName::Pencil,
                move |s, window, cx| s.edit_event(&edit, window, cx),
            ))
        })
        .item(item(
            this,
            tr!("Duplicate event"),
            IconName::Copy,
            move |s, window, cx| s.duplicate_event(&dup, window, cx),
        ))
        .item(item(
            this,
            tr!("Save as .ics"),
            IconName::Download,
            move |s, _, cx| s.save_ics(&ics, cx),
        ))
        .separator()
        .item(item(this, del_label, IconName::Trash, move |s, _, cx| {
            s.cal_delete(&del, cx)
        }))
}
