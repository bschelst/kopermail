// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reading pane: header with recipients and categories, attachments to save, the body as
//! rich text (html) or plain text, the rest of the conversation, agent proposals.

mod message;
mod pane;

use chrono::{DateTime, Local};
use gpui::{Context, Div, FontWeight, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use mail::ComposeKind;
use settings::{DateStyle, TimeFormat};

use super::list_columns::size_label;
use crate::state::Shell;
use crate::theme::Palette;

/// the logo in the empty reading pane
const EMPTY_LOGO: f32 = 96.;

/// For in the app itself, in the language of the screen.
pub(crate) fn full_date(unix: i64, fmt: TimeFormat) -> String {
    let Some(t) = local_time(unix) else {
        return String::new();
    };
    // the time apart: am and pm are empty in many languages, 3:05 could be both then
    day_and_clock(&t, fmt)
}

/// The same for the head over a quoted mail, in the language of the app like outlook does.
pub(crate) fn full_date_sent(unix: i64, fmt: TimeFormat) -> String {
    local_time(unix).map_or_else(String::new, |t| day_and_clock(&t, fmt))
}

fn day_and_clock(t: &DateTime<Local>, fmt: TimeFormat) -> String {
    // chinese and japanese write no comma between the day and the time
    let between = if matches!(lang::current(), "zh-CN" | "ja") { " " } else { ", " };
    format!("{}{between}{}", t.format_localized(lang::date("%A %-d %B %Y"), lang::locale()), clock(t, fmt))
}

fn local_time(unix: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(unix, 0).filter(|_| unix != 0).map(|t| t.with_timezone(&Local))
}

fn clock(t: &DateTime<Local>, fmt: TimeFormat) -> String {
    match fmt {
        TimeFormat::H24 => t.format("%H:%M").to_string(),
        TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
    }
}

/// "Ann Smith <ann@x.com>" to ("Ann Smith", "ann@x.com"), a bare address to ("", it).
pub(crate) fn split_name(s: &str) -> (String, String) {
    let s = s.trim();
    match (s.rfind('<'), s.ends_with('>')) {
        (Some(i), true) => (
            s[..i].trim().trim_matches('"').to_owned(),
            s[i + 1..s.len() - 1].to_owned(),
        ),
        _ if s.contains('@') => (String::new(), s.to_owned()),
        _ => (s.to_owned(), String::new()),
    }
}

/// "Fri 27 Nov 2026 19:41" (or "Fri 27/11/2026 19:41"), shorter than the full date.
pub(crate) fn short_full_date(unix: i64, fmt: TimeFormat, style: DateStyle) -> String {
    let Some(t) = DateTime::from_timestamp(unix, 0).filter(|_| unix != 0) else {
        return String::new();
    };
    let t = t.with_timezone(&Local);
    let day = t.format_localized(lang::date(style.day_pattern()), lang::locale());
    let time = match fmt {
        TimeFormat::H24 => t.format("%H:%M"),
        TimeFormat::H12 => t.format("%-I:%M %p"),
    };
    format!("{day} {time}")
}

/// Bytes at the start that every preview shares (cut at a word), when that is a real
/// piece like a "CAUTION: this message originated externally" banner. 0 when not.
fn shared_lead(previews: &[String]) -> usize {
    const MIN: usize = 24;
    let Some((first, rest)) = previews.split_first() else {
        return 0;
    };
    if rest.is_empty() {
        return 0;
    }
    let mut len = first.len();
    for p in rest {
        len = len.min(
            first
                .char_indices()
                .zip(p.chars())
                .find(|((_, a), b)| a != b)
                .map_or(first.len().min(p.len()), |((i, _), _)| i),
        );
    }
    // back to a word edge, so no half word stays in front
    let cut = first[..len].rfind(' ').map_or(0, |i| i + 1);
    let full_word = len == first.len() || first[len..].starts_with(' ');
    let cut = if full_word { len } else { cut };
    // every mail must keep some own text, else the lead is all there is
    if cut < MIN || previews.iter().any(|p| p[cut..].trim().is_empty()) {
        return 0;
    }
    cut
}

/// header text the user can select and copy, same as the subject
pub(crate) fn pickable(id: impl Into<gpui::ElementId>, text: &str) -> gpui_kit::component::text::TextView {
    gpui_kit::component::text::TextView::markdown(id, crate::people::view::md_escape(text))
        .selectable(true)
}

/// bytes of text shown while the drawing of the mail is not there yet
const TEXT_FIRST_CAP: usize = 30_000;
/// bytes of text in the plain view of a very long mail
const TEXT_ONLY_CAP: usize = 400_000;

/// attachments shown before the Show all button
const ATT_FIRST: usize = 6;

/// a subject longer than this gets a tooltip with all of it
const SUBJECT_TIP_FROM: usize = 60;


/// Outlook preset colors, preset0 is red and so on. Unknown ones get the accent.
pub(crate) fn category_color(
    name: &str,
    cats: &[mail::mailbox::Category],
    p: &Palette,
) -> gpui::Hsla {
    let preset = cats
        .iter()
        .find(|c| c.name == name)
        .and_then(|c| c.color.strip_prefix("preset"))
        .and_then(|n| n.parse::<u32>().ok());
    match preset {
        Some(n) => {
            const HUES: [f32; 10] = [0., 25., 40., 55., 120., 170., 210., 260., 300., 340.];
            gpui::hsla(HUES[n as usize % HUES.len()] / 360., 0.6, 0.5, 1.)
        }
        None => p.accent,
    }
}

/// A file name as the part that may get "..." and the extension that stays in view.
pub(crate) fn split_ext(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.chars().count() <= 8 => {
            (stem.to_owned(), format!(".{ext}"))
        }
        _ => (name.to_owned(), String::new()),
    }
}

