// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Home tab of the ribbon.

use lang::tr;
use super::*;

impl Shell {
    pub(super) fn home_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let selected = self.selected().cloned();
        // a draft is not answered, like in the reading pane
        let can_answer = selected.as_ref().is_some_and(|m| !m.is_draft);
        let has = selected.is_some();
        // delete, move, archive and More also work on a ctrl/shift selection
        let any = has || self.selection.len() > 1;
        let this = cx.entity().downgrade();
        // hidden folders are not a target, see hidden_folders.rs
        let folders: Vec<(String, String)> = self
            .shown_folders(&self.active_id)
            .iter()
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        // with more mails selected: Read when one of them is unread, Clear flag when all
        // have one (like mark_many does)
        let multi = self.selection.len() > 1;
        let picked: Vec<&outlook_core::MessageSummary> = if multi {
            self.visible_messages()
                .iter()
                .filter(|m| self.selection.contains(&m.id))
                .collect()
        } else {
            selected.iter().collect()
        };
        let unread = picked.iter().any(|m| !m.is_read);
        let flagged = !picked.is_empty() && picked.iter().all(|m| m.flagged);
        let pinned = selected.as_ref().is_some_and(|m| m.pinned);

        let big = ribbon::is_big();
        // the line ribbon drops labels group by group from the right, the big one moves
        // whole groups that do not fit into the "..." menu. Both on a guess of the widths.
        let was_compact = ribbon::is_compact();
        let keep = if big {
            usize::MAX
        } else {
            line_labels(ribbon::width() - LINE_CHROME)
        };
        // line groups: 0 New, 1 Delete, 2 Respond, 3 Tags, 4 Sync
        let labels = |g: usize| {
            if !big {
                ribbon::set_compact(g >= keep)
            }
        };
        // Delete and Reply keep their name always
        let main = || {
            if !big {
                ribbon::set_compact(false)
            }
        };
        let hidden: Vec<BigGroup> = if big {
            // names on the small buttons while all fits with them, then without them,
            // only then whole groups into "..."
            let (compact, fit) = big_fit(ribbon::width() - BIG_CHROME);
            ribbon::set_compact(compact);
            BigGroup::ALL.iter().skip(fit).copied().collect()
        } else {
            Vec::new()
        };
        let new_mail = if big {
            ribbon::large("tb-new", IconName::SquarePen, tr!("New mail"))
        } else {
            Button::new("tb-new")
                .icon(IconName::SquarePen)
                .label(tr!("New mail"))
                .small()
        }
        .primary()
        .tooltip(tr!("Write a new mail"))
        .on_click(cx.listener(|this, _, _, cx| this.open_compose(ComposeKind::New, cx)));

