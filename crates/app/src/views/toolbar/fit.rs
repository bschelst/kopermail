// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! What fits in the ribbon, and the menu for the rest.

use lang::tr;
use super::*;

pub(super) struct MoreInput {
    pub(super) this: WeakEntity<Shell>,
    pub(super) has: bool,
    pub(super) cats: Vec<mail::mailbox::Category>,
    pub(super) chosen: Vec<String>,
    pub(super) pinned: bool,
    pub(super) focused: bool,
    pub(super) folder: Option<String>,
    /// the list shows only the new senders of that folder
    pub(super) in_new: bool,
    /// big ribbon groups that did not fit, their buttons come on top of the menu
    pub(super) hidden: Vec<BigGroup>,
    /// one mail open (reply needs one, not a selection)
    pub(super) one: bool,
    pub(super) msg: Option<String>,
    pub(super) unread: bool,
    pub(super) flagged: bool,
    pub(super) folders: Vec<(String, String)>,
}

/// The groups of the big ribbon after New, in their order. The ones at the right go
/// first into the "..." menu when the window is too narrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BigGroup {
    Delete,
    Respond,
    Move,
    Tags,
    QuickSteps,
    Later,
    Sync,
    /// Focused/Other and Save as .eml, only when the window is wide (they are in "..."
    /// anyway)
    Organize,
}

impl BigGroup {
    pub(super) const ALL: [BigGroup; 8] = [
        BigGroup::Delete,
        BigGroup::Respond,
        BigGroup::Move,
        BigGroup::Tags,
        BigGroup::QuickSteps,
        BigGroup::Later,
        BigGroup::Sync,
        BigGroup::Organize,
    ];
}

pub(super) fn act(
    this: &WeakEntity<Shell>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    PopupMenuItem::new(label)
        .disabled(!enabled)
        .on_click(move |_, _, cx| {
            let _ = this.update(cx, |s, cx| {
                f(s, cx);
                cx.notify();
            });
        })
}

/// Everything outlook has under the "..." of a mail, as far as there is an api.
pub(super) fn more_menu(
    menu: PopupMenu,
    i: &MoreInput,
    window: &mut gpui::Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let this = &i.this;
    let has = i.has;
    let cats = i.cats.clone();
    let chosen = i.chosen.clone();
    let cat_this = this.clone();
    let snooze_this = this.clone();
    let sweep_this = this.clone();
    let focused = i.focused;
    let folder = i.folder.clone();
    let menu = hidden_items(menu, i, window, cx);
    let menu = menu
        .item(act(
            this,
            if i.pinned { tr!("Unpin") } else { tr!("Pin (local)") },
            has,
            |s, cx| s.toggle_pin(cx),
        ))
        .submenu(tr!("Snooze (local)"), window, cx, move |m, _, _| {
            let t = snooze_this.clone();
            let at = |label: &'static str, secs: Option<i64>| {
                act(&t, label, has, move |s, cx| match secs {
                    Some(n) => s.snooze(n, cx),
                    None => {
                        let n = crate::compose::tomorrow_morning()
                            .map_or(86_400, |at| at - chrono::Utc::now().timestamp());
                        s.snooze(n, cx)
                    }
                })
            };
            m.item(at(tr!("1 hour"), Some(crate::mail_ops::SNOOZE_HOUR)))
                .item(at(tr!("4 hours"), Some(4 * crate::mail_ops::SNOOZE_HOUR)))
                .item(at(tr!("Tomorrow 08:00"), None))
                .item(at(tr!("Next week"), Some(7 * 24 * crate::mail_ops::SNOOZE_HOUR)))
        })
        .submenu(tr!("Categorize"), window, cx, move |m, _, _| {
            if cats.is_empty() {
                return m.item(
                    PopupMenuItem::new(tr!("No categories yet, they load after a sync")).disabled(true),
                );
            }
            cats.iter().fold(crate::ui::long_menu(m), |m, c| {
                let name = c.name.clone();
                let on = chosen.contains(&name);
                let t = cat_this.clone();
                m.item(
                    PopupMenuItem::new(name.clone())
                        .checked(on)
                        .disabled(!has)
                        .on_click(move |_, _, cx| {
                            let name = name.clone();
                            let _ = t.update(cx, |s, cx| {
                                s.toggle_category(name, cx);
                                cx.notify();
                            });
                        }),
                )
            })
        })
        .separator()
        .item(act(
            this,
            if focused {
                tr!("Move to Other")
            } else {
                tr!("Move to Focused")
            },
            has,
            move |s, cx| s.set_focus_of_selected(!focused, false, cx),
        ))
        .item(act(
            this,
            if focused {
                tr!("Always move sender to Other")
            } else {
                tr!("Always move sender to Focused")
            },
            has,
            move |s, cx| s.set_focus_of_selected(!focused, true, cx),
        ))
        .separator()
        .submenu(tr!("Sweep this sender"), window, cx, move |m, _, _| {
            let t = sweep_this.clone();
            m.item(act(&t, tr!("Delete all their mail here"), has, |s, cx| {
                s.sweep(BulkAction::Delete { permanent: false }, cx)
            }))
            .item(act(&t, tr!("Archive all their mail here"), has, |s, cx| {
                s.sweep(BulkAction::Move(MoveTarget::Archive), cx)
            }))
            .item(act(&t, tr!("Move all their mail to Junk"), has, |s, cx| {
                s.sweep(BulkAction::Move(MoveTarget::Junk), cx)
            }))
        })
        .item(act(this, tr!("Junk"), has, |s, cx| {
            s.move_targets(MoveTarget::Junk, cx)
        }))
        .item(act(this, tr!("Not junk (to Inbox)"), has, |s, cx| {
            s.move_targets(MoveTarget::Inbox, cx)
        }))
        .separator();
    // the new senders are a part of the inbox, these two would take all of it
    let whole = folder.is_some() && !i.in_new;
    let f1 = folder.clone();
    let f2 = folder.clone();
    menu.item(act(
        this,
        tr!("Mark all in folder as read"),
        whole,
        move |s, cx| {
            if let Some(f) = f1.clone() {
                s.mark_folder_read(f, cx)
            }
        },
    ))
    .item(act(this, tr!("Empty folder"), whole, move |s, cx| {
        if let Some(f) = f2.clone() {
            s.empty_folder(f, cx)
        }
    }))
    .separator()
    .item(act(this, tr!("Save as .eml"), has, |s, cx| s.save_as_eml(cx)))
    .item(act(this, tr!("Delete permanently"), has, |s, cx| {
        s.delete_targets(true, cx)
    }))
}

