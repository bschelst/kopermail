// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Dates, times and the first day of the week.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeFormat {
    #[default]
    H24,
    H12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    #[default]
    Monday,
    Sunday,
}

/// How a date is written where it is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateStyle {
    /// 29 Nov 2026
    #[default]
    Names,
    /// 29/11/2026
    Numbers,
    /// 11/29/2026, like in the US
    Us,
    /// 2026-11-29
    Iso,
}

impl DateStyle {
    pub const ALL: [Self; 4] = [Self::Names, Self::Numbers, Self::Us, Self::Iso];

    /// The same without the year, for the mail list: a day of this year.
    pub fn short_pattern(self) -> &'static str {
        match self {
            Self::Names => "%a %-d %b",
            Self::Numbers => "%a %d/%m",
            Self::Us => "%a %m/%d",
            Self::Iso => "%a %m-%d",
        }
    }

    /// The day with its weekday in front, for the dates in the mail list and the reader.
    pub const fn day_pattern(self) -> &'static str {
        match self {
            Self::Names => "%a %-d %b %Y",
            Self::Numbers => "%a %d/%m/%Y",
            Self::Us => "%a %m/%d/%Y",
            Self::Iso => "%a %Y-%m-%d",
        }
    }

    /// The day as a chrono pattern.
    pub const fn pattern(self) -> &'static str {
        match self {
            Self::Names => "%-d %b %Y",
            Self::Numbers => "%d/%m/%Y",
            Self::Us => "%m/%d/%Y",
            Self::Iso => "%Y-%m-%d",
        }
    }

    /// A day as it looks, for the buttons in the settings.
    pub const fn example(self) -> &'static str {
        match self {
            Self::Names => "29 Nov 2026",
            Self::Numbers => "29/11/2026",
            Self::Us => "11/29/2026",
            Self::Iso => "2026-11-29",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Regional {
    pub time_format: TimeFormat,
    pub week_start: WeekStart,
    pub date_style: DateStyle,
}

impl Regional {
    /// What a short date needs: the clock and how a day is written.
    pub const fn day_and_time(&self) -> (TimeFormat, DateStyle) {
        (self.time_format, self.date_style)
    }
}
