// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contact card of a token (double click, or "Open contact card"), like outlook:
//! a big avatar, the name, Send email and Copy address, then Overview and Contact
//! with what the contacts and the directory know. X or Esc closes it.

use lang::{tr, trc};
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::recips::{address_of, shown_name};
use super::{AddressField, ComposeView};
use crate::theme::Palette;

const CARD_W: f32 = 640.;
const CARD_MIN_H: f32 = 440.;
const BIG_AVATAR: f32 = 72.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardTab {
    Overview,
    Contact,
}

/// What we know of the person, empty what is not known.
#[derive(Debug, Clone, Default)]
pub(crate) struct CardInfo {
    pub title: String,
    pub department: String,
    pub company: String,
    pub office: String,
    pub location: String,
    pub phones: Vec<String>,
    /// name and address of the manager
    pub manager: Option<(String, String)>,
}

pub(crate) struct Card {
    pub name: String,
    pub addr: String,
    pub tab: CardTab,
    pub info: CardInfo,
    /// the directory is asked right now
    pub loading: bool,
    _lookup: Option<gpui::Task<()>>,
}

/// The fields of a contact, the directory adds to it later.
pub(crate) fn info_from_contact(c: &mail::contacts::Contact) -> CardInfo {
    CardInfo {
        title: c.job_title.clone(),
        department: c.department.clone(),
        company: c.company.clone(),
        phones: c.phones.iter().map(|p| p.number.clone()).collect(),
        ..Default::default()
    }
}

/// The directory over what the contact had: a field it has wins.
pub(crate) fn merge_org(mut info: CardInfo, v: &mail::org::OrgView) -> CardInfo {
    let p = &v.person;
    let take = |mine: &mut String, theirs: &str| {
        if !theirs.trim().is_empty() {
            *mine = theirs.trim().to_owned();
        }
    };
    take(&mut info.title, &p.title);
    take(&mut info.department, &p.department);
    take(&mut info.company, &p.company);
    take(&mut info.office, &p.office);
    take(&mut info.location, &p.location);
    for ph in &p.phones {
        if !info.phones.contains(ph) {
            info.phones.push(ph.clone());
        }
    }
    if let Some(m) = v.managers.first() {
        info.manager = Some((m.name.clone(), m.address.clone()));
    }
    info
}

/// Made up for the demo screenshots, only in --demo.
pub(crate) fn demo_info() -> CardInfo {
    CardInfo {
        title: "Project lead".into(),
        department: "Logistics".into(),
        company: "Example Freight".into(),
        office: "Building 2".into(),
        location: "Ghent, Belgium".into(),
        phones: vec!["+32 9 000 00 00".into()],
        manager: Some(("Morgan Example".into(), "morgan@example.com".into())),
    }
}

impl ComposeView {
    pub(super) fn open_card(&mut self, f: AddressField, i: usize, cx: &mut gpui::Context<Self>) {
        let Some(entry) = self.recips.list(f).get(i).cloned() else {
            return;
        };
        self.open_card_for(&entry, cx);
    }

