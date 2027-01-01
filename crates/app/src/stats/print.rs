// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Print the statistics: a light html page with the same numbers and the charts as
//! inline svg, written where the mail print writes its page (the cache folder of the
//! app, the next print replaces it). The browser opens it with its print dialog. Every
//! name goes through `esc`. The page has mail addresses in it: never logged.

use lang::tr;
use std::fmt::Write as _;

use chrono::{Local, TimeZone as _};
use gpui::Context;
pub(crate) use outlook_core::text::html_escape as esc;

use super::view::{folders_title, hero_line, pct, senders_title};
use super::{AccountStats, DAYS, StatsData, TOP_FOLDERS, count_text, merge};
use crate::settings::human_size;
use crate::state::Shell;

/// the colours of the parts on paper: dark enough on white, far from each other
const INK: [&str; 7] = ["#c2571a", "#2f6fb3", "#1f8a7a", "#b08a12", "#7a4fb0", "#b0407a", "#4f8a2f"];
/// the "rest" part
const REST: &str = "#c9c9c9";
const PIE_PARTS: usize = 5;

/// (start, end) of each part as a part of the turn; the last one ends at exactly 1
fn turns(values: &[u64]) -> Vec<(f64, f64)> {
    let total: u64 = values.iter().sum();
    if total == 0 {
        return vec![(0., 0.); values.len()];
    }
    let mut sum = 0u64;
    values
        .iter()
        .map(|v| {
            let from = sum as f64 / total as f64;
            sum += v;
            (from, sum as f64 / total as f64)
        })
        .collect()
}

fn ring_xy(r: f64, turn: f64) -> (f64, f64) {
    let a = turn * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
    (60. + r * a.cos(), 60. + r * a.sin())
}

/// A donut as svg with its legend: (label, value, colour) per part. With `focus` the
/// hole shows the share of that part, like on the page, else the total.
fn donut_svg(
    parts: &[(String, u64, &str)],
    unit: &str,
    value: fn(u64) -> String,
    focus: Option<usize>,
) -> String {
    let values: Vec<u64> = parts.iter().map(|p| p.1).collect();
    let total: u64 = values.iter().sum();
    let (outer, inner) = (56., 36.);
    let mut svg = String::from(
        "<svg viewBox=\"0 0 120 120\" width=\"120\" height=\"120\" class=\"pie\">",
    );
    for ((from, to), (_, _, color)) in turns(&values).into_iter().zip(parts) {
        if to - from <= 0. {
            continue;
        }
        if to - from >= 0.9999 {
            // one part is the whole ring: two circles, an arc cannot close on itself
            let _ = write!(
                svg,
                "<circle cx=\"60\" cy=\"60\" r=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{}\"/>",
                (outer + inner) / 2.,
                outer - inner
            );
            continue;
        }
        let large = u8::from(to - from > 0.5);
        let (x0, y0) = ring_xy(outer, from);
        let (x1, y1) = ring_xy(outer, to);
        let (x2, y2) = ring_xy(inner, to);
        let (x3, y3) = ring_xy(inner, from);
        let _ = write!(
            svg,
            "<path d=\"M{x0:.2} {y0:.2} A{outer} {outer} 0 {large} 1 {x1:.2} {y1:.2} \
             L{x2:.2} {y2:.2} A{inner} {inner} 0 {large} 0 {x3:.2} {y3:.2} Z\" fill=\"{color}\" \
             stroke=\"#fff\" stroke-width=\"0.8\"/>"
        );
    }
    let _ = write!(
        svg,
        "<text x=\"60\" y=\"60\" class=\"big\">{}</text>\
         <text x=\"60\" y=\"75\" class=\"unit\">{}</text></svg>",
        esc(&match focus.and_then(|i| parts.get(i)) {
            Some(f) => pct(f.1, total),
            None => value(total),
        }),
        esc(unit)
    );
    let mut legend = String::from("<table class=\"legend\">");
    for (label, v, color) in parts {
        let _ = write!(
            legend,
            "<tr><td class=\"k\"><i style=\"background:{color}\"></i>{}</td><td class=\"n\">{}</td>\
             <td class=\"n\">{}</td></tr>",
            esc(label),
            esc(&value(*v)),
            esc(&pct(*v, total))
        );
    }
    legend.push_str("</table>");
    format!("<div class=\"donut\">{svg}{legend}</div>")
}