/// A byte place at or before `cap` that is a char boundary.
fn cut_at(text: &str, cap: usize) -> usize {
    if text.len() <= cap {
        return text.len();
    }
    let mut end = cap;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// The first lines of the styled text up to about `cap` bytes, and whether some
/// were left out.
fn first_lines(lines: &[mail::format::RichLine], cap: usize) -> (&[mail::format::RichLine], bool) {
    let mut used = 0usize;
    for (i, l) in lines.iter().enumerate() {
        used += l.iter().map(|s| s.text.len()).sum::<usize>() + 1;
        if used > cap {
            return (&lines[..i.max(1).min(lines.len())], true);
        }
    }
    (lines, false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn thread_previews_lose_the_shared_banner() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let banner = "CAUTION: This message originated externally, please use caution";
        let both = v(&[&format!("{banner} Hi Bart"), &format!("{banner} Thanks, done")]);
        let cut = super::shared_lead(&both);
        assert_eq!(&both[0][cut..], "Hi Bart");
        assert_eq!(&both[1][cut..], "Thanks, done");
        // a short shared start is no banner, half words never get cut
        assert_eq!(super::shared_lead(&v(&["Hello there", "Hello again"])), 0);
        // one mail or all text the same: nothing cut
        assert_eq!(super::shared_lead(&v(&[banner])), 0);
        assert_eq!(super::shared_lead(&v(&[banner, banner])), 0);
        assert_eq!(super::shared_lead(&[]), 0);
        // no panic on letters of more bytes
        let _ = super::shared_lead(&v(&["\u{e9}\u{e9}\u{e9} a", "\u{e9}\u{e8}"]));
    }

    #[test]
    fn the_extension_stays_out_of_the_cut_part() {
        let (s, e) = super::split_ext("Change_request_Azure.docx");
        assert_eq!((s.as_str(), e.as_str()), ("Change_request_Azure", ".docx"));
        assert_eq!(super::split_ext(".bashrc").1, "");
        assert_eq!(super::split_ext("noext").1, "");
        assert_eq!(super::split_ext("a.verylongextension").1, "");
    }

    use super::*;

    #[test]
    fn names_and_addresses() {
        assert_eq!(
            split_name("Ann Smith <ann@x.com>"),
            ("Ann Smith".into(), "ann@x.com".into())
        );
        assert_eq!(
            split_name("\"Gruyaert, E\" <e@x.com>"),
            ("Gruyaert, E".into(), "e@x.com".into())
        );
        assert_eq!(split_name("bob@x.com"), (String::new(), "bob@x.com".into()));
    }

    #[test]
    fn sizes() {
        assert_eq!(size_label(10), "1 KB");
        assert_eq!(size_label(3 * 1024 * 1024), "3.0 MB");
    }
}

#[cfg(test)]
mod date_style_tests {
    use super::short_full_date;
    use settings::{DateStyle, TimeFormat};

    #[test]
    fn short_date_uses_month_names_or_numbers() {
        // noon utc: the same day in every time zone of europe and america
        let t = chrono::NaiveDate::from_ymd_opt(2026, 11, 29)
            .and_then(|d| d.and_hms_opt(12, 0, 0))
            .map(|d| d.and_utc().timestamp())
            .unwrap_or_default();
        let names = short_full_date(t, TimeFormat::H24, DateStyle::Names);
        assert!(names.starts_with("Sun 29 Nov 2026 "), "{names}");
        let nums = short_full_date(t, TimeFormat::H24, DateStyle::Numbers);
        assert!(nums.starts_with("Sun 29/11/2026 "), "{nums}");
        for s in DateStyle::ALL {
            let shown = short_full_date(t, TimeFormat::H24, s);
            assert!(shown.starts_with(&format!("Sun {} ", s.example())), "{shown}");
        }
        assert_eq!(short_full_date(0, TimeFormat::H24, DateStyle::Names), "");
    }
}