/// The big ribbon in `avail` px: (small buttons without names, how many groups of
/// BigGroup::ALL fit). With names when everything fits with them.
pub(super) fn big_fit(avail: f32) -> (bool, usize) {
    big_fit_with(&big_widths(false), &big_widths(true), avail)
}

pub(super) fn big_fit_with(named: &[f32], compact: &[f32], avail: f32) -> (bool, usize) {
    // New is the first width, it stays always
    let all = named.len();
    if ribbon::fit_count(named, avail) == all {
        return (false, all - 1);
    }
    // Organize (the last group) is in "..." too: names rather than that group
    if all > 2 && ribbon::fit_count(&named[..all - 1], avail) == all - 1 {
        return (false, all - 2);
    }
    (true, ribbon::fit_count(compact, avail).saturating_sub(1))
}

/// Widths of the big ribbon groups: New, then the ones of BigGroup::ALL.
/// `compact`: the small buttons show only their icon.
pub(super) fn big_widths(compact: bool) -> Vec<f32> {
    let large = ribbon::est_large;
    // a column of small buttons is as wide as its widest one
    let col = |items: &[(&str, bool)]| {
        items
            .iter()
            .map(|(l, c)| ribbon::est_button(l, *c, !compact))
            .fold(0., f32::max)
    };
    vec![
        ribbon::est_group(&[large(tr!("New mail"), false)]),
        ribbon::est_group(&[
            large(tr!("Delete"), false),
            large(tr!("Archive"), false),
            col(&[(tr!("Report"), true), (tr!("Sweep"), true)]),
        ]),
        ribbon::est_group(&[
            col(&[(tr!("Reply"), false), (tr!("Reply all"), false), (tr!("Forward"), false)]),
            large(tr!("Meeting"), false),
        ]),
        ribbon::est_group(&[large(tr!("Move to"), true)]),
        ribbon::est_group(&[
            large(tr!("Unread"), false),
            large(tr!("Mark all as read"), false),
            col(&[
                (tr!("Categorize"), true),
                (tr!("Clear flag"), false),
                (tr!("Unpin"), false),
            ]),
        ]),
        ribbon::est_group(&[large(tr!("Quick steps"), true)]),
        ribbon::est_group(&[large(tr!("Snooze"), true)]),
        ribbon::est_group(&[large(tr!("Sync"), false)]),
        ribbon::est_group(&[large(tr!("Move to Focused"), false), large(tr!("Save as .eml"), false)]),
    ]
}

