// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sender of an opened mail (reading pane and mail window): the name gives way
//! first, the address keeps its domain in view (that tells a fake sender apart). A
//! hover (or a click) opens the contact card (hover_card.rs), a right click has Copy
//! address and Add to contacts.

use lang::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, WeakEntity,
    div,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::h_flex;

use crate::state::Shell;
use crate::theme::Palette;

/// the name keeps this much when it has to give way to the address
const NAME_MIN: f32 = 80.;

/// The address in two: the part before the @ (may be cut) and "@domain" (stays).
/// No @: all of it is the first part.
pub(crate) fn split_addr(addr: &str) -> (&str, &str) {
    match addr.rfind('@') {
        Some(i) if i > 0 => (&addr[..i], &addr[i..]),
        _ => (addr, ""),
    }
}

/// "r" for the reading pane, "w:<mail>" for a mail window (one card each)
pub(crate) fn hover_place(place: &str, mail_id: &str) -> SharedString {
    if place == "r" {
        "r".into()
    } else {
        format!("{place}:{mail_id}").into()
    }
}

/// Everything the line and its card need.
pub(crate) struct Sender<'a> {
    /// "r" for the reading pane, "w" for a mail window
    pub place: &'static str,
    pub mail_id: &'a str,
    pub name: &'a str,
    pub addr: &'a str,
    pub unverified: bool,
    pub shell: WeakEntity<Shell>,
}

impl Sender<'_> {
    /// where the hover card of this line lives: the reading pane, or this mail window
    pub(crate) fn hover_place(&self) -> SharedString {
        hover_place(self.place, self.mail_id)
    }

    /// The one line: name, then "<local@domain>" with the local part cut first.
    /// `inline_addr` false: only the name here, `addr_row` gives the address its own
    /// row (the reading pane, where the actions take the room next to the name).
    pub(crate) fn line<V: 'static>(&self, p: &Palette, inline_addr: bool, cx: &mut Context<V>) -> AnyElement {
        let (local, domain) = split_addr(self.addr);
        let (copy, add_name, add_addr) = (
            self.addr.to_owned(),
            self.name.to_owned(),
            self.addr.to_owned(),
        );
        let shell = self.shell.clone();
        let has_name = !self.name.trim().is_empty() && self.name.trim() != self.addr.trim();
        let row = h_flex()
            .id(SharedString::from(format!("{}-sender", self.place)))
            .min_w_0()
            // short of room the address goes to its own line under the name, whole
            // with its domain, it is never cut away behind the name
            .flex_wrap()
            .gap_x_2()
            .items_baseline()
            .cursor_pointer();
        // the contact card on hover (and at once on a click), like outlook
        crate::hover_card::hover_name(
            row,
            self.hover_place(),
            self.name.to_owned(),
            self.addr.to_owned(),
            self.mail_id.to_owned(),
            self.unverified,
            cx,
        )
            .context_menu(move |menu, _, _| {
                let copy = copy.clone();
                let (n, a, sh) = (add_name.clone(), add_addr.clone(), shell.clone());
                menu.item(
                    PopupMenuItem::new(tr!("Copy address"))
                        .icon(IconName::Copy)
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        }),
                )
                .item(
                    PopupMenuItem::new(tr!("Add to contacts"))
                        .icon(IconName::UserPlus)
                        .on_click(move |_, window, cx| {
                            let (n, a) = (n.clone(), a.clone());
                            let _ = sh.update(cx, |s, cx| s.add_to_contacts(n, a, window, cx));
                        }),
                )
            })
            .when(has_name, |d| {
                d.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .min_w(crate::theme::spx(NAME_MIN))
                        // the name gives way first
                        .flex_shrink(100.)
                        .truncate()
                        .child(SharedString::from(self.name.trim().to_owned())),
                )
            })
            .when(!self.addr.is_empty() && (inline_addr || !has_name), |d| {
                d.child(
                    h_flex()
                        .min_w_0()
                        .when(has_name, |d| d.text_sm().text_color(p.muted))
                        .when(!has_name, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(div().min_w_0().truncate().child(SharedString::from(
                            if has_name { format!("<{local}") } else { local.to_owned() },
                        )))
                        // the domain stays whole, it shows where the mail comes from
                        .child(div().flex_shrink(0.01).min_w_0().truncate().child(SharedString::from(if has_name {
                            format!("{domain}>")
                        } else {
                            domain.to_owned()
                        }))),
                )
            })
            .into_any_element()
    }

    /// The address on a row of its own, under the name: the part before the @ is cut
    /// first, the domain stays whole. None when the name line shows it already.
    /// `dot`: the teams status of the sender, before the address like on the To line
    pub(crate) fn addr_row(&self, p: &Palette, dot: Option<u32>) -> Option<AnyElement> {
        let has_name = !self.name.trim().is_empty() && self.name.trim() != self.addr.trim();
        if !has_name || self.addr.is_empty() {
            return None;
        }
        Some(
            h_flex()
                .min_w_0()
                .text_sm()
                .text_color(p.muted)
                // "From:" like the To: and Cc: lines under it
                .child(div().flex_none().pr_1().child(tr!("From:")))
                .children(dot.map(super::people_fit::small_dot))
                // selectable, people want to copy the address out of it. flex_1: the rest of
                // the row, else the box shrinks to one letter wide and stays so when the
                // pane gets wider again
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(super::plain_select::plain_view("reader-from-addr", self.addr)),
                )
                .into_any_element(),
        )
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_part_keeps_its_at() {
        assert_eq!(
            split_addr("it.communications.department@verylongsubsidiary-example.com"),
            ("it.communications.department", "@verylongsubsidiary-example.com")
        );
        assert_eq!(split_addr("plain"), ("plain", ""));
        assert_eq!(split_addr("@x.com"), ("@x.com", ""));
        // the last @ counts, a quoted local part can have one
        assert_eq!(split_addr("\"a@b\"@c.com"), ("\"a@b\"", "@c.com"));
    }

}
