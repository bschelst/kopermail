// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The statistics made ready to draw, the same for the gateway window and for
//! Settings > Gateway in kopermail: the graph points per range, texts and rows.

use lang::{tk, tr};

use super::stats::{Bytes, ConnStat, GatewayStats};

const DAY: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Range {
    #[default]
    TenMinutes,
    Day,
    Month,
}

impl Range {
    pub const ALL: [Range; 3] = [Range::TenMinutes, Range::Day, Range::Month];

    pub fn label(self) -> &'static str {
        match self {
            Range::TenMinutes => tr!("10 min"),
            Range::Day => tr!("24 h"),
            Range::Month => tr!("30 days"),
        }
    }
}

/// One graph: a value per bar, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chart {
    pub points: Vec<Bytes>,
    /// the values are bytes per second (else bytes per bar, the days)
    pub is_rate: bool,
    /// seconds one bar stands for
    pub bucket: u64,
    /// under the left end, the middle and the right end
    pub labels: [String; 3],
}

impl Chart {
    /// The highest bar (in + out together), for the axis.
    pub fn peak(&self) -> u64 {
        self.points.iter().map(|b| b.total()).max().unwrap_or(0)
    }

    /// Hover text of bar `i`.
    pub fn tip(&self, i: usize) -> String {
        let Some(b) = self.points.get(i) else {
            return String::new();
        };
        let back = (self.points.len() - 1 - i) as u64 * self.bucket;
        let when = if self.bucket >= DAY {
            match back / DAY {
                0 => tr!("today").to_owned(),
                1 => tr!("yesterday").to_owned(),
                n => tr!("{n} days ago", n = n),
            }
        } else {
            ago(back)
        };
        let fmt = |n| if self.is_rate { rate_text(n) } else { size_text(n) };
        tr!("{when}: in {inn}, out {out}", when = when, inn = fmt(b.inn), out = fmt(b.out))
    }
}

fn ago(secs: u64) -> String {
    match secs {
        0..60 => tr!("now").into(),
        60..3600 => tr!("{n} min ago", n = secs / 60),
        _ if secs.is_multiple_of(3600) => tr!("{n} h ago", n = secs / 3600),
        _ => tr!("{h} h {m} min ago", h = secs / 3600, m = (secs % 3600) / 60),
    }
}

/// Average of every `n` values, as rate per second over `secs_each` seconds a value.
fn squeeze(values: &[Bytes], n: usize, secs_each: u64) -> Vec<Bytes> {
    values
        .chunks(n.max(1))
        .map(|c| {
            let sum = c.iter().fold(Bytes::default(), |a, b| a.plus(*b));
            let secs = (c.len() as u64 * secs_each).max(1);
            Bytes::new(sum.inn / secs, sum.out / secs)
        })
        .collect()
}

/// The graph for one range: 120 bars of 5 s, 144 of 10 min, or 30 days.
pub fn chart(s: &GatewayStats, range: Range) -> Chart {
    match range {
        Range::TenMinutes => Chart {
            points: squeeze(&s.per_second, 5, 1),
            is_rate: true,
            bucket: 5,
            labels: [ago(600), ago(300), ago(0)],
        },
        Range::Day => Chart {
            points: squeeze(&s.per_minute, 10, 60),
            is_rate: true,
            bucket: 600,
            labels: [ago(DAY), ago(DAY / 2), ago(0)],
        },
        Range::Month => {
            let today = s.now / DAY;
            let points = (0..super::stats::DAYS as u64)
                .rev()
                .map(|back| {
                    let day = today.saturating_sub(back);
                    s.per_day
                        .iter()
                        .find(|d| d.day == day)
                        .map(|d| d.bytes)
                        .unwrap_or_default()
                })
                .collect();
            Chart {
                points,
                is_rate: false,
                bucket: DAY,
                labels: [tr!("{n} days ago", n = 30), tr!("{n} days ago", n = 15), tr!("today").into()],
            }
        }
    }
}