/// The line ribbon: how many groups keep their labels in `avail` px. Per button its
/// label, a dropdown caret, and if it keeps the label always (empty label: only an icon).
pub(super) fn line_labels(avail: f32) -> usize {
    type Item<'a> = (&'a str, bool, bool);
    let est = |(l, c, keep): &Item, labeled: bool| {
        if l.is_empty() {
            28.
        } else {
            ribbon::est_button(l, *c, labeled || *keep)
        }
    };
    let group = |items: &[Item]| {
        let with: Vec<f32> = items.iter().map(|i| est(i, true)).collect();
        let without: Vec<f32> = items.iter().map(|i| est(i, false)).collect();
        (ribbon::est_group(&with), ribbon::est_group(&without))
    };
    let groups = [
        group(&[(tr!("New mail"), false, true)]),
        group(&[
            (tr!("Delete"), false, true),
            (tr!("Archive"), false, false),
            (tr!("Report"), true, false),
            (tr!("Sweep"), true, false),
            (tr!("Move to"), true, false),
        ]),
        group(&[
            (tr!("Reply"), false, true),
            (tr!("Reply all"), false, false),
            (tr!("Forward"), false, false),
            (tr!("Meeting"), false, false),
        ]),
        group(&[
            (tr!("Unread"), false, false),
            (tr!("Categorize"), true, false),
            ("", false, false),
            ("", false, false),
            (tr!("Snooze"), true, false),
        ]),
        group(&[(tr!("Sync"), false, false)]),
    ];
    ribbon::labeled_groups(&groups, avail)
}

/// The buttons of the big ribbon groups that did not fit, on top of the "..." menu.
/// Snooze, categorize, pin, junk and mark all are in the menu already.
fn hidden_items(
    mut menu: PopupMenu,
    i: &MoreInput,
    window: &mut gpui::Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let this = &i.this;
    let (any, one) = (i.has, i.one);
    for g in &i.hidden {
        match g {
            BigGroup::Delete => {
                menu = menu
                    .item(act(this, tr!("Delete"), any, |s, cx| {
                        s.delete_targets(false, cx)
                    }))
                    .item(act(this, tr!("Archive"), any, |s, cx| {
                        s.move_targets(MoveTarget::Archive, cx)
                    }));
            }
            BigGroup::Respond => {
                let reply = |label: &'static str, kind: fn(String) -> ComposeKind| {
                    let msg = i.msg.clone();
                    act(this, label, one, move |s, cx| {
                        if let Some(id) = msg.clone() {
                            s.open_compose(kind(id), cx)
                        }
                    })
                };
                let t = this.clone();
                menu = menu
                    .item(reply(tr!("Reply"), ComposeKind::Reply))
                    .item(reply(tr!("Reply all"), ComposeKind::ReplyAll))
                    .item(reply(tr!("Forward"), ComposeKind::Forward))
                    .item(
                        PopupMenuItem::new(tr!("Reply with a meeting"))
                            .disabled(!one)
                            .on_click(move |_, window, cx| {
                                let _ = t.update(cx, |s, cx| s.reply_with_meeting(window, cx));
                            }),
                    );
            }
            BigGroup::Move => {
                let (t, folders) = (this.clone(), i.folders.clone());
                menu = menu.submenu(tr!("Move to"), window, cx, move |m, _, _| {
                    folders.iter().fold(crate::ui::long_menu(m), |m, (id, name)| {
                        let (t, id) = (t.clone(), id.clone());
                        m.item(PopupMenuItem::new(name.clone()).disabled(!any).on_click(
                            move |_, _, cx| {
                                let target = MoveTarget::Folder(id.clone());
                                let _ = t.update(cx, |s, cx| s.move_targets(target, cx));
                            },
                        ))
                    })
                });
            }
            BigGroup::Tags => {
                let read = if i.unread {
                    tr!("Mark as read")
                } else {
                    tr!("Mark as unread")
                };
                let flag = if i.flagged { tr!("Clear flag") } else { tr!("Flag") };
                menu = menu
                    .item(act(this, read, any, |s, cx| s.toggle_read_targets(cx)))
                    .item(act(this, flag, any, |s, cx| s.toggle_flag_targets(cx)));
            }
            BigGroup::QuickSteps => {
                let t = this.clone();
                menu = menu.submenu(tr!("Quick steps"), window, cx, move |mut m, _, _| {
                    for step in crate::quick_steps::QuickStep::ALL {
                        m = m.item(act(&t, step.label(), any, move |s, cx| {
                            s.quick_step(step, cx)
                        }));
                    }
                    m
                });
            }
            // snooze is in the menu already
            BigGroup::Later => {}
            BigGroup::Sync => {
                menu = menu.item(act(this, tr!("Sync now"), true, |s, cx| {
                    s.start_sync(std::time::Duration::ZERO, cx)
                }));
            }
            // its buttons are in the menu below already
            BigGroup::Organize => {}
        }
    }
    if i.hidden.iter().all(|g| *g == BigGroup::Organize) {
        menu
    } else {
        menu.separator()
    }
}
