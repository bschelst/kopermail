// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Small text helpers of the template variables: names, subjects, dates, greetings.

use chrono::{Datelike as _, NaiveDateTime, Timelike as _};

use super::Lang;

/// First and last name from a display name. "Last, First" is turned around, quotes
/// go, "Jan van der Berg" gives Jan and "van der Berg". Without a name the part of
/// the address before the @ is used ("ann.smith" gives Ann and Smith).
pub fn split_name(display: &str, addr: &str) -> (String, String) {
    let clean: String = display
        .trim()
        .trim_matches(['"', '\''])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // an address as the name is no name
    let clean = if clean.contains('@') { String::new() } else { clean };
    if let Some((last, first)) = clean.split_once(',') {
        let (first, last) = (first.trim(), last.trim());
        if !first.is_empty() && !last.is_empty() {
            return (first.to_owned(), last.to_owned());
        }
    }
    let mut words = clean.split(' ').filter(|w| !w.is_empty());
    match words.next() {
        Some(first) => (first.to_owned(), words.collect::<Vec<_>>().join(" ")),
        None => from_address(addr),
    }
}

fn from_address(addr: &str) -> (String, String) {
    let local = addr.split('@').next().unwrap_or_default();
    let mut parts = local
        .split(['.', '_', '-'])
        .filter(|p| !p.is_empty() && p.chars().all(char::is_alphabetic))
        .map(capital);
    let first = parts.next().unwrap_or_default();
    let last = parts.collect::<Vec<_>>().join(" ");
    (first, last)
}

fn capital(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}

/// The subject without the reply and forward marks in front ("RE: FW: Plan" is "Plan").
pub fn strip_subject(s: &str) -> String {
    const MARKS: [&str; 9] = ["re", "fw", "fwd", "aw", "wg", "antw", "tr", "sv", "vs"];
    let mut rest = s.trim();
    loop {
        let Some((head, tail)) = rest.split_once(':') else {
            return rest.to_owned();
        };
        let h = head.trim().to_ascii_lowercase();
        // "RE[2]" counts too
        let h = h.split('[').next().unwrap_or_default().trim();
        if MARKS.contains(&h) {
            rest = tail.trim_start();
        } else {
            return rest.to_owned();
        }
    }
}

const DAYS_EN: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const DAYS_NL: [&str; 7] = [
    "maandag",
    "dinsdag",
    "woensdag",
    "donderdag",
    "vrijdag",
    "zaterdag",
    "zondag",
];
const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_NL: [&str; 12] = [
    "januari",
    "februari",
    "maart",
    "april",
    "mei",
    "juni",
    "juli",
    "augustus",
    "september",
    "oktober",
    "november",
    "december",
];

pub fn day_name(t: &NaiveDateTime, lang: Lang) -> &'static str {
    let i = t.weekday().num_days_from_monday() as usize;
    match lang {
        Lang::Nl => DAYS_NL[i],
        Lang::En => DAYS_EN[i],
    }
}

fn month_name(t: &NaiveDateTime, lang: Lang) -> &'static str {
    let i = t.month0() as usize;
    match lang {
        Lang::Nl => MONTHS_NL[i],
        Lang::En => MONTHS_EN[i],
    }
}

/// A date as the regional setting has it: "1 Dec 2026" or "01/12/2026".
pub fn date(t: &NaiveDateTime, numbers: bool) -> String {
    if numbers {
        t.format("%d/%m/%Y").to_string()
    } else {
        t.format("%-d %b %Y").to_string()
    }
}

/// A time as the regional setting has it: "14:05" or "2:05 PM".
pub fn time(t: &NaiveDateTime, h12: bool) -> String {
    if h12 {
        t.format("%-I:%M %p").to_string()
    } else {
        t.format("%H:%M").to_string()
    }
}

/// A date in an own pattern like "dd-MM-yyyy" (the way of The Bat! and windows):
/// yyyy yy MMMM MMM MM M dddd ddd dd d HH H hh h mm ss tt, the rest stays as it is.
pub fn date_format(t: &NaiveDateTime, pattern: &str, lang: Lang) -> String {
    const TOKENS: [&str; 17] = [
        "yyyy", "MMMM", "dddd", "MMM", "ddd", "yy", "MM", "dd", "HH", "hh", "mm", "ss", "tt", "M",
        "d", "H", "h",
    ];
    let mut out = String::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        let Some(tok) = TOKENS.iter().find(|t| rest.starts_with(**t)) else {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let hour12 = match t.hour() % 12 {
            0 => 12,
            h => h,
        };
        let part = match *tok {
            "yyyy" => format!("{:04}", t.year()),
            "yy" => format!("{:02}", t.year().rem_euclid(100)),
            "MMMM" => month_name(t, lang).to_owned(),
            "MMM" => month_name(t, lang).chars().take(3).collect(),
            "MM" => format!("{:02}", t.month()),
            "M" => t.month().to_string(),
            "dddd" => day_name(t, lang).to_owned(),
            "ddd" => day_name(t, lang).chars().take(3).collect(),
            "dd" => format!("{:02}", t.day()),
            "d" => t.day().to_string(),
            "HH" => format!("{:02}", t.hour()),
            "H" => t.hour().to_string(),
            "hh" => format!("{hour12:02}"),
            "h" => hour12.to_string(),
            "mm" => format!("{:02}", t.minute()),
            "ss" => format!("{:02}", t.second()),
            _ => if t.hour() < 12 { "AM" } else { "PM" }.to_owned(),
        };
        out.push_str(&part);
        rest = &rest[tok.len()..];
    }
    out
}

