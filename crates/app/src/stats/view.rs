// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The layout of the statistics page: one big number on top with the smaller ones
//! next to it, the donuts over all accounts, a part per account and the graphs over
//! the cached mail. Few boxes: space and type sizes make the order. Everything wraps,
//! so it works from a small window up.

use lang::{tr, trn};
use chrono::{Local, TimeZone as _};
use gpui::{
    App, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};

use super::charts::{self, BarRow};
use super::pie::{self, Donut, Slice};
use super::{AccountStats, DAYS, StatsData, count_text};
use crate::ribbon::{self, PageGroup};
use crate::settings::human_size;
use crate::state::Shell;
use crate::theme::Palette;

/// what a number shows when the server does not give it
pub fn not_known() -> &'static str {
    tr!("not known")
}
/// the column charts are this high
const CHART_H: f32 = 150.;
/// a label in the account picker of the graphs is cut after this
const SCOPE_CHARS: usize = 28;
/// the big number on top
const HERO_PX: f32 = 60.;
/// the donuts over all accounts, and the smaller ones per account
pub(super) const DONUT_BIG: f32 = 156.;
pub(super) const DONUT_SMALL: f32 = 148.;
/// the graphs of the cached mail: two next to each other on a wide window
const GRAPH_W: f32 = 480.;
/// the donuts over all accounts: three next to each other
/// and the three columns of an account use the same, so all share one grid
pub(super) const DONUT_CARD_W: f32 = 380.;
pub(super) const DONUT_CARD_MAX: f32 = 470.;

pub(super) fn mails(n: u64) -> String {
    trn!(n as usize, "{count} mail", "{count} mails", count = count_text(n))
}

fn accounts(n: usize) -> String {
    trn!(n, "{count} account", "{count} accounts", count = count_text(n as u64))
}

/// "42%" of a part, "" when the whole is 0
pub(super) fn pct(part: u64, whole: u64) -> String {
    if whole == 0 {
        return String::new();
    }
    let p = part as f64 * 100. / whole as f64;
    if p > 0. && p < 1. {
        "<1%".into()
    } else {
        format!("{}%", p.round().min(100.))
    }
}

/// The line under the big number: in how many accounts, and which one gave no count.
pub(super) fn hero_line(accts: &[AccountStats]) -> String {
    let unknown: Vec<&AccountStats> = accts.iter().filter(|a| a.server_total().is_none()).collect();
    let known = accts.len() - unknown.len();
    // one account is one server, more accounts are more servers
    let place = if known > 1 {
        tr!("on the servers, in {accounts}", accounts = accounts(known))
    } else {
        tr!("on the server, in {accounts}", accounts = accounts(known))
    };
    match unknown.as_slice() {
        [] => place,
        _ if known == 0 => tr!("on the server: the servers gave no count yet").to_owned(),
        [a] => tr!("{place}. {who} gave no count yet", place = place, who = a.label),
        many => tr!("{place}. {who} gave no count yet", place = place, who = accounts(many.len())),
    }
}

/// "Top 9 senders": named by the rows there are, not by the most there could be
pub(super) fn senders_title(n: usize) -> String {
    match n {
        1 => tr!("Top sender").to_owned(),
        n => tr!("Top {n} senders", n = n),
    }
}

/// the folder bars: "Biggest 10 folders" only when more are left out
pub(super) fn folders_title(shown: usize, more: bool) -> String {
    if more {
        tr!("Biggest {shown} folders", shown = shown)
    } else {
        tr!("Folders, biggest first").to_owned()
    }
}

pub(super) fn section_title(text: &str, p: &Palette) -> Div {
    div()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child(text.to_owned())
}

/// The mailbox size over all accounts, with a short line when some are not known.
fn size_figure(id: ElementId, accts: &[AccountStats], p: &Palette) -> gpui::AnyElement {
    let t = super::size_total(accts);
    let (value, hover) = if t.known == 0 {
        (not_known().to_owned(), tr!("The servers gave no mailbox size").to_owned())
    } else {
        (
            super::size_text(t.used, t.limit),
            tr!("All folders on the server, as the servers report it").to_owned(),
        )
    };
    v_flex()
        .flex_none()
        .gap_0p5()
        .child(figure(id, value, tr!("mailbox size on the server"), Some(hover), p))
        .children(super::size_remark(&t).map(|r| {
            div().text_xs().text_color(p.muted).max_w(px(260.)).child(r)
        }))
        .into_any_element()
}