        labels(1);
        let move_menu = {
            let this = this.clone();
            let folders = folders.clone();
            ribbon::sized("tb-move", IconName::FolderInput, tr!("Move to"), true)
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    folders.iter().fold(crate::ui::long_menu(menu), |menu, (id, name)| {
                        let (this, id) = (this.clone(), id.clone());
                        menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                            let target = MoveTarget::Folder(id.clone());
                            let _ = this.update(cx, |s, cx| s.move_targets(target, cx));
                        }))
                    })
                })
        };
        let report = {
            let this = this.clone();
            ribbon::button("tb-report", IconName::ShieldAlert, tr!("Report"))
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    menu.item(menu_act(&this, tr!("Report junk"), any, |s, cx| {
                        s.move_targets(MoveTarget::Junk, cx)
                    }))
                    .item(menu_act(
                        &this,
                        tr!("Not junk (to Inbox)"),
                        any,
                        |s, cx| s.move_targets(MoveTarget::Inbox, cx),
                    ))
                    .item(menu_act(&this, tr!("Block sender…"), any, |s, cx| s.block_sender(cx)))
                })
        };
        let sweep = {
            let this = this.clone();
            ribbon::button("tb-sweep", IconName::BrushCleaning, tr!("Sweep"))
                .disabled(!has)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    menu.item(menu_act(
                        &this,
                        tr!("Delete all from this sender here"),
                        has,
                        |s, cx| s.sweep(BulkAction::Delete { permanent: false }, cx),
                    ))
                    .item(menu_act(
                        &this,
                        tr!("Archive all from this sender here"),
                        has,
                        |s, cx| s.sweep(BulkAction::Move(MoveTarget::Archive), cx),
                    ))
                    .item(menu_act(
                        &this,
                        tr!("Move all from this sender to Junk"),
                        has,
                        |s, cx| s.sweep(BulkAction::Move(MoveTarget::Junk), cx),
                    ))
                })
        };
        labels(3);
        let categorize = {
            let this = this.clone();
            let cats = self.categories.clone();
            let chosen = selected
                .as_ref()
                .map(|m| m.categories.clone())
                .unwrap_or_default();
            ribbon::button("tb-categorize", IconName::Tag, tr!("Categorize"))
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let t = this.clone();
                    let new_one = PopupMenuItem::new(tr!("New category..."))
                        .icon(IconName::Plus)
                        .on_click(move |_, window, cx| {
                            let _ = t.update(cx, |s, cx| s.new_category(window, cx));
                        });
                    let menu = if cats.is_empty() {
                        menu.item(
                            PopupMenuItem::new(tr!("Your mailbox has no categories yet")).disabled(true),
                        )
                    } else {
                        menu
                    };
                    let menu = cats.iter().fold(crate::ui::long_menu(menu), |menu, c| {
                        let name = c.name.clone();
                        let on = chosen.contains(&name);
                        let t = this.clone();
                        menu.item(PopupMenuItem::new(name.clone()).checked(on).on_click(
                            move |_, _, cx| {
                                let name = name.clone();
                                let _ = t.update(cx, |s, cx| {
                                    s.toggle_category(name, cx);
                                    cx.notify();
                                });
                            },
                        ))
                    });
                    menu.separator().item(new_one)
                })
        };
        let snooze = {
            let this = this.clone();
            ribbon::sized("tb-snooze", IconName::AlarmClock, tr!("Snooze"), true)
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let hour = crate::mail_ops::SNOOZE_HOUR;
                    menu.item(menu_act(&this, tr!("In 1 hour"), any, move |s, cx| {
                        s.snooze(hour, cx)
                    }))
                    .item(menu_act(&this, tr!("In 4 hours"), any, move |s, cx| {
                        s.snooze(4 * hour, cx)
                    }))
                    .item(menu_act(&this, tr!("Tomorrow 08:00"), any, |s, cx| {
                        let n = crate::compose::tomorrow_morning()
                            .map_or(86_400, |at| at - chrono::Utc::now().timestamp());
                        s.snooze(n, cx)
                    }))
                    .item(menu_act(&this, tr!("Next week"), any, move |s, cx| {
                        s.snooze(7 * 24 * hour, cx)
                    }))
                })
        };
        let more = {
            let this = this.clone();
            let cats = self.categories.clone();
            let chosen = selected
                .as_ref()
                .map(|m| m.categories.clone())
                .unwrap_or_default();
            let focused = selected.as_ref().is_none_or(|m| m.focused);
            let folder = self.selected_folder.clone();
            let in_new = self.new_senders_open();
            let hidden = hidden.clone();
            let msg = selected.as_ref().map(|m| m.id.clone());
            let folders = folders.clone();
            Button::new("tb-more")
                .icon(IconName::Ellipsis)
                .small()
                .ghost()
                .tooltip(tr!("More actions"))
                .dropdown_menu(move |menu, window, cx| {
                    more_menu(
                        menu,
                        &MoreInput {
                            this: this.clone(),
                            has: any,
                            cats: cats.clone(),
                            chosen: chosen.clone(),
                            pinned,
                            focused,
                            folder: folder.clone(),
                            in_new,
                            hidden: hidden.clone(),
                            one: can_answer,
                            msg: msg.clone(),
                            unread,
                            flagged,
                            folders: folders.clone(),
                        },
                        window,
                        cx,
                    )
                })
        };
        let reply = |id: &'static str,
                     icon: IconName,
                     label: &'static str,
                     kind: fn(String) -> ComposeKind| {
            let msg = selected.as_ref().map(|m| m.id.clone());
            ribbon::button(id, icon, label)
                .disabled(!can_answer)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = msg.clone() {
                        this.open_compose(kind(id), cx);
                    }
                }))
                .into_any_element()
        };
        let meeting = ribbon::sized("tb-meeting", IconName::CalendarPlus, tr!("Meeting"), true)
            .tooltip(tr!("Reply with a meeting invite to the people of this mail"))
            .disabled(!can_answer)
            .on_click(cx.listener(|this, _, window, cx| this.reply_with_meeting(window, cx)))
            .into_any_element();
        main();
        let first = reply("tb-reply", IconName::Reply, tr!("Reply"), ComposeKind::Reply);
        labels(2);
        let reply_group = vec![
            first,
            reply(
                "tb-reply-all",
                IconName::ReplyAll,
                tr!("Reply all"),
                ComposeKind::ReplyAll,
            ),
            reply(
                "tb-forward",
                IconName::Forward,
                tr!("Forward"),
                ComposeKind::Forward,
            ),
        ];
        main();
        let delete = ribbon::sized("tb-delete", IconName::Trash, tr!("Delete"), true)
            .disabled(!any)
            .on_click(cx.listener(|this, _, _, cx| this.delete_targets(false, cx)))
            .into_any_element();
        labels(1);
        let archive = ribbon::sized("tb-archive", IconName::Archive, tr!("Archive"), true)
            .disabled(!any)
            .on_click(cx.listener(|this, _, _, cx| this.move_targets(MoveTarget::Archive, cx)))
            .into_any_element();
        labels(3);
        let read = ribbon::sized(
            "tb-read",
            IconName::MailOpen,
            if unread { tr!("Read") } else { tr!("Unread") },
            true,
        )
        .tooltip(crate::keymap::with_hint(
            if unread { tr!("Mark as read") } else { tr!("Mark as unread") },
            &self.settings.shortcuts,
            "mail.toggle_read",
        ))
        .disabled(!any)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_read_targets(cx)))
        .into_any_element();
        // in the big ribbon flag and pin get their name, in the line only the icon
        let toggle = |id: &'static str, icon: IconName, label: &'static str, on: bool| {
            if big {
                ribbon::button(id, icon, label).when(on, |b| b.primary())
            } else {
                ribbon::icon(id, icon, label, on)
            }
        };
        let flag = toggle(
            "tb-flag",
            IconName::Flag,
            if flagged { tr!("Clear flag") } else { tr!("Flag") },
            flagged,
        )
        .disabled(!any)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_flag_targets(cx)))
        .into_any_element();
        let pin = toggle(
            "tb-pin",
            IconName::Pin,
            if pinned { tr!("Unpin") } else { tr!("Pin") },
            pinned,
        )
        .disabled(!any)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx)))
        .into_any_element();
        // the whole folder read, like the button on the home tab of outlook web; a big
        // button next to Read
        let mark_all = {
            let folder = self.selected_folder.clone();
            ribbon::sized(
                "tb-mark-all",
                IconName::CheckCheck,
                tr!("Mark all as read"),
                true,
            )
            .tooltip(tr!("Mark every mail in this folder as read"))
            // the new senders are a part of the inbox, this would mark all of it
            .disabled(folder.is_none() || self.new_senders_open())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(f) = folder.clone() {
                    this.mark_folder_read(f, cx)
                }
            }))
            .into_any_element()
        };
        let quick = {
            let this = this.clone();
            ribbon::sized("tb-quick", IconName::Zap, tr!("Quick steps"), true)
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |mut menu, _, _| {
                    for step in crate::quick_steps::QuickStep::ALL {
                        menu = menu.item(menu_act(&this, step.label(), any, move |s, cx| {
                            s.quick_step(step, cx)
                        }));
                    }
                    menu
                })
                .into_any_element()
        };
        labels(4);
        let sync = ribbon::sized("tb-sync", IconName::RefreshCw, tr!("Sync"), true)
            .tooltip(tr!("Send and receive (F9)"))
            .on_click(cx.listener(|this, _, _, cx| this.start_sync(std::time::Duration::ZERO, cx)))
            .into_any_element();
        ribbon::set_compact(was_compact);
        if big {
            // only on a wide screen: two things of the "..." as buttons of their own,
            // at 2560 px half the ribbon was empty while they sat in the menu
            let to_focused = selected.as_ref().is_none_or(|m| m.focused);
            let organize = ribbon::large(
                "tb-other",
                IconName::Inbox,
                if to_focused { tr!("Move to Other") } else { tr!("Move to Focused") },
            )
            .disabled(!any)
            .tooltip(tr!("Move the selected mail to the other tab of the inbox"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_focus_of_selected(!to_focused, false, cx)
            }))
            .into_any_element();
            let save_eml = ribbon::large("tb-save-eml", IconName::Download, tr!("Save as .eml"))
                .disabled(!has)
                .on_click(cx.listener(|this, _, _, cx| this.save_as_eml(cx)))
                .into_any_element();
            let groups = [
                (
                    BigGroup::Delete,
                    ribbon::big_group(
                        tr!("Delete"),
                        vec![delete, archive],
                        vec![report.into_any_element(), sweep.into_any_element()],
                        p,
                    ),
                ),
                (
                    BigGroup::Respond,
                    ribbon::big_group_after(tr!("Respond"), reply_group, vec![meeting], p),
                ),
                (
                    BigGroup::Move,
                    ribbon::big_group(tr!("Move"), vec![move_menu.into_any_element()], vec![], p),
                ),
                (
                    BigGroup::Tags,
                    ribbon::big_group(
                        tr!("Tags"),
                        vec![read, mark_all],
                        vec![categorize.into_any_element(), flag, pin],
                        p,
                    ),
                ),
                (
                    BigGroup::QuickSteps,
                    ribbon::big_group(tr!("Quick steps"), vec![quick], vec![], p),
                ),
                (
                    BigGroup::Later,
                    ribbon::big_group(tr!("Later"), vec![snooze.into_any_element()], vec![], p),
                ),
                (
                    BigGroup::Sync,
                    ribbon::big_group(tr!("Sync"), vec![sync], vec![], p),
                ),
                (
                    BigGroup::Organize,
                    ribbon::big_group(tr!("Organize"), vec![organize, save_eml], vec![], p),
                ),
            ];
            let strip = ribbon::big_strip(p).child(ribbon::big_group(
                tr!("New"),
                vec![new_mail.into_any_element()],
                vec![],
                p,
            ));
            return groups
                .into_iter()
                .filter(|(g, _)| !hidden.contains(g))
                .fold(strip, |s, (_, d)| s.child(d))
                .child(v_flex().justify_center().child(more))
                .child(div().flex_1())
                .child(self.ribbon_size_toggle(cx));
        }
        ribbon::strip(p)
            .child(ribbon::group(vec![new_mail.into_any_element()], p))
            .child(ribbon::group(
                vec![
                    delete,
                    archive,
                    report.into_any_element(),
                    sweep.into_any_element(),
                    move_menu.into_any_element(),
                ],
                p,
            ))
            .child(ribbon::group(
                {
                    let mut g = reply_group;
                    g.push(meeting);
                    g
                },
                p,
            ))
            .child(ribbon::group(
                vec![
                    read,
                    categorize.into_any_element(),
                    flag,
                    pin,
                    snooze.into_any_element(),
                ],
                p,
            ))
            .child(ribbon::group(vec![sync], p))
            .child(more)
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx))
    }
}