/// Vertical bars as svg, with the max on top and a few labels under it.
fn columns_svg(values: &[u64], ticks: &[(usize, String)]) -> String {
    let (w, h) = (520., 120.);
    let top = super::nice_max(values.iter().copied().max().unwrap_or(0)) as f64;
    let n = values.len().max(1) as f64;
    let slot = (w - 40.) / n;
    let mut svg = format!(
        "<svg viewBox=\"0 0 {w} {}\" width=\"100%\" class=\"cols\">\
         <line x1=\"40\" y1=\"0.5\" x2=\"{w}\" y2=\"0.5\" stroke=\"#e4e4e4\"/>\
         <line x1=\"40\" y1=\"{}\" x2=\"{w}\" y2=\"{}\" stroke=\"#e4e4e4\"/>\
         <line x1=\"40\" y1=\"{h}\" x2=\"{w}\" y2=\"{h}\" stroke=\"#bbb\"/>\
         <text x=\"34\" y=\"8\" class=\"ax\">{}</text><text x=\"34\" y=\"{}\" class=\"ax\">{}</text>\
         <text x=\"34\" y=\"{h}\" class=\"ax\">0</text>",
        h + 16.,
        h / 2.,
        h / 2.,
        count_text(top as u64),
        h / 2. + 3.,
        count_text(top as u64 / 2)
    );
    for (i, v) in values.iter().enumerate() {
        let bh = *v as f64 / top * (h - 4.);
        let _ = write!(
            svg,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{bh:.2}\" fill=\"{}\"/>",
            40. + i as f64 * slot + 1.,
            h - bh,
            (slot - 2.).max(1.),
            INK[0]
        );
    }
    for (i, t) in ticks {
        let _ = write!(
            svg,
            "<text x=\"{:.2}\" y=\"{}\" class=\"tick\">{}</text>",
            40. + *i as f64 * slot,
            h + 13.,
            esc(t)
        );
    }
    svg.push_str("</svg>");
    svg
}

/// Horizontal bars as an html table: label, bar, value.
fn bars_html(rows: &[(String, u64, String)]) -> String {
    let max = rows.iter().map(|r| r.1).max().unwrap_or(0).max(1);
    let mut out = String::from("<table class=\"bars\">");
    for (label, v, text) in rows {
        let pct = *v as f64 * 100. / max as f64;
        let _ = write!(
            out,
            "<tr><td class=\"l\">{}</td><td class=\"b\"><span style=\"width:{pct:.1}%\"></span></td>\
             <td class=\"n\">{}</td></tr>",
            esc(label),
            esc(text)
        );
    }
    out.push_str("</table>");
    out
}

