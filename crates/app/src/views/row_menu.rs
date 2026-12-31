// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Right click on a mail in the list, the same menu outlook web has as far as there is
//! an api for it. It works on the picked mails, or on the one that was clicked.

use lang::tr;
use gpui::{Context, WeakEntity, Window};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use mail::folders::BulkAction;
use mail::{ComposeKind, MoveTarget};

use crate::state::Shell;

/// folders in the Move submenu, the top level ones are enough there
const MOVE_FOLDERS: usize = 25;

fn item(
    this: &WeakEntity<Shell>,
    label: &'static str,
    icon: Option<IconName>,
    f: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    let it = PopupMenuItem::new(label).on_click(move |_, _, cx| {
        let _ = this.update(cx, |s, cx| {
            f(s, cx);
            cx.notify();
        });
    });
    match icon {
        Some(i) => it.icon(i),
        None => it,
    }
}

pub(super) fn row_menu(
    menu: PopupMenu,
    this: &WeakEntity<Shell>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(shell) = this.upgrade() else {
        return menu;
    };
    let (many, unread, flagged, pinned, folders, cats, chosen, tab_ok, draft) = {
        let s = shell.read(cx);
        // the mail the actions go by, the open one can be an other than the ticked one
        let m = s.lead();
        let many = s.bulk();
        let unread = if many { s.any_unread_picked() } else { m.is_some_and(|m| !m.is_read) };
        // without tabs and with this mail open before the right click a new tab gives
        // nothing: one tab alone is no tab, so the item is not there
        let tab_ok = s.selected_message.as_deref().is_some_and(|id| {
            s.can_tab(id)
                && (s.mail_tabs.shown()
                    || s.mail_tabs.before_menu.as_deref().is_some_and(|b| b != id))
        });
        let folders: Vec<(String, String)> = s
            .shown_folders(&s.active_id)
            .iter()
            .filter(|f| f.parent_id.is_none())
            .take(MOVE_FOLDERS)
            .map(|f| (f.id.clone(), f.name.clone()))
            .collect();
        (
            many,
            unread,
            m.is_some_and(|m| m.flagged),
            m.is_some_and(|m| m.pinned),
            folders,
            s.categories.clone(),
            m.map(|m| m.categories.clone()).unwrap_or_default(),
            tab_ok,
            m.is_some_and(|m| m.is_draft),
        )
    };
    // in a Focused/Other inbox: this sender always to the one or the other, like outlook
    let focus_of = {
        let s = shell.read(cx);
        (s.list_focus() != store::Focus::All)
            .then(|| s.selected().is_none_or(|m| m.focused))
    };
    let reply_kind = |make: fn(String) -> ComposeKind| {
        move |s: &mut Shell, cx: &mut Context<Shell>| {
            if let Some(id) = s.selected_message.clone() {
                s.open_compose(make(id), cx);
            }
        }
    };
    let mut menu = menu;
    // answering is about one mail, and never a draft
    if !many && !draft {
        menu = menu
            .item(item(
                this,
                tr!("Reply"),
                Some(IconName::Reply),
                reply_kind(ComposeKind::Reply),
            ))
            .item(item(
                this,
                tr!("Reply all"),
                Some(IconName::ReplyAll),
                reply_kind(ComposeKind::ReplyAll),
            ))
            .item(item(
                this,
                tr!("Forward"),
                Some(IconName::Forward),
                reply_kind(ComposeKind::Forward),
            ));
    }
    if !many {
        menu = menu
            .item(item(
                this,
                tr!("Forward as attachment"),
                Some(IconName::Paperclip),
                |s, cx| {
                    if let Some(id) = s.selected_message.clone() {
                        s.forward_as_attachment(id, cx);
                    }
                },
            ))
            .separator();
    }
    let move_this = this.clone();
    menu = menu
        .item(item(this, tr!("Delete"), Some(IconName::Trash), |s, cx| {
            s.delete_targets(false, cx)
        }))
        .item(item(this, tr!("Archive"), Some(IconName::Archive), |s, cx| {
            s.move_targets(MoveTarget::Archive, cx)
        }))
        .submenu(tr!("Move"), window, cx, move |m, _, _| {
            folders.iter().fold(crate::ui::long_menu(m), |m, (id, name)| {
                let (t, id) = (move_this.clone(), id.clone());
                m.item(PopupMenuItem::new(name.clone()).icon(IconName::Folder).on_click(move |_, _, cx| {
                    let target = MoveTarget::Folder(id.clone());
                    let _ = t.update(cx, |s, cx| s.move_targets(target, cx));
                }))
            })
        })
        .separator()
        .item(item(
            this,
            if unread {
                tr!("Mark as read")
            } else {
                tr!("Mark as unread")
            },
            Some(IconName::MailOpen),
            |s, cx| s.toggle_read_targets(cx),
        ))
        .item(item(
            this,
            if pinned { tr!("Unpin") } else { tr!("Pin") },
            Some(IconName::Pin),
            |s, cx| s.toggle_pin(cx),
        ));
    let cat_this = this.clone();
    menu = menu
        .submenu(tr!("Categorize"), window, cx, move |m, _, _| {
            category_items(m, &cat_this, &cats, &chosen)
        })
        .item(item(
            this,
            if flagged { tr!("Clear flag") } else { tr!("Flag") },
            Some(IconName::Flag),
            |s, cx| s.toggle_flag_targets(cx),
        ))
        .separator()
        .item(item(
            this,
            tr!("Report junk"),
            Some(IconName::ShieldAlert),
            |s, cx| s.move_targets(MoveTarget::Junk, cx),
        ));
    // block, ignore and sweep work on one mail, with more picked it is not clear which one
    if !many {
        menu = menu.item(item(
            this,
            tr!("Move all from this sender to Junk"),
            Some(IconName::ShieldBan),
            |s, cx| s.sweep(BulkAction::Move(MoveTarget::Junk), cx),
        ));
        menu = menu.item(item(
            this,
            tr!("Block sender…"),
            Some(IconName::Ban),
            |s, cx| s.block_sender(cx),
        ));
        if shell.read(cx).picked_new_sender().is_some() {
            menu = menu.item(item(this, tr!("Let sender in"), Some(IconName::Check), |s, cx| {
                s.let_sender_in(cx)
            }));
        }
        let ignored = shell.read(cx).selected_is_ignored();
        menu = menu.item(item(
            this,
            if ignored { tr!("Stop ignoring conversation") } else { tr!("Ignore conversation…") },
            Some(IconName::BellOff),
            |s, cx| s.toggle_ignore_conversation(cx),
        ));
    }
    if let (false, Some(focused)) = (many, focus_of) {
        menu = menu
            .separator()
            .item(item(
                this,
                if focused { tr!("Move to Other") } else { tr!("Move to Focused") },
                Some(IconName::Inbox),
                move |s, cx| s.set_focus_of_selected(!focused, false, cx),
            ))
            .item(item(this, tr!("Always move to Focused"), None, |s, cx| {
                s.set_focus_of_selected(true, true, cx)
            }))
            .item(item(this, tr!("Always move to Other"), None, |s, cx| {
                s.set_focus_of_selected(false, true, cx)
            }));
    }
    if !many {
        menu = menu
            .separator()
            .item(item(
                this,
                tr!("Download (.eml)"),
                Some(IconName::Download),
                |s, cx| s.save_as_eml(cx),
            ))
            .submenu_with_icon(
                Some(IconName::ListFilter.into()),
                tr!("Filter"),
                window,
                cx,
                {
                    let t = this.clone();
                    move |m, _, cx| text_filter_items(m, &t, cx)
                },
            )
            .item({
                let t = this.clone();
                PopupMenuItem::new(tr!("Create rule..."))
                    .icon(IconName::ListFilter)
                    .on_click(move |_, window, cx| {
                        let _ = t.update(cx, |s, cx| s.create_rule_from_selected(window, cx));
                    })
            })
            .item({
                let t = this.clone();
                PopupMenuItem::new(tr!("Colour mails from this sender..."))
                    .icon(IconName::Paintbrush)
                    .on_click(move |_, window, cx| {
                        let _ = t.update(cx, |s, cx| s.colour_rule_from_selected(window, cx));
                    })
            });
        if tab_ok {
            menu = menu.item(item(
                this,
                tr!("Open in new tab"),
                Some(IconName::PanelTop),
                |s, cx| {
                    // the right click opened this mail in the open tab already: the
                    // mail of before goes back in there
                    let keep = s.mail_tabs.before_menu.take();
                    if let Some(id) = s.selected_message.clone() {
                        s.open_in_new_tab(id, keep, cx);
                    }
                },
            ));
        }
        menu = menu
            .item(item(
                this,
                tr!("Open in new window"),
                Some(IconName::ExternalLink),
                |s, cx| {
                    if let Some(id) = s.selected_message.clone() {
                        s.open_mail_window(id, cx);
                    }
                },
            ));
    }
    menu
}

