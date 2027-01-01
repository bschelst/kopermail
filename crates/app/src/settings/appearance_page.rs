// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Appearance: theme, colours, background picture, font size and the title bar.

use lang::{tk, tr};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::*};
use settings::{MAX_FONT_SIZE, MIN_FONT_SIZE, Shade};

use crate::state::Shell;
use crate::theme::{Palette, SCHEMES};
use crate::ui;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::ButtonVariants as _;

/// the decorations are set when the window is made
const SYSTEM_BAR_HINT: &str = tk!("The title bar of the desktop instead of the top bar of the app. For a desktop where moving or resizing the window does not work well. Takes effect after a restart.");

impl Shell {
    pub(super) fn page_appearance(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let a = &self.settings.appearance;
        // a own theme sets all colours, so shade and scheme do nothing: shown grey, not clickable
        let custom = a.theme.as_deref().map(|id| {
            self.themes.installed.iter().find(|t| t.id == id).map_or(id.to_owned(), |t| t.name.clone())
        });
        let locked = custom.is_some();
        let mut shades = div().flex().gap_1().when(locked, |d| d.opacity(0.45));
        for (i, shade) in Shade::ALL.iter().copied().enumerate() {
            shades = shades.child(
                ui::segment(("shade", i), shade.label(), p, a.shade == shade).map(|d| {
                    if locked {
                        let bg = if a.shade == shade { p.accent } else { p.surface };
                        d.cursor_default().hover(move |s| s.bg(bg)).active(|s| s.opacity(1.))
                    } else {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.update_settings(|s| s.appearance.shade = shade, cx)
                        }))
                    }
                }),
            );
        }
        // a coloured square per scheme, the name as tooltip, like the outlook themes
        // all on one row, the same gap between them
        let mut schemes = div().flex().gap_1p5().when(locked, |d| d.opacity(0.45));
        for (i, sch) in SCHEMES.iter().enumerate() {
            let id = sch.id;
            let on = a.scheme == id;
            let name = lang::text(sch.name);
            schemes = schemes.child(
                div()
                    .id(("scheme", i))
                    .size(gpui::px(24.))
                    .flex_none()
                    .bg(sch.swatch())
                    .border_2()
                    .border_color(if on {
                        p.text
                    } else {
                        gpui::transparent_black()
                    })
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx)
                    })
                    .when(!locked, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.update_settings(|s| s.appearance.scheme = id.to_string(), cx)
                        }))
                    }),
            );
        }
        let picture = a
            .header_image
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string());
        let image_row = div()
            .flex()
            .gap_2()
            .child(
                gpui_kit::component::button::Button::new("bg-choose")
                    .outline()
                    .label(tr!("Choose picture..."))
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_header_image(cx))),
            )
            .when(picture.is_some(), |d| {
                d.child(
                    gpui_kit::component::button::Button::new("bg-remove")
                        .danger().outline()
                        .label(tr!("Remove"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_settings(|s| s.appearance.header_image = None, cx);
                            this.header_image = None;
                        })),
                )
            });
        let locked_note = custom.map(|n| {
            tr!("Not used now: the theme {n} sets the colours. Pick Default in Add-ons to use this again.", n = n)
        });
        let font = self.stepper(
            "font",
            format!("{}", a.font_size),
            |s, up| s.appearance.font_size += if up { 1.0 } else { -1.0 },
            p,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Appearance"), p))
            .child(ui::row(
                tr!("Name at the top"),
                Some(tr!("Your own name for the app at the top left, at most 30 characters")),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().text_color(p.text).child(
                            a.title
                                .clone()
                                .unwrap_or_else(|| ::settings::DISPLAY_NAME.to_owned()),
                        ),
                    )
                    .child(ui::button("title-change", tr!("Change"), false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.ask_text(
                                tr!("Name at the top"),
                                tr!("At most 30 characters. Empty gives Kopermail back."),
                                ::settings::DISPLAY_NAME,
                                tr!("Use this name"),
                                |s, name, cx| {
                                    let t = ::settings::clean_title(&name);
                                    s.update_settings(move |st| st.appearance.title = t, cx);
                                    cx.notify();
                                },
                                window,
                                cx,
                            );
                        },
                    )))
                    .when(a.title.is_some(), |d| {
                        d.child(ui::button("title-reset", tr!("Kopermail"), false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.update_settings(|st| st.appearance.title = None, cx);
                                cx.notify();
                            }),
                        ))
                    }),
                p,
            ))
            .child(ui::row(tr!("Theme"), locked_note.as_deref(), shades, p))
            .child(ui::row(tr!("Colour scheme"), locked_note.as_deref(), schemes, p))
            .child(self.toggle(
                "dark-mail",
                tr!("Dark mails in a dark theme"),
                Some(tr!("The text of a mail turns light and its page gets the background colour of the theme, pictures stay as they are. Printing and replies keep the real colours")),
                self.settings.mail.dark_mail,
                |s| s.mail.dark_mail = !s.mail.dark_mail,
                p,
                cx,
            ))
            .child(ui::row(
                tr!("Background picture"),
                Some(&picture.unwrap_or_else(|| {
                    tr!("A picture behind the top bar, like the themes of mail on the web").into()
                })),
                image_row,
                p,
            ))
            .child(ui::row(
                tr!("Font size"),
                Some(&tr!("Text size of the app in points, {min} to {max}", min = MIN_FONT_SIZE, max = MAX_FONT_SIZE)),
                font,
                p,
            ))
            .child(self.toggle(
                "compact",
                tr!("Compact list"),
                Some(tr!("Less space between messages")),
                a.compact,
                |s| s.appearance.compact = !s.appearance.compact,
                p,
                cx,
            ))
            .child(self.toggle(
                "focus-edge",
                tr!("Border around the active pane"),
                Some(tr!("A thin line in the theme colour around the mail list, the open mail or the AI panel, whichever one the keyboard works in")),
                a.focus_edge,
                |s| s.appearance.focus_edge = !s.appearance.focus_edge,
                p,
                cx,
            ))
            .child(self.toggle(
                "ribbon-big",
                tr!("Big ribbon"),
                Some(tr!("Large buttons with their group names under them. When off, the ribbon is one slim row of buttons. The arrow at the right end of the ribbon also switches it.")),
                a.ribbon_big,
                |s| s.appearance.ribbon_big = !s.appearance.ribbon_big,
                p,
                cx,
            ))
            .child(self.toggle(
                "system-title-bar",
                tr!("Use the system title bar"),
                Some(lang::text(SYSTEM_BAR_HINT)),
                a.system_title_bar,
                |s| s.appearance.system_title_bar = !s.appearance.system_title_bar,
                p,
                cx,
            ))
            .child(self.emoji_rows(p, cx))
    }
}