fn account_html(a: &AccountStats) -> String {
    let mut out = format!(
        "<section class=\"acct\"><h3>{} <small>{}</small></h3>",
        esc(&a.label),
        esc(a.kind)
    );
    if !a.address.is_empty() && a.address != a.label {
        let _ = write!(out, "<p class=\"addr\">{}</p>", esc(&a.address));
    }
    if let Some(e) = &a.failed {
        let _ = write!(out, "<p class=\"note\">{}</p></section>", esc(e));
        return out;
    }
    if a.is_empty() {
        let _ = write!(out, "<p class=\"note\">{}</p></section>", esc(tr!("Nothing in the cache yet.")));
        return out;
    }
    let server = a.server_total();
    let (bytes, _) = a.sized();
    let not_known = || format!("<span class=\"m\">{}</span>", esc(super::view::not_known()));
    // the values are html here: escaped numbers, a muted share or "not known"
    let offline = match server {
        Some(t) if t > 0 => format!(
            "<span class=\"m\">{}</span> {}",
            esc(&pct(a.cached(), t)),
            esc(&count_text(a.cached()))
        ),
        _ => esc(&count_text(a.cached())),
    };
    let facts = [
        (tr!("Mails on the server"), server.map_or_else(not_known, |t| esc(&count_text(t)))),
        // no server count: the unread count is not known either
        (tr!("Unread"), server.map_or_else(not_known, |_| esc(&count_text(a.server_unread())))),
        (tr!("Folders"), esc(&count_text(a.folders.len() as u64))),
        (tr!("Kept offline"), offline),
        (tr!("Full texts offline"), esc(&count_text(a.bodies))),
        (tr!("Size of cached mails"), esc(&human_size(bytes))),
        (
            tr!("Mailbox size on the server"),
            a.server_size.map_or_else(not_known, |s| esc(&super::size_text(s.used, s.limit))),
        ),
        (tr!("Cache on disk"), esc(&human_size(a.cache_bytes))),
    ];
    out.push_str("<div class=\"row\"><table class=\"facts\">");
    for (k, v) in facts {
        let _ = write!(out, "<tr><td>{}</td><td class=\"n\">{v}</td></tr>", esc(k));
    }
    out.push_str("</table>");
    let known = server.is_some();
    let value = |f: &store::FolderUsage| if known { f.server_total.max(f.cached) } else { f.cached };
    let mut folders: Vec<&store::FolderUsage> = a.folders.iter().filter(|f| value(f) > 0).collect();
    folders.sort_by(|x, y| value(y).cmp(&value(x)).then_with(|| x.name.cmp(&y.name)));
    let rest: u64 = folders.iter().skip(PIE_PARTS).map(|f| value(f)).sum();
    let mut parts: Vec<(String, u64, &str)> = folders
        .iter()
        .take(PIE_PARTS)
        .enumerate()
        .map(|(i, f)| (f.name.clone(), value(f), INK[i % INK.len()]))
        .collect();
    if rest > 0 {
        parts.push((tr!("Other folders").into(), rest, REST));
    }
    out.push_str(&donut_svg(&parts, if known { tr!("mails") } else { tr!("cached mails") }, count_text, None));
    out.push_str("</div>");
    let more = folders.len() > TOP_FOLDERS;
    let rows: Vec<(String, u64, String)> = folders
        .iter()
        .take(TOP_FOLDERS)
        .map(|f| (f.name.clone(), value(f), count_text(value(f))))
        .collect();
    let _ = write!(
        out,
        "<h4>{}</h4>{}<p class=\"note\">{}</p></section>",
        esc(&folders_title(rows.len(), more)),
        bars_html(&rows),
        if known {
            tr!("Mails on the server at the last sync.")
        } else {
            tr!("Cached mails: the server gave no count.")
        }
    );
    out
}