/// The categories to switch on and off for the open mail, and New category. In the
/// right click menu and behind the square of the Categories column.
pub(super) fn category_items(
    m: PopupMenu,
    this: &WeakEntity<Shell>,
    cats: &[mail::mailbox::Category],
    chosen: &[String],
) -> PopupMenu {
    let m = cats.iter().fold(crate::ui::long_menu(m), |m, c| {
        let (t, name) = (this.clone(), c.name.clone());
        let on = chosen.contains(&name);
        m.item(
            PopupMenuItem::new(name.clone())
                .checked(on)
                .on_click(move |_, _, cx| {
                    let name = name.clone();
                    let _ = t.update(cx, |s, cx| s.toggle_category(name, cx));
                }),
        )
    });
    let t = this.clone();
    m.separator().item(
        PopupMenuItem::new(tr!("New category...")).icon(IconName::Plus).on_click(move |_, window, cx| {
            let _ = t.update(cx, |s, cx| s.new_category(window, cx));
        }),
    )
}

/// Right click > Filter: only the mails of this sender, or of this subject (a reply
/// counts too), and back to all when a filter is on.
pub(super) fn text_filter_items(
    menu: PopupMenu,
    this: &WeakEntity<Shell>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    use crate::list_view::TextFilter;
    let Some(shell) = this.upgrade() else {
        return menu;
    };
    let (sender, subject, on) = {
        let s = shell.read(cx);
        let m = s.selected();
        (
            m.and_then(TextFilter::from_sender),
            m.and_then(TextFilter::from_subject),
            s.list_text_filter.clone(),
        )
    };
    let pick = |menu: PopupMenu, label: String, icon: IconName, f: Option<TextFilter>| {
        let t = this.clone();
        let checked = f.is_some() && f == on;
        menu.item(
            PopupMenuItem::new(label)
                .icon(icon)
                .checked(checked)
                .on_click(move |_, _, cx| {
                    let f = f.clone();
                    let _ = t.update(cx, |s, cx| s.set_text_filter(f, cx));
                }),
        )
    };
    let mut menu = menu;
    if let Some(f) = sender {
        menu = pick(menu, tr!("From {who}", who = f.value()), IconName::User, Some(f));
    }
    if let Some(f) = subject {
        menu = pick(menu, tr!("With this subject").to_owned(), IconName::Mail, Some(f));
    }
    if on.is_some() {
        menu = pick(menu.separator(), tr!("Show all mails").to_owned(), IconName::X, None);
    }
    menu
}
