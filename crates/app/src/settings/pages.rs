// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

use lang::tr;
use gpui::{Context, Div, ParentElement, Stateful, Styled, div, prelude::*};
use settings::{DateStyle, MAX_MARK_READ_SECS, ReadingPane, Settings, TimeFormat, WeekStart};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;
use gpui_kit::component::Sizable as _;


impl Shell {
    // ui builder, a struct for these args makes every call site longer not clearer
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn toggle(
        &self,
        id: &'static str,
        label: &str,
        desc: Option<&str>,
        on: bool,
        flip: fn(&mut Settings),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::toggle_row(id, label, desc, on, p)
            .on_click(cx.listener(move |this, _, _, cx| this.update_settings(flip, cx)))
    }

    /// - value + buttons, the setter clamps through sanitized()
    pub(super) fn stepper(
        &self,
        id: &'static str,
        value: String,
        step: fn(&mut Settings, bool),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::button((id, 0usize), "\u{2212}", false).on_click(
                cx.listener(move |this, _, _, cx| this.update_settings(|s| step(s, false), cx)),
            ))
            .child(
                div()
                    .min_w(gpui::rems(3.))
                    .flex()
                    .justify_center()
                    .text_color(p.text)
                    .child(value),
            )
            .child(ui::button((id, 1usize), "+", false).on_click(
                cx.listener(move |this, _, _, cx| this.update_settings(|s| step(s, true), cx)),
            ))
    }

    pub(super) fn page_general(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.settings.general;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("General"), p))
            // the browser only runs for microsoft 365 and outlook.com, with only imap or
            // pop accounts these two rows did nothing
            .when(self.has_browser_account(), |d| {
                d.child(self.browser_row(p, cx))
                    .child(self.toggle("headless", tr!("Hidden browser"), Some(tr!("Only show the browser window when Microsoft asks you to sign in")), g.headless, |s| s.general.headless = !s.general.headless, p, cx))
            })
            .child(self.autostart_row(p, cx))
            .child(self.eml_default_row(p, cx))
            .child(self.toggle("start-min", tr!("Start minimized"), None, g.start_minimized, |s| s.general.start_minimized = !s.general.start_minimized, p, cx))
            .child(self.toggle("close-tray", tr!("Close to tray"), Some(tr!("The close button keeps Kopermail running in the system tray, Quit is in the tray menu")), g.close_to_tray, |s| s.general.close_to_tray = !s.general.close_to_tray, p, cx))
            .child(self.toggle("statistics", tr!("Statistics page"), Some(tr!("Statistics of your accounts and the cached mail, in the left bar. Off: no item and no counting")), g.statistics, |s| s.general.statistics = !s.general.statistics, p, cx))
            .when(self.has_m365(), |d| {
                d.child(self.toggle("presence", tr!("Teams presence"), Some(tr!("A coloured dot with the Teams status of colleagues and of yourself")), g.show_presence, |s| s.general.show_presence = !s.general.show_presence, p, cx))
            })
            .child(self.toggle("photos", tr!("Photos of people"), Some(tr!("The profile photo of senders and colleagues, else their initials. Kept encrypted in the cache so they show at once after a start")), g.show_photos, |s| s.general.show_photos = !s.general.show_photos, p, cx))
            .child(ui::row(
                tr!("Saved photos"),
                Some(tr!("Remove the photos kept on this computer for all accounts, they are asked again when needed")),
                gpui_kit::component::button::Button::new("photos-clear")
                    .label(tr!("Clear"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.clear_saved_photos(cx))),
                p,
            ))
            .child(self.proxy_rows(p, cx))
            .child(ui::row(
                tr!("Reset all settings"),
                Some(tr!("Every setting back to how it was. Your accounts, PIN, signatures, templates, trusted senders, assistants and keys stay")),
                gpui_kit::component::button::Button::new("settings-reset")
                    .label(tr!("Reset"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.ask_reset_settings(cx))),
                p,
            ))
    }

    fn ask_reset_settings(&mut self, cx: &mut Context<Self>) {
        self.ask(
            tr!("Reset all settings?"),
            tr!("Every setting goes back to its default. Your accounts, PIN and pattern, signatures, templates, trusted senders, assistants, MCP tokens and PGP keys stay."),
            tr!("Reset"),
            true,
            |s, cx| {
                let fresh = s.settings.reset_keeping_accounts();
                s.update_settings(move |st| *st = fresh, cx);
                s.notice = Some(tr!("Settings reset, your accounts are kept").into());
            },
            cx,
        );
    }

    pub(super) fn page_mail(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        let mut panes = div().flex().gap_1();
        for (i, pane) in ReadingPane::ALL.iter().copied().enumerate() {
            panes = panes.child(
                ui::segment(("pane", i), pane.label(), p, m.reading_pane == pane).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.mail.reading_pane = pane, cx)
                    }),
                ),
            );
        }
        // a choice, not a counter: right away or after a few seconds
        let mut mark = div().flex().flex_wrap().gap_1();
        for (i, v) in mark_read_values(m.mark_read_after_secs)
            .into_iter()
            .enumerate()
        {
            let label = if v == 0 {
                tr!("Right away").to_string()
            } else {
                tr!("After {v} s", v = v)
            };
            mark = mark.child(
                ui::segment(("mark-read", i), label, p, v == m.mark_read_after_secs).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.mail.mark_read_after_secs = v, cx)
                    }),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Reading & layout"), p))
            .child(ui::row(tr!("Reading pane"), None, panes, p))
            .child(ui::row(
                tr!("Mark as read"),
                Some(tr!("When a mail you open counts as read")),
                mark,
                p,
            ))
            .child(self.toggle(
                "conv",
                tr!("Group by conversation"),
                None,
                m.conversation_view,
                |s| s.mail.conversation_view = !s.mail.conversation_view,
                p,
                cx,
            ))
            .child(self.toggle(
                "focused-inbox",
                tr!("Focused Inbox"),
                Some(tr!("Focused and Other tabs in the inbox. Microsoft 365 sorts them on the server")),
                m.focused_inbox,
                |s| s.mail.focused_inbox = !s.mail.focused_inbox,
                p,
                cx,
            ))
            .children(self.local_focus_rows(p, cx))
            .child(
                ui::toggle_row(
                    "new-senders",
                    tr!("New senders apart"),
                    Some(tr!("Mail from someone this computer has no older mail of waits behind a line on top of the inbox, until you let the sender in or block them. After 30 days it comes in the inbox by itself. Not in All inboxes")),
                    m.hold_new_senders,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_new_senders(cx))),
            )
            .child(self.toggle(
                "junk-filter",
                tr!("Learning junk filter"),
                Some(tr!("For IMAP and POP accounts. Learns on this computer from the mail in Junk and the mail you read, and moves new mail that looks like junk to Junk. It starts after 20 mails of both kinds. Mail from people you know always stays")),
                m.junk_filter,
                |s| s.mail.junk_filter = !s.mail.junk_filter,
                p,
                cx,
            ))
            .child(
                ui::toggle_row(
                    "fold-quotes",
                    tr!("Fold the old mail under a reply"),
                    Some(tr!("A button with three dots shows it again")),
                    m.fold_quotes,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(|s| s.mail.fold_quotes = !s.mail.fold_quotes, cx);
                    this.redraw_mail(cx);
                })),
            )
            .child(self.toggle(
                "new-drawing",
                tr!("New drawing engine (experimental)"),
                Some(tr!("Shows mail faster and with less memory. Turn it off if a mail does not look right")),
                m.new_drawing,
                |s| s.mail.new_drawing = !s.mail.new_drawing,
                p,
                cx,
            ))
            .child(ui::row(
                tr!("Save attachments in"),
                None,
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(ui::path_text(
                        "download-dir",
                        &if self.demo {
                            // the demo shows no real home folder on screen
                            "/home/alex/Downloads".to_owned()
                        } else {
                            self.download_dir().display().to_string()
                        },
                        36,
                        p,
                    ))
                    .child(
                        ui::button("pick-download-dir", tr!("Choose..."), false)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_download_dir(cx))),
                    )
                    .child(
                        ui::button("default-download-dir", tr!("Default"), false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.update_settings(|s| s.mail.download_dir = None, cx)
                            }),
                        ),
                    ),
                p,
            ))
    }

    /// Writing and answering mail: html, receipts asked, undo send, spelling
    pub(super) fn page_compose(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Compose & reply"), p))
            .child(self.toggle(
                "compose-html",
                tr!("Write new mail as HTML"),
                Some(tr!("Bold, lists and links in new mail. Off sends plain text")),
                m.compose_html,
                |s| s.mail.compose_html = !s.mail.compose_html,
                p,
                cx,
            ))
            .child(self.toggle(
                "ask-receipt",
                tr!("Ask a read receipt on every mail"),
                Some(tr!("New mail starts with Request a read receipt on, you can still turn it off per mail")),
                m.ask_read_receipt,
                |s| s.mail.ask_read_receipt = !s.mail.ask_read_receipt,
                p,
                cx,
            ))
            .child(ui::row(
                tr!("Undo send"),
                Some(tr!("Sent mail waits this long so you can take it back")),
                self.choices(
                    "undo",
                    &[0, 5, 10, 30],
                    m.undo_send_secs,
                    |v| tr!("{secs} s", secs = v),
                    |s, v| s.mail.undo_send_secs = v,
                    p,
                    cx,
                ),
                p,
            ))
            .child(self.toggle(
                "spell-check",
                tr!("Check spelling"),
                Some(tr!("A red line under wrong words while you write. Get the languages you write in below.")),
                m.spell_check,
                |s| {
                    s.mail.spell_check = !s.mail.spell_check;
                    crate::spell::set_enabled(
                        s.mail.spell_check,
                        crate::spell::wanted(&s.mail.spell_languages),
                        s.mail.own_words.clone(),
                    );
                },
                p,
                cx,
            ))
            .when(m.spell_check, |d| d.child(self.dictionary_row(p, cx)))
            .child(self.toggle(
                "emoticons",
                tr!("Turn :) and friends into emoji"),
                Some(tr!("While you write, :) ;) :D :P <3 :o and the like become an emoji after a space. Ctrl+Z right after gives the text back.")),
                m.emoticons,
                |s| s.mail.emoticons = !s.mail.emoticons,
                p,
                cx,
            ))
            .when(dictate::AVAILABLE, |d| d.child(self.speech_rows(p, cx)))
    }

    /// The translate service, its key and the language
    pub(super) fn page_translate(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Translate"), p))
            .children(self.translate_rows(p, cx))
    }

    /// How often and how mail syncs
    pub(super) fn page_sync(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Sync"), p))
            .child(ui::row(
                tr!("Sync by itself"),
                Some(tr!("Minutes between syncs while signed in")),
                self.choices(
                    "sync-every",
                    &[0, 5, 15, 30, 60],
                    m.sync_every_mins,
                    |v| tr!("{n} min", n = v),
                    |s, v| s.mail.sync_every_mins = v,
                    p,
                    cx,
                ),
                p,
            ))
            .children(self.sync_extra_rows(p, cx))
    }

    /// The mail rows that are about privacy, under the privacy page: pictures from the
    /// internet, the trusted senders and the read receipts others ask
    pub(super) fn mail_privacy_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.settings.mail;
        let mut receipts = div().flex().flex_wrap().gap_1();
        for (i, v) in settings::ReceiptAnswer::ALL.into_iter().enumerate() {
            receipts = receipts.child(
                ui::segment(("receipts", i), v.label(), p, v == m.send_receipts).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.mail.send_receipts = v, cx)
                    }),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(ui::section_title(tr!("Mail"), p))
            .child(self.toggle(
                "remote-img",
                tr!("Always load pictures from the internet"),
                Some(tr!("Off: blocked until you click Show pictures, this stops tracking pixels")),
                m.load_remote_images,
                |s| s.mail.load_remote_images = !s.mail.load_remote_images,
                p,
                cx,
            ))
            .child(ui::row(
                tr!("Read receipts asked by others"),
                Some(tr!("Never sent for mail in Junk or from an unverified sender")),
                receipts,
                p,
            ))
            .when(!m.trusted_senders.is_empty(), |page| {
                let mut list = div().flex().flex_col().gap_1();
                for (i, addr) in m.trusted_senders.iter().enumerate() {
                    let a = addr.clone();
                    list = list.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(ui::caption(addr.clone(), p))
                            .child(ui::danger_button(("untrust", i), tr!("Remove")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let a = a.clone();
                                    this.update_settings(
                                        move |s| s.mail.trusted_senders.retain(|x| *x != a),
                                        cx,
                                    )
                                }),
                            )),
                    );
                }
                page.child(ui::row(
                    tr!("Pictures always load from"),
                    Some(tr!("Senders added with Always from this sender")),
                    list,
                    p,
                ))
            })
            .when(!m.verified_senders.is_empty(), |page| {
                let mut list = div().flex().flex_col().gap_1();
                for (i, addr) in m.verified_senders.iter().enumerate() {
                    let a = addr.clone();
                    list = list.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(ui::caption(addr.clone(), p))
                            .child(ui::danger_button(("unverify", i), tr!("Remove")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let a = a.clone();
                                    this.update_settings(
                                        move |s| s.mail.verified_senders.retain(|x| *x != a),
                                        cx,
                                    )
                                }),
                            )),
                    );
                }
                page.child(ui::row(
                    tr!("No unverified warning for"),
                    Some(tr!("Senders marked with Verify sender. A faked mail with their address is not warned for")),
                    list,
                    p,
                ))
            })
    }

    /// A row of chips for a few fixed values, 0 shows as Off.
    // the parts of one setting row, a struct would only move them
    #[allow(clippy::too_many_arguments)]
    pub(super) fn choices(
        &self,
        id: &'static str,
        values: &[u32],
        current: u32,
        label: fn(u32) -> String,
        set: fn(&mut settings::Settings, u32),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().gap_1();
        for (i, v) in values.iter().copied().enumerate() {
            let label = if v == 0 {
                tr!("Off").to_string()
            } else {
                label(v)
            };
            row = row.child(ui::segment((id, i), label, p, v == current).on_click(
                cx.listener(move |this, _, _, cx| this.update_settings(|s| set(s, v), cx)),
            ));
        }
        row
    }

    fn pick_download_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut dirs))) = rx.await
                && let Some(dir) = dirs.pop()
            {
                let _ = this.update(cx, |s, cx| {
                    s.update_settings(|st| st.mail.download_dir = Some(dir), cx)
                });
            }
        })
        .detach();
    }

    /// To Do, like the settings of to do on the web (the ones this app can follow).
    pub(super) fn page_todo(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let t = &self.settings.todo;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("To Do"), p))
            .child(self.toggle(
                "todo-confirm",
                tr!("Confirm before deleting"),
                Some(tr!("Ask first when a task is deleted")),
                t.confirm_delete,
                |s| s.todo.confirm_delete = !s.todo.confirm_delete,
                p,
                cx,
            ))
            .child(self.toggle(
                "todo-new-top",
                tr!("Add new tasks on top"),
                Some(tr!("Off: the newest at the bottom of the list")),
                t.new_on_top,
                |s| s.todo.new_on_top = !s.todo.new_on_top,
                p,
                cx,
            ))
            .child(self.toggle(
                "todo-star-top",
                tr!("Move starred tasks to the top"),
                None,
                t.starred_on_top,
                |s| s.todo.starred_on_top = !s.todo.starred_on_top,
                p,
                cx,
            ))
            .child(ui::section_title(tr!("Smart lists"), p))
            .child(self.toggle(
                "todo-smart-important",
                tr!("Important"),
                Some(tr!("The tasks with a star, from all lists")),
                t.show_important,
                |s| s.todo.show_important = !s.todo.show_important,
                p,
                cx,
            ))
            .child(self.toggle(
                "todo-smart-planned",
                tr!("Planned"),
                Some(tr!("The tasks with a due date, from all lists")),
                t.show_planned,
                |s| s.todo.show_planned = !s.todo.show_planned,
                p,
                cx,
            ))
    }

    /// Calendar: the working hours (shaded in the calendar, the span of the work week,
    /// what "find a free slot" keeps to) and the meetings of all accounts in one.
    pub(super) fn page_calendar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &self.settings.general;
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Calendar"), p))
            .child(self.work_hours_rows(p, cx))
            .when(self.has_accounts_to_combine(), |d| {
                d.child(self.toggle(
                    "combined-calendar",
                    tr!("All accounts in one calendar"),
                    Some(tr!("The meetings of every account together, each in its own colour")),
                    g.combined_calendar,
                    |s| s.general.combined_calendar = !s.general.combined_calendar,
                    p,
                    cx,
                ))
            })
            .child(self.teams_row(p, cx))
    }

    /// The caldav / carddav accounts and the one on this computer: accounts, so in the
    /// Accounts group now and not at the bottom of the calendar page
    pub(super) fn page_dav_accounts(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Calendar & contact accounts"), p))
            .child(self.dav_section(p, cx))
    }

    pub(super) fn page_regional(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let r = &self.settings.regional;
        let time = div()
            .flex()
            .gap_1()
            .child(
                ui::segment("t24", tr!("24 hour"), p, r.time_format == TimeFormat::H24).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.regional.time_format = TimeFormat::H24, cx)
                    }),
                ),
            )
            .child(
                ui::segment("t12", tr!("12 hour"), p, r.time_format == TimeFormat::H12).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.regional.time_format = TimeFormat::H12, cx)
                    }),
                ),
            );
        // in two rows when they dont fit next to the name
        let date = div().flex().flex_wrap().justify_end().gap_1().children(
            DateStyle::ALL.into_iter().map(|d| {
                ui::segment(d.example(), day_example(d), p, r.date_style == d).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.update_settings(|s| s.regional.date_style = d, cx)
                    },
                ))
            }),
        );
        let week = div()
            .flex()
            .gap_1()
            .child(
                ui::segment("mon", tr!("Monday"), p, r.week_start == WeekStart::Monday).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.regional.week_start = WeekStart::Monday, cx)
                    }),
                ),
            )
            .child(
                ui::segment("sun", tr!("Sunday"), p, r.week_start == WeekStart::Sunday).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.update_settings(|s| s.regional.week_start = WeekStart::Sunday, cx)
                    }),
                ),
            );
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Regional"), p))
            .child(self.language_row(p))
            .child(ui::row(tr!("Time format"), None, time, p))
            .child(ui::row(
                tr!("Date format"),
                Some(tr!("How a day is written in the mail list, the reading pane, the calendar and templates")),
                date,
                p,
            ))
            .child(ui::row(tr!("Week starts on"), None, week, p))

    }
}

/// The day of the buttons in the language of the screen: 29 nov 2026, 29. Nov 2026.
fn day_example(style: DateStyle) -> String {
    chrono::NaiveDate::from_ymd_opt(2026, 11, 29)
        .map(|d| d.format_localized(lang::date(style.pattern()), lang::locale()).to_string())
        .unwrap_or_else(|| style.example().to_owned())
}

/// the seconds offered for "Mark as read", the current one stays in when it is another
fn mark_read_values(current: u32) -> Vec<u32> {
    let mut v: Vec<u32> = [0, 1, 3, 5, 10]
        .into_iter()
        .filter(|s| *s <= MAX_MARK_READ_SECS)
        .collect();
    if current <= MAX_MARK_READ_SECS && !v.contains(&current) {
        v.push(current);
        v.sort_unstable();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::mark_read_values;

    #[test]
    fn mark_read_presets() {
        assert_eq!(mark_read_values(0), vec![0, 1, 3, 5, 10]);
    }

    #[test]
    fn mark_read_keeps_a_custom_value() {
        assert_eq!(mark_read_values(7), vec![0, 1, 3, 5, 7, 10]);
    }
}