/// The top of the axis: the peak rounded up to 1, 2 or 5 times a power of 1024 or
/// of ten under it, so the labels read round ("2 MB/s", "500 KB/s"). At least 1.
pub fn nice_top(peak: u64) -> u64 {
    if peak <= 1 {
        return 1;
    }
    let mut unit = 1u64;
    while unit.saturating_mul(1024) <= peak && unit < 1 << 50 {
        unit *= 1024;
    }
    let mut pow = unit;
    while pow.saturating_mul(10) < peak {
        pow = pow.saturating_mul(10);
    }
    for step in [1u64, 2, 5, 10] {
        let top = pow.saturating_mul(step);
        if top >= peak {
            return top;
        }
    }
    peak
}

/// Pixel height of a bar of `value` on a axis to `top`, at least 1 when there is
/// anything, never higher than `height`.
pub fn bar_px(value: u64, top: u64, height: u32) -> u32 {
    if value == 0 || height == 0 {
        return 0;
    }
    let h = (value as f64 / top.max(1) as f64 * f64::from(height)).round() as u32;
    h.clamp(1, height)
}

/// Left and right pixel of bar `i` of `n` over `width`, a gap of 1 px between bars
/// when they are wide enough for it.
pub fn bar_span(i: usize, n: usize, width: u32) -> (u32, u32) {
    let n = n.max(1) as u64;
    let w = u64::from(width);
    let x0 = (i as u64 * w / n) as u32;
    let x1 = ((i as u64 + 1) * w / n) as u32;
    let gap = u32::from(x1.saturating_sub(x0) >= 3);
    (x0, x1.saturating_sub(gap).max(x0 + 1).min(width.max(1)))
}

/// 1536 -> "1.5 KB"
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn rate_text(bytes_per_sec: u64) -> String {
    format!("{}/s", size_text(bytes_per_sec))
}

/// "3 min", "2 h 5 min", "4 d 1 h"
pub fn duration_text(secs: u64) -> String {
    match secs {
        0..60 => tr!("under a minute").into(),
        60..3600 => tr!("{n} min", n = secs / 60),
        3600..DAY => tr!("{h} h {m} min", h = secs / 3600, m = (secs % 3600) / 60),
        _ => tr!("{d} d {h} h", d = secs / DAY, h = (secs % DAY) / 3600),
    }
}

/// The heads of the table, shown with `lang::text`.
pub const COLUMNS: [&str; 6] =
    [tk!("Account"), tk!("User"), tk!("From"), tk!("Connected"), tk!("In / out"), tk!("Now")];

/// The cells of one table row, in COLUMNS order.
pub fn row(c: &ConnStat, now: u64) -> [String; 6] {
    [
        // the name kopermail sent, else the pseudonym of the account
        if c.name.is_empty() { c.account.clone() } else { c.name.clone() },
        c.user.clone(),
        c.peer.clone(),
        duration_text(now.saturating_sub(c.since)),
        format!("{} / {}", size_text(c.bytes.inn), size_text(c.bytes.out)),
        // in and out together, the table stays narrow enough for a full IPv6 address
        rate_text(c.rate.total()),
    ]
}