    pub(super) fn open_card_for(&mut self, entry: &str, cx: &mut gpui::Context<Self>) {
        // never both cards at once, the double click came after the hover one opend
        crate::hover_card::close(&self.hover_place(cx));
        let addr = address_of(entry);
        let name = shown_name(entry);
        let key = addr.to_ascii_lowercase();
        let shell = self.shell.upgrade();
        let contact = shell.as_ref().and_then(|s| {
            s.read(cx)
                .people
                .list
                .iter()
                .find(|c| c.emails.iter().any(|e| e.to_ascii_lowercase() == key))
                .cloned()
        });
        let mut info = contact.as_ref().map(info_from_contact).unwrap_or_default();
        if self.demo && contact.is_none() {
            info = demo_info();
        }
        // the photo, when the main window has not asked it yet
        if let Some(s) = shell.clone() {
            let a = addr.clone();
            cx.defer(move |cx| s.update(cx, |s, cx| s.want_photos([a.as_str()], cx)));
        }
        let work = shell.as_ref().is_some_and(|s| {
            matches!(
                s.read(cx).kind_of(&self.account),
                settings::AccountKind::Microsoft
            )
        });
        let lookup = match (self.handle.clone(), self.demo, work) {
            (Some(h), false, true) if mail::bare_address(&addr).is_some() => {
                let who = addr.clone();
                let task = self
                    .rt
                    .spawn(async move { mail::org::card(&h, &who).await });
                Some(cx.spawn(async move |this, cx| {
                    let found = match task.await {
                        Ok(Ok(v)) => Some(v),
                        Ok(Err(e)) => {
                            tracing::debug!("contact card directory: {e:#}");
                            None
                        }
                        Err(_) => None,
                    };
                    let _ = this.update(cx, |v, cx| {
                        if let Some(card) = v.card.as_mut() {
                            card.loading = false;
                            if let Some(o) = found
                                && o.person.address.eq_ignore_ascii_case(&card.addr)
                            {
                                card.info = merge_org(std::mem::take(&mut card.info), &o);
                            }
                        }
                        cx.notify();
                    });
                }))
            }
            _ => None,
        };
        self.card = Some(Card {
            name,
            addr,
            tab: CardTab::Overview,
            info,
            loading: lookup.is_some(),
            _lookup: lookup,
        });
        cx.notify();
    }

    pub(super) fn close_card(&mut self, cx: &mut gpui::Context<Self>) {
        if self.card.take().is_some() {
            cx.notify();
        }
    }

