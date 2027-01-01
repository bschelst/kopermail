// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Public holidays per country, made here (no server, no network): the fixed days and
//! the ones that move with Easter or a weekday. National days only, not the regional
//! ones, and no "next monday" when a holiday falls in the weekend.

use lang::{tk, tr};
use chrono::{Datelike as _, NaiveDate, Weekday};

/// (code, name in the menu)
pub const COUNTRIES: &[(&str, &str)] = &[
    ("be", tk!("Belgium")),
    ("nl", tk!("Netherlands")),
    ("lu", tk!("Luxembourg")),
    ("de", tk!("Germany")),
    ("fr", tk!("France")),
    ("gb", tk!("United Kingdom")),
    ("us", tk!("United States")),
];

pub fn country_name(code: &str) -> Option<&'static str> {
    COUNTRIES.iter().find(|(c, _)| *c == code).map(|(_, n)| lang::text(n))
}

/// Easter sunday (gregorian), the anonymous algorithm.
fn easter(year: i32) -> Option<NaiveDate> {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    NaiveDate::from_ymd_opt(year, month as u32, day as u32)
}

/// The n-th weekday of a month (1 = first), or the last one with n = 0.
fn nth(year: i32, month: u32, wd: Weekday, n: u32) -> Option<NaiveDate> {
    if n == 0 {
        let next = if month == 12 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        let mut d = next.pred_opt()?;
        while d.weekday() != wd {
            d = d.pred_opt()?;
        }
        return Some(d);
    }
    NaiveDate::from_weekday_of_month_opt(year, month, wd, n as u8)
}

/// The public holidays of a country in a year, sorted. Unknown country: none.
pub fn holidays(country: &str, year: i32) -> Vec<(NaiveDate, &'static str)> {
    if !(1900..=2200).contains(&year) {
        return Vec::new();
    }
    let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(year, m, day);
    let Some(easter) = easter(year) else {
        return Vec::new();
    };
    let e = |days: i64| easter.checked_add_signed(chrono::Duration::days(days));
    let list: Vec<(Option<NaiveDate>, &'static str)> = match country {
        "be" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(1), tr!("Easter Monday")),
            (d(5, 1), tr!("Labour Day")),
            (e(39), tr!("Ascension Day")),
            (e(50), tr!("Whit Monday")),
            (d(7, 21), tr!("Belgian National Day")),
            (d(8, 15), tr!("Assumption Day")),
            (d(11, 1), tr!("All Saints' Day")),
            (d(11, 11), tr!("Armistice Day")),
            (d(12, 25), tr!("Christmas Day")),
        ],
        "nl" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(-2), tr!("Good Friday")),
            (Some(easter), tr!("Easter Sunday")),
            (e(1), tr!("Easter Monday")),
            // on a sunday it is the day before
            (
                d(4, 27).map(|k| {
                    if k.weekday() == Weekday::Sun {
                        k - chrono::Duration::days(1)
                    } else {
                        k
                    }
                }),
                tr!("King's Day"),
            ),
            (d(5, 5), tr!("Liberation Day")),
            (e(39), tr!("Ascension Day")),
            (e(49), tr!("Whit Sunday")),
            (e(50), tr!("Whit Monday")),
            (d(12, 25), tr!("Christmas Day")),
            (d(12, 26), tr!("Second Christmas Day")),
        ],
        "lu" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(1), tr!("Easter Monday")),
            (d(5, 1), tr!("Labour Day")),
            (d(5, 9), tr!("Europe Day")),
            (e(39), tr!("Ascension Day")),
            (e(50), tr!("Whit Monday")),
            (d(6, 23), tr!("National Day")),
            (d(8, 15), tr!("Assumption Day")),
            (d(11, 1), tr!("All Saints' Day")),
            (d(12, 25), tr!("Christmas Day")),
            (d(12, 26), tr!("St Stephen's Day")),
        ],
        "de" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(-2), tr!("Good Friday")),
            (e(1), tr!("Easter Monday")),
            (d(5, 1), tr!("Labour Day")),
            (e(39), tr!("Ascension Day")),
            (e(50), tr!("Whit Monday")),
            (d(10, 3), tr!("German Unity Day")),
            (d(12, 25), tr!("Christmas Day")),
            (d(12, 26), tr!("Second Christmas Day")),
        ],
        "fr" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(1), tr!("Easter Monday")),
            (d(5, 1), tr!("Labour Day")),
            (d(5, 8), tr!("Victory in Europe Day")),
            (e(39), tr!("Ascension Day")),
            (e(50), tr!("Whit Monday")),
            (d(7, 14), tr!("Bastille Day")),
            (d(8, 15), tr!("Assumption Day")),
            (d(11, 1), tr!("All Saints' Day")),
            (d(11, 11), tr!("Armistice Day")),
            (d(12, 25), tr!("Christmas Day")),
        ],
        "gb" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (e(-2), tr!("Good Friday")),
            (e(1), tr!("Easter Monday")),
            (nth(year, 5, Weekday::Mon, 1), tr!("Early May bank holiday")),
            (nth(year, 5, Weekday::Mon, 0), tr!("Spring bank holiday")),
            (nth(year, 8, Weekday::Mon, 0), tr!("Summer bank holiday")),
            (d(12, 25), tr!("Christmas Day")),
            (d(12, 26), tr!("Boxing Day")),
        ],
        "us" => vec![
            (d(1, 1), tr!("New Year's Day")),
            (nth(year, 1, Weekday::Mon, 3), tr!("Martin Luther King Jr. Day")),
            (nth(year, 2, Weekday::Mon, 3), tr!("Presidents' Day")),
            (nth(year, 5, Weekday::Mon, 0), tr!("Memorial Day")),
            (d(6, 19), tr!("Juneteenth")),
            (d(7, 4), tr!("Independence Day")),
            (nth(year, 9, Weekday::Mon, 1), tr!("Labor Day")),
            (nth(year, 10, Weekday::Mon, 2), tr!("Columbus Day")),
            (d(11, 11), tr!("Veterans Day")),
            (nth(year, 11, Weekday::Thu, 4), tr!("Thanksgiving Day")),
            (d(12, 25), tr!("Christmas Day")),
        ],
        _ => Vec::new(),
    };
    let mut out: Vec<(NaiveDate, &'static str)> = list
        .into_iter()
        .filter_map(|(d, n)| d.map(|d| (d, n)))
        .collect();
    out.sort_by_key(|(d, _)| *d);
    out
}

