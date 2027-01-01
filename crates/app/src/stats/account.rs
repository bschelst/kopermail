// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! One account on the statistics page: its numbers as a short list, a donut of its
//! folders and the bars of its biggest folders. A line between the accounts, no box.

use lang::tr;
use gpui::{
    Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{h_flex, v_flex};
use store::FolderUsage;

use super::charts::{self, BarRow};
use super::pie::{self, Donut, Slice};
use super::view::{
    DONUT_CARD_MAX, DONUT_CARD_W, DONUT_SMALL, folders_title, mails, not_known, pct, section_title,
};
use super::{AccountStats, StatsData, TOP_FOLDERS, count_text};
use crate::settings::human_size;
use crate::state::Shell;
use crate::theme::Palette;

/// folders with their own part in the donut, the rest is "other"
const PIE_FOLDERS: usize = 5;

/// the size of a folder for the charts: the server count when the account has one
fn folder_value(f: &FolderUsage, by_size: bool, server_known: bool) -> u64 {
    match (by_size, server_known) {
        (true, _) => f.bytes,
        (false, true) => f.server_total.max(f.cached),
        (false, false) => f.cached,
    }
}

/// The biggest `n` folders and the sum of the rest.
fn top_folders(
    folders: &[FolderUsage],
    n: usize,
    value: impl Fn(&FolderUsage) -> u64,
) -> (Vec<&FolderUsage>, u64) {
    let mut all: Vec<&FolderUsage> = folders.iter().filter(|f| value(f) > 0).collect();
    all.sort_by(|x, y| value(y).cmp(&value(x)).then_with(|| x.name.cmp(&y.name)));
    let rest = all.iter().skip(n).map(|f| value(f)).sum();
    all.truncate(n);
    (all, rest)
}

/// A line of the number list of an account: label left, value right. `share` is a
/// muted percent before the value, out of it so the digits stay right aligned.
fn line(
    id: ElementId,
    label: &str,
    (value, share): (String, Option<String>),
    hover: Option<String>,
    p: &Palette,
) -> gpui::AnyElement {
    let unknown = value == not_known();
    let el = h_flex()
        .id(id)
        .w_full()
        .gap_4()
        .py(px(5.))
        .border_b_1()
        .border_color(p.border.opacity(0.6))
        .text_sm()
        .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(label.to_owned()))
        .children(share.map(|s| {
            div().flex_none().whitespace_nowrap().text_color(p.muted).child(s)
        }))
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .font_weight(if unknown {
                    FontWeight::NORMAL
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if unknown { p.muted } else { p.text })
                .child(value),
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

/// the heading of a column of an account: one height for all, so the three headings
/// and what comes under them start on the same line
fn col_head(title: &str, right: Option<Div>, p: &Palette) -> Div {
    h_flex()
        .w_full()
        .h(px(28.))
        .gap_2()
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(title.to_owned()),
        )
        .children(right)
}

impl Shell {
    pub(super) fn stats_accounts(&self, d: &StatsData, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut list = v_flex().w_full();
        for (i, a) in d.accounts.iter().enumerate() {
            list = list.child(self.account_part(i, a, p, cx));
        }
        v_flex().gap_2().child(section_title(tr!("Accounts"), p)).child(list)
    }

    fn account_part(&self, i: usize, a: &AccountStats, p: &Palette, cx: &mut Context<Self>) -> Div {
        let hover = if a.address.is_empty() || a.address == a.label {
            a.label.clone()
        } else {
            format!("{}\n{}", a.label, a.address)
        };
        let name = h_flex()
            .id(ElementId::named_usize("st-acct-name", i))
            .w_full()
            .min_w_0()
            .gap_3()
            // centered: baseline put the small kind and the address lower then the name
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .truncate()
                    .child(a.label.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px_1p5()
                    .border_1()
                    // a label, no action: grey, the accent is for what you can click
                    .border_color(p.border)
                    .rounded_sm()
                    .text_xs()
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(a.kind),
            )
            .when(!a.address.is_empty() && a.address != a.label, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .text_sm()
                        .text_color(p.muted)
                        .truncate()
                        .child(a.address.clone()),
                )
            })
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(SharedString::from(hover.clone()))
                    .build(window, cx)
            });
        let part = v_flex()
            .w_full()
            .gap_5()
            .py_6()
            .border_t_1()
            .border_color(p.border)
            .child(name);
        if let Some(e) = &a.failed {
            return part.child(div().text_sm().text_color(p.danger).child(e.clone()));
        }
        if a.is_empty() {
            return part.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(tr!("Nothing in the cache yet. The numbers come after the first sync.")),
            );
        }
        part.child(
            h_flex()
                .w_full()
                .flex_wrap()
                // stretched, so the notes under the donut and the bars end level
                .items_stretch()
                .gap_x(px(48.))
                .gap_y_6()
                .child(self.account_lines(i, a, p))
                .child(self.folder_donut(i, a, p, cx))
                .child(self.folder_bars(i, a, p, cx)),
        )
    }

    fn account_lines(&self, i: usize, a: &AccountStats, p: &Palette) -> Div {
        let id = |n: &str| ElementId::named_usize(format!("st-line-{n}"), i);
        let cached = a.cached();
        let server = a.server_total();
        let (bytes, sized) = a.sized();
        let offline = match server {
            Some(t) if t > 0 => (count_text(cached), Some(pct(cached, t))),
            _ => (count_text(cached), None),
        };
        let v = |text: String| (text, None);
        // without a server count the unread count is not known either, not 0
        let unread = server.map_or_else(|| not_known().to_owned(), |_| count_text(a.server_unread()));
        let size_hover = if sized < cached {
            tr!(
                "As the server reports it. The server gave a size for {sized} of the {cached} cached mails.", sized = count_text(sized), cached = count_text(cached))
        } else {
            tr!("As the server reports it, for all cached mails").to_owned()
        };
        v_flex()
            .flex_1()
            .min_w(px(DONUT_CARD_W))
            .max_w(px(DONUT_CARD_MAX))
            .gap_3()
            .child(col_head(tr!("Numbers"), None, p))
            .child(v_flex().w_full().child(line(
                id("server"),
                tr!("Mails on the server"),
                v(server.map_or_else(|| not_known().to_owned(), count_text)),
                server.is_none().then(|| {
                    tr!("This server gave no mail count yet. An IMAP account gives it from the next sync on.")
                        .to_owned()
                }),
                p,
            ))
            .child(line(id("unread"), tr!("Unread"), v(unread), Some(tr!("All folders, at the last sync").into()), p))
            .child(line(id("folders"), tr!("Folders"), v(count_text(a.folders.len() as u64)), None, p))
            .child(line(id("cached"), tr!("Kept offline"), offline, Some(tr!("Mails in the local cache, and their part of the mails on the server").into()), p))
            .child(line(id("bodies"), tr!("Full texts offline"), v(count_text(a.bodies)), Some(tr!("Mails whose whole text is in the cache, they open without the server").into()), p))
            .child(line(id("size"), tr!("Size of cached mails"), v(human_size(bytes)), Some(size_hover), p))
            .child(line(id("quota"), tr!("Mailbox size on the server"), v(a.server_size.map_or_else(|| not_known().to_owned(), |s| super::size_text(s.used, s.limit))), Some(if a.server_size.is_some() { tr!("All folders on the server, as the server reports it").to_owned() } else { tr!("The server gave no mailbox size").to_owned() }), p))
            .child(line(id("disk"), tr!("Cache on disk"), v(human_size(a.cache_bytes)), None, p)))
    }

    /// The share of the biggest folders, the rest as one "other" part.
    fn folder_donut(&self, i: usize, a: &AccountStats, p: &Palette, cx: &mut Context<Self>) -> Div {
        let known = a.server_total().is_some();
        let (top, rest) = top_folders(&a.folders, PIE_FOLDERS, |f| folder_value(f, false, known));
        let colors = pie::colors(p);
        let mut slices: Vec<Slice> = top
            .iter()
            .enumerate()
            .map(|(n, f)| Slice {
                label: f.name.clone(),
                value: folder_value(f, false, known),
                color: colors[n % colors.len()],
            })
            .collect();
        if rest > 0 {
            slices.push(Slice {
                label: tr!("Other folders").into(),
                value: rest,
                color: pie::rest_color(p),
            });
        }
        let id = format!("st-pie-folders-{i}");
        let d = Donut {
            id: &id,
            size: DONUT_SMALL,
            unit: if known { tr!("mails") } else { tr!("cached mails") },
            focus: None,
            value_text: count_text,
            hovered: self.donut_hovered(&id),
        };
        let note = if known {
            tr!("Mails on the server at the last sync.")
        } else {
            tr!("Cached mails: the server gave no count.")
        };
        v_flex()
            .flex_1()
            .min_w(px(DONUT_CARD_W))
            .max_w(px(DONUT_CARD_MAX))
            .gap_3()
            .child(col_head(tr!("Mail by folder"), None, p))
            .child(if slices.is_empty() {
                div().text_sm().text_color(p.muted).child(tr!("No folder has mail yet."))
            } else {
                pie::donut(d, slices, self.donut_hover(&id, cx), p)
            })
            .child(charts::note_line(note, p))
    }

    fn folder_bars(&self, i: usize, a: &AccountStats, p: &Palette, cx: &mut Context<Self>) -> Div {
        let by_size = self.stats.by_size.contains(&a.id);
        let known = a.server_total().is_some();
        let (folders, rest) = top_folders(&a.folders, TOP_FOLDERS, |f| folder_value(f, by_size, known));
        // named by what it shows: all folders when they fit, never "10" over 4 rows
        let title = folders_title(folders.len(), rest > 0);
        let rows: Vec<BarRow> = folders
            .iter()
            .map(|f| {
                let hover = if by_size {
                    tr!("{folder}: {size} for {mails} cached", folder = f.name, size = human_size(f.bytes), mails = mails(f.cached))
                } else if known {
                    tr!("{folder}: {mails} on the server, {cached} cached", folder = f.name, mails = mails(f.server_total), cached = count_text(f.cached))
                } else {
                    tr!("{folder}: {mails} cached", folder = f.name, mails = mails(f.cached))
                };
                let value = folder_value(f, by_size, known);
                BarRow {
                    label: f.name.clone(),
                    hover,
                    value,
                    value_text: if by_size {
                        human_size(f.bytes)
                    } else {
                        count_text(value)
                    },
                    faint: false,
                }
            })
            .collect();
        let id = a.id.clone();
        let toggle = |label: &'static str, size: bool| {
            let id = id.clone();
            crate::ui::chip(
                ElementId::named_usize(format!("st-by-{label}"), i),
                label,
                p,
                by_size == size,
            )
            .text_xs()
            .on_click(cx.listener(move |this, _, _, cx| {
                if size {
                    this.stats.by_size.insert(id.clone());
                } else {
                    this.stats.by_size.remove(&id);
                }
                cx.notify();
            }))
        };
        let note = match (by_size, known) {
            (true, _) => tr!("Size of the cached mails only, as the server reports it."),
            (false, true) => tr!("Mails on the server at the last sync."),
            (false, false) => tr!("Cached mails: the server gave no count."),
        };
        v_flex()
            .flex_1()
            .min_w(px(DONUT_CARD_W))
            .max_w(px(DONUT_CARD_MAX))
            .gap_3()
            .child(col_head(
                &title,
                Some(h_flex().child(toggle(tr!("Mails"), false)).child(toggle(tr!("Size"), true))),
                p,
            ))
            .child(if rows.is_empty() {
                div().text_sm().text_color(p.muted).child(tr!("No folder has mail yet."))
            } else {
                charts::bar_list(&format!("st-folders-{i}"), rows, p)
            })
            .child(charts::note_line(note, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str, total: u64, cached: u64, bytes: u64) -> FolderUsage {
        FolderUsage {
            id: name.into(),
            name: name.into(),
            server_total: total,
            cached,
            bytes,
            ..FolderUsage::default()
        }
    }

    #[test]
    fn the_top_folders_and_the_rest_add_up() {
        let all = [f("a", 10, 1, 5), f("b", 30, 2, 1), f("c", 20, 0, 0), f("d", 0, 0, 0)];
        let (top, rest) = top_folders(&all, 2, |x| folder_value(x, false, true));
        let names: Vec<_> = top.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["b", "c"]);
        assert_eq!(rest, 10);
        // by size: an empty folder is left out
        let (top, rest) = top_folders(&all, 5, |x| folder_value(x, true, true));
        assert_eq!(top.len(), 2);
        assert_eq!(rest, 0);
        // without a server count the cache counts
        assert_eq!(folder_value(&all[0], false, false), 1);
        // a server count lower than the cache (an old count): the cache
        assert_eq!(folder_value(&f("x", 1, 4, 0), false, true), 4);
    }
}
