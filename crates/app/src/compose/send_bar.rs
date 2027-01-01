// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The bar under Send when something looks forgotten, and the dark page switch.

use lang::{tr, trc};
use gpui::{AnyElement, Context, Div, IntoElement as _, ParentElement, SharedString, Styled, div};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ComposeView;
use crate::theme::Palette;


/// "Dark page" of the editor, copied out of the settings by the main window. Compose
/// is drawn while the main window is busy drawing itself (the ribbon of a mail in a
/// tab), so reading the settings there panicked: it reads this copy instead.
static DARK_PAGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub(crate) fn set_dark_page(on: bool) {
    DARK_PAGE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn dark_page() -> bool {
    DARK_PAGE.load(std::sync::atomic::Ordering::Relaxed)
}

impl ComposeView {
    /// "No subject" / "no file attached", with Send anyway and Cancel.
    pub(super) fn send_warn_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let warn = self.send_warn.as_ref()?;
        Some(
            h_flex()
                .mx_4()
                .mb_1()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .border_1()
                .border_color(p.accent)
                .rounded_md()
                .bg(p.selected)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .children(warn.iter().map(|w| div().child(SharedString::from(*w))))
                        .child(div().text_color(p.muted).child(tr!("Send it like this?"))),
                )
                .child(
                    Button::new("send-anyway")
                        .label(tr!("Send anyway"))
                        .small()
                        .primary()
                        .on_click(cx.listener(|v, _, window, cx| v.send_now(window, cx))),
                )
                .child(
                    Button::new("send-cancel")
                        .label(trc!("send|Cancel"))
                        .small()
                        .outline()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.send_warn = None;
                            cx.notify();
                        })),
                ),
        )
    }

    /// Files of the original that can not go along: each with its reason, with "Send
    /// without them" and Cancel. A forward never goes without them unasked
    pub(super) fn missing_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !self.missing_ask {
            return None;
        }
        let text = super::orig_plan::ask_text(&self.originals_missing);
        Some(
            h_flex()
                .mx_4()
                .mb_1()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .border_1()
                .border_color(p.danger)
                .rounded_md()
                .bg(p.selected)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .child(div().child(SharedString::from(text)))
                        .child(div().text_color(p.muted).child(tr!("Send the mail without them?"))),
                )
                .child(
                    Button::new("send-without-missing")
                        .label(tr!("Send without them"))
                        .small()
                        .danger()
                        .on_click(cx.listener(|v, _, window, cx| {
                            v.missing_ok = true;
                            v.missing_ask = false;
                            v.send_now(window, cx);
                        })),
                )
                .child(
                    Button::new("send-missing-cancel")
                        .label(trc!("send|Cancel"))
                        .small()
                        .outline()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.missing_ask = false;
                            cx.notify();
                        })),
                ),
        )
    }

    /// Options > Dark page: a dark page while writing in dark mode, saved in settings.
    pub(super) fn dark_page_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = dark_page();
        super::bar::toggle_button("rb-dark-page", tr!("Dark page"), on)
            .tooltip(tr!("In dark mode, write on a dark page. The mail is sent as normal."))
            .on_click(cx.listener(move |v, _, _, cx| {
                // at once on screen, the settings follow
                set_dark_page(!on);
                if let Some(shell) = v.shell.upgrade() {
                    cx.defer(move |cx| {
                        shell.update(cx, |s, cx| {
                            s.update_settings(|st| st.mail.compose_dark_page = !on, cx);
                            cx.notify();
                        });
                    });
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// Bcc as a small switch at the end of the To line, Cc is always there like outlook.
    pub(super) fn cc_bcc_toggles(&self, cx: &mut Context<Self>) -> Div {
        // lit up (outline) when the line is shown, plain when not
        let switch = |id: &'static str, label: &'static str, on: bool| {
            // mouse only, Tab goes from To straight on to the next line or Subject
            let b = Button::new(id).label(label).xsmall().tab_stop(false);
            if on { b.outline() } else { b.ghost() }
        };
        h_flex()
            .gap_1()
            .child(
                switch("show-bcc", tr!("Bcc"), self.show_bcc)
                    .tooltip(tr!("Show or hide the Bcc line"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.show_bcc = !v.show_bcc;
                        cx.notify();
                    })),
            )
    }
}
