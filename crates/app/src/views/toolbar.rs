// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The ribbon of the main window: Home (mail actions), View (panes, conversations,
//! focused inbox, density) and Help, laid out like the new outlook.

use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement, Styled, WeakEntity, div, prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::folders::BulkAction;
use mail::{ComposeKind, MoveTarget};

use settings::ReadingPane;

use crate::ribbon;
use crate::state::Shell;
use crate::theme::Palette;

/// the user guide on the website, opened from Help
const USER_GUIDE_URL: &str = "https://kopermail.com/guide";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainTab {
    #[default]
    Home,
    View,
    Help,
}

fn menu_act(
    this: &WeakEntity<Shell>,
    label: &'static str,
    enabled: bool,
    f: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> PopupMenuItem {
    act(this, label, enabled, f)
}

/// one choice of a View menu: its name, on now, what it sets
pub(crate) type ViewOption = (&'static str, bool, fn(&mut settings::Settings));

impl Shell {
    fn main_tab(
        &self,
        tab: MainTab,
        label: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let writing = self.ribbon_compose && self.compose_active.is_some();
        ribbon::tab(
            ("main-tab", tab as usize),
            label,
            !writing && self.main_tab == tab,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.main_tab = tab;
            this.ribbon_compose = false;
            cx.notify();
        }))
        .into_any_element()
    }

    /// The ribbon of the main window, like the new outlook: Home, View, Help.
    pub(super) fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let p = &p.area(::settings::ThemeArea::Ribbon);
        let mut tabs = ribbon::tabs(p)
            .child(self.folder_pane_toggle(cx))
            .child(self.file_menu(true, cx))
            .child(self.main_tab(MainTab::Home, "Home", p, cx))
            .child(self.main_tab(MainTab::View, "View", p, cx))
            .child(self.main_tab(MainTab::Help, "Help", p, cx));
        let next = self.next_meeting_chip(p, cx);
        // a mail being written: its tabs come after Help, like outlook, and its buttons
        // fill the same ribbon
        let writing = self
            .compose_active
            .and_then(|i| self.compose_tabs.get(i))
            .cloned();
        let mut compose_strip = None;
        if let Some(view) = writing {
            let show = self.ribbon_compose;
            let (buttons, strip) = view.update(cx, |v, cx| {
                let b = v.ribbon_tab_buttons(p, cx);
                let s = show.then(|| v.ribbon_strip(p, cx));
                (b, s)
            });
            tabs = tabs.children(buttons);
            compose_strip = strip;
        }
        let strip = match compose_strip {
            Some(s) => s.child(div().flex_1()).child(self.ribbon_size_toggle(cx)),
            None => match self.main_tab {
                MainTab::Home => self.home_strip(p, cx),
                MainTab::View => self.view_strip(p, cx),
                MainTab::Help => self.help_strip(p, cx),
            },
        };
        // the next meeting at the right of the tabs, like outlook
        let tabs = tabs.child(div().flex_1()).children(next);
        let root = v_flex().bg(p.surface).border_b_1().border_color(p.border);
        crate::theme::backdrop(root, ::settings::ThemeArea::Ribbon, p, cx)
            .child(tabs)
            .child(strip)
    }

    /// The hamburger left of the tabs: the folder pane away and back, like outlook.
    fn folder_pane_toggle(&self, cx: &mut Context<Self>) -> Button {
        let shown = self.folders_shown();
        Button::new("tb-hamburger")
            .icon(IconName::Menu)
            .small()
            .ghost()
            .tooltip(if shown {
                "Hide the folder pane"
            } else {
                "Show the folder pane"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_folders(cx);
                cx.notify();
            }))
    }

    /// File, like outlook: account info, download, print, settings. The other pages
    /// (`mail` false) get only the parts that are not about a mail.
    pub(super) fn file_menu(&self, mail: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let has = self.selected().is_some();
        // only with a microsoft 365 account: imap and outlook.com have no shared ones
        let can_share = mail && self.shared_owner().is_some();
        let has_pin = self.has_pin();
        // imported mail goes in imap folders, the menu has no tooltips so the label says it
        let can_import = matches!(
            self.kind_of(&self.active_id),
            settings::AccountKind::Imap { .. }
        );
        Button::new("tb-file")
            .label("File")
            .small()
            .ghost()
            .dropdown_menu(move |menu, _, _| {
                let t = this.clone();
                let section = move |s: crate::settings::Section| {
                    let t = t.clone();
                    move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            sh.open_section(s, window, cx);
                            cx.notify();
                        });
                    }
                };
                let act = |f: fn(&mut Shell, &mut Context<Shell>)| {
                    let t = this.clone();
                    move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            f(sh, cx);
                            cx.notify();
                        });
                    }
                };
                let shared = {
                    let t = this.clone();
                    move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
                        let _ = t.update(cx, |sh, cx| {
                            // more microsoft 365 accounts: the choice through which one is
                            // made in Settings > Account
                            if sh.m365_accounts().len() > 1 {
                                sh.open_section(crate::settings::Section::Account, window, cx);
                            } else {
                                sh.ask_shared_mailbox(None, window, cx);
                            }
                        });
                    }
                };
                menu.item(
                    PopupMenuItem::new("Account info")
                        .icon(IconName::User)
                        .on_click(section(crate::settings::Section::Account)),
                )
                .when(has_pin, |m| {
                    m.item(
                        PopupMenuItem::new("Lock now")
                            .icon(IconName::ShieldAlert)
                            .on_click(act(|s, cx| s.lock_now(cx))),
                    )
                })
                .when(can_share, |m| {
                    m.item(
                        PopupMenuItem::new("Open shared mailbox...")
                            .icon(IconName::Users)
                            .on_click(shared),
                    )
                })
                .when(mail, |m| {
                    m.separator()
                        .item(
                            PopupMenuItem::new("Download this mail (.eml)")
                                .icon(IconName::Download)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.save_as_eml(cx))),
                        )
                        .item(
                            PopupMenuItem::new("Print")
                                .icon(IconName::Printer)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.print_mail(cx))),
                        )
                        .item(
                            PopupMenuItem::new("Save as PDF...")
                                .icon(IconName::Download)
                                .disabled(!has)
                                .on_click(act(|s, cx| s.save_mail_pdf(cx))),
                        )
                })
                .separator()
                .item(
                    PopupMenuItem::new("Open saved mail (.eml)...")
                        .icon(IconName::Mail)
                        .on_click(act(|s, cx| s.pick_eml(cx))),
                )
                .item(
                    PopupMenuItem::new("Open Outlook data file (.pst)...")
                        .icon(IconName::FolderOpen)
                        .on_click(act(|s, cx| s.open_pst_dialog(cx))),
                )
                .item(
                    PopupMenuItem::new(if can_import {
                        "Import mail (mbox, Maildir, .eml, Thunderbird)..."
                    } else {
                        "Import mail (needs an IMAP account)"
                    })
                    .icon(IconName::FolderInput)
                    .disabled(!can_import)
                    .on_click(act(|s, cx| s.open_mail_import(cx))),
                )
                .when(mail, |m| {
                    m.item(
                        PopupMenuItem::new("Export to Outlook data file (.pst)...")
                            .icon(IconName::Download)
                            .on_click(act(|s, cx| s.open_pst_export(cx))),
                    )
                })
                .separator()
                .item(
                    PopupMenuItem::new("Settings")
                        .icon(IconName::Settings)
                        .on_click(section(crate::settings::Section::General)),
                )
                // the whole app, also when it closes to the tray. The cleanup is in
                // on_app_quit, same as Quit of the tray
                .separator()
                .item(
                    PopupMenuItem::new("Exit")
                        .icon(IconName::Close)
                        .on_click(|_, _, cx| cx.quit()),
                )
            })
    }

    /// "Weekly call / Tomorrow 10:00 Microsoft Teams": a click opens it at the right.
    pub(super) fn next_meeting_chip(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let now = chrono::Utc::now().timestamp();
        let coming = crate::bell::coming_meetings(self.bell_upcoming(), now);
        let count = coming.len();
        // a meeting that went by makes the list shorter: stay on one that is there
        let at = self.meeting_offset.min(count.checked_sub(1)?);
        let e = coming[at].clone();
        let start = chrono::DateTime::from_timestamp(e.start, 0)?.with_timezone(&chrono::Local);
        let today = chrono::Local::now().date_naive();
        let day = match (start.date_naive() - today).num_days() {
            d if e.start <= now => {
                if d <= 0 {
                    "Now".to_owned()
                } else {
                    String::new()
                }
            }
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            _ => start.format("%A").to_string(),
        };
        let place = if e.online_meeting_url.is_some() {
            "Microsoft Teams meeting".to_owned()
        } else {
            e.location.clone()
        };
        let when = if day == "Now" {
            format!(
                "Now, until {}",
                chrono::DateTime::from_timestamp(e.end, 0)?
                    .with_timezone(&chrono::Local)
                    .format("%H:%M")
            )
        } else {
            format!("{day} {}", start.format("%H:%M"))
        };
        let hover = p.raised;
        let id = e.id.clone();
        Some(
            h_flex()
                .id("next-meeting")
                .gap_2()
                .px_2()
                .mr_2()
                .max_w(crate::theme::spx(320.))
                .cursor_pointer()
                .rounded_sm()
                .hover(move |s| s.bg(hover))
                .tooltip(move |window, cx| {
                    let tip = if at == 0 {
                        "Your next meeting".to_owned()
                    } else {
                        format!("Meeting {} of {count}", at + 1)
                    };
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    // the same chip again closes it, an other meeting switches
                    this.meeting_panel = match &this.meeting_panel {
                        Some(open) if *open == id => None,
                        _ => Some(id.clone()),
                    };
                    cx.notify();
                }))
                .child(div().text_color(p.accent).child(IconName::Calendar))
                .child(
                    v_flex()
                        .min_w_0()
                        .text_xs()
                        .child(
                            div()
                                .truncate()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(e.subject.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(p.muted)
                                .child(if place.is_empty() {
                                    when
                                } else {
                                    format!("{when} {place}")
                                }),
                        ),
                )
                .into_any_element(),
        )
        .map(|chip| {
            // small arrows to step through the meetings that come after it
            let step =
                |id: &'static str, icon: IconName, to: Option<usize>, cx: &mut Context<Self>| {
                    Button::new(id)
                        .icon(icon)
                        .xsmall()
                        .ghost()
                        .disabled(to.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(to) = to {
                                this.meeting_offset = to;
                                cx.notify();
                            }
                        }))
                };
            h_flex()
                .items_center()
                .child(step(
                    "meeting-prev",
                    IconName::ChevronLeft,
                    at.checked_sub(1),
                    cx,
                ))
                .child(chip)
                .child(step(
                    "meeting-next",
                    IconName::ChevronRight,
                    (at + 1 < count).then_some(at + 1),
                    cx,
                ))
                .into_any_element()
        })
    }

    fn home_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let selected = self.selected().cloned();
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
            ribbon::large("tb-new", IconName::SquarePen, "New mail")
        } else {
            Button::new("tb-new")
                .icon(IconName::SquarePen)
                .label("New mail")
                .small()
        }
        .primary()
        .tooltip("Write a new mail")
        .on_click(cx.listener(|this, _, _, cx| this.open_compose(ComposeKind::New, cx)));

        labels(1);
        let move_menu = {
            let this = this.clone();
            let folders = folders.clone();
            ribbon::sized("tb-move", IconName::FolderInput, "Move to", true)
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
            ribbon::button("tb-report", IconName::ShieldAlert, "Report")
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    menu.item(menu_act(&this, "Report junk", any, |s, cx| {
                        s.move_targets(MoveTarget::Junk, cx)
                    }))
                    .item(menu_act(
                        &this,
                        "Not junk (to Inbox)",
                        any,
                        |s, cx| s.move_targets(MoveTarget::Inbox, cx),
                    ))
                    .item(menu_act(&this, "Block sender…", any, |s, cx| s.block_sender(cx)))
                })
        };
        let sweep = {
            let this = this.clone();
            ribbon::button("tb-sweep", IconName::BrushCleaning, "Sweep")
                .disabled(!has)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    menu.item(menu_act(
                        &this,
                        "Delete all from this sender here",
                        has,
                        |s, cx| s.sweep(BulkAction::Delete { permanent: false }, cx),
                    ))
                    .item(menu_act(
                        &this,
                        "Archive all from this sender here",
                        has,
                        |s, cx| s.sweep(BulkAction::Move(MoveTarget::Archive), cx),
                    ))
                    .item(menu_act(
                        &this,
                        "Move all from this sender to Junk",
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
            ribbon::button("tb-categorize", IconName::Tag, "Categorize")
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let t = this.clone();
                    let new_one = PopupMenuItem::new("New category...")
                        .icon(IconName::Plus)
                        .on_click(move |_, window, cx| {
                            let _ = t.update(cx, |s, cx| s.new_category(window, cx));
                        });
                    let menu = if cats.is_empty() {
                        menu.item(
                            PopupMenuItem::new("Your mailbox has no categories yet").disabled(true),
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
            ribbon::sized("tb-snooze", IconName::AlarmClock, "Snooze", true)
                .disabled(!any)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    let hour = crate::mail_ops::SNOOZE_HOUR;
                    menu.item(menu_act(&this, "In 1 hour", any, move |s, cx| {
                        s.snooze(hour, cx)
                    }))
                    .item(menu_act(&this, "In 4 hours", any, move |s, cx| {
                        s.snooze(4 * hour, cx)
                    }))
                    .item(menu_act(&this, "Tomorrow 08:00", any, |s, cx| {
                        let n = crate::compose::tomorrow_morning()
                            .map_or(86_400, |at| at - chrono::Utc::now().timestamp());
                        s.snooze(n, cx)
                    }))
                    .item(menu_act(&this, "Next week", any, move |s, cx| {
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
            let hidden = hidden.clone();
            let msg = selected.as_ref().map(|m| m.id.clone());
            let folders = folders.clone();
            Button::new("tb-more")
                .icon(IconName::Ellipsis)
                .small()
                .ghost()
                .tooltip("More actions")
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
                            hidden: hidden.clone(),
                            one: has,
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
                .disabled(!has)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = msg.clone() {
                        this.open_compose(kind(id), cx);
                    }
                }))
                .into_any_element()
        };
        let meeting = ribbon::sized("tb-meeting", IconName::CalendarPlus, "Meeting", true)
            .tooltip("Reply with a meeting invite to the people of this mail")
            .disabled(!has)
            .on_click(cx.listener(|this, _, window, cx| this.reply_with_meeting(window, cx)))
            .into_any_element();
        main();
        let first = reply("tb-reply", IconName::Reply, "Reply", ComposeKind::Reply);
        labels(2);
        let reply_group = vec![
            first,
            reply(
                "tb-reply-all",
                IconName::ReplyAll,
                "Reply all",
                ComposeKind::ReplyAll,
            ),
            reply(
                "tb-forward",
                IconName::Forward,
                "Forward",
                ComposeKind::Forward,
            ),
        ];
        main();
        let delete = ribbon::sized("tb-delete", IconName::Trash, "Delete", true)
            .disabled(!any)
            .on_click(cx.listener(|this, _, _, cx| this.delete_targets(false, cx)))
            .into_any_element();
        labels(1);
        let archive = ribbon::sized("tb-archive", IconName::Archive, "Archive", true)
            .disabled(!any)
            .on_click(cx.listener(|this, _, _, cx| this.move_targets(MoveTarget::Archive, cx)))
            .into_any_element();
        labels(3);
        let read = ribbon::sized(
            "tb-read",
            IconName::MailOpen,
            if unread { "Read" } else { "Unread" },
            true,
        )
        .tooltip(crate::keymap::with_hint(
            if unread { "Mark as read" } else { "Mark as unread" },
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
            if flagged { "Clear flag" } else { "Flag" },
            flagged,
        )
        .disabled(!any)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_flag_targets(cx)))
        .into_any_element();
        let pin = toggle(
            "tb-pin",
            IconName::Pin,
            if pinned { "Unpin" } else { "Pin" },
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
                "Mark all as read",
                true,
            )
            .tooltip("Mark every mail in this folder as read")
            .disabled(folder.is_none())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(f) = folder.clone() {
                    this.mark_folder_read(f, cx)
                }
            }))
            .into_any_element()
        };
        let quick = {
            let this = this.clone();
            ribbon::sized("tb-quick", IconName::Zap, "Quick steps", true)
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
        let sync = ribbon::sized("tb-sync", IconName::RefreshCw, "Sync", true)
            .tooltip("Send and receive (F9)")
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
                if to_focused { "Move to Other" } else { "Move to Focused" },
            )
            .disabled(!any)
            .tooltip("Move the selected mail to the other tab of the inbox")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_focus_of_selected(!to_focused, false, cx)
            }))
            .into_any_element();
            let save_eml = ribbon::large("tb-save-eml", IconName::Download, "Save as .eml")
                .disabled(!has)
                .on_click(cx.listener(|this, _, _, cx| this.save_as_eml(cx)))
                .into_any_element();
            let groups = [
                (
                    BigGroup::Delete,
                    ribbon::big_group(
                        "Delete",
                        vec![delete, archive],
                        vec![report.into_any_element(), sweep.into_any_element()],
                        p,
                    ),
                ),
                (
                    BigGroup::Respond,
                    ribbon::big_group_after("Respond", reply_group, vec![meeting], p),
                ),
                (
                    BigGroup::Move,
                    ribbon::big_group("Move", vec![move_menu.into_any_element()], vec![], p),
                ),
                (
                    BigGroup::Tags,
                    ribbon::big_group(
                        "Tags",
                        vec![read, mark_all],
                        vec![categorize.into_any_element(), flag, pin],
                        p,
                    ),
                ),
                (
                    BigGroup::QuickSteps,
                    ribbon::big_group("Quick steps", vec![quick], vec![], p),
                ),
                (
                    BigGroup::Later,
                    ribbon::big_group("Later", vec![snooze.into_any_element()], vec![], p),
                ),
                (
                    BigGroup::Sync,
                    ribbon::big_group("Sync", vec![sync], vec![], p),
                ),
                (
                    BigGroup::Organize,
                    ribbon::big_group("Organize", vec![organize, save_eml], vec![], p),
                ),
            ];
            let strip = ribbon::big_strip(p).child(ribbon::big_group(
                "New",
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

    /// The chevron at the right end: big ribbon or one line, like in outlook.
    pub(super) fn ribbon_size_toggle(&self, cx: &mut Context<Self>) -> Button {
        let big = self.settings.appearance.ribbon_big;
        Button::new("tb-ribbon-size")
            .icon(if big {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .xsmall()
            .ghost()
            .tooltip(if big {
                "Show the ribbon as one line"
            } else {
                "Show the big ribbon"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.appearance.ribbon_big = !s.appearance.ribbon_big, cx);
                cx.notify();
            }))
    }

    /// A View button with a menu of choices, the active one has a check mark. The
    /// button gets a frame when it is not on its normal choice, so that shows too.
    pub(crate) fn view_choice(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        changed: bool,
        options: Vec<ViewOption>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.entity().downgrade();
        ribbon::sized(id, icon, label, true)
            .dropdown_caret(true)
            .when(changed, |b| b.outline())
            .dropdown_menu(move |menu, _, _| {
                options.iter().fold(menu, |menu, (name, on, f)| {
                    let (t, f) = (this.clone(), *f);
                    menu.item(
                        PopupMenuItem::new(*name)
                            .checked(*on)
                            .on_click(move |_, _, cx| {
                                let _ = t.update(cx, |s, cx| {
                                    s.update_settings(f, cx);
                                    s.reload_from_store();
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    /// View, like outlook: settings; messages (conversations, preview, zoom, sync);
    /// layout (ribbon, folder pane, reading pane, density, focused inbox).
    fn view_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = self.settings.mail.clone();
        let a = self.settings.appearance.clone();
        let pane = m.reading_pane;
        let view_settings = ribbon::sized(
            "tb-view-settings",
            IconName::Settings,
            "View settings",
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_section(crate::settings::Section::Mail, window, cx);
            cx.notify();
        }))
        .into_any_element();
        let conv = self.view_choice(
            "tb-conv",
            IconName::MessagesSquare,
            "Conversations",
            !m.conversation_view,
            vec![
                ("Group mails by conversation", m.conversation_view, |s| {
                    s.mail.conversation_view = true
                }),
                ("Show every mail on its own", !m.conversation_view, |s| {
                    s.mail.conversation_view = false
                }),
            ],
            cx,
        );
        let preview = self.view_choice(
            "tb-preview",
            IconName::TextAlignStart,
            "Message preview",
            !m.list_preview,
            vec![
                ("Show the preview text", m.list_preview, |s| {
                    s.mail.list_preview = true
                }),
                ("Hide the preview text", !m.list_preview, |s| {
                    s.mail.list_preview = false
                }),
                ("Show attachment previews", m.list_thumbs, |s| {
                    s.mail.list_thumbs = true
                }),
                ("Hide attachment previews", !m.list_thumbs, |s| {
                    s.mail.list_thumbs = false
                }),
            ],
            cx,
        );
        let zoom = self.zoom_choice(cx);
        let sync = ribbon::sized("tb-view-sync", IconName::RefreshCw, "Sync", true)
            .on_click(cx.listener(|this, _, _, cx| this.start_sync(std::time::Duration::ZERO, cx)))
            .into_any_element();
        let ribbon_choice = self.ribbon_choice(cx);
        let folders = self.view_choice(
            "tb-folders",
            IconName::PanelLeft,
            "Folder pane",
            !a.folder_pane,
            vec![
                ("Show", a.folder_pane, |s| s.appearance.folder_pane = true),
                ("Hide", !a.folder_pane, |s| s.appearance.folder_pane = false),
            ],
            cx,
        );
        let reading = self.view_choice(
            "tb-pane",
            IconName::PanelRight,
            "Reading pane",
            pane != ReadingPane::Right,
            vec![
                ("Show on the right", pane == ReadingPane::Right, |s| {
                    s.mail.reading_pane = ReadingPane::Right
                }),
                ("Show on the bottom", pane == ReadingPane::Bottom, |s| {
                    s.mail.reading_pane = ReadingPane::Bottom
                }),
                ("Hide", pane == ReadingPane::Off, |s| {
                    s.mail.reading_pane = ReadingPane::Off
                }),
            ],
            cx,
        );
        let layout = self.settings.list_columns.layout;
        let list_layout = self.view_choice(
            "tb-list-layout",
            IconName::Table,
            "Message list",
            layout != settings::ListLayout::Compact,
            vec![
                ("Compact", layout == settings::ListLayout::Compact, |s| {
                    s.list_columns.layout = settings::ListLayout::Compact
                }),
                ("Columns", layout == settings::ListLayout::Columns, |s| {
                    s.list_columns.layout = settings::ListLayout::Columns
                }),
            ],
            cx,
        );
        let density = self.view_choice(
            "tb-density",
            IconName::Rows3,
            "Density",
            a.compact,
            vec![
                ("Roomy", !a.compact, |s| s.appearance.compact = false),
                ("Compact", a.compact, |s| s.appearance.compact = true),
            ],
            cx,
        );
        let focused = self.view_choice(
            "tb-focused",
            IconName::Inbox,
            "Focused Inbox",
            !m.focused_inbox,
            vec![
                ("Focused and Other", m.focused_inbox, |s| {
                    s.mail.focused_inbox = true
                }),
                ("One inbox", !m.focused_inbox, |s| {
                    s.mail.focused_inbox = false
                }),
            ],
            cx,
        );
        if ribbon::is_big() {
            return ribbon::big_strip(p)
                .child(ribbon::big_group(
                    "Settings",
                    vec![view_settings],
                    vec![],
                    p,
                ))
                .child(ribbon::big_group(
                    "Messages",
                    vec![conv, preview, zoom, sync],
                    vec![],
                    p,
                ))
                .child(ribbon::big_group(
                    "Layout",
                    vec![
                        ribbon_choice,
                        folders,
                        reading,
                        list_layout,
                        density,
                        focused,
                    ],
                    vec![],
                    p,
                ))
                .child(div().flex_1())
                .child(self.ribbon_size_toggle(cx));
        }
        ribbon::strip(p)
            .child(ribbon::group(vec![view_settings], p))
            .child(ribbon::group(vec![conv, preview, zoom, sync], p))
            .child(ribbon::group(
                vec![
                    ribbon_choice,
                    folders,
                    reading,
                    list_layout,
                    density,
                    focused,
                ],
                p,
            ))
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx))
    }

    pub(super) fn help_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let page =
            |id: &'static str, icon: IconName, label: &'static str, s: crate::settings::Section| {
                ribbon::sized(id, icon, label, true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_section(s, window, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            };
        let pages = vec![
            page(
                "tb-help",
                IconName::CircleQuestionMark,
                "Help",
                crate::settings::Section::Help,
            ),
            // the guide on the website, in the browser of the user
            ribbon::sized("tb-guide", IconName::BookOpen, "User guide", true)
                .on_click(|_, _, cx| cx.open_url(USER_GUIDE_URL))
                .into_any_element(),
            page(
                "tb-about",
                IconName::Info,
                "About",
                crate::settings::Section::About,
            ),
            page(
                "tb-settings",
                IconName::Settings,
                "Settings",
                crate::settings::Section::General,
            ),
        ];
        if ribbon::is_big() {
            return ribbon::big_strip(p)
                .child(ribbon::big_group("Help", pages, vec![], p))
                .child(div().flex_1())
                .child(self.ribbon_size_toggle(cx));
        }
        ribbon::strip(p)
            .child(ribbon::group(pages, p))
            .child(div().flex_1())
            .child(self.ribbon_size_toggle(cx))
    }
}

struct MoreInput {
    this: WeakEntity<Shell>,
    has: bool,
    cats: Vec<mail::mailbox::Category>,
    chosen: Vec<String>,
    pinned: bool,
    focused: bool,
    folder: Option<String>,
    /// big ribbon groups that did not fit, their buttons come on top of the menu
    hidden: Vec<BigGroup>,
    /// one mail open (reply needs one, not a selection)
    one: bool,
    msg: Option<String>,
    unread: bool,
    flagged: bool,
    folders: Vec<(String, String)>,
}

fn act(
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
fn more_menu(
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
            if i.pinned { "Unpin" } else { "Pin (local)" },
            has,
            |s, cx| s.toggle_pin(cx),
        ))
        .submenu("Snooze (local)", window, cx, move |m, _, _| {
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
            m.item(at("1 hour", Some(crate::mail_ops::SNOOZE_HOUR)))
                .item(at("4 hours", Some(4 * crate::mail_ops::SNOOZE_HOUR)))
                .item(at("Tomorrow 08:00", None))
                .item(at("Next week", Some(7 * 24 * crate::mail_ops::SNOOZE_HOUR)))
        })
        .submenu("Categorize", window, cx, move |m, _, _| {
            if cats.is_empty() {
                return m.item(
                    PopupMenuItem::new("No categories yet, they load after a sync").disabled(true),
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
                "Move to Other"
            } else {
                "Move to Focused"
            },
            has,
            move |s, cx| s.set_focus_of_selected(!focused, false, cx),
        ))
        .item(act(
            this,
            if focused {
                "Always move sender to Other"
            } else {
                "Always move sender to Focused"
            },
            has,
            move |s, cx| s.set_focus_of_selected(!focused, true, cx),
        ))
        .separator()
        .submenu("Sweep this sender", window, cx, move |m, _, _| {
            let t = sweep_this.clone();
            m.item(act(&t, "Delete all their mail here", has, |s, cx| {
                s.sweep(BulkAction::Delete { permanent: false }, cx)
            }))
            .item(act(&t, "Archive all their mail here", has, |s, cx| {
                s.sweep(BulkAction::Move(MoveTarget::Archive), cx)
            }))
            .item(act(&t, "Move all their mail to Junk", has, |s, cx| {
                s.sweep(BulkAction::Move(MoveTarget::Junk), cx)
            }))
        })
        .item(act(this, "Junk", has, |s, cx| {
            s.move_targets(MoveTarget::Junk, cx)
        }))
        .item(act(this, "Not junk (to Inbox)", has, |s, cx| {
            s.move_targets(MoveTarget::Inbox, cx)
        }))
        .separator();
    let f1 = folder.clone();
    let f2 = folder.clone();
    menu.item(act(
        this,
        "Mark all in folder as read",
        folder.is_some(),
        move |s, cx| {
            if let Some(f) = f1.clone() {
                s.mark_folder_read(f, cx)
            }
        },
    ))
    .item(act(this, "Empty folder", folder.is_some(), move |s, cx| {
        if let Some(f) = f2.clone() {
            s.empty_folder(f, cx)
        }
    }))
    .separator()
    .item(act(this, "Save as .eml", has, |s, cx| s.save_as_eml(cx)))
    .item(act(this, "Delete permanently", has, |s, cx| {
        s.delete_targets(true, cx)
    }))
}

/// The groups of the big ribbon after New, in their order. The ones at the right go
/// first into the "..." menu when the window is too narrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BigGroup {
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
    const ALL: [BigGroup; 8] = [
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

/// what is next to the groups: the rail, the strip border, "..." and the size chevron,
/// plus some air
const LINE_CHROME: f32 = 200.;
/// the rail (68), the strip margins and border (26), "..." (32), the fold button (24)
/// and the gaps
const BIG_CHROME: f32 = 165.;

/// Every label of the mail ribbon, measured with the real font before it is fitted.
pub(super) const RIBBON_LABELS: &[&str] = &[
    "New mail",
    "Delete",
    "Archive",
    "Report",
    "Sweep",
    "Reply",
    "Reply all",
    "Forward",
    "Meeting",
    "Move to",
    "Unread",
    "Mark all as read",
    "Categorize",
    "Clear flag",
    "Unpin",
    "Quick steps",
    "Snooze",
    "Sync",
    "Move to Focused",
    "Save as .eml",
];

/// The big ribbon in `avail` px: (small buttons without names, how many groups of
/// BigGroup::ALL fit). With names when everything fits with them.
fn big_fit(avail: f32) -> (bool, usize) {
    big_fit_with(&big_widths(false), &big_widths(true), avail)
}

fn big_fit_with(named: &[f32], compact: &[f32], avail: f32) -> (bool, usize) {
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
fn big_widths(compact: bool) -> Vec<f32> {
    let large = ribbon::est_large;
    // a column of small buttons is as wide as its widest one
    let col = |items: &[(&str, bool)]| {
        items
            .iter()
            .map(|(l, c)| ribbon::est_button(l, *c, !compact))
            .fold(0., f32::max)
    };
    vec![
        ribbon::est_group(&[large("New mail", false)]),
        ribbon::est_group(&[
            large("Delete", false),
            large("Archive", false),
            col(&[("Report", true), ("Sweep", true)]),
        ]),
        ribbon::est_group(&[
            col(&[("Reply", false), ("Reply all", false), ("Forward", false)]),
            large("Meeting", false),
        ]),
        ribbon::est_group(&[large("Move to", true)]),
        ribbon::est_group(&[
            large("Unread", false),
            large("Mark all as read", false),
            col(&[
                ("Categorize", true),
                ("Clear flag", false),
                ("Unpin", false),
            ]),
        ]),
        ribbon::est_group(&[large("Quick steps", true)]),
        ribbon::est_group(&[large("Snooze", true)]),
        ribbon::est_group(&[large("Sync", false)]),
        ribbon::est_group(&[large("Move to Focused", false), large("Save as .eml", false)]),
    ]
}

/// The line ribbon: how many groups keep their labels in `avail` px. Per button its
/// label, a dropdown caret, and if it keeps the label always (empty label: only an icon).
fn line_labels(avail: f32) -> usize {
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
        group(&[("New mail", false, true)]),
        group(&[
            ("Delete", false, true),
            ("Archive", false, false),
            ("Report", true, false),
            ("Sweep", true, false),
            ("Move to", true, false),
        ]),
        group(&[
            ("Reply", false, true),
            ("Reply all", false, false),
            ("Forward", false, false),
            ("Meeting", false, false),
        ]),
        group(&[
            ("Unread", false, false),
            ("Categorize", true, false),
            ("", false, false),
            ("", false, false),
            ("Snooze", true, false),
        ]),
        group(&[("Sync", false, false)]),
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
                    .item(act(this, "Delete", any, |s, cx| {
                        s.delete_targets(false, cx)
                    }))
                    .item(act(this, "Archive", any, |s, cx| {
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
                    .item(reply("Reply", ComposeKind::Reply))
                    .item(reply("Reply all", ComposeKind::ReplyAll))
                    .item(reply("Forward", ComposeKind::Forward))
                    .item(
                        PopupMenuItem::new("Reply with a meeting")
                            .disabled(!one)
                            .on_click(move |_, window, cx| {
                                let _ = t.update(cx, |s, cx| s.reply_with_meeting(window, cx));
                            }),
                    );
            }
            BigGroup::Move => {
                let (t, folders) = (this.clone(), i.folders.clone());
                menu = menu.submenu("Move to", window, cx, move |m, _, _| {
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
                    "Mark as read"
                } else {
                    "Mark as unread"
                };
                let flag = if i.flagged { "Clear flag" } else { "Flag" };
                menu = menu
                    .item(act(this, read, any, |s, cx| s.toggle_read_targets(cx)))
                    .item(act(this, flag, any, |s, cx| s.toggle_flag_targets(cx)));
            }
            BigGroup::QuickSteps => {
                let t = this.clone();
                menu = menu.submenu("Quick steps", window, cx, move |mut m, _, _| {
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
                menu = menu.item(act(this, "Sync now", true, |s, cx| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_window_keeps_all_labels_a_narrow_one_drops_from_the_right() {
        assert_eq!(line_labels(5000.), 5);
        assert!(line_labels(900.) < 5);
        assert_eq!(line_labels(0.), 0);
        assert_eq!(big_widths(false).len(), BigGroup::ALL.len() + 1);
        // labels on the small buttons make the big ribbon wider
        let wide: f32 = big_widths(false).iter().sum();
        let small: f32 = big_widths(true).iter().sum();
        assert!(wide > small);
    }

    #[test]
    fn big_ribbon_keeps_names_while_all_fits() {
        let named = [80., 200., 150., 90., 300., 110., 80., 60.];
        let compact = [80., 150., 100., 90., 220., 110., 80., 60.];
        let sum = |w: &[f32]| w.iter().map(|x| x + 4.).sum::<f32>();
        // room for all with names: names, nothing hidden
        assert_eq!(big_fit_with(&named, &compact, sum(&named)), (false, 7));
        // room for all but the last with names: names, the last one in "..."
        assert_eq!(big_fit_with(&named, &compact, sum(&named[..7])), (false, 6));
        // not with names but without: no names, nothing hidden
        assert_eq!(big_fit_with(&named, &compact, sum(&compact)), (true, 7));
        // less: groups go from the right, New stays
        let (c, n) = big_fit_with(&named, &compact, sum(&compact[..5]));
        assert!(c && n == 4);
        assert_eq!(big_fit_with(&named, &compact, 10.).1, 0);
    }
}
