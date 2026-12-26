// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Text for the terminal: dates, fitting in a column, and mail text made safe.

use chrono::{DateTime, Datelike, Local, TimeZone};
use outlook_core::MessageBody;

/// Mail text can hold escape codes; in a terminal they move the cursor, change the
/// title or worse. Every control character goes, only new line and tab stay.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// One line for a list: also no new lines.
pub fn one_line(s: &str) -> String {
    clean(s).replace('\n', " ")
}

/// The readable text of a body: the html as text when there is html.
pub fn body_text(b: &MessageBody) -> String {
    let raw = match &b.html {
        Some(h) if !h.trim().is_empty() => mail::format::html_to_text(h),
        _ => b.text.clone(),
    };
    clean(&raw)
}

/// Cut to `width` characters (with … when cut) and fill up with spaces.
pub fn fit(s: &str, width: usize) -> String {
    let count = s.chars().count();
    if count <= width {
        return format!("{s}{}", " ".repeat(width - count));
    }
    if width == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(width - 1).collect();
    out.push('…');
    out
}

fn local(ts: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(ts, 0).single()
}

/// Short date for the list: the time today, the day this week, else day and month.
pub fn short_date(ts: i64, now: DateTime<Local>) -> String {
    let Some(t) = local(ts) else {
        return String::new();
    };
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else if (now - t).num_days() < 6 && t <= now {
        t.format("%a").to_string()
    } else if t.year() == now.year() {
        t.format("%-d %b").to_string()
    } else {
        t.format("%-d %b %y").to_string()
    }
}

pub fn full_date(ts: i64) -> String {
    local(ts)
        .map(|t| t.format("%a %-d %b %Y %H:%M").to_string())
        .unwrap_or_default()
}

/// The first line in the editor when what was typed is not good yet.
const REFUSED: &str = "# not saved: ";

/// What was typed again, with the reason on top.
pub fn with_problem(text: &str, why: &str) -> String {
    format!("{REFUSED}{}\n{text}", one_line(why))
}

/// Without the line of [`with_problem`], when it is still there.
pub fn without_problem(text: &str) -> &str {
    if !text.starts_with(REFUSED) {
        return text;
    }
    text.split_once('\n').map_or("", |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_goes_on_top_and_off_again() {
        let t = "Subject: x\n\nbody";
        let shown = with_problem(t, "bad\ndate");
        assert!(shown.starts_with("# not saved: bad date\n"));
        assert_eq!(without_problem(&shown), t);
        assert_eq!(without_problem(t), t);
    }

    #[test]
    fn escape_codes_do_not_reach_the_terminal() {
        assert_eq!(clean("a\u{1b}]0;pwned\u{7}b"), "a]0;pwnedb");
        assert_eq!(clean("x\u{9b}31my"), "x31my");
        assert_eq!(clean("line\nnext\tend"), "line\nnext end");
        assert_eq!(one_line("a\nb"), "a b");
    }

    #[test]
    fn fit_cuts_and_fills() {
        assert_eq!(fit("abc", 5), "abc  ");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("é€x", 3), "é€x");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn dates_get_shorter_when_recent() {
        let now = Local.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap();
        let today = Local.with_ymd_and_hms(2026, 12, 7, 9, 4, 0).unwrap();
        let earlier = Local.with_ymd_and_hms(2026, 11, 2, 9, 0, 0).unwrap();
        let last_year = Local.with_ymd_and_hms(2025, 3, 1, 9, 0, 0).unwrap();
        assert_eq!(short_date(today.timestamp(), now), "09:04");
        assert_eq!(short_date(earlier.timestamp(), now), "2 Nov");
        assert_eq!(short_date(last_year.timestamp(), now), "1 Mar 25");
    }

    #[test]
    fn html_wins_over_text() {
        let b = MessageBody {
            text: "plain".into(),
            html: Some("<p>rich <b>text</b></p>".into()),
            ..Default::default()
        };
        assert!(body_text(&b).contains("rich"));
        let only = MessageBody {
            text: "plain".into(),
            ..Default::default()
        };
        assert_eq!(body_text(&only), "plain");
    }
}