    /// The card over the compose window, None when it is closed.
    pub(super) fn card_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.card.as_ref()?;
        let photo = self.photo_of(&card.addr, cx);
        let mut bg = p.bg;
        bg.a = 1.;
        let body = match card.tab {
            CardTab::Overview => self.card_overview(card, p),
            CardTab::Contact => self.card_contact(card, p),
        };
        let panel = v_flex()
            .id("contact-card")
            .occlude()
            .w(crate::theme::spx(CARD_W))
            .min_h(px(CARD_MIN_H))
            .max_h(px(620.))
            .overflow_y_scroll()
            .bg(bg)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .child(self.card_head(card, photo, cx))
            .child(self.card_tabs(card.tab, p, cx))
            .child(body);
        Some(
            gpui::deferred(div().absolute().top(px(40.)).left(px(48.)).child(panel))
                .with_priority(2)
                .into_any_element(),
        )
    }

    fn card_head(
        &self,
        card: &Card,
        photo: Option<std::sync::Arc<crate::views::avatar::Pic>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let face = div()
            .relative()
            .flex_none()
            .size(px(BIG_AVATAR))
            .child(crate::views::avatar::avatar(
                &card.name, photo, BIG_AVATAR, self.scale,
            ));
        let mail_to = card.addr.clone();
        let copy = card.addr.clone();
        let shell = self.shell.clone();
        h_flex()
            .relative()
            .items_start()
            .gap_5()
            .px_5()
            .pt_6()
            .pb_3()
            .child(face)
            .child(
                v_flex()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(22.))
                            .truncate()
                            .child(SharedString::from(card.name.clone())),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("card-mail")
                                    .icon(IconName::Mail)
                                    .label(tr!("Send email"))
                                    .small()
                                    .ghost()
                                    .on_click(move |_, _, cx| {
                                        let a = mail_to.clone();
                                        if let Some(s) = shell.upgrade() {
                                            cx.defer(move |cx| {
                                                s.update(cx, |s, cx| s.compose_to(a, cx))
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("card-copy")
                                    .icon(IconName::Copy)
                                    .label(tr!("Copy address"))
                                    .small()
                                    .ghost()
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy.clone(),
                                        ));
                                    }),
                            ),
                    ),
            )
            .child(
                div().absolute().top(px(8.)).right(px(8.)).child(
                    Button::new("card-close")
                        .icon(IconName::X)
                        .small()
                        .outline()
                        .tooltip(tr!("Close (Esc)"))
                        .on_click(cx.listener(|v, _, _, cx| v.close_card(cx))),
                ),
            )
    }

    fn card_tabs(&self, tab: CardTab, p: &Palette, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, label: &'static str, t: CardTab, cx: &mut Context<Self>| {
            let on = tab == t;
            v_flex()
                .id(id)
                .cursor_pointer()
                .pt_1()
                .text_sm()
                .child(div().px_1().child(label))
                .child(
                    div()
                        .mt_1()
                        .h(px(2.))
                        .w_full()
                        .when(on, |d| d.bg(p.accent)),
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(c) = v.card.as_mut() {
                        c.tab = t;
                    }
                    cx.notify();
                }))
        };
        h_flex()
            .gap_5()
            .px_5()
            .border_b_1()
            .border_color(p.border)
            .child(item("card-tab-overview", tr!("Overview"), CardTab::Overview, cx))
            .child(item("card-tab-contact", tr!("Contact"), CardTab::Contact, cx))
    }

    fn card_overview(&self, card: &Card, p: &Palette) -> Div {
        let i = &card.info;
        let mut work = Vec::new();
        if !i.title.is_empty() {
            work.push(field(IconName::Briefcase, tr!("Job title"), &i.title, false, p));
        }
        if !i.department.is_empty() {
            work.push(field(IconName::Building2, tr!("Department"), &i.department, false, p));
        }
        if let Some(ph) = i.phones.first() {
            work.push(field(IconName::Phone, tr!("Phone"), ph, true, p));
        }
        if let Some((n, _)) = &i.manager {
            work.push(field(IconName::User, tr!("Manager"), n, false, p));
        }
        v_flex()
            .px_6()
            .py_4()
            .gap_3()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Contact information")),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_8()
                    .gap_y_3()
                    .child(field(IconName::Mail, tr!("Email"), &card.addr, true, p))
                    .children(work),
            )
            .child(rule(p))
            .when(card.loading, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(tr!("Looking up the directory...")),
                )
            })
    }

    fn card_contact(&self, card: &Card, p: &Palette) -> Div {
        let i = &card.info;
        let mut col = v_flex()
            .px_6()
            .py_4()
            .gap_3()
            .child(field(IconName::Mail, tr!("Email"), &card.addr, true, p));
        for ph in &i.phones {
            col = col.child(field(IconName::Phone, tr!("Phone"), ph, true, p));
        }
        let rows = [
            (IconName::Briefcase, tr!("Job title"), &i.title),
            (IconName::Building2, tr!("Department"), &i.department),
            (IconName::Building2, tr!("Company"), &i.company),
            (IconName::Building2, tr!("Office"), &i.office),
            (IconName::MapPin, trc!("place|Location"), &i.location),
        ];
        for (icon, label, v) in rows {
            if !v.is_empty() {
                col = col.child(field(icon, label, v, false, p));
            }
        }
        if let Some((n, a)) = &i.manager {
            let shown = if a.is_empty() {
                n.clone()
            } else {
                format!("{n} ({a})")
            };
            col = col.child(field(IconName::User, tr!("Manager"), &shown, false, p));
        }
        if i.phones.is_empty() && i.title.is_empty() && i.manager.is_none() && !card.loading {
            col = col.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Nothing more is known about this person.")),
            );
        }
        col
    }
}

fn rule(p: &Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.border)
}

/// An icon, a small label and the value under it, a link colour for mail and phone.
pub(crate) fn field(icon: IconName, label: &str, value: &str, link: bool, p: &Palette) -> Div {
    h_flex()
        .items_start()
        .gap_2()
        .child(div().mt_1().text_color(p.muted).child(icon))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(SharedString::from(label.to_owned())),
                )
                .child(
                    div()
                        .text_sm()
                        // a address broke in the middle of a word, cut it off at the end
                        .when(link, |d| d.text_color(p.accent).truncate())
                        .child(SharedString::from(value.to_owned())),
                ),
        )
}
