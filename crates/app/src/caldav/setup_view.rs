// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The look of "Calendars & contacts (CalDAV / CardDAV)" on the Calendar page: the dav
//! accounts with their state, the add / edit form and the found collections.

use gpui::{
    Context, Div, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use super::setup::{DavForm, mail_accounts};
use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

/// the found list grows to this, then scrolls
const FOUND_MAX_H: f32 = 280.;
const REFRESH_CHOICES: [u32; 6] = [0, 5, 15, 30, 60, 240];

fn refresh_label(m: u32) -> String {
    match m {
        0 => "Only by hand".into(),
        m if m < 60 => format!("Every {m} minutes"),
        60 => "Every hour".into(),
        m => format!("Every {} hours", m / 60),
    }
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 90 => "just now".into(),
        s if s < 3600 => format!("{} minutes ago", s / 60),
        s if s < 86_400 => format!("{} hours ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

impl Shell {
    /// The whole section on the Calendar page.
    pub(crate) fn dav_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        // a row like the ones above it: name, the text a step in, the add button right
        let has_local = self.settings.dav.iter().any(|a| a.local);
        let add = h_flex().gap_2().when(self.dav.form.is_none(), |d| {
            // without a server: a calendar and address book that only live here
            d.when(!has_local, |d| {
                d.child(
                    Button::new("dav-add-local")
                        .icon(IconName::HardDrive)
                        .label("On this computer")
                        .small()
                        .outline()
                        .tooltip("A calendar and an address book without a server, kept encrypted on this computer")
                        .on_click(cx.listener(|this, _, _, cx| this.dav_add_local(cx))),
                )
            })
            .child(
                Button::new("dav-add")
                    .icon(IconName::CalendarPlus)
                    .label("Add calendar & contacts")
                    .small()
                    .outline()
                    .tooltip("Add a CalDAV / CardDAV account")
                    .on_click(cx.listener(|this, _, window, cx| this.open_dav_form(None, window, cx))),
            )
        });
        let mut col = v_flex().gap_2().child(ui::row(
            "Accounts (CalDAV / CardDAV)",
            Some(
                "Calendars and address books of Nextcloud, Radicale, Baikal, SOGo, iCloud, Fastmail and other \
                 servers. They show next to the Outlook ones in Calendar and People.",
            ),
            add,
            p,
        ));
        let now = super::now();
        for (i, a) in self.settings.dav.iter().enumerate() {
            let on = a.collections.iter().filter(|c| c.enabled).count();
            let state = if a.local {
                "Only on this computer, no server".to_owned()
            } else if self.dav.busy.contains(&a.id) {
                "Syncing...".to_owned()
            } else if let Some(e) = self.dav.errors.get(&a.id) {
                e.chars().take(200).collect()
            } else if let Some(t) = self.dav.last.get(&a.id) {
                format!("Synced {}", ago(now - t))
            } else {
                "Not synced yet".into()
            };
            let failed = self.dav.errors.contains_key(&a.id);
            let (sid, eid, rid) = (a.id.clone(), a.id.clone(), a.id.clone());
            col = col.child(
                h_flex()
                    .id(("dav-acct", i))
                    .gap_3()
                    .items_center()
                    .p_2()
                    .border_1()
                    .border_color(p.border)
                    .rounded_md()
                    .child(div().text_color(p.muted).child(IconName::CalendarSync))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(a.name.clone()))
                            .child(div().text_xs().text_color(p.muted).truncate().child(if a.local {
                                "Calendar and contacts, kept encrypted".to_owned()
                            } else {
                                format!(
                                    "{on} of {} shown · {}{}",
                                    a.collections.len(),
                                    refresh_label(a.refresh_mins).to_lowercase(),
                                    if a.same_login { " · login of the mail account" } else { "" }
                                )
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if failed { p.danger } else { p.muted })
                                    .truncate()
                                    .child(state),
                            ),
                    )
                    // nothing to sync or to set for a local one, only remove
                    .when(!a.local, |row| row.child(
                        Button::new(("dav-sync", i))
                            .icon(IconName::RefreshCw)
                            .xsmall()
                            .ghost()
                            .tooltip("Sync now")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dav_sync(&sid, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("dav-edit", i))
                            .label("Edit")
                            .xsmall()
                            .outline()
                            .on_click(cx.listener(move |this, _, window, cx| this.open_dav_form(Some(eid.clone()), window, cx))),
                    ))
                    .child(
                        Button::new(("dav-remove", i))
                            .icon(IconName::Trash)
                            .xsmall()
                            .ghost()
                            .tooltip("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| this.dav_ask_remove(rid.clone(), cx))),
                    ),
            );
        }
        col.children(self.dav_form_view(p, cx))
    }

    fn dav_form_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.dav.form.as_ref()?;
        let row = |label: &'static str, e: &Entity<InputState>, off: bool| {
            h_flex()
                .gap_3()
                .items_center()
                .child(div().w(crate::theme::spx(130.)).text_sm().text_color(p.muted).child(label))
                .child(div().flex_1().child(Input::new(e).small().disabled(off)))
        };
        let linked = f.linked.is_some();
        let mut col = v_flex()
            .gap_2()
            .p_4()
            .mt_2()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                if let Some(crate::modal::Answer::Cancel) = crate::modal::answer_for(&k.key, &k.modifiers, true) {
                    cx.stop_propagation();
                    this.dav.form = None;
                    cx.notify();
                }
            }))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(if f.editing.is_some() {
                "Calendars & contacts"
            } else {
                "Add calendar & contacts"
            }))
            .child(div().text_sm().text_color(p.muted).child(
                "Only https (http just for a server on this pc). iCloud, Fastmail and Yahoo need an app \
                 password. The password stays in the keyring.",
            ))
            .children(self.dav_link_pick(f, p, cx))
            .child(row("Server", &f.server, false))
            .child(row("Email address", &f.email, linked))
            .child(row("User name", &f.username, linked))
            .when(!linked, |d| d.child(row("Password", &f.password, false)))
            .child(self.dav_refresh_pick(f, p, cx))
            .child(
                h_flex().justify_end().child(
                    Button::new("dav-find")
                        .icon(IconName::Search)
                        .label(if f.busy { "Looking..." } else { "Find calendars and address books" })
                        .small()
                        .outline()
                        .loading(f.busy)
                        .disabled(f.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.dav_discover(cx))),
                ),
            )
            .children(self.dav_found_list(f, p, cx));
        if let Some(e) = &f.error {
            col = col.child(div().text_sm().text_color(p.danger).child(e.clone()));
        }
        Some(
            col.child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("dav-cancel").label("Cancel").small().outline().on_click(cx.listener(|this, _, _, cx| {
                        this.dav.form = None;
                        cx.notify();
                    })))
                    .child(
                        Button::new("dav-save")
                            .label("Save")
                            .small()
                            .primary()
                            .disabled(f.found.is_empty() || f.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.dav_form_save(cx))),
                    ),
            ),
        )
    }

    /// "Use the login of" one of the imap / pop accounts.
    fn dav_link_pick(&self, f: &DavForm, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let accounts = mail_accounts(&self.settings);
        if accounts.is_empty() {
            return None;
        }
        let label = f
            .linked
            .as_ref()
            .and_then(|l| accounts.iter().find(|a| &a.0 == l))
            .map_or_else(|| "Its own login".to_owned(), |a| a.1.clone());
        let this = cx.entity().downgrade();
        let current = f.linked.clone();
        Some(
            h_flex()
                .gap_3()
                .items_center()
                .child(div().w(crate::theme::spx(130.)).text_sm().text_color(p.muted).child("Login"))
                .child(
                    Button::new("dav-link")
                        .label(label)
                        .small()
                        .outline()
                        .dropdown_caret(true)
                        .dropdown_menu(move |mut menu, _, _| {
                            menu = menu.scrollable(true).max_h(px(320.));
                            let items = std::iter::once((None, "Its own login".to_owned()))
                                .chain(accounts.iter().map(|a| (Some(a.0.clone()), format!("Same as {}", a.1))));
                            for (id, name) in items {
                                let t = this.clone();
                                let on = id == current;
                                menu = menu.item(PopupMenuItem::new(name).checked(on).on_click(move |_, window, cx| {
                                    let id = id.clone();
                                    let _ = t.update(cx, |s, cx| s.dav_form_link(id, window, cx));
                                }));
                            }
                            menu
                        }),
                ),
        )
    }

    fn dav_refresh_pick(&self, f: &DavForm, p: &Palette, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        h_flex()
            .gap_3()
            .items_center()
            .child(div().w(crate::theme::spx(130.)).text_sm().text_color(p.muted).child("Sync"))
            .child(
                Button::new("dav-refresh-mins")
                    .label(refresh_label(f.refresh_mins))
                    .small()
                    .outline()
                    .dropdown_caret(true)
                    .dropdown_menu({
                        let current = f.refresh_mins;
                        move |mut menu, _, _| {
                            for m in REFRESH_CHOICES {
                                let t = this.clone();
                                menu = menu.item(PopupMenuItem::new(refresh_label(m)).checked(m == current).on_click(
                                    move |_, _, cx| {
                                        let _ = t.update(cx, |s, cx| s.dav_form_refresh(m, cx));
                                    },
                                ));
                            }
                            menu
                        }
                    }),
            )
    }

    /// The found calendars and address books, each with its box. Scrolls when long.
    fn dav_found_list(&self, f: &DavForm, p: &Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if f.found.is_empty() {
            return None;
        }
        let mut list = v_flex()
            .id("dav-found")
            .max_h(px(FOUND_MAX_H))
            .overflow_y_scroll()
            .border_1()
            .border_color(p.border)
            .rounded_md()
            .p_2()
            .gap_1();
        for (i, r) in f.found.iter().enumerate() {
            let cal = r.coll.kind == dav::Kind::Cal;
            let color = r
                .coll
                .color
                .as_deref()
                .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                .map_or(p.muted, |v| gpui::rgb(v).into());
            list = list.child(
                h_flex()
                    .id(("dav-found-row", i))
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.dav_form_toggle(i, cx)))
                    .child(crate::calendar::check_box(r.on, if cal { color } else { p.accent }))
                    .child(div().text_color(p.muted).child(if cal { IconName::Calendar } else { IconName::BookOpen }))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(r.coll.name.clone()))
                    .child(div().text_xs().text_color(p.muted).child(match (cal, r.coll.can_write) {
                        (true, true) => "Calendar",
                        (true, false) => "Calendar, read only",
                        (false, true) => "Address book",
                        (false, false) => "Address book, read only",
                    })),
            );
        }
        let n = f.found.iter().filter(|r| r.on).count();
        Some(
            v_flex()
                .gap_1()
                .child(div().text_sm().child(format!("Found {}, {n} switched on:", f.found.len())))
                .child(list)
                .into_any_element(),
        )
    }
}
