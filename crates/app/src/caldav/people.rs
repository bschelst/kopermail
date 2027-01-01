// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The dav address books in People: their contacts next to the ones of the account,
//! each book as a folder in the left column, and save / delete of a contact in it.

use lang::tr;
use dav::client::Cond;
use dav::vcard::{Card, Phone as VPhone};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use mail::contacts::{Contact, NewContact, Phone, PhoneKind};

use super::cal::item_key;
use super::cal_write::Write;
use super::{ItemRef, coll_id};
use crate::people::PeopleFilter;
use crate::state::Shell;
use crate::theme::Palette;

/// the books part of the left column grows to this, then scrolls
const BOOKS_MAX_H: f32 = 220.;
const MAX_CONTACTS: usize = 20_000;

fn kind_of(t: &str) -> PhoneKind {
    if t.contains("cell") || t.contains("mobile") {
        PhoneKind::Mobile
    } else if t.contains("home") {
        PhoneKind::Home
    } else {
        PhoneKind::Business
    }
}

fn type_of(k: PhoneKind) -> &'static str {
    match k {
        PhoneKind::Mobile => "cell",
        PhoneKind::Home => "home",
        PhoneKind::Business => "work",
    }
}

/// the form has a work and a mobile number, fax and home stay as they are
fn shown_in_form(t: &str) -> bool {
    !t.contains("fax") && !t.contains("pager") && matches!(kind_of(t), PhoneKind::Business | PhoneKind::Mobile)
}

/// A card as a contact of the app; its id is "dav:<key>", its folder the book.
pub(crate) fn contact_of(c: &Card, key: &str, book: &str) -> Contact {
    Contact {
        id: format!("{}{key}", super::PREFIX),
        display_name: c.full_name.clone(),
        given_name: c.given.clone(),
        surname: c.family.clone(),
        emails: c.emails.clone(),
        phones: c.phones.iter().map(|p| Phone { kind: kind_of(&p.kind), number: p.number.clone() }).collect(),
        company: c.org.clone(),
        job_title: c.title.clone(),
        department: String::new(),
        categories: c.categories.clone(),
        folder_id: book.to_owned(),
    }
}

/// The form fields over a card: the first address and the phone of each kind are
/// replaced, the other ones stay.
pub(crate) fn card_from(old: &Card, n: &NewContact) -> Card {
    let mut emails = n.emails.clone();
    emails.extend(old.emails.iter().skip(1).filter(|e| !n.emails.contains(e)).cloned());
    let mut phones: Vec<VPhone> = n.phones.iter().map(|p| VPhone { kind: type_of(p.kind).into(), number: p.number.clone() }).collect();
    phones.extend(old.phones.iter().filter(|p| !shown_in_form(&p.kind)).cloned());
    let name_changed = n.display_name != old.full_name;
    let (given, family) = if name_changed { dav::vcard::split_name(&n.display_name) } else { (old.given.clone(), old.family.clone()) };
    Card {
        full_name: n.display_name.clone(),
        given,
        family,
        emails,
        phones,
        org: n.company.clone(),
        title: n.job_title.clone(),
        ..old.clone()
    }
}

impl Shell {
    /// The contacts of the switched on books into People.
    pub(crate) fn dav_fill_people(&mut self) {
        self.dav_load();
        let mut list = Vec::new();
        let mut refs = Vec::new();
        for a in &self.settings.dav {
            for b in a.collections.iter().filter(|c| c.enabled && !c.is_calendar()) {
                let Some(st) = self.dav.colls.get(&b.url) else { continue };
                let book = coll_id(&b.url);
                for (href, item) in &st.items {
                    let Some(card) = dav::vcard::parse(&item.data) else { continue };
                    let key = item_key(&b.url, href);
                    list.push(contact_of(&card, &key, &book));
                    refs.push((key, ItemRef { acct: a.id.clone(), coll: b.url.clone(), href: href.clone() }));
                    if list.len() >= MAX_CONTACTS {
                        break;
                    }
                }
            }
        }
        self.dav.index.retain(|_, r| !self.settings.dav.iter().any(|a| a.collections.iter().any(|c| c.url == r.coll && !c.is_calendar())));
        self.dav.index.extend(refs);
        self.people.dav = crate::people::sorted(list);
    }

    /// The name of a dav book, for the title of the list.
    pub(crate) fn dav_book_name(&self, id: &str) -> Option<String> {
        self.dav_coll(id).map(|(_, c)| c.name.clone())
    }

    /// The book a new contact goes in: the picked one, else (an account without contacts
    /// of its own) the first one we may write in.
    pub(crate) fn dav_new_contact_book(&self) -> Option<String> {
        if let PeopleFilter::Folder(id) = &self.people.filter
            && super::is_dav(id)
        {
            return Some(id.clone());
        }
        if !self.kind_of(&self.active_id).is_mail_server() {
            return None;
        }
        self.settings
            .dav
            .iter()
            .flat_map(|a| a.collections.iter())
            .find(|c| c.enabled && !c.is_calendar() && c.can_write)
            .map(|c| coll_id(&c.url))
    }

