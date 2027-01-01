// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The body of the hover card, like the people card of the new outlook: a status box,
//! the contact details in two columns and the organisation (the manager).

use lang::{tr, trc};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};

use crate::compose::contact_card::{CardInfo, field};
use crate::hover_card::{Known, Target, open_now};
use crate::hover_dir::Away;
use crate::state::Shell;
use crate::theme::Palette;

/// cells shown before "Show more"
const SHORT_CELLS: usize = 4;
const MANAGER_AVATAR: f32 = 32.;

/// What teams says in words, None when it does not know.
pub(crate) fn presence_label(pr: &mail::presence::Presence) -> Option<String> {
    use mail::presence::Availability as A;
    let base = match pr.availability {
        A::Available => tr!("Available"),
        A::Busy if pr.activity == "InAMeeting" => tr!("In a meeting"),
        A::Busy if pr.activity == "InACall" => tr!("In a call"),
        A::Busy => tr!("Busy"),
        A::DoNotDisturb if pr.activity == "Presenting" => tr!("Presenting"),
        A::DoNotDisturb => tr!("Do not disturb"),
        A::Away => tr!("Away"),
        A::BeRightBack => tr!("Be right back"),
        A::Offline => tr!("Offline"),
        A::Unknown => return None,
    };
    Some(if pr.out_of_office { tr!("{base} • Out of office", base = base) } else { base.to_owned() })
}

/// The colour of the dot, the ones teams uses.
/// the colour of teams and outlook for "out of office", it wins over the status
pub(crate) const OUT_OF_OFFICE_RGB: u32 = 0xB4009E;

pub(crate) fn presence_rgb(a: &mail::presence::Availability) -> Option<u32> {
    use mail::presence::Availability as A;
    match a {
        A::Available => Some(0x6BB700),
        A::Busy | A::DoNotDisturb => Some(0xC4314B),
        A::Away | A::BeRightBack => Some(0xFFAA44),
        A::Offline => Some(0x8A8886),
        A::Unknown => None,
    }
}

/// The dot in the corner of the photo, with a ring in the colour of the card.
pub(crate) fn presence_dot(rgb: u32, p: &Palette) -> AnyElement {
    presence_dot_sized(rgb, p, 16.)
}

/// The same dot in an other size, the small avatar at the top has a small one.
pub(crate) fn presence_dot_sized(rgb: u32, p: &Palette, size: f32) -> AnyElement {
    div()
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(size))
            .rounded_full()
            .border_2()
            .border_color(p.surface)
            .bg(gpui::rgb(rgb))
            .into_any_element()
}

/// "Job title • Department", only the parts that are there.
pub(crate) fn subtitle(i: &CardInfo) -> String {
    [i.title.trim(), i.department.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" • ")
}

fn until_text(until: Option<i64>) -> Option<String> {
    let at = chrono::DateTime::from_timestamp(until?, 0)?.with_timezone(&chrono::Local);
    Some(at.format_localized(lang::date("%a %-d %b %Y"), lang::locale()).to_string())
}

/// First line and small line of the status box, None when there is nothing to say.
pub(crate) fn status_lines(
    away: Option<&Away>,
    presence: Option<&str>,
) -> Option<(String, Option<String>)> {
    if let Some(a) = away {
        let head = match until_text(a.until) {
            Some(d) => tr!("Out of office until {d}", d = d),
            None => tr!("Out of office").to_owned(),
        };
        let small = (!a.text.is_empty()).then(|| a.text.clone());
        return Some((head, small));
    }
    presence.filter(|p| !p.trim().is_empty()).map(|p| (p.trim().to_owned(), None))
}

/// The bordered box under the name: out of office now, presence later.
pub(crate) fn status_box(k: &Known, p: &Palette) -> Option<AnyElement> {
    let label = k.presence.as_ref().and_then(presence_label);
    let (head, small) = status_lines(k.away.as_ref(), label.as_deref())?;
    let warn = k.away.is_some();
    Some(
        v_flex()
            .mx_4()
            .mb_3()
            .px_3()
            .py_2()
            .gap_1()
            .border_1()
            .border_color(if warn { p.warning } else { p.border })
            .rounded(px(4.))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(warn, |d| d.text_color(p.warning))
                    .child(SharedString::from(head)),
            )
            .when_some(small, |d, s| {
                d.child(div().text_xs().text_color(p.muted).child(SharedString::from(s)))
            })
            .into_any_element(),
    )
}

/// One field of the contact details.
pub(crate) struct Cell {
    pub icon: IconName,
    pub label: &'static str,
    pub value: String,
    /// a click starts a new mail to it
    pub mail: bool,
}

fn cell(icon: IconName, label: &'static str, value: &str, mail: bool) -> Option<Cell> {
    let v = value.trim();
    (!v.is_empty()).then(|| Cell { icon, label, value: v.to_owned(), mail })
}

