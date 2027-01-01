// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Teams bits of the calendar: the on/off button on top of the event form, the
//! description editor, and the join block in the event panel (like outlook has it).

use lang::tr;
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Styled as _, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};

use crate::editor::RichEditor;
use crate::state::Shell;
use crate::theme::Palette;

/// Outlook puts a line of underscores before its teams block in the text.
pub(super) const TEAMS_CUT: &str = "________";

/// The text for the description of a copied or changed event: the preview without the
/// teams block (the server makes a new one).
pub(super) fn description_seed(preview: &str) -> String {
    let text = preview.split(TEAMS_CUT).next().unwrap_or_default();
    text.trim().to_owned()
}

/// Plain text into a small html doc for the editor: escaped, a paragraph per line.
pub(super) fn plain_to_html(text: &str) -> String {
    text.lines()
        .map(|l| {
            let esc = l
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;");
            format!("<p>{esc}</p>")
        })
        .collect()
}

impl Shell {
    /// Teams works for work or school accounts, not for personal outlook.com.
    pub(super) fn teams_allowed(&self, calendar_id: &str) -> bool {
        let acct = super::foreign_account(calendar_id).unwrap_or(&self.active_id);
        self.kind_of(acct) != settings::AccountKind::Personal
    }

    /// The "Teams meeting" row on top of the form: the icon, the words and a switch at
    /// the right, the hint under it. Off and greyed where teams does not work.
    pub(super) fn cal_teams_toggle(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let f = self.cal.form.as_ref()?;
        let allowed = self.teams_allowed(&f.editing_cal);
        let on = f.teams && allowed;
        let switch = gpui_kit::component::switch::Switch::new("ev-teams")
            .checked(on)
            .disabled(!allowed)
            .tooltip(if !allowed {
                tr!("Teams works with a work or school account")
            } else if on {
                tr!("A Teams link is added when you save")
            } else {
                tr!("Add a Teams link to this event")
            })
            .on_click(cx.listener(|this, on: &bool, _, cx| {
                if let Some(f) = this.cal.form.as_mut() {
                    f.teams = *on;
                }
                cx.notify();
            }));
        let hint = if !allowed {
            Some(tr!("Not available for this calendar"))
        } else if on {
            Some(tr!("Join link comes after saving"))
        } else {
            None
        };
        Some(
            v_flex()
                .py_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .when(!allowed, |d| d.opacity(0.5))
                        .child(div().text_color(p.accent).child(IconName::Video))
                        .child(div().flex_1().text_sm().child(tr!("Teams meeting")))
                        .child(switch),
                )
                .children(hint.map(|h| {
                    div()
                        .pl(px(24.))
                        .text_xs()
                        .text_color(p.muted)
                        .child(h)
                }))
                .into_any_element(),
        )
    }

    /// The description: the rich editor with a short formatting bar.
    pub(super) fn cal_description(
        &self,
        editor: &Entity<RichEditor>,
        note: Option<&'static str>,
        scroll: &super::desc_scroll::DescScroll,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // the whole text is not there (yet): nothing to change
        if let Some(note) = note {
            return v_flex()
                .gap_1()
                .text_color(p.muted)
                .child(div().text_xs().child(tr!("Description")))
                .child(div().text_sm().child(note))
                .into_any_element();
        }
        let f = crate::compose::format_parts_for(editor.clone(), cx);
        // a dark page in dark mode like the mail you write, a white box stood out
        let dark = p.bg.l < 0.5 && crate::compose::dark_page();
        editor.update(cx, |e, cx| e.set_dark(dark, cx));
        v_flex()
            .gap_1()
            .child(div().text_xs().text_color(p.muted).child(tr!("Description")))
            .child(
                v_flex()
                    .border_1()
                    .border_color(p.border)
                    .rounded_md()
                    .overflow_hidden()
                    // the bar on top of the box, same width, it was inset before
                    .child(
                        crate::ribbon::strip(p)
                            .mx_0()
                            .my_0()
                            .rounded_none()
                            .border_0()
                            .border_b_1()
                            .child(crate::ribbon::group(
                                vec![f.bold, f.italic, f.underline, f.bullets, f.numbers],
                                p,
                            )),
                    )
                    .child(
                        div()
                            .id("ev-description")
                            .h(px(120.))
                            // the editor has its own margin, the text starts where the
                            // fields above start
                            .p(px(2.))
                            .when(dark, |d| d.bg(gpui::rgb(0x1e1e1e)).text_color(p.text))
                            .when(!dark, |d| d.bg(gpui::white()).text_color(gpui::black()))
                            .overflow_y_scrollbar()
                            .track_scroll(&scroll.handle)
                            .child(editor.clone()),
                    )
                    .child(scroll.follower(editor.clone())),
            )
            .into_any_element()
    }

    /// The Teams block of an event: a join button, the link itself and Copy.
    pub(super) fn cal_teams_block(
        &self,
        url: &str,
        calendar_id: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (join, copy) = (url.to_owned(), url.to_owned());
        let account = self.account_of_calendar(calendar_id);
        let teams = url.contains("teams.microsoft.") || url.contains("teams.live.");
        v_flex()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(p.border)
            .bg(p.raised)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_color(p.accent).child(IconName::Video))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if teams {
                        tr!("Microsoft Teams meeting")
                    } else {
                        tr!("Online meeting")
                    })),
            )
            .child(
                // the german button is long, the copy one goes to the next line then
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("cal-join")
                            .icon(IconName::Video)
                            .label(if teams { tr!("Join Teams meeting") } else { tr!("Join") })
                            .small()
                            .primary()
                            .on_click(cx.listener(move |this, _, _, cx| this.open_link_of(&join, &account, cx))),
                    )
                    .child(
                        Button::new("cal-join-copy")
                            .icon(IconName::Copy)
                            .label(tr!("Copy link"))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.notice = Some(tr!("Teams link copied").into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .child(url.chars().take(300).collect::<String>()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_drops_the_teams_block() {
        let p = "Agenda first\n________________\nMicrosoft Teams meeting Join on your computer";
        assert_eq!(description_seed(p), "Agenda first");
        assert_eq!(description_seed("  just text "), "just text");
        assert_eq!(description_seed(""), "");
    }

    #[test]
    fn plain_text_is_escaped() {
        assert_eq!(
            plain_to_html("a<b>\nc & d"),
            "<p>a&lt;b&gt;</p><p>c &amp; d</p>"
        );
    }
}