/// A number with its label under it, no box. `hover` explains where it comes from.
pub(super) fn figure(
    id: ElementId,
    value: String,
    label: &str,
    hover: Option<String>,
    p: &Palette,
) -> gpui::AnyElement {
    let unknown = value == not_known();
    let el = v_flex()
        .id(id)
        .flex_none()
        .min_w(px(96.))
        .child(
            div()
                .text_xl()
                .font_weight(if unknown {
                    FontWeight::NORMAL
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if unknown { p.muted } else { p.text })
                .whitespace_nowrap()
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.muted)
                .whitespace_nowrap()
                .child(label.to_owned()),
        );
    match hover {
        Some(h) => el
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(SharedString::from(h.clone()))
                    .build(window, cx)
            })
            .into_any_element(),
        None => el.into_any_element(),
    }
}

impl Shell {
    /// the part of donut `id` under the mouse, if any
    pub(super) fn donut_hovered(&self, id: &str) -> Option<usize> {
        self.stats
            .hover
            .as_ref()
            .filter(|(h, _)| h == id)
            .map(|(_, i)| *i)
    }

    /// What a donut calls when the mouse moves over its parts. Leaving clears only its
    /// own hover, not the one another donut just set.
    pub(super) fn donut_hover(
        &self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> impl Fn(Option<usize>, &mut Window, &mut App) + Clone + 'static {
        let id = id.to_owned();
        let this = cx.entity().downgrade();
        move |at, _, cx| {
            let _ = this.update(cx, |s, cx| {
                let mine = s.stats.hover.as_ref().is_none_or(|(h, _)| *h == id);
                let new = at.map(|i| (id.clone(), i));
                if (at.is_some() || mine) && s.stats.hover != new {
                    s.stats.hover = new;
                    cx.notify();
                }
            });
        }
    }

    /// A donut over the chart width with a title and note, like the other graphs.
    pub(super) fn donut_card(
        &self,
        id: &str,
        (title, unit, focus): (&str, &str, Option<usize>),
        slices: Vec<Slice>,
        note: String,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = Donut {
            id,
            size: DONUT_BIG,
            unit,
            focus,
            value_text: count_text,
            hovered: self.donut_hovered(id),
        };
        let donut = pie::donut(d, slices, self.donut_hover(id, cx), p);
        // the same width for all three, also a lone one on its own row
        charts::card(title, note, donut, DONUT_CARD_W, p).max_w(px(DONUT_CARD_MAX))
    }

