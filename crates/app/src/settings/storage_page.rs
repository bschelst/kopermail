// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The Storage group of the settings: Disk usage, Kept offline and Clean up, each page
//! in small blocks with a title and one line that says what the block is for.

use lang::{tr, trc};
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, Div, FontWeight, ParentElement, SharedString, Styled, div, px, relative};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use settings::{MAX_CACHED_BODIES, MAX_SYNC_DAYS, MIN_CACHED_BODIES, MIN_SYNC_DAYS};

use crate::state::Shell;
use crate::storage::AccountSize;
use crate::theme::Palette;
use crate::ui;
use crate::ui::share;

/// the name column of the per account list
const NAME_W: f32 = 240.;
const VALUE_W: f32 = 90.;

/// 1536 bytes -> "1.5 KB"
pub(crate) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        lang::number(format!("{value:.1} {}", UNITS[unit]))
    }
}

/// The next number for + and −: small steps for a small number, bigger ones later, and
/// always on a round one. With 500 each time 100 went to 600.
fn next_count(v: u32, up: bool) -> u32 {
    // going down from 1000 takes the small step again
    let step = match if up { v } else { v.saturating_sub(1) } {
        0..1_000 => 100,
        1_000..5_000 => 500,
        5_000..10_000 => 1_000,
        _ => 5_000,
    };
    let next = if up { v / step * step + step } else { v.saturating_sub(1) / step * step };
    next.clamp(MIN_CACHED_BODIES, MAX_CACHED_BODIES)
}

/// a block of a storage page: its title and one line what it is for
fn block(title: &str, explain: &str, p: &Palette) -> Div {
    ui::section_title_with(title.to_owned(), explain.to_owned(), p)
}

/// one account of the disk usage list: name, a bar against the biggest, the size
fn size_row(a: &AccountSize, biggest: u64, clear: Button, p: &Palette) -> Div {
    let all = a.total();
    let rest = all.saturating_sub(a.texts).saturating_sub(a.files);
    let name = v_flex()
        .w(crate::theme::spx(NAME_W))
        .flex_none()
        .min_w_0()
        .child(
            div()
                .text_sm()
                .text_color(p.text)
                .truncate()
                .child(a.label.clone()),
        )
        .children((!a.address.is_empty() && a.address != a.label).then(|| {
            div()
                .text_xs()
                .text_color(p.muted)
                .truncate()
                .child(a.address.clone())
        }));
    let value = if a.failed {
        tr!("not readable").to_owned()
    } else {
        human_size(all)
    };
    let bar = h_flex()
        .h(px(8.))
        .w(relative(share(all, biggest)))
        .rounded_sm()
        .overflow_hidden()
        .child(div().h_full().w(relative(share(a.texts, all))).bg(p.accent))
        .child(
            div()
                .h_full()
                .w(relative(share(a.files, all)))
                .bg(p.warning),
        )
        // grey like on the Statistics page, a light accent looked like "Full texts"
        .child(
            div()
                .h_full()
                .w(relative(share(rest, all)))
                .bg(p.muted.opacity(0.7)),
        );
    h_flex()
        .gap_4()
        .py_2()
        .items_center()
        .border_b_1()
        .border_color(p.border)
        .child(name)
        .child(div().flex_1().min_w_0().child(bar))
        .child(
            div()
                .w(crate::theme::spx(VALUE_W))
                .flex_none()
                .text_right()
                .text_sm()
                .text_color(if a.failed { p.muted } else { p.text })
                .child(value),
        )
        .child(clear)
}

