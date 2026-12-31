// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The dates and group names in the list.

use lang::tr;
use super::*;

/// The group a mail falls in by its date: Today, Yesterday, a day this week, Last week,
/// then the month.
pub(crate) fn date_group(unix: i64, today: chrono::NaiveDate) -> String {
    let Some(day) = DateTime::from_timestamp(unix, 0).map(|t| t.with_timezone(&Local).date_naive())
    else {
        return tr!("Older").into();
    };
    let days = (today - day).num_days();
    let monday = today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
    match days {
        d if d <= 0 => tr!("Today").into(),
        1 => tr!("Yesterday").into(),
        _ if day >= monday => heading(day.format_localized("%A", lang::locale())),
        _ if day >= monday - chrono::Duration::days(7) => tr!("Last week").into(),
        _ if day.year() == today.year() => heading(day.format_localized("%B", lang::locale())),
        _ => heading(day.format_localized("%B %Y", lang::locale())),
    }
}

/// With a capital: most languages write "maandag" and "november" without one, next to
/// "Vandaag" that looks wrong.
fn heading(text: impl std::fmt::Display) -> String {
    let text = text.to_string();
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

pub(super) fn group_header(
    i: usize,
    label: &str,
    hidden: bool,
    p: &Palette,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let key = label.to_owned();
    let hover = p.raised;
    h_flex()
        .id(("group", i))
        // full width, else the line and the colour stopped after the label
        .w_full()
        .gap_2()
        .px_3()
        .py_1()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(p.surface)
        .border_b_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.collapsed_groups.remove(&key) {
                this.collapsed_groups.insert(key.clone());
            }
            cx.notify();
        }))
        .child(div().text_color(p.muted).child(if hidden {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        }))
        .child(label.to_owned())
}

/// Day, date and time like the Received column of outlook: "Tue 01/12/2026 15:15".
pub(crate) fn full_date(unix: i64, fmt: TimeFormat, style: settings::DateStyle) -> String {
    if unix == 0 {
        return String::new();
    }
    let Some(utc) = DateTime::from_timestamp(unix, 0) else {
        return String::new();
    };
    let t = utc.with_timezone(&Local);
    let day = format!("{} {}", t.format_localized("%a", lang::locale()), t.format_localized(style.pattern(), lang::locale()));
    let time = match fmt {
        TimeFormat::H24 => t.format("%H:%M"),
        TimeFormat::H12 => t.format("%-I:%M %p"),
    };
    format!("{day} {time}")
}

/// Today: time. This year: day and month. Older: full date.
pub(crate) fn short_date(unix: i64, (fmt, style): (TimeFormat, settings::DateStyle)) -> String {
    let Some(utc) = DateTime::from_timestamp(unix, 0) else {
        return String::new();
    };
    if unix == 0 {
        return String::new();
    }
    let t = utc.with_timezone(&Local);
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        match fmt {
            TimeFormat::H24 => t.format("%H:%M").to_string(),
            TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
        }
    } else if t.year() == now.year() {
        t.format_localized(style.short_pattern(), lang::locale()).to_string()
    } else {
        t.format_localized(style.pattern(), lang::locale()).to_string()
    }
}

/// One line for the list: whitespace collapsed, cut with an ellipsis. Full text is in the reader.
pub(in crate::views) fn list_preview(text: &str) -> SharedString {
    const MAX: usize = 140;
    // the lines of a table drawn as text are no text, they also glued the cells
    // together ("HARBOUR WEEKLYIssue 48")
    let flat = super::super::preview_text::strip_marks(text)
        .split(|c: char| c.is_whitespace() || super::super::boxtext::is_box_line(c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= MAX {
        return flat.into();
    }
    let cut: String = flat.chars().take(MAX).collect();
    format!("{}…", cut.trim_end()).into()
}