    /// Save the form of People into a dav book (`id` set: a change).
    pub(crate) fn dav_save_contact(&mut self, id: Option<String>, new: NewContact, book: Option<String>, cx: &mut Context<Self>) {
        let made = (|| match id {
            Some(id) => {
                let key = id.strip_prefix(super::PREFIX).ok_or("not a dav contact")?;
                let r = self.dav.index.get(key).cloned().ok_or(tr!("That contact is not here any more"))?;
                let item = self.dav.colls.get(&r.coll).and_then(|s| s.items.get(&r.href)).cloned().ok_or(tr!("That contact is not here any more"))?;
                self.dav_book_writable(&r.coll)?;
                let old = dav::vcard::parse(&item.data).ok_or(tr!("The contact on the server can not be read"))?;
                let body = dav::vcard::update_card(&item.data, &card_from(&old, &new)).ok_or(tr!("The contact on the server can not be read"))?;
                let cond = if item.etag.is_empty() { Cond::Match("*".into()) } else { Cond::Match(item.etag) };
                Ok::<_, String>((r, Write::Put { body, cond }))
            }
            None => {
                let book = book.ok_or(tr!("No address book to save in"))?;
                let (a, b) = self.dav_coll(&book).ok_or(tr!("That address book is gone"))?;
                self.dav_book_writable(&b.url)?;
                let uid = uuid::Uuid::new_v4().to_string();
                let card = Card { uid: uid.clone(), ..card_from(&Card::default(), &new) };
                let r = ItemRef { acct: a.id.clone(), coll: b.url.clone(), href: format!("{}{uid}.vcf", b.url) };
                Ok((r, Write::Put { body: dav::vcard::new_card(&card), cond: Cond::New }))
            }
        })();
        match made {
            Ok((r, w)) => self.dav_write(r, w, tr!("Contact saved"), cx),
            Err(e) => {
                if let Some(f) = self.people.form.as_mut() {
                    f.error = Some(e.clone());
                }
                self.notice = Some(e);
            }
        }
        cx.notify();
    }

    fn dav_book_writable(&self, url: &str) -> Result<(), String> {
        let ok = self.settings.dav.iter().flat_map(|a| a.collections.iter()).any(|c| c.url == url && c.can_write);
        if ok { Ok(()) } else { Err(tr!("That address book is read only").into()) }
    }

    /// Delete dav contacts (with If-Match each).
    pub(crate) fn dav_delete_contacts(&mut self, ids: &[String], cx: &mut Context<Self>) {
        for id in ids {
            let Some(key) = id.strip_prefix(super::PREFIX) else { continue };
            let Some(r) = self.dav.index.get(key).cloned() else { continue };
            if self.dav_book_writable(&r.coll).is_err() {
                self.notice = Some(tr!("That address book is read only").into());
                continue;
            }
            let etag = self.dav.colls.get(&r.coll).and_then(|s| s.items.get(&r.href)).map(|i| i.etag.clone()).filter(|e| !e.is_empty());
            self.dav_write(r, Write::Delete { etag }, tr!("Contact deleted"), cx);
        }
    }

    /// The books in the left column of People, under the folders. Scrolls when long.
    pub(crate) fn dav_people_nav(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let books: Vec<(String, String, usize)> = self
            .settings
            .dav
            .iter()
            .flat_map(|a| a.collections.iter().filter(|c| c.enabled && !c.is_calendar()).map(move |c| (a, c)))
            .map(|(a, c)| {
                let id = coll_id(&c.url);
                let n = self.people.dav.iter().filter(|x| x.folder_id == id).count();
                (id, super::shown_coll(a, c), n)
            })
            .collect();
        if books.is_empty() {
            return None;
        }
        let mut rows = v_flex().id("pn-dav-books").max_h(px(BOOKS_MAX_H)).overflow_y_scroll();
        for (i, (id, name, n)) in books.into_iter().enumerate() {
            let on = self.people.filter == PeopleFilter::Folder(id.clone());
            let hover = p.raised;
            rows = rows.child(
                h_flex()
                    .id(("pn-dav", i))
                    .gap_2()
                    .pl(px(10.))
                    .pr_3()
                    .py_1()
                    .cursor_pointer()
                    .map(|d| crate::views::folder_pick::row_look(d, on, p))
                    .when(on, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!on, |d| d.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.people_pick(PeopleFilter::Folder(id.clone()), cx)))
                    .child(div().text_color(p.muted).child(IconName::BookOpen))
                    .child(div().truncate().child(format!("{name} ({n})"))),
            );
        }
        Some(
            v_flex()
                .child(div().px_3().pt_4().pb_1().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Address books")))
                .child(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_keeps_what_it_does_not_show() {
        let old = Card {
            uid: "u".into(),
            full_name: "Jan de Vries".into(),
            given: "Jan".into(),
            family: "de Vries".into(),
            emails: vec!["a@x.org".into(), "b@x.org".into()],
            phones: vec![
                VPhone { kind: "cell".into(), number: "1".into() },
                VPhone { kind: "fax".into(), number: "2".into() },
            ],
            note: "keep".into(),
            ..Card::default()
        };
        let c = contact_of(&old, "k", "dav:b");
        assert_eq!(c.id, "dav:k");
        assert_eq!(c.phones[0].kind, PhoneKind::Mobile);
        let mut n = NewContact::from(&c);
        n.emails = vec!["new@x.org".into()];
        n.phones = vec![Phone { kind: PhoneKind::Mobile, number: "9".into() }];
        let back = card_from(&old, &n);
        assert_eq!(back.emails, vec!["new@x.org", "b@x.org"]);
        assert_eq!(back.phones.len(), 2);
        assert!(back.phones.iter().any(|p| p.kind == "fax"));
        assert_eq!(back.note, "keep");
        assert_eq!((back.given.as_str(), back.family.as_str()), ("Jan", "de Vries"));
    }
}
