// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The contact groups in Settings > Mail: a box with one group per line.

use gpui::{
    AppContext as _, Context, Div, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    /// The box of the groups, filled with what is saved.
    pub(crate) fn open_contact_groups(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let saved = settings::groups_text(&self.settings.mail.contact_groups);
        let area = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .placeholder("Team: ana@example.com, Bob <bob@example.com>")
        });
        area.update(cx, |st, cx| st.set_value(saved, window, cx));
        self.groups_area = Some(area);
    }

    fn save_contact_groups(&mut self, cx: &mut Context<Self>) {
        let Some(area) = &self.groups_area else {
            return;
        };
        let (groups, bad) = settings::parse_groups(&area.read(cx).value());
        let n = groups.len();
        self.update_settings(move |st| st.mail.contact_groups = groups, cx);
        let saved = match n {
            0 => "No contact groups".to_owned(),
            1 => "1 contact group saved".to_owned(),
            n => format!("{n} contact groups saved"),
        };
        self.notice = Some(match bad {
            0 => saved,
            1 => format!("{saved}, 1 line left out, a line needs \"Name:\" and a good address"),
            b => format!("{saved}, {b} lines left out, a line needs \"Name:\" and a good address"),
        });
        cx.notify();
    }

    pub(super) fn contact_groups_section(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(area) = &self.groups_area else {
            return div();
        };
        v_flex()
            .gap_2()
            .child(
                div()
                    .pt_4()
                    .text_sm()
                    .text_color(p.muted)
                    .child("Contact groups"),
            )
            .child(ui::caption(
                "One group per line: a name, a colon and the people, split by commas. Type the \
                 name in To, Cc or Bcc and pick it, then everybody of the group is added.",
                p,
            ))
            .child(gpui_kit::component::input::Textarea::new(area))
            .child(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    // the status bar with the notice sits behind the settings
                    .when_some(
                        self.notice.clone().filter(|n| n.contains("contact group")),
                        |d, n| {
                            d.child(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(SharedString::from(n)),
                            )
                        },
                    )
                    .child(
                        Button::new("groups-save")
                            .label("Save groups")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.save_contact_groups(cx))),
                    ),
            )
    }
}
