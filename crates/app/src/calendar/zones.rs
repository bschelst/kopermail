// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The second time zone of the calendar: a short list to pick from, and the hour
//! labels of a day in that zone (summer time of that zone is taken in account).

use lang::tk;
use chrono::{Local, NaiveDate, TimeZone as _};
use chrono_tz::Tz;

/// (IANA name, what the menu shows)
pub const ZONES: &[(&str, &str)] = &[
    ("UTC", "UTC"),
    ("Europe/London", tk!("London, Dublin, Lisbon")),
    ("Europe/Brussels", tk!("Brussels, Amsterdam, Paris, Berlin")),
    ("Europe/Helsinki", tk!("Helsinki, Athens, Kyiv")),
    ("Europe/Istanbul", tk!("Istanbul")),
    ("Europe/Moscow", tk!("Moscow")),
    ("Asia/Dubai", tk!("Dubai")),
    ("Asia/Kolkata", tk!("India")),
    ("Asia/Singapore", tk!("Singapore, Kuala Lumpur")),
    ("Asia/Shanghai", tk!("China, Hong Kong")),
    ("Asia/Tokyo", tk!("Tokyo, Seoul")),
    ("Australia/Sydney", tk!("Sydney, Melbourne")),
    ("Pacific/Auckland", tk!("Auckland")),
    ("America/Sao_Paulo", tk!("Sao Paulo")),
    ("America/New_York", tk!("New York, Toronto")),
    ("America/Chicago", tk!("Chicago, Mexico City")),
    ("America/Denver", tk!("Denver")),
    ("America/Los_Angeles", tk!("Los Angeles, Vancouver")),
];

pub fn parse(name: Option<&str>) -> Option<Tz> {
    name?.trim().parse::<Tz>().ok()
}

/// The short name above the column: the city of the list, else the IANA name.
pub fn short_name(name: &str) -> String {
    ZONES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, l)| lang::text(l).split(',').next().unwrap_or_default().trim().to_owned())
        .unwrap_or_else(|| name.rsplit('/').next().unwrap_or(name).replace('_', " "))
}

/// Our hour `h` of this day, as the time in `tz` ("15:30" for India). A local hour that
/// does not exist (the summer time jump) gives an empty label.
pub fn hour_in(tz: Tz, day: NaiveDate, h: u32) -> String {
    day.and_hms_opt(h, 0, 0)
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map(|t| t.with_timezone(&tz).format("%H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_parse_and_hours_move() {
        for (n, _) in ZONES {
            assert!(parse(Some(n)).is_some(), "{n}");
        }
        assert!(parse(Some("Nowhere/Land")).is_none());
        assert!(parse(None).is_none());
        assert_eq!(short_name("America/New_York"), "New York");
        assert_eq!(short_name("America/Argentina/Buenos_Aires"), "Buenos Aires");
        let day = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        // the local zone of the test machine is not known: only the shape is checked
        let l = hour_in(chrono_tz::Tz::UTC, day, 12);
        assert_eq!(l.len(), 5);
        assert!(l.ends_with(":00") || l.ends_with(":30") || l.ends_with(":45"));
    }
}