    fn stats_home(&self, _: &Palette, cx: &mut Context<Self>) -> Vec<PageGroup> {
        let refresh = ribbon::sized("stats-refresh", IconName::RefreshCw, tr!("Refresh"), true)
            .tooltip(tr!("Count the numbers again"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_stats(cx);
                cx.notify();
            }))
            .into_any_element();
        let print = ribbon::sized("stats-print", IconName::Printer, tr!("Print"), true)
            .tooltip(tr!("Print the statistics, from the browser"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.print_stats(cx);
                cx.notify();
            }))
            .into_any_element();
        let pdf = ribbon::sized("stats-pdf", IconName::Download, tr!("Save as PDF..."), true)
            .tooltip(tr!("Save the statistics as a PDF file"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.save_stats_pdf(cx);
                cx.notify();
            }))
            .into_any_element();
        vec![(tr!("Statistics"), vec![refresh, print, pdf], vec![])]
    }

    fn stats_view(&self, _: &Palette, _: &mut Context<Self>) -> Vec<PageGroup> {
        Vec::new()
    }

    pub fn stats_body(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let content = match &self.stats.data {
            None => crate::ui::page_busy(tr!("Counting the mail..."), p),
            Some(d) if d.accounts.is_empty() => self.stats_no_account(p, cx),
            Some(d) => v_flex()
                .w_full()
                .gap(px(56.))
                // what every account takes on this computer, first: the question the
                // page is opened for most
                .child(super::local::local_sizes(&d.accounts, p))
                .child(self.stats_hero(d, p, cx))
                .child(self.stats_accounts(d, p, cx))
                .child(self.stats_graphs(d, p, cx)),
        };
        v_flex()
            .size_full()
            .child(self.page_top(false, Self::stats_home, Self::stats_view, p, cx))
            .child(
                div()
                    .id("stats-scroll")
                    .flex_1()
                    .min_h_0()
                    // on a wide screen the page stood left with a big empty right side:
                    // now a card in the middle with a soft shadow
                    .flex()
                    .flex_col()
                    .items_center()
                    .px_6()
                    .py_6()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(1500.))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border)
                            .rounded_lg()
                            .shadow_lg()
                            .px_8()
                            .pt_6()
                            .pb(px(64.))
                            .gap_8()
                            .child(self.stats_header(p))
                            .child(content),
                    )
                    // a real scrollbar to see and drag, the page had none
                    .overflow_y_scrollbar(),
            )
    }

    fn stats_header(&self, p: &Palette) -> Div {
        let when = self
            .stats
            .data
            .as_ref()
            .and_then(|d| Local.timestamp_opt(d.made, 0).single())
            .map(|t| tr!("Counted at {t}", t = t.format("%H:%M")));
        let sub = match (self.demo, when) {
            (true, _) => tr!("Demo: made-up numbers, no real mailbox is read").to_owned(),
            (false, Some(w)) => {
                tr!("{when}. Server numbers are from the last sync, the rest from the local cache.", when = w)
            }
            (false, None) => String::new(),
        };
        h_flex()
            .w_full()
            .gap_4()
            .flex_wrap()
            .items_end()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(240.))
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(tr!("Statistics")),
                    )
                    .child(div().text_sm().text_color(p.muted).child(sub)),
            )
            .when(self.stats.loading && self.stats.data.is_some(), |d| {
                d.child(crate::ui::busy(tr!("Counting..."), p))
            })
    }

    fn stats_no_account(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .w_full()
            .min_h(px(320.))
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(tr!("No account yet")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Add an account, its numbers show here after the first sync")),
            )
            .child(
                Button::new("stats-add-account")
                    .icon(IconName::Plus)
                    .label(tr!("Add an account"))
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.onboarding = true;
                        cx.notify();
                    })),
            )
    }

    /// The big number (mails on the server) with the smaller ones next to it, then
    /// the donuts over all accounts.
    fn stats_hero(&self, d: &StatsData, p: &Palette, cx: &mut Context<Self>) -> Div {
        let accts = &d.accounts;
        // nothing synced at all: no big 0 and a row of zeros, they look like real counts
        if accts.iter().all(AccountStats::is_empty) {
            // the same look as "No account yet": a title and a line, not a huge grey word
            return v_flex()
                .py_6()
                .gap_2()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(tr!("Nothing synced yet")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(tr!("The numbers come after the first sync")),
                );
        }
        let folders: usize = accts.iter().map(|a| a.folders.len()).sum();
        let unknown = accts.iter().filter(|a| a.server_total().is_none()).count();
        let server: u64 = accts.iter().filter_map(AccountStats::server_total).sum();
        let all_unknown = unknown == accts.len();
        let hero_sub = hero_line(accts);
        let unread: u64 = accts.iter().filter_map(AccountStats::known_unread).sum();
        let cached: u64 = accts.iter().map(AccountStats::cached).sum();
        let bodies: u64 = accts.iter().map(|a| a.bodies).sum();
        let disk: u64 = accts.iter().map(|a| a.cache_bytes).sum();
        let id = |n: &str| ElementId::Name(format!("st-hero-{n}").into());
        // tops in one line: the size with its remark under it sat higher than the rest
        let support = h_flex()
            .flex_wrap()
            .items_start()
            .gap_x(px(40.))
            .gap_y_4()
            .child(figure(id("unread"), count_text(unread), tr!("unread"), Some(tr!("In all folders, as the server counted them at the last sync").into()), p))
            .child(figure(id("folders"), count_text(folders as u64), tr!("folders"), None, p))
            .child(figure(id("cached"), count_text(cached), tr!("kept offline"), Some(tr!("Mails in the local cache, {bodies} of them with their whole text", bodies = count_text(bodies))), p))
            .child(figure(id("disk"), human_size(disk), tr!("cache on disk"), Some(tr!("The size of the local cache files").into()), p))
            .child(size_figure(id("quota"), accts, p));
        let headline = v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(px(HERO_PX))
                    .line_height(px(HERO_PX * 1.1))
                    .font_weight(if all_unknown {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::BOLD
                    })
                    .text_color(if all_unknown { p.muted } else { p.text })
                    .child(if all_unknown {
                        not_known().to_owned()
                    } else {
                        count_text(server)
                    }),
            )
            .child(div().text_sm().text_color(p.muted).child(hero_sub));
        v_flex()
            .gap(px(48.))
            .child(v_flex().gap_6().child(headline).child(support))
            .child(self.overview_donuts(d, p, cx))
    }

    /// Mail per account, read and unread, kept offline: the donuts over all accounts.
    /// All three count the same: the accounts with a server count, so the totals in
    /// the middle are the same number.
    fn overview_donuts(&self, d: &StatsData, p: &Palette, cx: &mut Context<Self>) -> Div {
        let colors = pie::colors(p);
        let rest = pie::rest_color(p);
        let known: Vec<(&AccountStats, u64)> = d
            .accounts
            .iter()
            .filter_map(|a| a.server_total().map(|t| (a, t)))
            .filter(|(_, t)| *t > 0)
            .collect();
        let total: u64 = known.iter().map(|(_, t)| t).sum();
        if total == 0 {
            return div();
        }
        let per_account: Vec<Slice> = known
            .iter()
            .enumerate()
            .map(|(i, (a, t))| Slice {
                label: a.label.clone(),
                value: *t,
                color: colors[i % colors.len()],
            })
            .collect();
        let unread: u64 = known.iter().map(|(a, _)| a.server_unread()).sum();
        let cached: u64 = known.iter().map(|(a, t)| a.cached().min(*t)).sum();
        // the donuts count what the big number counts, an account without a server
        // count is named once under that number, not under every donut
        h_flex()
            .w_full()
            .flex_wrap()
            .items_stretch()
            .gap_x(px(48.))
            .gap_y(px(40.))
            .child(self.donut_card(
                "st-pie-accounts",
                (tr!("Mail per account"), tr!("on the server"), None),
                per_account,
                tr!("Server counts, last sync.").to_owned(),
                p,
                cx,
            ))
            .child(self.donut_card(
                "st-pie-read",
                (tr!("Read and unread"), tr!("unread"), Some(0)),
                vec![
                    Slice {
                        label: tr!("Unread").into(),
                        value: unread.min(total),
                        color: colors[0],
                    },
                    Slice {
                        label: tr!("Read").into(),
                        value: total.saturating_sub(unread),
                        color: rest,
                    },
                ],
                tr!("All folders, last sync.").to_owned(),
                p,
                cx,
            ))
            .child(self.donut_card(
                "st-pie-offline",
                (tr!("Kept offline"), tr!("in the cache"), Some(0)),
                vec![
                    Slice {
                        label: tr!("In the cache").into(),
                        value: cached,
                        color: colors[1],
                    },
                    Slice {
                        label: tr!("Server only").into(),
                        value: total - cached,
                        color: rest,
                    },
                ],
                tr!("Readable without a connection.").to_owned(),
                p,
                cx,
            ))
    }

    fn stats_graphs(&self, d: &StatsData, p: &Palette, cx: &mut Context<Self>) -> Div {
        let scope = self.stats.scope.as_deref();
        let in_scope: Vec<&AccountStats> = d
            .accounts
            .iter()
            .filter(|a| scope.is_none_or(|s| s == a.id))
            .collect();
        let m = super::merge(in_scope.iter().copied());
        let with_mail: Vec<&AccountStats> = d.accounts.iter().filter(|a| a.cached() > 0).collect();
        let mut head = h_flex()
            .w_full()
            .flex_wrap()
            .gap_4()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(220.))
                    .child(section_title(tr!("Mail in the cache"), p))
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child(tr!(
                                "From the {cached} cached mails, not from the whole mailbox", cached = count_text(m.cached))),
                    ),
            );
        if with_mail.len() > 1 {
            let pick = |idx: usize, label: String, id: Option<String>| {
                let on = scope == id.as_deref();
                crate::ui::chip(ElementId::named_usize("st-scope", idx), label, p, on)
                    .text_sm()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stats.scope = id.clone();
                        cx.notify();
                    }))
            };
            let mut picks = h_flex().flex_wrap().child(pick(0, tr!("All accounts").into(), None));
            for (n, a) in with_mail.iter().enumerate() {
                let short = crate::ui::middle_ellipsis(&a.label, SCOPE_CHARS);
                picks = picks.child(pick(n + 1, short, Some(a.id.clone())));
            }
            head = head.child(picks);
        }
        let body = if m.cached == 0 {
            div()
                .text_sm()
                .text_color(p.muted)
                .child(tr!("No mail in the cache yet, the graphs come after the first sync."))
        } else {
            h_flex()
                .w_full()
                .flex_wrap()
                .items_stretch()
                .gap_x(px(48.))
                .gap_y(px(48.))
                .child(self.days_card(&m.days, p))
                .child(hours_card(&m.hours, p))
                .child(senders_card(&m.senders, p))
                .child(self.files_card(&m, p, cx))
        };
        v_flex().gap_6().child(head).child(body)
    }

    fn days_card(&self, days: &[u64], p: &Palette) -> Div {
        let today = Local::now().date_naive();
        let day_of = |i: usize| today - chrono::Days::new((DAYS - 1 - i) as u64);
        // a label a week apart, counted back from today; today itself has none, it
        // would run into the one before it (the tooltip names every day)
        let ticks: Vec<(usize, String)> = (0..days.len().saturating_sub(1))
            .filter(|i| (DAYS - 1 - i).is_multiple_of(7))
            .map(|i| (i, day_of(i).format_localized(lang::date("%-d %b"), lang::locale()).to_string()))
            .collect();
        let tips = (0..days.len())
            .map(|i| format!("{}: {}", day_of(i).format_localized(lang::date("%a %-d %b"), lang::locale()), mails(days[i])))
            .collect();
        let total: u64 = days.iter().sum();
        let keep = self.settings.mail.sync_days;
        let mut note = tr!(
            "{total} in the last {days} days. Sent items and drafts not counted.", total = mails(total), days = DAYS);
        if !self.demo && (keep as usize) < DAYS {
            note.push(' ');
            note.push_str(&tr!("The cache keeps {days} days of mail.", days = keep));
        }
        charts::card(
            tr!("Mail received per day"),
            note,
            charts::columns("st-days", days, &ticks, tips, CHART_H, p),
            GRAPH_W,
            p,
        )
    }

    fn files_card(&self, m: &super::Merged, p: &Palette, cx: &mut Context<Self>) -> Div {
        let without = m.sized_bytes.saturating_sub(m.with_files_bytes);
        let id = "st-pie-files";
        let d = Donut {
            id,
            size: DONUT_SMALL,
            unit: tr!("size with files"),
            focus: Some(0),
            value_text: human_size,
            hovered: self.donut_hovered(id),
        };
        let slices = vec![
            Slice {
                label: tr!("With files").into(),
                value: m.with_files_bytes,
                color: pie::colors(p)[0],
            },
            Slice {
                label: tr!("Without files").into(),
                value: without,
                color: pie::rest_color(p),
            },
        ];
        // the size is in the legend of the donut, only the count stands on its own
        let numbers = figure(
            "st-files-n".into(),
            count_text(m.with_files),
            tr!("mails with files"),
            Some(tr!("{cached} of the cached mails", cached = pct(m.with_files, m.cached))),
            p,
        );
        charts::card(
            tr!("Attachments"),
            tr!("Size of the whole mails, as the server gives it.").into(),
            v_flex()
                .w_full()
                .gap_5()
                .child(numbers)
                .child(pie::donut(d, slices, self.donut_hover(id, cx), p)),
            GRAPH_W,
            p,
        )
    }
}

