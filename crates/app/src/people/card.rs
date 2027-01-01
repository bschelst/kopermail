// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The details card at the right of the People page, like the contact card of
//! outlook: big picture, name, title, the actions, then Contact, Organization and the
//! last mails of this person.

use lang::tr;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use mail::contacts::{Contact, PhoneKind};

use super::view::md_escape;
use crate::state::Shell;
use crate::theme::Palette;

/// how many recent mails the card lists
const RECENT: usize = 5;

/// "Job title · Company" under the name, the parts that are there.
pub(crate) fn subtitle(c: &Contact) -> String {
    [c.job_title.trim(), c.company.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Label and value lines as markdown, so the text can be selected and copied.
fn details(lines: &[(&str, String)]) -> String {
    lines
        .iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(l, v)| format!("**{l}**  \n{}\n\n", md_escape(v)))
        .collect()
}

impl Shell {
    /// "Add to contacts" of a sender: People with a new contact, name and address in.
    pub(crate) fn add_to_contacts(
        &mut self,
        name: String,
        addr: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.open_people(window, cx);
        self.edit_contact(None, window, cx);
        if let Some(f) = self.people.form.as_ref() {
            let (n, e) = (f.name.clone(), f.email.clone());
            let shown = if name.trim().is_empty() { addr.clone() } else { name };
            n.update(cx, |s, cx| s.set_value(shown, window, cx));
            e.update(cx, |s, cx| s.set_value(addr, window, cx));
        }
        cx.notify();
    }

    pub(super) fn contact_card(&self, c: &Contact, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mail = c.emails.first().cloned().unwrap_or_default();
        let phone = |k: PhoneKind| {
            c.phones
                .iter()
                .filter(|x| x.kind == k)
                .map(|x| x.number.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut contact: Vec<(&str, String)> =
            c.emails.iter().map(|e| (tr!("Email"), e.clone())).collect();
        contact.push((tr!("Mobile"), phone(PhoneKind::Mobile)));
        contact.push((tr!("Work phone"), phone(PhoneKind::Business)));
        contact.push((tr!("Home phone"), phone(PhoneKind::Home)));
        let org = details(&[
            (tr!("Company"), c.company.clone()),
            (tr!("Department"), c.department.clone()),
            (tr!("Job title"), c.job_title.clone()),
        ]);
        let contact = details(&contact);
        let section = |t: &'static str| {
            div()
                .pt_3()
                .pb_1()
                .mb_1()
                .border_b_1()
                .border_color(p.border)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(t)
        };
        let sub = subtitle(c);
        let body = v_flex()
            .id("contact-card")
            .size_full()
            .p_5()
            .gap_1()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .pb_3()
                    .child(crate::views::avatar::avatar(
                        &c.display_name,
                        self.photos.get(&mail),
                        88.,
                        self.scale,
                    ))
                    .child(
                        div()
                            .pt_2()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_center()
                            .child(super::shown_name(c).to_owned()),
                    )
                    .when(!sub.is_empty(), |d| {
                        d.child(div().text_sm().text_color(p.muted).text_center().child(sub))
                    }),
            )
            .child(self.card_actions(c, &mail, cx))
            .when(!contact.is_empty(), |d| {
                d.child(section(tr!("Contact")))
                    .child(div().text_sm().child(crate::ai::answer_view("contact-details", &contact)))
            })
            .when(!org.is_empty(), |d| {
                d.child(section(tr!("Organisation")))
                    .child(div().text_sm().child(crate::ai::answer_view("contact-org", &org)))
            })
            .children(self.card_recent(c, p, cx).map(|list| {
                v_flex().child(section(tr!("Recent mail"))).child(list)
            }));
        v_flex()
            .w(px(super::table::card_w()))
            .flex_none()
            .h_full()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.border)
            .child(body.overflow_y_scrollbar())
    }

    /// Send mail, Meeting, Edit and Favorite, one style, the mail one filled.
    fn card_actions(&self, c: &Contact, mail: &str, cx: &mut Context<Self>) -> Div {
        let (to, meet_to) = (mail.to_owned(), mail.to_owned());
        let (edit_id, fav_id) = (c.id.clone(), c.id.clone());
        let fav = self.settings.general.people_favorites.contains(&c.id);
        let has_mail = !mail.is_empty();
        h_flex()
            .gap_2()
            .justify_center()
            .flex_wrap()
            .pb_2()
            .child(
                Button::new("contact-mail")
                    .icon(IconName::Mail)
                    .label(tr!("Send mail"))
                    .small()
                    .primary()
                    .disabled(!has_mail)
                    .tooltip(tr!("Write a mail to this person"))
                    .on_click(cx.listener(move |this, _, _, cx| this.compose_to(to.clone(), cx))),
            )
            .child(
                Button::new("contact-meet")
                    .icon(IconName::Calendar)
                    .label(tr!("Meeting"))
                    .small()
                    .outline()
                    .disabled(!has_mail)
                    .tooltip(tr!("A new meeting with this person invited"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.new_meeting_with(meet_to.clone(), window, cx)
                    })),
            )
            .child(
                Button::new("contact-edit")
                    .icon(IconName::Pencil)
                    .label(tr!("Edit"))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_contact(Some(edit_id.clone()), window, cx)
                    })),
            )
            .child(
                Button::new("contact-fav")
                    .icon(IconName::Star)
                    .small()
                    .outline()
                    .selected(fav)
                    .tooltip(if fav { tr!("Remove from Favorites") } else { tr!("Add to Favorites") })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_people_favorite(fav_id.clone(), cx)
                    })),
            )
    }

    /// The last mails from this person in the mail that is loaded, newest first. Cheap:
    /// only what is in memory already, no server call.
    fn card_recent(&self, c: &Contact, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let mine: Vec<String> = c.emails.iter().map(|e| e.to_lowercase()).collect();
        if mine.is_empty() {
            return None;
        }
        let mut found: Vec<&outlook_core::MessageSummary> = self
            .messages
            .iter()
            .filter(|m| mine.contains(&m.from_address.to_lowercase()))
            .collect();
        if found.is_empty() {
            return None;
        }
        found.sort_by_key(|m| std::cmp::Reverse(m.received));
        let hover = p.raised;
        let mut col = v_flex();
        for (i, m) in found.into_iter().take(RECENT).enumerate() {
            let id = m.id.clone();
            let when = chrono::DateTime::from_timestamp(m.received, 0)
                .map(|t| t.with_timezone(&chrono::Local).format_localized(lang::date("%-d %b"), lang::locale()).to_string())
                .unwrap_or_default();
            let subject = if m.subject.trim().is_empty() {
                tr!("(no subject)").to_owned()
            } else {
                m.subject.clone()
            };
            col = col.child(
                h_flex()
                    .id(("contact-recent", i))
                    .gap_2()
                    .px_1()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .text_sm()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.view = crate::state::View::Mail;
                        this.open_message(id.clone(), cx);
                        cx.notify();
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(subject))
                    .child(div().flex_none().text_xs().text_color(p.muted).child(when)),
            );
        }
        Some(col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_joins_only_what_is_there() {
        let mut c = Contact::default();
        assert_eq!(subtitle(&c), "");
        c.company = "Example Logistics".into();
        assert_eq!(subtitle(&c), "Example Logistics");
        c.job_title = "Planner".into();
        assert_eq!(subtitle(&c), "Planner · Example Logistics");
    }

    #[test]
    fn empty_details_are_left_out() {
        let t = details(&[("Mobile", String::new()), ("Email", "a@example.com".into())]);
        assert!(!t.contains("Mobile"));
        assert!(t.contains("**Email**"));
    }
}