/// Good morning, afternoon or evening by the hour.
pub fn greeting(hour: u32, lang: Lang) -> &'static str {
    match (lang, hour) {
        (Lang::Nl, 0..12) => "Goedemorgen",
        (Lang::Nl, 12..18) => "Goedemiddag",
        (Lang::Nl, _) => "Goedenavond",
        (Lang::En, 0..12) => "Good morning",
        (Lang::En, 12..18) => "Good afternoon",
        (Lang::En, _) => "Good evening",
    }
}

/// The language of a template from its words: dutch when it clearly has more dutch
/// little words than english ones, else english.
pub fn guess_lang(text: &str) -> Lang {
    const NL: [&str; 14] = [
        "de", "het", "een", "en", "van", "ik", "je", "u", "met", "voor", "niet", "dat", "groeten",
        "beste",
    ];
    const EN: [&str; 12] = [
        "the", "and", "a", "you", "to", "of", "for", "with", "not", "that", "regards", "dear",
    ];
    let words: Vec<String> = strip_tags(text)
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let nl = words.iter().filter(|w| NL.contains(&w.as_str())).count();
    let en = words.iter().filter(|w| EN.contains(&w.as_str())).count();
    if nl >= 2 && nl > en { Lang::Nl } else { Lang::En }
}

/// Html to plain text, roughly: tags out, the common entities back, a block or <br>
/// is a new line.
pub fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for c in html.chars() {
        match (in_tag, c) {
            (false, '<') => {
                in_tag = true;
                tag.clear();
            }
            (true, '>') => {
                in_tag = false;
                let t = tag.trim_start_matches('/').to_ascii_lowercase();
                let name = t.split([' ', '/']).next().unwrap_or_default();
                if matches!(name, "br" | "div" | "p" | "li" | "tr" | "blockquote")
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
            }
            (true, c) => tag.push(c),
            (false, c) => out.push(c),
        }
    }
    unescape(out.trim_end_matches('\n'))
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn unescape(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn at(h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 3, 5)
            .unwrap()
            .and_hms_opt(h, m, 7)
            .unwrap()
    }

    #[test]
    fn names_in_both_orders() {
        assert_eq!(split_name("Smith, Ann", ""), ("Ann".into(), "Smith".into()));
        assert_eq!(split_name("\"Peeters, Jan\"", ""), ("Jan".into(), "Peeters".into()));
        assert_eq!(split_name("Ann Smith", ""), ("Ann".into(), "Smith".into()));
        assert_eq!(
            split_name("Jan van der Berg", ""),
            ("Jan".into(), "van der Berg".into())
        );
        assert_eq!(split_name("Cher", ""), ("Cher".into(), String::new()));
        assert_eq!(
            split_name("", "ann.smith@example.com"),
            ("Ann".into(), "Smith".into())
        );
        assert_eq!(split_name("bob@x.com", "bob@x.com"), ("Bob".into(), String::new()));
        assert_eq!(split_name("", ""), (String::new(), String::new()));
    }

    #[test]
    fn subject_marks_go() {
        assert_eq!(strip_subject("RE: FW: Plan"), "Plan");
        assert_eq!(strip_subject("Re[2]: Antw: Offerte"), "Offerte");
        assert_eq!(strip_subject("Plan: phase 2"), "Plan: phase 2");
        assert_eq!(strip_subject("  fwd:  Hi "), "Hi");
    }

    #[test]
    fn dates_and_times() {
        let t = at(14, 5);
        assert_eq!(date(&t, false), "5 Mar 2026");
        assert_eq!(date(&t, true), "05/03/2026");
        assert_eq!(time(&t, false), "14:05");
        assert_eq!(time(&t, true), "2:05 PM");
        assert_eq!(date_format(&t, "dd-MM-yyyy", Lang::En), "05-03-2026");
        assert_eq!(date_format(&t, "dddd d MMMM yy", Lang::En), "Thursday 5 March 26");
        assert_eq!(date_format(&t, "ddd d MMM", Lang::Nl), "don 5 maa");
        assert_eq!(date_format(&t, "h:mm tt / HH:mm:ss", Lang::En), "2:05 PM / 14:05:07");
        assert_eq!(day_name(&t, Lang::Nl), "donderdag");
    }

    #[test]
    fn greetings_by_hour_and_language() {
        assert_eq!(greeting(8, Lang::En), "Good morning");
        assert_eq!(greeting(12, Lang::En), "Good afternoon");
        assert_eq!(greeting(19, Lang::En), "Good evening");
        assert_eq!(greeting(0, Lang::Nl), "Goedemorgen");
        assert_eq!(greeting(15, Lang::Nl), "Goedemiddag");
        assert_eq!(greeting(23, Lang::Nl), "Goedenavond");
    }

    #[test]
    fn language_of_a_template() {
        assert_eq!(guess_lang("<div>Beste klant, met vriendelijke groeten</div>"), Lang::Nl);
        assert_eq!(guess_lang("Dear customer, thank you for the mail"), Lang::En);
        assert_eq!(guess_lang("{{KM_Greeting}}"), Lang::En);
    }

    #[test]
    fn html_to_text() {
        assert_eq!(strip_tags("<div>a &amp; b</div><div>c<br>d</div>"), "a & b\nc\nd");
        assert_eq!(escape("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
    }
}