/// The contact details that have a value, in the order of outlook.
pub(crate) fn detail_cells(addr: &str, i: &CardInfo) -> Vec<Cell> {
    let mut out: Vec<Cell> = [
        cell(IconName::Mail, tr!("Work email"), addr, true),
        cell(IconName::MessagesSquare, tr!("Chat"), addr, false),
        cell(IconName::MapPin, tr!("Work location"), &i.office, false),
        cell(IconName::Building2, tr!("Company"), &i.company, false),
        cell(IconName::Briefcase, tr!("Job title"), &i.title, false),
        cell(IconName::Building2, tr!("Department"), &i.department, false),
        cell(IconName::MapPin, trc!("place|Location"), &i.location, false),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.extend(i.phones.iter().filter_map(|ph| cell(IconName::Phone, tr!("Phone"), ph, false)));
    out
}

/// The cells shown: the first few, or all after "Show more".
pub(crate) fn shown_cells(all: &[Cell], more: bool) -> &[Cell] {
    if more { all } else { &all[..all.len().min(SHORT_CELLS)] }
}

fn cell_el(n: usize, c: &Cell, shell: &WeakEntity<Shell>, p: &Palette) -> AnyElement {
    let base = div()
        .id(ElementId::Name(format!("hc-cell-{n}").into()))
        .flex_1()
        .min_w_0()
        .child(field(c.icon,c.label, &c.value, c.mail, p));
    if !c.mail {
        return base.into_any_element();
    }
    let (s, a) = (shell.clone(), c.value.clone());
    base.cursor_pointer()
        .on_click(move |_, _, cx| {
            let _ = s.update(cx, |s, cx| s.compose_to(a.clone(), cx));
        })
        .into_any_element()
}

/// "Contact details" in two columns.
pub(crate) fn details(cells: &[Cell], shell: &WeakEntity<Shell>, p: &Palette) -> AnyElement {
    let mut col = v_flex()
        .px_4()
        .py_3()
        .gap_2()
        .border_t_1()
        .border_color(p.border)
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr!("Contact details")));
    for (row, pair) in cells.chunks(2).enumerate() {
        let mut line = h_flex().items_start().gap_3();
        for (j, c) in pair.iter().enumerate() {
            line = line.child(cell_el(row * 2 + j, c, shell, p));
        }
        // a lone cell keeps its half of the width
        if pair.len() == 1 {
            line = line.child(div().flex_1());
        }
        col = col.child(line);
    }
    col.into_any_element()
}

/// "Organisation" with the manager, a click opens the card for the manager.
pub(crate) fn organisation<V: 'static>(
    place: SharedString,
    t: &Target,
    k: &Known,
    scale: f32,
    p: &Palette,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let (name, addr) = k.info.manager.clone()?;
    let shown = if name.trim().is_empty() { addr.clone() } else { name.trim().to_owned() };
    let next = Target {
        name: name.clone(),
        addr: addr.clone(),
        mail: t.mail.clone(),
        at: t.at,
        unverified: false,
    };
    let avatar = crate::views::avatar::avatar(&shown, k.manager_photo.clone(), MANAGER_AVATAR, scale);
    let who = v_flex()
        .min_w_0()
        .child(div().text_sm().text_color(p.accent).truncate().child(SharedString::from(shown)))
        .when(!k.manager_title.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .child(SharedString::from(k.manager_title.clone())),
            )
        });
    let row = h_flex()
        .id("hc-manager")
        .gap_2()
        .p_1()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(p.raised))
        .child(div().flex_none().size(px(MANAGER_AVATAR)).child(avatar))
        .child(who)
        .on_click(cx.listener(move |_, _, _, cx| {
            open_now(&place, next.clone());
            // pinned: the card of the manager has a other size, the mouse may end up
            // next to it and that closed it
            crate::hover_card::pin(&place);
            cx.notify();
        }));
    Some(
        v_flex()
            .px_4()
            .py_3()
            .gap_2()
            .border_t_1()
            .border_color(p.border)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr!("Organisation")))
            .child(div().text_xs().text_color(p.muted).child(tr!("Manager")))
            .child(row)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_only_what_is_there() {
        let mut i = CardInfo { title: "Lead".into(), ..Default::default() };
        assert_eq!(subtitle(&i), "Lead");
        i.department = "Sales".into();
        assert_eq!(subtitle(&i), "Lead • Sales");
        i.title.clear();
        assert_eq!(subtitle(&i), "Sales");
    }

    #[test]
    fn status_says_out_of_office_first() {
        let a = Away { text: "On holiday".into(), until: None };
        let (head, small) = status_lines(Some(&a), Some("Available")).unwrap();
        assert_eq!(head, "Out of office");
        assert_eq!(small.as_deref(), Some("On holiday"));
        assert_eq!(status_lines(None, Some("Available")).unwrap().0, "Available");
        assert!(status_lines(None, None).is_none());
    }

    #[test]
    fn cells_skip_empty_and_cut_short() {
        let i = CardInfo { company: "Acme".into(), phones: vec!["1".into()], ..Default::default() };
        let all = detail_cells("a@example.com", &i);
        let labels: Vec<_> = all.iter().map(|c| c.label).collect();
        assert_eq!(labels, vec!["Work email", "Chat", "Company", "Phone"]);
        assert_eq!(shown_cells(&all, false).len(), SHORT_CELLS.min(all.len()));
        assert_eq!(shown_cells(&all, true).len(), all.len());
    }
}