const STYLE: &str = "@page{size:A4;margin:14mm}\
body{font:10.5pt/1.45 sans-serif;color:#1a1a1a;margin:0 auto;max-width:182mm}\
h1{font-size:20pt;margin:0}\
h2{font-size:14pt;margin:26px 0 10px;border-bottom:1px solid #ccc;padding-bottom:3px;break-after:avoid}\
h3{font-size:12pt;margin:0}h3 small{font-size:8pt;color:#c2571a;text-transform:uppercase;margin-left:6px}\
h4{font-size:10pt;margin:0 0 6px;break-after:avoid}.sub,.note,.addr{color:#666;font-size:8.5pt;margin:2px 0}\
.note{margin-top:6px}.m{color:#888;font-weight:400;margin-right:6px}\
.hero{font-size:38pt;line-height:1.1;font-weight:700;margin:16px 0 0}\
.figs{display:flex;flex-wrap:wrap;gap:6px 30px;margin:10px 0 22px}\
.figs b{display:block;font-size:13pt}.figs b.m{font-weight:400;color:#888;margin:0}.figs span{color:#666;font-size:8.5pt}\
.trio{display:grid;grid-template-columns:repeat(3,1fr);gap:0 22px;break-inside:avoid}\
.trio .donut{flex-direction:column;gap:8px}.trio .legend{width:100%}\
.row{display:grid;grid-template-columns:64mm 1fr;gap:10px 26px;align-items:start;margin-top:8px}\
.donut{display:flex;gap:14px;align-items:flex-start;break-inside:avoid}\
.pie{flex:none}.pie text{text-anchor:middle;font-family:sans-serif}.pie .big{font-size:14px;font-weight:700}\
.pie .unit{font-size:8px;fill:#666}\
.legend{border-collapse:collapse}.legend td{padding:1px 0 1px 8px;font-size:9pt}.legend td.k{padding-left:0}\
.legend i{display:inline-block;width:8px;height:8px;border-radius:4px;margin-right:6px}\
.n{text-align:right;white-space:nowrap;color:#444}\
.facts{width:100%;border-collapse:collapse}.facts td{padding:2px 0;font-size:9pt;border-bottom:1px solid #eee}\
.bars{width:100%;border-collapse:collapse;table-layout:fixed}.bars td{padding:1px 0;font-size:9pt}\
.bars .l{width:34%;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;padding-right:8px}.bars .n{width:14%}\
.bars .b span{display:block;height:8px;background:#c2571a;-webkit-print-color-adjust:exact;print-color-adjust:exact}\
.acct{break-inside:avoid;border-top:1px solid #ddd;padding:12px 0 14px}h2+.acct{border-top:0;padding-top:4px}.acct .bars{margin-top:4px}\
.acct h4{margin-top:12px}.cols .ax{font-size:8px;text-anchor:end;fill:#666}\
.cols .tick{font-size:8px;fill:#666}.graph{break-inside:avoid;margin-bottom:18px}\
svg *{-webkit-print-color-adjust:exact;print-color-adjust:exact}";

/// The whole page. `demo`: the made-up numbers of the demo, said so on top.
/// `dialog`: with the script that opens the print dialog (the system browser), not for a pdf.
pub(crate) fn report_html(d: &StatsData, demo: bool, dialog: bool) -> String {
    let made = Local
        .timestamp_opt(d.made, 0)
        .single()
        .map(|t| t.format_localized(lang::date("%A %-d %B %Y %H:%M"), lang::locale()).to_string())
        .unwrap_or_default();
    let accts = &d.accounts;
    let known: Vec<(&AccountStats, u64)> = accts
        .iter()
        .filter_map(|a| a.server_total().map(|t| (a, t)))
        .collect();
    let server: u64 = known.iter().map(|(_, t)| t).sum();
    let mut out = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title>\
         <style>{STYLE}</style></head><body><h1>{}</h1><p class=\"sub\">{}{}</p>",
        esc(tr!("Kopermail statistics")),
        esc(tr!("Statistics")),
        if demo { tr!("Demo, made-up numbers. ") } else { "" },
        esc(&tr!("{when}. Server numbers are from the last sync, the rest from the local cache.", when = made))
    );
    let _ = write!(
        out,
        "<p class=\"hero\">{}</p><p class=\"sub\">{}</p>",
        if known.is_empty() { super::view::not_known().to_owned() } else { count_text(server) },
        esc(&hero_line(accts))
    );
    let size = super::size_total(accts);
    let figs = [
        (count_text(accts.iter().filter_map(AccountStats::known_unread).sum()), tr!("unread")),
        (count_text(accts.iter().map(|a| a.folders.len() as u64).sum()), tr!("folders")),
        (count_text(accts.iter().map(AccountStats::cached).sum()), tr!("kept offline")),
        (human_size(accts.iter().map(|a| a.cache_bytes).sum()), tr!("cache on disk")),
        (
            if size.known == 0 {
                super::view::not_known().to_owned()
            } else {
                super::size_text(size.used, size.limit)
            },
            tr!("mailbox size on the server"),
        ),
    ];
    out.push_str("<div class=\"figs\">");
    for (v, k) in figs {
        // "not known" is no value: plain and grey, like on the page
        let class = if v == super::view::not_known() { " class=\"m\"" } else { "" };
        let _ = write!(out, "<div><b{class}>{}</b><span>{}</span></div>", esc(&v), esc(k));
    }
    out.push_str("</div>");
    if let Some(r) = super::size_remark(&size) {
        let _ = write!(out, "<p class=\"sub\">{}</p>", esc(&r));
    }
    if server > 0 {
        // the accounts with mail on the server only, as on the page
        let parts: Vec<(String, u64, &str)> = known
            .iter()
            .filter(|(_, t)| *t > 0)
            .enumerate()
            .map(|(i, (a, t))| (a.label.clone(), *t, INK[i % INK.len()]))
            .collect();
        let unread: u64 = known.iter().map(|(a, _)| a.server_unread()).sum::<u64>().min(server);
        let cached: u64 = known.iter().map(|(a, t)| a.cached().min(*t)).sum();
        let _ = write!(
            out,
            "<div class=\"trio\"><div><h4>{}</h4>{}</div><div><h4>{}</h4>{}</div>\
             <div><h4>{}</h4>{}</div></div>",
            esc(tr!("Mail per account")),
            donut_svg(&parts, tr!("on the server"), count_text, None),
            esc(tr!("Read and unread")),
            donut_svg(
                &[(tr!("Unread").into(), unread, INK[0]), (tr!("Read").into(), server - unread, REST)],
                tr!("unread"),
                count_text,
                Some(0)
            ),
            esc(tr!("Kept offline")),
            donut_svg(
                &[
                    (tr!("In the cache").into(), cached, INK[1]),
                    (tr!("Server only").into(), server - cached, REST)
                ],
                tr!("in the cache"),
                count_text,
                Some(0)
            ),
        );
    }
    let _ = write!(out, "<h2>{}</h2>", esc(tr!("Accounts")));
    for a in accts {
        out.push_str(&account_html(a));
    }
    out.push_str(&graphs_html(d));
    if dialog {
        out.push_str(crate::print::DIALOG_SCRIPT);
    }
    out.push_str("</body></html>");
    out
}

