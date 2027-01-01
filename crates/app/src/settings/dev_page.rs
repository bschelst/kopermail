// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Developer: how much is logged, the log file and the sent log. Mail
//! addresses and tokens are masked in the file, the sent log has no mail text.

use lang::tr;
use gpui::{
    Context, Div, ParentElement, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};

use super::ui;
use crate::state::Shell;
use crate::theme::Palette;

const SHOWN_SENT: usize = 30;

impl Shell {
    pub(super) fn page_developer(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let dev = &self.settings.developer;
        let current = dev.level().to_owned();
        let levels = h_flex().gap_1().children(
            [
                ("error", tr!("Errors")),
                ("warn", tr!("Warnings")),
                ("info", tr!("Normal")),
                ("debug", tr!("Detailed")),
                ("trace", tr!("Everything")),
            ]
            .map(|(lvl, label)| {
                let on = current == lvl;
                ui::segment(lvl, label, p, on)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.developer.log_level = lvl.into(), cx)
                    }))
            }),
        );
        let dir = self.log_dir();
        let open_dir = dir.clone();
        let clear_dir = dir.clone();
        let sent = crate::devlog::read_sent(&dir, SHOWN_SENT);
        v_flex()
            .child(ui::heading(tr!("Developer"), p))
            .child(ui::row(
                tr!("Log level"),
                Some(tr!("How much the app writes about what it does. Detailed is for finding a problem.")),
                levels,
                p,
            ))
            .child(self.toggle(
                "dev-file",
                tr!("Write the log to a file"),
                Some(tr!("Mail addresses keep only their domain and tokens are removed before a line is written")),
                dev.log_to_file,
                |s| s.developer.log_to_file = !s.developer.log_to_file,
                p,
                cx,
            ))
            .child(self.toggle(
                "dev-sent",
                tr!("Keep a log of sent mail"),
                Some(tr!("Time, number of recipients, their domains and the result, no addresses or text")),
                dev.sent_log,
                |s| s.developer.sent_log = !s.developer.sent_log,
                p,
                cx,
            ))
            .child(self.toggle(
                "dev-sent-subject",
                tr!("Put the subject in the sent log too"),
                Some(tr!("Off by default, the subject can tell what a mail is about")),
                dev.sent_log_subjects,
                |s| s.developer.sent_log_subjects = !s.developer.sent_log_subjects,
                p,
                cx,
            ))
            .child(ui::row(
                tr!("Log folder"),
                Some(&dir.display().to_string()),
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("dev-open")
                            .label(tr!("Open folder"))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let _ = std::fs::create_dir_all(&open_dir);
                                cx.open_with_system(&open_dir);
                            })),
                    )
                    .child(
                        Button::new("dev-clear")
                            .label(tr!("Clear logs"))
                            .small()
                            .danger().outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let dir = clear_dir.clone();
                                this.ask(
                                    tr!("Clear the logs?"),
                                    tr!("The log file and the sent log are removed."),
                                    tr!("Clear"),
                                    true,
                                    move |s, cx| {
                                        s.notice = Some(match crate::devlog::clear(&dir) {
                                            Ok(()) => tr!("Logs cleared").into(),
                                            Err(e) => tr!("Clearing the logs failed: {e}", e = e),
                                        });
                                        cx.notify();
                                    },
                                    cx,
                                )
                            })),
                    ),
                p,
            ))
            .child(ui::row(
                tr!("Settings file"),
                Some(&self.paths.settings.display().to_string()),
                self.file_buttons(cx),
                p,
            ))
            .child(crate::ui::section_title(tr!("Last sent mail"), p))
            .when(sent.is_empty(), |d| {
                d.child(div().text_sm().text_color(p.muted).child(tr!("Nothing in the sent log yet")))
            })
            .children(sent.into_iter().map(|line| {
                div()
                    .py_1()
                    .text_xs()
                    .font_family("monospace")
                    .text_color(p.muted)
                    .border_b_1()
                    .border_color(p.border)
                    .child(line)
            }))
            // what the web client of the session calls, for building the mail client
            .child(crate::ui::section_title(
                tr!("Endpoints seen ({n})", n = self.endpoints.len()),
                p,
            ))
            .child(self.endpoint_list(p, cx))
    }
}