/// The holidays on one day (none, or one; two on the same day are rare).
pub fn on_day(country: &str, day: NaiveDate) -> Vec<&'static str> {
    holidays(country, day.year())
        .into_iter()
        .filter(|(d, _)| *d == day)
        .map(|(_, n)| n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn easter_is_right() {
        assert_eq!(easter(2024), Some(ymd(2024, 3, 31)));
        assert_eq!(easter(2025), Some(ymd(2025, 4, 20)));
        assert_eq!(easter(2026), Some(ymd(2026, 4, 5)));
        assert_eq!(easter(2027), Some(ymd(2027, 3, 28)));
    }

    #[test]
    fn countries_have_their_days() {
        // 2026: easter 5 april, ascension 14 may, whit monday 25 may
        let be = holidays("be", 2026);
        assert!(be.contains(&(ymd(2026, 4, 6), "Easter Monday")));
        assert!(be.contains(&(ymd(2026, 5, 14), "Ascension Day")));
        assert!(be.contains(&(ymd(2026, 5, 25), "Whit Monday")));
        assert!(be.contains(&(ymd(2026, 7, 21), "Belgian National Day")));
        assert_eq!(be.len(), 10);
        // king's day 2025 fell on a sunday: the saturday
        assert!(holidays("nl", 2025).contains(&(ymd(2025, 4, 26), "King's Day")));
        // thanksgiving 2026: 26 november, memorial day: 25 may
        let us = holidays("us", 2026);
        assert!(us.contains(&(ymd(2026, 11, 26), "Thanksgiving Day")));
        assert!(us.contains(&(ymd(2026, 5, 25), "Memorial Day")));
        assert!(holidays("gb", 2026).contains(&(ymd(2026, 8, 31), "Summer bank holiday")));
        assert!(holidays("xx", 2026).is_empty());
        assert!(holidays("be", 1800).is_empty());
        assert_eq!(on_day("be", ymd(2026, 12, 25)), ["Christmas Day"]);
        for (c, _) in COUNTRIES {
            assert!(!holidays(c, 2026).is_empty(), "{c}");
        }
    }
}