/// The totals as (label, value) pairs.
pub fn totals(s: &GatewayStats) -> Vec<(&'static str, String)> {
    let both = |b: Bytes| tr!("{inn} in, {out} out", inn = size_text(b.inn), out = size_text(b.out));
    let now_rate = s.conns.iter().fold(Bytes::default(), |a, c| a.plus(c.rate));
    vec![
        (tr!("Open now"), s.conns.len().to_string()),
        (tr!("Throughput now"), tr!("{inn} in, {out} out", inn = rate_text(now_rate.inn), out = rate_text(now_rate.out))),
        (tr!("Today"), both(s.today())),
        (tr!("Last 30 days"), both(s.month())),
        (tr!("Since start"), both(s.since_start)),
        (
            tr!("Up for"),
            tr!("{time} ({n} connections)", time = duration_text(s.now.saturating_sub(s.started)), n = s.served),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::stats::{DayTotal, MINUTES, SECONDS};
    use super::*;

    fn stats() -> GatewayStats {
        GatewayStats {
            now: 100 * DAY + 3600,
            started: 100 * DAY,
            per_second: vec![Bytes::new(10, 20); SECONDS],
            per_minute: vec![Bytes::new(600, 1200); MINUTES],
            per_day: vec![
                DayTotal { day: 99, bytes: Bytes::new(5, 5) },
                DayTotal { day: 100, bytes: Bytes::new(7, 7) },
            ],
            ..GatewayStats::default()
        }
    }

    #[test]
    fn ranges_have_the_right_bars() {
        let s = stats();
        let ten = chart(&s, Range::TenMinutes);
        assert_eq!(ten.points.len(), 120);
        assert_eq!(ten.points[0], Bytes::new(10, 20), "a rate per second");
        let day = chart(&s, Range::Day);
        assert_eq!(day.points.len(), 144);
        assert_eq!(day.points[0], Bytes::new(10, 20));
        let month = chart(&s, Range::Month);
        assert_eq!(month.points.len(), 30);
        assert_eq!(month.points[29], Bytes::new(7, 7));
        assert_eq!(month.points[28], Bytes::new(5, 5));
        assert_eq!(month.points[0], Bytes::default());
        assert_eq!(month.tip(29), "today: in 7 B, out 7 B");
        assert_eq!(month.tip(28), "yesterday: in 5 B, out 5 B");
        assert!(ten.tip(0).starts_with("9 min ago"), "{}", ten.tip(0));
        assert_eq!(ten.tip(500), "");
    }

    #[test]
    fn empty_stats_draw_flat() {
        let s = GatewayStats::default();
        for r in Range::ALL {
            let c = chart(&s, r);
            assert_eq!(c.peak(), 0);
        }
        assert_eq!(chart(&s, Range::Month).points.len(), 30);
    }

    #[test]
    fn axis_tops_are_round_and_never_below_the_peak() {
        assert_eq!(nice_top(0), 1);
        assert_eq!(nice_top(7), 10);
        assert_eq!(nice_top(1500), 2048);
        assert_eq!(nice_top(3 * 1024 * 1024), 5 * 1024 * 1024);
        for peak in [1u64, 999, 1024, 123_456_789, u64::MAX / 3, u64::MAX] {
            assert!(nice_top(peak) >= peak, "{peak}");
        }
    }

    #[test]
    fn bars_fit_in_the_plot() {
        assert_eq!(bar_px(0, 100, 200), 0);
        assert_eq!(bar_px(1, u64::MAX, 200), 1, "a tiny value still shows");
        assert_eq!(bar_px(100, 100, 200), 200);
        assert_eq!(bar_px(u64::MAX, 100, 200), 200, "a spike over the top is cut");
        let n = 144;
        let mut last = 0;
        for i in 0..n {
            let (a, b) = bar_span(i, n, 700);
            assert!(a >= last && b > a && b <= 700, "{i}: {a}..{b}");
            last = b;
        }
        assert_eq!(bar_span(0, 0, 0), (0, 1));
    }

    #[test]
    fn texts() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(500 * 1024 * 1024), "500 MB");
        assert_eq!(size_text(u64::MAX), "16777216 TB");
        assert_eq!(rate_text(2048), "2.0 KB/s");
        assert_eq!(duration_text(30), "under a minute");
        assert_eq!(duration_text(3900), "1 h 5 min");
        assert_eq!(duration_text(DAY + 7200), "1 d 2 h");
        let t = totals(&stats());
        assert_eq!(t[2].1, "7 B in, 7 B out");
        assert_eq!(t[5].1, "1 h 0 min (0 connections)");
    }
}
