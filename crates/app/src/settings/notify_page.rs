// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Notifications: new mail popups, the sound and the meeting reminders.

use gpui::{Context, Div, ParentElement, Styled, div, prelude::*};

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

impl Shell {
    pub(super) fn page_notifications(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let n = &self.settings.notifications;
        div()
            .flex()
            .flex_col()
            .child(ui::heading("Notifications", p))
            .child(self.toggle(
                "notif-on",
                "Desktop notifications",
                Some("For new mail in the inbox"),
                n.enabled,
                |s| s.notifications.enabled = !s.notifications.enabled,
                p,
                cx,
            ))
            .child(self.toggle(
                "notif-in-app",
                "Show in the app",
                Some("A small card at the top right of the window for new mail and meetings"),
                n.in_app,
                |s| s.notifications.in_app = !s.notifications.in_app,
                p,
                cx,
            ))
            .child(self.toggle(
                "notif-sound",
                "Play a sound",
                Some("A short sound for new mail and reminders"),
                n.sound,
                |s| s.notifications.sound = !s.notifications.sound,
                p,
                cx,
            ))
            .when(n.sound, |d| {
                d.child(ui::row(
                    "Sound",
                    Some("A click plays it"),
                    self.sound_chips(p, cx),
                    p,
                ))
            })
            .child(self.toggle(
                "notif-preview",
                "Show sender and subject",
                Some("Turn off when you share your screen a lot"),
                n.show_preview,
                |s| s.notifications.show_preview = !s.notifications.show_preview,
                p,
                cx,
            ))
            .child(self.toggle(
                "notif-badge",
                "Unread count on the app icon",
                Some("In the task bar or dock, for the inboxes of all accounts. Only on desktops that can show it"),
                n.badge,
                |s| s.notifications.badge = !s.notifications.badge,
                p,
                cx,
            ))
            .child(self.toggle(
                "notif-invites",
                "Pop up new meeting invites",
                Some("Answer a new invite right away: Accept, Tentative or Decline"),
                n.invite_popups,
                |s| s.notifications.invite_popups = !s.notifications.invite_popups,
                p,
                cx,
            ))
            .child(self.toggle(
                "notif-remind",
                "Meeting reminders",
                Some("A card before a meeting starts, with Snooze and Join"),
                n.meeting_reminders,
                |s| s.notifications.meeting_reminders = !s.notifications.meeting_reminders,
                p,
                cx,
            ))
            .when(n.meeting_reminders, |d| d.child(self.reminder_rows(p, cx)))
            .child(self.popup_time_row(p, cx))
    }

    /// how long the popups of new mail and new invites stay
    fn popup_time_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = self.settings.notifications.popup_secs;
        let mut chips = div().flex().flex_wrap().gap_1();
        for (i, secs) in settings::POPUP_SECS_CHOICES.iter().copied().enumerate() {
            let label = if secs == 0 {
                "Until closed".to_owned()
            } else {
                format!("{secs} s")
            };
            chips = chips.child(
                ui::segment(("popup-secs", i), label, p, now == secs).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.update_settings(|s| s.notifications.popup_secs = secs, cx)
                    },
                )),
            );
        }
        ui::row(
            "Popups go away after",
            Some("New mail and new invites. Meeting reminders stay until you answer them"),
            chips,
            p,
        )
    }

    /// lead time and repeats of the meeting reminders, as chips
    fn reminder_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let n = &self.settings.notifications;
        let mut before = div().flex().flex_wrap().gap_1();
        for (i, m) in settings::REMIND_BEFORE_CHOICES.iter().copied().enumerate() {
            let label = if m == 0 {
                "At start".to_owned()
            } else {
                format!("{m} min")
            };
            before = before.child(
                ui::segment(("remind-before", i), label, p, n.remind_before_mins == m).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.notifications.remind_before_mins = m, cx)
                    }),
                ),
            );
        }
        let mut repeat = div().flex().flex_wrap().gap_1();
        for (i, c) in settings::REMIND_REPEAT_CHOICES.iter().copied().enumerate() {
            let label = match c {
                0 => "Never".to_owned(),
                1 => "Once".to_owned(),
                _ => format!("{c} times"),
            };
            repeat = repeat.child(
                ui::segment(("remind-repeat", i), label, p, n.remind_repeat == c).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(|s| s.notifications.remind_repeat = c, cx)
                    }),
                ),
            );
        }
        let mut every = div().flex().flex_wrap().gap_1();
        for (i, m) in settings::REMIND_EVERY_CHOICES.iter().copied().enumerate() {
            every = every.child(
                ui::segment(
                    ("remind-every", i),
                    format!("{m} min"),
                    p,
                    n.remind_every_mins == m,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_settings(|s| s.notifications.remind_every_mins = m, cx)
                })),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(ui::row("Remind me before a meeting", None, before, p))
            .child(ui::row(
                "Remind again if not answered",
                Some("Until you close it, snooze it or join"),
                repeat,
                p,
            ))
            .when(n.remind_repeat > 0, |d| {
                d.child(ui::row("Time between reminders", None, every, p))
            })
    }

    /// The sounds as chips, a click picks one and plays it once.
    fn sound_chips(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = self.settings.notifications.sound_name.clone();
        settings::SOUND_CHOICES.iter().enumerate().fold(
            div().flex().flex_wrap().gap_1(),
            |row, (i, (name, label))| {
                let name = *name;
                row.child(
                    ui::segment(("notif-sound-pick", i), *label, p, now == name).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.update_settings(|s| s.notifications.sound_name = name.into(), cx);
                            crate::bell::play_sound(name);
                        }),
                    ),
                )
            },
        )
    }
}