impl Shell {
    fn account_sizes_list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(list) = &self.account_sizes else {
            return div().py_3().child(ui::busy(tr!("Counting..."), p));
        };
        let biggest = list.iter().map(AccountSize::total).max().unwrap_or(0);
        let total: u64 = list.iter().map(AccountSize::total).sum();
        let key = |c: gpui::Hsla, t: &str| {
            h_flex()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(p.muted)
                .child(div().size(px(8.)).rounded_sm().bg(c))
                .child(t.to_owned())
        };
        v_flex()
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .pt_2()
                    .child(key(p.accent, tr!("Full texts")))
                    .child(key(p.warning, tr!("Offline files")))
                    .child(key(p.muted.opacity(0.7), tr!("Mail list and index"))),
            )
            .children(list.iter().enumerate().map(|(i, a)| {
                let one = a.clone();
                let clear = Button::new(("clear-account", i))
                    .label(tr!("Clear"))
                    .small()
                    .outline()
                    .disabled(a.failed)
                    .tooltip(tr!("Remove the cached mail of this account from this computer"))
                    .on_click(cx.listener(move |this, _, _, cx| this.ask_clear_account(&one, cx)));
                size_row(a, biggest, clear, p)
            }))
            .child(
                h_flex()
                    .pt_3()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!("Total")),
                    )
                    .child(
                        div()
                            .w(crate::theme::spx(VALUE_W))
                            .text_right()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(human_size(total)),
                    ),
            )
    }

    /// Settings > Disk usage: what every account takes, and the cache file itself.
    pub(super) fn page_storage(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let info = &self.cache_info;
        let protection = div()
            .text_sm()
            // the demo has no file at all, that is no warning
            .text_color(if !self.demo && (info.key_in_file || !info.encrypted) {
                p.danger
            } else {
                p.muted
            })
            .child(SharedString::from(info.note.clone()));
        let usage = match &self.storage_stats {
            Some(s) => tr!(
                "{size} on disk, {folders} folders, {messages} messages, {texts} full texts",
                size = human_size(s.bytes),
                folders = s.folders,
                messages = s.messages,
                texts = s.bodies
            ),
            None => tr!("Counting...").to_string(),
        };
        let folder = self
            .paths
            .database
            .parent()
            .map(|d| d.to_path_buf())
            .unwrap_or_default();
        let shown = folder.display().to_string();
        let open = Button::new("open-cache-dir")
            .label(tr!("Open folder"))
            .small()
            .outline()
            .on_click(cx.listener(move |_, _, _, cx| {
                // the file manager of the system, also on windows
                cx.open_with_system(&folder);
            }));
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Disk usage"), p))
            .when(!self.no_account(), |d| {
                d.child(block(
                    tr!("Per account"),
                    tr!("What each account keeps on this computer, the biggest first."),
                    p,
                ).pt_2())
                .child(self.account_sizes_list(p, cx))
            })
            .child(if self.no_account() {
                block(tr!("Mail cache"), tr!("Where the mail of your accounts is kept. Empty, there is no account yet."), p)
            } else {
                block(tr!("Cache of this account"), tr!("The local mail cache of the open account and where it is."), p)
            })
            .child(ui::row(tr!("Mail cache"), None, protection, p))
            .child(ui::row(
                tr!("In use"),
                None,
                div().text_sm().text_color(p.muted).child(usage),
                p,
            ))
            .child(ui::row(tr!("Location"), Some(&shown), open, p))
            .child(block(
                tr!("Backup"),
                tr!("Settings and accounts in one file, to move to another computer or keep safe."),
                p,
            ))
            .child(self.backup_rows(p, cx))
    }

    /// Settings > Kept offline: what stays readable without a connection.
    pub(super) fn page_storage_offline(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let st = &self.settings.storage;
        let bodies = self.stepper(
            "max-bodies",
            st.max_cached_bodies.to_string(),
            |s, up| {
                s.storage.max_cached_bodies = next_count(s.storage.max_cached_bodies, up);
            },
            p,
            cx,
        );
        let attach = self.stepper(
            "offline-attach",
            format!("{} MB", st.offline_attachment_mb),
            |s, up| {
                let v = s.storage.offline_attachment_mb;
                s.storage.offline_attachment_mb = if up {
                    v.saturating_add(1).min(settings::MAX_OFFLINE_ATTACH_MB)
                } else {
                    v.saturating_sub(1)
                };
            },
            p,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Kept offline"), p))
            .child(block(
                tr!("Opened mails"),
                tr!("Mails you opened keep their whole text, so they open again without a connection."),
                p,
            ))
            .child(ui::row(
                tr!("Full texts kept"),
                Some(&tr!(
                    "The newest win, {min} to {max}",
                    min = crate::views::stats_card::group(u64::from(MIN_CACHED_BODIES)),
                    max = crate::views::stats_card::group(u64::from(MAX_CACHED_BODIES))
                )),
                bodies,
                p,
            ))
            .child(block(
                tr!("Offline folders and accounts"),
                tr!("Folders and whole accounts kept complete on this computer, with their files."),
                p,
            ))
            .child(ui::row(
                tr!("Attachments up to"),
                Some(tr!("Files of offline mail up to this size are kept too, 0 keeps none")),
                attach,
                p,
            ))
            .child(div().pt_2().pb_4().child(self.offline_storage_list(p, cx)))
    }

    /// Settings > Clean up: the keep period, the cleanup after a sync and the buttons.
    pub(super) fn page_storage_cleanup(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let st = &self.settings.storage;
        let days = self.stepper(
            "keep-days",
            tr!("{n} days", n = self.settings.mail.sync_days),
            |s, up| {
                let v = s.mail.sync_days;
                s.mail.sync_days = if up {
                    v.saturating_add(7)
                } else {
                    v.saturating_sub(7)
                };
            },
            p,
            cx,
        );
        let actions = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(
                Button::new("cleanup-now")
                    .label(tr!("Clean up now"))
                    .small()
                    .danger().outline()
                    .on_click(cx.listener(|this, _, _, cx| this.cleanup_now(cx))),
            )
            .child(
                Button::new("compact-now")
                    .label(trc!("make the cache smaller|Compact"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.compact_now(cx))),
            );
        // the one that removes everything sits in a block of its own
        let clear = Button::new("clear-cache")
            .label(tr!("Clear cache"))
            .small()
            .danger().outline()
            .on_click(cx.listener(|this, _, _, cx| this.ask_clear_cache(cx)));
        div()
            .flex()
            .flex_col()
            .child(ui::heading(tr!("Clean up"), p))
            .child(block(
                tr!("Keep period"),
                tr!("Mail older than this leaves the cache, offline folders stay whole."),
                p,
            ).pt_2())
            .child(ui::row(
                tr!("Keep mail for"),
                Some(&tr!("{min} to {max} days", min = MIN_SYNC_DAYS, max = MAX_SYNC_DAYS)),
                days,
                p,
            ))
            .child(block(
                tr!("After every sync"),
                tr!("What happens by itself once a sync is done."),
                p,
            ))
            .child(self.toggle(
                "auto-cleanup",
                tr!("Clean up after every sync"),
                Some(
                    tr!("Removes mail past the keep period and extra full texts, offline folders stay"),
                ),
                st.auto_cleanup,
                |s| s.storage.auto_cleanup = !s.storage.auto_cleanup,
                p,
                cx,
            ))
            .child(self.toggle(
                "compact-after",
                tr!("Compact after cleanup"),
                Some(tr!("Gives the freed space back to the disk, takes a moment on a big cache")),
                st.compact_after_cleanup,
                |s| s.storage.compact_after_cleanup = !s.storage.compact_after_cleanup,
                p,
                cx,
            ))
            .child(block(
                tr!("Clean up now"),
                tr!("Frees space by hand, nothing you still keep goes."),
                p,
            ))
            .child(ui::row(
                tr!("Maintenance"),
                Some(tr!("Clean up and compact the cache")),
                actions,
                p,
            ))
            .child(block(
                tr!("Danger zone"),
                tr!("Starts the cache over, the next sync downloads the mail again."),
                p,
            ))
            .child(ui::row(
                tr!("Clear cache"),
                Some(tr!("Removes all mail cached on this computer. Asks first.")),
                clear,
                p,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{human_size, share};

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn share_is_safe() {
        assert_eq!(share(1, 0), 0.);
        assert_eq!(share(3, 4), 0.75);
        assert_eq!(share(9, 4), 1.);
    }
}

#[cfg(test)]
mod count_tests {
    use super::*;

    #[test]
    fn the_steps_grow_with_the_number_and_go_back_the_same_way() {
        let mut v = MIN_CACHED_BODIES;
        let mut seen = vec![v];
        while v < MAX_CACHED_BODIES {
            v = next_count(v, true);
            seen.push(v);
        }
        assert_eq!(seen[..4], [100, 200, 300, 400]);
        assert!(seen.contains(&1_500) && seen.contains(&6_000) && seen.contains(&15_000));
        let mut back = vec![v];
        while v > MIN_CACHED_BODIES {
            v = next_count(v, false);
            back.push(v);
        }
        back.reverse();
        assert_eq!(seen, back);
        // a odd number from an old settings file goes to a round one
        assert_eq!((next_count(550, true), next_count(550, false)), (600, 500));
        assert_eq!(next_count(MAX_CACHED_BODIES, true), MAX_CACHED_BODIES);
        assert_eq!(next_count(MIN_CACHED_BODIES, false), MIN_CACHED_BODIES);
    }
}