fn graphs_html(d: &StatsData) -> String {
    let m = merge(&d.accounts);
    if m.cached == 0 {
        return String::new();
    }
    let today = Local::now().date_naive();
    let day_ticks: Vec<(usize, String)> = (0..DAYS - 1)
        .filter(|i| (DAYS - 1 - i).is_multiple_of(7))
        .map(|i| (i, (today - chrono::Days::new((DAYS - 1 - i) as u64)).format_localized(lang::date("%-d %b"), lang::locale()).to_string()))
        .collect();
    let hour_ticks: Vec<(usize, String)> =
        [0usize, 6, 12, 18].iter().map(|h| (*h, format!("{h:02}:00"))).collect();
    let senders: Vec<(String, u64, String)> = m
        .senders
        .iter()
        .map(|s| {
            // one line per sender: the name, the address when there is none
            let who = if s.name.trim().is_empty() {
                s.address.clone()
            } else {
                s.name.clone()
            };
            (who, s.count, count_text(s.count))
        })
        .collect();
    let without = m.sized_bytes.saturating_sub(m.with_files_bytes);
    format!(
        "<div class=\"graph\"><h2>{}</h2><p class=\"sub\">{}</p>\
         <h4 style=\"margin-top:12px\">{}</h4>{}</div>\
         <div class=\"graph\"><h4>{}</h4>{}</div>\
         <div class=\"graph\"><h4>{}</h4>{}<p class=\"note\">{}</p></div>\
         <div class=\"graph\"><h4>{}</h4>{}\
         <p class=\"note\">{}</p></div>",
        esc(tr!("Mail in the cache")),
        esc(&tr!(
            "From the {count} cached mails of all accounts, not the whole mailbox. Sent items and drafts not counted.",
            count = count_text(m.cached)
        )),
        esc(&tr!("Mail received per day, last {days} days", days = DAYS)),
        columns_svg(&m.days, &day_ticks),
        esc(tr!("Mail by hour of the day (local time)")),
        columns_svg(&m.hours, &hour_ticks),
        esc(&senders_title(senders.len())),
        bars_html(&senders),
        esc(tr!("By address, received mail only.")),
        esc(&tr!("Attachments: {count} mails with files", count = count_text(m.with_files))),
        donut_svg(
            &[
                (tr!("With files").into(), m.with_files_bytes, INK[0]),
                (tr!("Without files").into(), without, REST)
            ],
            tr!("size with files"),
            human_size,
            Some(0)
        ),
        esc(tr!("Size of the whole mails, as the server gives it.")),
    )
}

