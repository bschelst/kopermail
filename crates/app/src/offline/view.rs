// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The offline mark on a folder row and the list on Settings > Storage.

use lang::tr;
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex};

use super::thousands;
use crate::state::Shell;
use crate::theme::Palette;

/// The tooltip of the mark: how far it is.
pub(crate) fn badge_tip(progress: Option<(u64, u64, u64, bool)>, online: bool) -> String {
    match progress {
        None => tr!("Available offline").into(),
        Some((ready, total, _, _)) if total > 0 && ready >= total => tr!(
            "Available offline: all {total} mails are on this computer",
            total = thousands(total)
        ),
        Some((ready, total, _, running)) => {
            let how = if running {
                tr!("the rest comes in the background")
            } else if online {
                tr!("the rest comes with the next sync")
            } else {
                tr!("the rest comes when you are online again")
            };
            tr!(
                "Available offline: {ready} of {total} mails ready, {how}",
                ready = thousands(ready),
                total = thousands(total),
                how = how
            )
        }
    }
}

/// the reason in the tooltip is cut after this many characters
const REASON_CHARS: usize = 160;

/// The tooltip when the last fill stopped on a error: what is there, why it stopped
/// and when it goes on. The error text is cut, a devtools error can be long
pub(crate) fn badge_error_tip(progress: Option<(u64, u64, u64, bool)>, error: &str, online: bool) -> String {
    let (ready, total) = progress.map_or((0, 0), |(r, t, _, _)| (r, t));
    let when = if online {
        tr!("it tries again with the next sync")
    } else {
        tr!("it tries again when you are online")
    };
    // one line and cut, a devtools error is long and has a chain of causes
    let line = error.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = if line.chars().count() > REASON_CHARS {
        format!("{}...", line.chars().take(REASON_CHARS).collect::<String>())
    } else {
        line
    };
    tr!(
        "Available offline: {ready} of {total} mails ready. The download stopped, {when}. Reason: {why}",
        ready = thousands(ready),
        total = thousands(total),
        when = when,
        why = why
    )
}

/// How far, as "33%" (never 100% before it is all there).
pub(crate) fn percent(ready: u64, total: u64) -> String {
    if total == 0 {
        return "0%".into();
    }
    let p = (ready.saturating_mul(100) / total).min(if ready < total { 99 } else { 100 });
    format!("{p}%")
}