fn hours_card(hours: &[u64; 24], p: &Palette) -> Div {
    let ticks: Vec<(usize, String)> = [0usize, 6, 12, 18]
        .iter()
        .map(|h| (*h, format!("{h:02}:00")))
        .collect();
    let tips = (0..24)
        .map(|h| format!("{h:02}:00 - {:02}:00: {}", (h + 1) % 24, mails(hours[h])))
        .collect();
    charts::card(
        tr!("Mail by hour of the day"),
        tr!("Local time. Sent items and drafts not counted.").into(),
        charts::columns("st-hours", hours, &ticks, tips, CHART_H, p),
        GRAPH_W,
        p,
    )
}

fn senders_card(senders: &[store::SenderCount], p: &Palette) -> Div {
    let rows: Vec<BarRow> = senders
        .iter()
        .map(|s| {
            let named = !s.name.trim().is_empty();
            BarRow {
                hover: if named {
                    format!("{} <{}>: {}", s.name, s.address, mails(s.count))
                } else {
                    format!("{}: {}", s.address, mails(s.count))
                },
                label: if named { s.name.clone() } else { s.address.clone() },
                value: s.count,
                value_text: count_text(s.count),
                faint: false,
            }
        })
        .collect();
    let body = if rows.is_empty() {
        div().text_sm().text_color(p.muted).child(tr!("No senders in the cache."))
    } else {
        charts::bar_list("st-senders", rows, p)
    };
    charts::card(
        &senders_title(senders.len()),
        tr!("By address, received mail only.").into(),
        body,
        GRAPH_W,
        p,
    )
}