impl Shell {
    /// Write the report and open it; the browser shows its print dialog.
    pub fn print_stats(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.stats.data.clone() else {
            self.notice = Some(tr!("The statistics are still counting, try again").into());
            return;
        };
        let page = report_html(&d, self.demo, true);
        match crate::print::write_print_file("statistics.html", &page) {
            Ok(path) => {
                self.rt.spawn(crate::open_files::forget_print_later());
                cx.open_with_system(&path)
            }
            Err(e) => self.notice = Some(tr!("Cannot print: {e}", e = e)),
        }
    }

    /// The report as a pdf, where the user wants it.
    pub fn save_stats_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.stats.data.clone() else {
            self.notice = Some(tr!("The statistics are still counting, try again").into());
            return;
        };
        let page = report_html(&d, self.demo, false);
        self.save_pdf(tr!("Statistics.pdf").into(), async move { page }, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_escaped() {
        assert_eq!(
            esc(r#"<b>"Tom" & 'Jerry'</b>"#),
            "&lt;b&gt;&quot;Tom&quot; &amp; &#39;Jerry&#39;&lt;/b&gt;"
        );
        let d = StatsData {
            accounts: vec![AccountStats {
                label: "<script>alert(1)</script>".into(),
                address: "a\"b@example.com".into(),
                kind: "IMAP",
                folders: vec![store::FolderUsage {
                    name: "<img src=x>".into(),
                    server_total: 3,
                    cached: 3,
                    ..Default::default()
                }],
                days: vec![0; DAYS],
                ..AccountStats::default()
            }],
            made: 0,
        };
        let page = report_html(&d, false, true);
        assert!(!page.contains("<script>alert"));
        assert!(!page.contains("<img src=x>"));
        assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(page.contains("a&quot;b@example.com"));
        // only the one print call, no other script
        assert_eq!(page.matches("<script>").count(), 1);
    }

    /// Writes the demo page to $STATS_PRINT_OUT, to look at it in a browser:
    /// `STATS_PRINT_OUT=/tmp/s.html cargo test -p app demo_print -- --ignored`
    #[test]
    #[ignore]
    fn the_print_has_the_mailbox_sizes() {
        let page = report_html(&super::super::demo::data(Local::now()), true, false);
        // the total of the known ones, the remark, and per account with its limit
        assert!(page.contains("9.4 GB"), "total");
        assert!(page.contains("3 of 4 accounts, the size of New account (signing in) is not known"));
        assert!(page.contains("2.1 GB of 15 GB"));
        assert!(page.contains("5.8 GB"));
    }

    #[test]
    fn demo_print_to_a_file() {
        let Ok(path) = std::env::var("STATS_PRINT_OUT") else { return };
        let page = report_html(&super::super::demo::data(Local::now()), true, true);
        std::fs::write(path, page).expect("write the page");
    }

    #[test]
    fn the_arcs_make_a_whole_turn() {
        let t = turns(&[3, 1, 7, 0, 9]);
        assert_eq!(t.first().unwrap().0, 0.);
        assert_eq!(t.last().unwrap().1, 1.);
        // each part starts where the one before ended
        for w in t.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
        let total: f64 = t.iter().map(|(a, b)| b - a).sum();
        assert!((total - 1.).abs() < 1e-12);
        assert!(turns(&[0, 0]).iter().all(|(a, b)| a == b));
        // one part alone is a full ring, drawn as a circle
        assert!(donut_svg(&[("x".into(), 5, "#000")], "u", count_text, None).contains("<circle"));
    }
}