impl Shell {
    /// The mark of an offline folder next to its count: an icon, and "33%" while it
    /// fills (the tooltip has "1,240 of 3,800").
    pub(crate) fn offline_badge(&self, account: &str, folder: &str, p: &Palette) -> Option<Div> {
        if !self.is_offline(account, folder) {
            return None;
        }
        let progress = self.offline_progress(account, folder);
        let filling = progress.filter(|(ready, total, _, _)| ready < total);
        let online = if account == self.active_id {
            self.handle.is_some()
        } else {
            self.others
                .iter()
                .any(|o| o.id == account && o.handle.is_some())
        };
        // a fill that stopped on a error: warning color and icon, the reason in the tip
        let failed = self
            .offline_error(account, folder)
            .filter(|_| !progress.is_some_and(|(_, _, _, running)| running));
        let tip = match &failed {
            Some(e) => badge_error_tip(progress, e, online),
            None => badge_tip(progress, online),
        };
        let color = match (&failed, &filling) {
            (Some(_), _) => p.warning,
            (None, Some(_)) => p.accent,
            (None, None) => p.muted,
        };
        let icon = match (&failed, &filling) {
            (Some(_), _) => IconName::TriangleAlert,
            (None, Some(_)) => IconName::CloudDownload,
            (None, None) => IconName::HardDriveDownload,
        };
        let id = SharedString::from(format!("offline-{account}-{folder}"));
        Some(
            div().child(
                h_flex()
                    .id(id)
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(color)
                    // short in the row, the numbers are in the tooltip
                    .children(filling.map(|(ready, total, _, _)| percent(ready, total)))
                    .child(
                        gpui_kit::component::Icon::new(icon).size(px(13.)),
                    )
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    }),
            ),
        )
    }

    /// Settings > Storage: the offline folders of all accounts, with a button to stop.
    pub(crate) fn offline_storage_list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let list = self.settings.storage.offline_folders.clone();
        let accounts = self.settings.storage.offline_accounts.clone();
        let mut col = v_flex().gap_1();
        for (i, a) in accounts.iter().enumerate() {
            col = col.child(self.offline_account_row(i, a, p, cx));
        }
        if list.is_empty() && !accounts.is_empty() {
            return col;
        }
        if list.is_empty() {
            return col.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("None yet. Right-click a folder and pick \"Available offline\".")),
            );
        }
        for (i, f) in list.into_iter().enumerate() {
            let name = self
                .folder_of(&f.account, &f.folder)
                .map(|x| x.name)
                .unwrap_or_else(|| tr!("A folder that is gone").into());
            let account = self
                .custom_label(&f.account)
                .or_else(|| self.account_address(&f.account))
                .unwrap_or_else(|| self.account_name(&f.account));
            let facts = match self.offline_progress(&f.account, &f.folder) {
                Some((ready, total, bytes, _)) => tr!(
                    "{ready} of {total} mails, {size}",
                    ready = thousands(ready),
                    total = thousands(total),
                    size = crate::settings::human_size(bytes)
                ),
                None => tr!("Not counted yet").into(),
            };
            let (a, id) = (f.account.clone(), f.folder.clone());
            col = col.child(
                h_flex()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(gpui_kit::component::Icon::new(IconName::HardDriveDownload)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(format!("{account} · {facts}")),
                            ),
                    )
                    .child(
                        Button::new(("offline-off", i))
                            .label(tr!("Turn off"))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_offline(a.clone(), id.clone(), cx)
                            })),
                    ),
            );
        }
        col
    }

    /// A whole account in the list: name, how many folders, a button to stop.
    fn offline_account_row(&self, i: usize, account: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let name = self
            .custom_label(account)
            .or_else(|| self.account_address(account))
            .unwrap_or_else(|| self.account_name(account));
        let folders = self.offline_folder_ids(account).len();
        let a = account.to_owned();
        h_flex()
            .gap_3()
            .py_1()
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .text_color(p.muted)
                    .child(gpui_kit::component::Icon::new(IconName::HardDriveDownload)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_sm().child(name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(tr!("Whole account · {n} folders", n = thousands(folders as u64))),
                    ),
            )
            .child(
                Button::new(("offline-acct-off", i))
                    .label(tr!("Turn off"))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_account_offline(a.clone(), cx)
                    })),
            )
    }

    /// The address of an account, for the list above.
    fn account_address(&self, id: &str) -> Option<String> {
        if id == self.active_id {
            return self.account.as_ref().map(|a| a.1.clone());
        }
        self.others
            .iter()
            .find(|o| o.id == id)
            .map(|o| o.address.clone())
            .filter(|a| !a.is_empty())
    }

    /// The list counted again (the page opens). A folder that fills already goes on.
    pub(crate) fn count_offline_folders(&mut self, cx: &mut Context<Self>) {
        for f in self.settings.storage.offline_folders.clone() {
            self.start_offline_fill(&f.account, &f.folder, cx);
        }
        for a in self.settings.storage.offline_accounts.clone() {
            self.fill_offline_folders(&a, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_never_full_too_early() {
        assert_eq!(percent(1240, 3800), "32%");
        assert_eq!(percent(3799, 3800), "99%");
        assert_eq!(percent(3800, 3800), "100%");
        assert_eq!(percent(0, 0), "0%");
    }

    #[test]
    fn tooltip_says_how_far() {
        assert_eq!(badge_tip(None, true), "Available offline");
        assert!(badge_tip(Some((3800, 3800, 0, false)), true).contains("all 3,800"));
        let t = badge_tip(Some((1240, 3800, 0, true)), true);
        assert!(t.contains("1,240 of 3,800"));
        assert!(t.contains("background"));
        assert!(badge_tip(Some((1, 2, 0, false)), false).contains("online again"));
    }

    #[test]
    fn stopped_fill_says_why_and_when_again() {
        let long = "x".repeat(500);
        let t = badge_error_tip(Some((0, 1636, 0, false)), &long, true);
        assert!(t.contains("0 of 1,636"));
        assert!(t.contains("next sync"));
        let why = t.split("Reason: ").nth(1).unwrap_or_default();
        assert_eq!(why.chars().count(), REASON_CHARS + 3, "reason is cut with ...");
        assert!(why.ends_with("..."));
        let lines = badge_error_tip(None, "first\n  caused by: second", true);
        assert!(lines.ends_with("Reason: first caused by: second"));
        assert!(badge_error_tip(None, "gone", false).contains("when you are online"));
    }
}
