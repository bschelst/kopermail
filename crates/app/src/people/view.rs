// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The People page: ribbon, the table of contacts, the details or the form on the right.

use lang::tr;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;

impl Shell {
    pub fn people_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (shown, rows) = self.people_rows(cx);
        let title = match &self.people.filter {
            super::PeopleFilter::All => tr!(
                "Your contacts ({n})", n = self.people.list.len() + self.people.dav.len()),
            super::PeopleFilter::Favorites => tr!("Favorites ({n})", n = shown.len()),
            super::PeopleFilter::Category(c) => format!("{c} ({})", shown.len()),
            super::PeopleFilter::Folder(id) => {
                let name = self
                    .people
                    .folders
                    .iter()
                    .find(|f| &f.id == id)
                    .map(|f| f.name.clone())
                    .or_else(|| self.dav_book_name(id))
                    .unwrap_or_else(|| tr!("Folder").into());
                format!("{name} ({})", shown.len())
            }
        };
        let side = if self.people.form.is_some() {
            Some(self.contact_form(p, cx))
        } else {
            self.people
                .open
                .as_ref()
                .and_then(|id| {
                    self.people
                        .list
                        .iter()
                        .chain(self.people.dav.iter())
                        .find(|c| &c.id == id)
                })
                .map(|c| self.contact_card(c, p, cx))
        };
        let has_side = side.is_some();
        v_flex()
            .size_full()
            .min_h_0()
            .child(self.page_top(true, Self::people_home, Self::people_view, p, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    // the hamburger hides it, like the folders on the mail page
                    .when(self.people_nav_shown(), |d| {
                        d.child(self.people_nav(p, cx))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                h_flex()
                                    .px_5()
                                    .py_3()
                                    .gap_4()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(p.border)
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    )
                                    .child(div().flex_1())
                                    .child(self.people_sort_button(false, cx))
                                    .children(self.people.search.as_ref().map(|s| {
                                        div().flex_1().min_w(px(140.)).max_w(px(280.)).child(
                                            Input::new(s)
                                                .small()
                                                .prefix(IconName::Search)
                                                .cleanable(true),
                                        )
                                    })),
                            )
                            .child(self.people_table(shown, rows, has_side, p, cx)),
                    )
                    .children(side),
            )
    }

    /// Home of the people ribbon.
    fn people_home(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<crate::ribbon::PageGroup> {
        let open = self.people.open.clone();
        let has = open.is_some();
        let edit_id = open.clone();
        let del_id = open.clone();
        // the open one can be of a folder or a carddav book too, not only the main list
        let mail_to = open
            .as_ref()
            .and_then(|id| {
                self.people
                    .list
                    .iter()
                    .chain(self.people.dav.iter())
                    .chain(self.people.folder_list.iter())
                    .find(|c| &c.id == id)
            })
            .and_then(|c| c.emails.first().cloned());
        let meet_to = mail_to.clone();
        use gpui::IntoElement as _;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let fav_id = open.clone();
        let is_fav = open
            .as_ref()
            .is_some_and(|id| self.settings.general.people_favorites.contains(id));
        let big = |id: &'static str, icon: IconName, label: &'static str| {
            crate::ribbon::sized(id, icon, label, true)
        };
        let new = big("pp-new", IconName::UserPlus, tr!("New contact"))
            .on_click(cx.listener(|this, _, window, cx| this.edit_contact(None, window, cx)))
            .into_any_element();
        let edit = big("pp-edit", IconName::Pencil, tr!("Edit"))
            .disabled(!has)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit_contact(edit_id.clone(), window, cx)
            }))
            .into_any_element();
        let ticked = !self.people.checked.is_empty();
        let delete = big("pp-delete", IconName::Trash, tr!("Delete"))
            .disabled(!has && !ticked)
            .on_click(cx.listener(move |this, _, _, cx| {
                // the ticked ones first, else the open one
                if !this.people.checked.is_empty() {
                    this.delete_checked(cx);
                } else if let Some(id) = del_id.clone() {
                    this.delete_contact(id, cx)
                }
            }))
            .into_any_element();
        let email = big("pp-mail", IconName::Mail, tr!("Send mail"))
            .disabled(mail_to.is_none())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(addr) = mail_to.clone() {
                    this.compose_to(addr, cx)
                }
            }))
            .into_any_element();
        let meet = big("pp-meet", IconName::Calendar, tr!("New meeting"))
            .disabled(meet_to.is_none())
            .tooltip(tr!("A new meeting with this person invited"))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(addr) = meet_to.clone() {
                    this.new_meeting_with(addr, window, cx)
                }
            }))
            .into_any_element();
        let fav = big(
            "pp-fav",
            IconName::Star,
            if is_fav {
                tr!("Remove from Favorites")
            } else {
                tr!("Add to Favorites")
            },
        )
        .disabled(!has)
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(id) = fav_id.clone() {
                this.toggle_people_favorite(id, cx)
            }
        }))
        .into_any_element();
        let import = big("pp-import", IconName::Download, tr!("Import contacts"))
            .tooltip(tr!("Add contacts from a vCard (.vcf) file"))
            .on_click(cx.listener(|this, _, _, cx| this.import_contacts(cx)))
            .into_any_element();
        let this = cx.entity().downgrade();
        let export = big("pp-export", IconName::Upload, tr!("Export contacts"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let (a, b) = (this.clone(), this.clone());
                menu.item(
                    PopupMenuItem::new(tr!("As vCard (.vcf)")).icon(IconName::Contact).on_click(move |_, _, cx| {
                        let _ = a.update(cx, |s, cx| s.export_contacts(false, cx));
                    }),
                )
                .item(
                    PopupMenuItem::new(tr!("As CSV (spreadsheet)")).icon(IconName::FileSpreadsheet).on_click(move |_, _, cx| {
                        let _ = b.update(cx, |s, cx| s.export_contacts(true, cx));
                    }),
                )
            })
            .into_any_element();
        let refresh = big("pp-refresh", IconName::RefreshCw, tr!("Refresh"))
            .tooltip(tr!("Load the contacts from the server again"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.load_people(cx);
                this.dav_sync_all(cx);
            }))
            .into_any_element();
        vec![
            (tr!("New"), vec![new], vec![]),
            (tr!("Edit"), vec![edit, delete], vec![]),
            (tr!("Communicate"), vec![email, meet], vec![]),
            (tr!("Categorize"), vec![fav], vec![]),
            (tr!("Import and export"), vec![import, export], vec![]),
            (tr!("Refresh"), vec![refresh], vec![]),
        ]
    }

    /// View of the people ribbon: the sort, the rest is the same on every page.
    fn people_view(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<crate::ribbon::PageGroup> {
        vec![(tr!("Sort"), vec![self.people_sort_button(true, cx)], vec![])]
    }

    /// The left column: all contacts, favorites, the categories and the folders.
    fn people_nav(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        use super::PeopleFilter as F;
        let favs = self.settings.general.people_favorites.len();
        let item = |id: gpui::SharedString,
                    icon: IconName,
                    label: String,
                    f: F,
                    cx: &mut Context<Self>| {
            let on = self.people.filter == f;
            let hover = p.raised;
            h_flex()
                .id(id)
                .gap_2()
                .pl(px(10.))
                .pr_3()
                .py_1()
                .cursor_pointer()
                // the same bar and fill as a picked folder in the mail folder pane
                .map(|d| crate::views::folder_pick::row_look(d, on, p))
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.people_pick(f.clone(), cx)))
                .child(div().text_color(p.muted).child(icon))
                .child(div().truncate().child(label))
        };
        // like the section titles of the mail folder pane: normal case, semibold
        let caption = |t: &'static str| {
            div()
                .px_3()
                .pt_4()
                .pb_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(t)
        };
        let accent = p.accent;
        let mut col = v_flex()
            .w(crate::theme::spx(super::table::NAV_W))
            .flex_none()
            .h_full()
            .py_3()
            .px_2()
            .border_r_1()
            .border_color(p.border)
            // the mailbox these contacts are of, like outlook
            .child(
                div()
                    .px_3()
                    .pb_2()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.mailbox_title()),
            )
            .child(
                div()
                    .id("pn-all-drop")
                    .rounded_sm()
                    .drag_over::<super::DraggedContacts>(move |s, _, _, _| s.bg(accent.opacity(0.25)))
                    .on_drop(cx.listener(|this, d: &super::DraggedContacts, _, cx| {
                        this.move_contacts(d.ids.clone(), None, cx)
                    }))
                    .child(item(
                        "pn-all".into(),
                        IconName::Users,
                        tr!("Your contacts ({n})", n = self.people.list.len() + self.people.dav.len()),
                        F::All,
                        cx,
                    )),
            )
            .child(item(
                "pn-fav".into(),
                IconName::Star,
                tr!("Favorites ({favs})", favs = favs),
                F::Favorites,
                cx,
            ));
        let cats = super::categories_of(&self.people.list);
        if !cats.is_empty() {
            col = col.child(caption(tr!("Categories")));
            for (i, c) in cats.into_iter().enumerate() {
                col = col.child(item(
                    gpui::SharedString::from(format!("pn-cat-{i}")),
                    IconName::Tag,
                    c.clone(),
                    F::Category(c),
                    cx,
                ));
            }
        }
        // always there, with a + to make the first one and a soft hint while empty
        let no_folders = self.people.folders.is_empty();
        col = col.child(
            h_flex()
                .items_center()
                .child(div().flex_1().child(caption(tr!("Contact folders"))))
                .child(
                    div().pt_3().child(
                        Button::new("pn-folder-new")
                            .icon(IconName::Plus)
                            .xsmall()
                            .ghost()
                            .tooltip(tr!("New contact folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_contact_folder(window, cx)
                            })),
                    ),
                ),
        );
        if no_folders {
            col = col.child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(p.muted)
                    .child(tr!("No folders yet. Use + to add one")),
            );
        }
        for (i, f) in self.people.folders.iter().enumerate().take(50) {
            let group = gpui::SharedString::from(format!("pn-folder-row-{i}"));
            let (rid, rname) = (f.id.clone(), f.name.clone());
            let (did, dname) = (f.id.clone(), f.name.clone());
            let drop_id = f.id.clone();
            col = col.child(
                h_flex()
                    .id(gpui::SharedString::from(format!("pn-folder-drop-{i}")))
                    .group(group.clone())
                    .items_center()
                    .rounded_sm()
                    .drag_over::<super::DraggedContacts>(move |s, _, _, _| s.bg(accent.opacity(0.25)))
                    .on_drop(cx.listener(move |this, d: &super::DraggedContacts, _, cx| {
                        this.move_contacts(d.ids.clone(), Some(drop_id.clone()), cx)
                    }))
                    .child(
                        div().flex_1().min_w_0().child(item(
                            gpui::SharedString::from(format!("pn-folder-{i}")),
                            IconName::Folder,
                            f.name.clone(),
                            F::Folder(f.id.clone()),
                            cx,
                        )),
                    )
                    // rename and delete show when the mouse is on the row
                    .child(
                        h_flex()
                            .opacity(0.)
                            .group_hover(group, |s| s.opacity(1.))
                            .child(
                                Button::new(("pn-folder-rename", i))
                                    .icon(IconName::Pencil)
                                    .xsmall()
                                    .ghost()
                                    .tooltip(tr!("Rename"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.rename_contact_folder(
                                            rid.clone(),
                                            rname.clone(),
                                            window,
                                            cx,
                                        )
                                    })),
                            )
                            .child(
                                Button::new(("pn-folder-delete", i))
                                    .icon(IconName::Trash)
                                    .xsmall()
                                    .ghost()
                                    .tooltip(tr!("Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ask_delete_contact_folder(
                                            did.clone(),
                                            dname.clone(),
                                            cx,
                                        )
                                    })),
                            ),
                    ),
            );
        }
        col.children(self.dav_people_nav(p, cx))
    }

    /// The tick box of a row: several contacts at once for Delete.
    pub(super) fn people_check(
        &self,
        i: usize,
        id: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = self.people.checked.contains(id);
        let id = id.to_owned();
        div()
            .id(("pcheck", i))
            .size(px(18.))
            .flex_none()
            .border_1()
            .rounded_sm()
            .border_color(if on { p.accent } else { p.muted })
            .when(on, |d| d.bg(p.accent).text_color(p.on_accent))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.people.checked.remove(&id) {
                    this.people.checked.insert(id.clone());
                }
                cx.notify();
            }))
            .when(on, |d| d.child(IconName::Check))
    }

    /// Sort on first or last name, like the "Voornaam" button of outlook.
    /// `in_ribbon`: the big one for View.
    fn people_sort_button(&self, in_ribbon: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let by_last = self.people.by_last;
        let this = cx.entity().downgrade();
        let label = if by_last { tr!("Last name") } else { tr!("First name") };
        let b = if in_ribbon {
            crate::ribbon::sized("pp-sort-ribbon", IconName::ArrowUpDown, tr!("Sort"), true)
                .dropdown_caret(true)
        } else {
            Button::new("pp-sort")
                .icon(IconName::ArrowUpDown)
                .label(label)
                .small()
                .ghost()
        };
        b.dropdown_menu(move |menu, _, _| {
            let (a, b) = (this.clone(), this.clone());
            menu.item(PopupMenuItem::new(tr!("First name")).checked(!by_last).on_click(
                move |_, _, cx| {
                    let _ = a.update(cx, |s, cx| {
                        s.people.by_last = false;
                        cx.notify();
                    });
                },
            ))
            .item(
                PopupMenuItem::new(tr!("Last name"))
                    .checked(by_last)
                    .on_click(move |_, _, cx| {
                        let _ = b.update(cx, |s, cx| {
                            s.people.by_last = true;
                            cx.notify();
                        });
                    }),
            )
        })
        .into_any_element()
    }

    /// The star of a row: a click puts the contact in Favorites or takes it out.
    pub(super) fn people_star(
        &self,
        i: usize,
        id: &str,
        row: gpui::SharedString,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = self
            .settings
            .general
            .people_favorites
            .iter()
            .any(|f| f == id);
        let id = id.to_owned();
        div()
            .id(("star", i))
            .w(px(18.))
            .flex_none()
            .cursor_pointer()
            .text_color(if on { p.flag } else { p.muted })
            // not a favorite: only there when the mouse is on the row
            .when(!on, |d| d.opacity(0.).group_hover(row, |s| s.opacity(0.8)))
            .when(on, |d| d.hover(|s| s.opacity(0.8)))
            .on_click(cx.listener(move |this, _, _, cx| {
                // the star only, the row does not open
                cx.stop_propagation();
                this.toggle_people_favorite(id.clone(), cx);
            }))
            .child(IconName::Star)
    }

    fn contact_form(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(f) = self.people.form.as_ref() else {
            return div();
        };
        let label = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        v_flex()
            .w(px(340.))
            .flex_none()
            .h_full()
            .p_5()
            .gap_2()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.border)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if f.id.is_some() {
                        tr!("Edit contact")
                    } else {
                        tr!("New contact")
                    }),
            )
            .child(label(tr!("Name")))
            .child(Input::new(&f.name).small())
            .child(label(tr!("Email address")))
            .child(Input::new(&f.email).small())
            .child(label(tr!("Work phone")))
            .child(Input::new(&f.phone).small())
            .child(label(tr!("Mobile")))
            .child(Input::new(&f.mobile).small())
            .child(label(tr!("Company")))
            .child(Input::new(&f.company).small())
            .child(label(tr!("Job title")))
            .child(Input::new(&f.title).small())
            .children(
                f.error
                    .clone()
                    .map(|e| div().text_sm().text_color(p.danger).child(e)),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("contact-cancel")
                            .label(tr!("Cancel"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.people.form = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("contact-save")
                            .icon(IconName::Save)
                            .label(tr!("Save"))
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_contact(cx))),
                    ),
            )
    }
}

/// A value as plain text in markdown: signs that would format something are escaped.
pub(crate) fn md_escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for ch in v.chars().filter(|c| !c.is_control()) {
        if "\\`*_{}[]()#+-.!<>|~".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
