// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Settings > Mail, under Sync by itself: the interval per account group (only with
//! groups) and the quick inbox check.

use lang::tr;
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::*};
use settings::SYNC_CHOICES;

use crate::state::Shell;
use crate::theme::Palette;
use crate::ui;

fn mins_label(v: u32) -> String {
    if v == 0 {
        tr!("Off").into()
    } else {
        tr!("{n} min", n = v)
    }
}

impl Shell {
    /// One row per group, then the inbox check. Without groups only the inbox check.
    pub(super) fn sync_extra_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows: Vec<Div> = self
            .settings
            .account_groups
            .groups
            .iter()
            .enumerate()
            .map(|(k, g)| self.group_sync_row(k, &g.id, &g.name, g.sync_every_mins, p, cx))
            .collect();
        rows.push(self.inbox_check_row(p, cx));
        rows.push(div().child(self.toggle(
            "fetch-ahead",
            tr!("Download mail ahead for work accounts"),
            Some(
                tr!("Mail opens faster, and more of it is there offline. Some companies lock an account that \
                 downloads a lot of mail, so ask your IT department first. Off: Kopermail only gets the inbox \
                 list and what you open, without small pictures in the list or reactions on sent mail. \
                 Folders you keep offline are still downloaded"),
            ),
            self.settings.mail.fetch_ahead,
            |s| s.mail.fetch_ahead = !s.mail.fetch_ahead,
            p,
            cx,
        )));
        // idle is imap only, without an imap account the switch did nothing
        if self.has_imap() {
            rows.push(self.push_row(p, cx));
        }
        rows
    }

    fn group_sync_row(
        &self,
        k: usize,
        id: &str,
        name: &str,
        now: Option<u32>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        // None is "Same", the general setting
        let picks = std::iter::once(None).chain(SYNC_CHOICES.iter().copied().map(Some));
        let mut seg = div().flex().gap_1();
        for (i, v) in picks.enumerate() {
            let label = v.map_or_else(|| tr!("Same").to_owned(), mins_label);
            let gid = id.to_owned();
            seg = seg.child(
                ui::segment(
                    SharedString::from(format!("group-sync-{k}-{i}")),
                    label,
                    p,
                    v == now,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let gid = gid.clone();
                    this.update_settings(
                        move |s| {
                            s.account_groups = s.account_groups.with_sync_every(&gid, v);
                        },
                        cx,
                    )
                })),
            );
        }
        // say what Same is now, else you have to scroll up to see it
        let desc = tr!(
            "The accounts in this group. Same follows Sync by itself ({time})",
            time = mins_label(self.settings.mail.sync_every_mins)
        );
        ui::row(tr!("Sync {name}", name = name), Some(&desc), seg, p)
    }

    /// IMAP IDLE: the server says when a mail comes in, no waiting on the timer
    fn push_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div().child(
            ui::toggle_row(
                "push-imap-idle",
                tr!("Push new mail (IMAP IDLE)"),
                Some(
                    tr!("IMAP accounts: one extra connection waits on the Inbox and new mail \
                     shows at once. Servers without IDLE keep the timed checks."),
                ),
                self.settings.push.imap_idle,
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.update_settings(|s| s.push.imap_idle = !s.push.imap_idle, cx);
                this.push_apply(cx);
            })),
        )
    }

    fn inbox_check_row(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let choices = self.settings.inbox_check_choices();
        let now = self.settings.mail.inbox_check_mins;
        let hint = if choices.len() > 1 {
            tr!("Only the newest mail of the inbox, between the syncs")
        } else {
            tr!("Turn on Sync by itself first, the check is always shorter")
        };
        let mut seg = div().flex().gap_1();
        for (i, v) in choices.into_iter().enumerate() {
            seg = seg.child(
                ui::segment(("inbox-check", i), mins_label(v), p, v == now).on_click(cx.listener(
                    move |this, _, _, cx| this.update_settings(|s| s.mail.inbox_check_mins = v, cx),
                )),
            );
        }
        ui::row(tr!("Check the inbox every"), Some(hint), seg, p)
    }
}
