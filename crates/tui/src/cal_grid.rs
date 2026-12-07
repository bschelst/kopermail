// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The calendar as a grid: the days as columns, the hours down. A event is a block from
//! its start to its end, events at the same time share the column. All day events get a
//! own row on top, a line in the color of the brand shows the time now.

use chrono::{Duration as Days, Local, NaiveDate, Timelike};
use mail::calendar::{Event, Response};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph, Wrap};

use crate::cal::{Cal, local, midnight};
use crate::text;
use crate::ui::{ACCENT, DIM, SELECTED, STRONG, pane};

/// a event that is not selected: the brand color, but dark
const BLOCK: Color = Color::Rgb(74, 52, 36);
/// the faint line of each hour
const HOUR_LINE: Color = Color::Rgb(52, 57, 66);
/// width of the hours on the left
const GUTTER: u16 = 6;
/// the hours shown at least, more when a event is earlier or later
const DAY_FROM: u32 = 8;
const DAY_TO: u32 = 18;

/// Where a event is on day `d`: `None` not on it, `Some(None)` all day, else the
/// minutes after midnight of its start and end on that day.
pub(crate) fn on_day(e: &Event, d: NaiveDate) -> Option<Option<(u32, u32)>> {
    if e.all_day {
        // all day is in utc dates, the end is the day after the last
        let day = |ts| chrono::DateTime::from_timestamp(ts, 0).map(|t| t.date_naive());
        let (first, after) = (day(e.start)?, day(e.end)?);
        let after = after.max(first + Days::days(1));
        return (d >= first && d < after).then_some(None);
    }
    let (from, to) = (midnight(d), midnight(d + Days::days(1)));
    let inside = e.start < to && (e.end > from || (e.end == e.start && e.start >= from));
    if !inside {
        return None;
    }
    let minutes = |ts: i64| u32::try_from((ts.clamp(from, to) - from) / 60).unwrap_or(0);
    let start = minutes(e.start);
    // a very short one still gets a line
    let end = minutes(e.end).max(start + 15).min(24 * 60);
    Some(Some((start, end)))
}

/// The indexes of the events on day `d`, all day ones first.
pub(crate) fn of_day(events: &[Event], d: NaiveDate) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..events.len()).filter(|&i| on_day(&events[i], d).is_some()).collect();
    ids.sort_by_key(|&i| (!events[i].all_day, events[i].start));
    ids
}

fn style_of(e: &Event, selected: bool) -> Style {
    if selected {
        return Style::default().bg(ACCENT).fg(Color::Black).add_modifier(Modifier::BOLD);
    }
    if e.is_cancelled || e.response == Response::Declined {
        return Style::default().bg(SELECTED).fg(DIM).add_modifier(Modifier::CROSSED_OUT);
    }
    Style::default().bg(BLOCK).fg(STRONG)
}

/// "? " before a invitation that waits on a answer
fn open_mark(e: &Event) -> &'static str {
    if e.response == Response::NotResponded && !e.is_organizer { "? " } else { "" }
}

/// The hours to show: the working day, longer when a event needs it.
fn hours(cal: &Cal, days: &[NaiveDate]) -> (u32, u32) {
    let (mut from, mut to) = (DAY_FROM, DAY_TO);
    // today shown: the line of now must fit too
    let now = Local::now();
    if days.contains(&now.date_naive()) {
        from = from.min(now.hour());
        to = to.max(now.hour() + 1);
    }
    for d in days {
        for e in &cal.events {
            if let Some(Some((s, en))) = on_day(e, *d) {
                from = from.min(s / 60);
                to = to.max(en.div_ceil(60));
            }
        }
    }
    (from, to.min(24).max(from + 1))
}

/// The grid of `days` (indexes in the week shown) over `area`. Gives where each event
/// landed, for the mouse.
pub fn draw(f: &mut Frame, cal: &Cal, area: Rect, days: &[usize], title: &str) -> Vec<(Rect, usize)> {
    let mut hits = Vec::new();
    let block = pane(title, true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let n = days.len() as u16;
    if n == 0 || inner.width < GUTTER + n * 4 || inner.height < 5 {
        return hits;
    }
    let col_w = (inner.width - GUTTER) / n;
    let first = local(cal.start).date();
    let dates: Vec<NaiveDate> = days.iter().map(|&i| first + Days::days(i as i64)).collect();
    let selected = cal.state.selected();
    let today = Local::now().date_naive();
    let col_x = |i: usize| inner.x + GUTTER + i as u16 * col_w;

    // the days on top
    for (i, (&idx, d)) in days.iter().zip(&dates).enumerate() {
        let label = if n == 1 { d.format("%A %-d %B").to_string() } else { d.format("%a %-d").to_string() };
        let mut st = Style::default().fg(DIM);
        if *d == today {
            st = st.fg(ACCENT).add_modifier(Modifier::BOLD);
        }
        if idx == cal.day && n > 1 {
            st = st.bg(SELECTED).fg(STRONG).add_modifier(Modifier::BOLD);
        }
        let r = Rect::new(col_x(i), inner.y, col_w, 1);
        f.render_widget(Paragraph::new(text::fit(&format!(" {label}"), col_w as usize)).style(st), r);
    }
    let mut y = inner.y + 1;

    // all day: one row, the first one and how many more
    let all_day: Vec<Vec<usize>> = dates
        .iter()
        .map(|d| of_day(&cal.events, *d).into_iter().filter(|&i| cal.events[i].all_day).collect())
        .collect();
    if all_day.iter().any(|v| !v.is_empty()) {
        f.render_widget(Paragraph::new("all").style(Style::default().fg(DIM)), Rect::new(inner.x, y, GUTTER, 1));
        for (i, ids) in all_day.iter().enumerate() {
            let Some(&e0) = ids.first() else { continue };
            let pick = ids.iter().copied().find(|&j| Some(j) == selected).unwrap_or(e0);
            let e = &cal.events[pick];
            let more = if ids.len() > 1 { format!(" +{}", ids.len() - 1) } else { String::new() };
            let label = format!("{}{}{more}", open_mark(e), text::one_line(&e.subject));
            let r = Rect::new(col_x(i) + 1, y, col_w.saturating_sub(1), 1);
            let p = Paragraph::new(text::fit(&label, r.width as usize)).style(style_of(e, Some(pick) == selected));
            f.render_widget(p, r);
            hits.push((r, pick));
        }
        y += 1;
    }

    let rows = inner.y + inner.height - y;
    if rows < 2 {
        return hits;
    }
    let (from_h, to_h) = hours(cal, &dates);
    let total = (to_h - from_h) * 60;
    let row_of = |min: u32| -> u16 {
        let m = min.saturating_sub(from_h * 60).min(total);
        u16::try_from(u64::from(m) * u64::from(rows) / u64::from(total)).unwrap_or(rows)
    };

    // the hours on the left and a faint line over the days, only where a new row starts
    let mut last = None;
    let width = inner.width - GUTTER;
    for h in from_h..to_h {
        let r = row_of(h * 60);
        if r < rows && last != Some(r) {
            let st = Style::default().fg(if h == Local::now().hour() { ACCENT } else { DIM });
            f.render_widget(Paragraph::new(format!("{h:02}:00")).style(st), Rect::new(inner.x, y + r, GUTTER, 1));
            let line = Paragraph::new("┈".repeat(width as usize)).style(Style::default().fg(HOUR_LINE));
            f.render_widget(line, Rect::new(inner.x + GUTTER, y + r, width, 1));
            last = Some(r);
        }
    }
    // a thin line left of each day
    let line: Vec<Line> = (0..rows).map(|_| Line::styled("│", Style::default().fg(SELECTED))).collect();
    for i in 0..dates.len() {
        f.render_widget(Paragraph::new(line.clone()), Rect::new(col_x(i), y, 1, rows));
    }

    for (i, d) in dates.iter().enumerate() {
        let inner_w = col_w.saturating_sub(1);
        // now, under the events
        if *d == today {
            let now = Local::now();
            let r = row_of(now.hour() * 60 + now.minute());
            if r < rows {
                let bar = "─".repeat(inner_w as usize);
                f.render_widget(Paragraph::new(bar).style(Style::default().fg(ACCENT)), Rect::new(col_x(i) + 1, y + r, inner_w, 1));
            }
        }
        // events at the same time each get a lane
        let ids: Vec<(usize, u32, u32)> = of_day(&cal.events, *d)
            .into_iter()
            .filter_map(|j| on_day(&cal.events[j], *d).flatten().map(|(s, e)| (j, s, e)))
            .collect();
        let mut lane_end: Vec<u32> = Vec::new();
        let mut lanes = Vec::with_capacity(ids.len());
        for &(_, s, e) in &ids {
            let lane = match lane_end.iter().position(|&end| end <= s) {
                Some(l) => {
                    lane_end[l] = e;
                    l
                }
                None => {
                    lane_end.push(e);
                    lane_end.len() - 1
                }
            };
            lanes.push(lane);
        }
        let n_lanes = lane_end.len().max(1) as u16;
        let lane_w = (inner_w / n_lanes).max(1);
        for (&(j, s, en), &lane) in ids.iter().zip(&lanes) {
            let e = &cal.events[j];
            let top = row_of(s);
            if top >= rows {
                continue;
            }
            let bottom = row_of(en).max(top + 1).min(rows);
            let x = col_x(i) + 1 + lane as u16 * lane_w;
            let w = if lane as u16 == n_lanes - 1 { inner_w - lane as u16 * lane_w } else { lane_w.saturating_sub(1).max(1) };
            let r = Rect::new(x, y + top, w, bottom - top);
            let time = if w >= 40 {
                format!("{}-{}", local(e.start).format("%H:%M"), local(e.end).format("%H:%M"))
            } else {
                local(e.start).format("%H:%M").to_string()
            };
            let mut lines = if w >= 14 {
                vec![Line::raw(format!("{time} {}{}", open_mark(e), text::one_line(&e.subject)))]
            } else {
                vec![Line::raw(format!("{}{}", open_mark(e), text::one_line(&e.subject)))]
            };
            if !e.location.trim().is_empty() {
                lines.push(Line::raw(text::one_line(&e.location)));
            }
            f.render_widget(Clear, r);
            let p = Paragraph::new(lines).style(style_of(e, Some(j) == selected)).wrap(Wrap { trim: true });
            f.render_widget(p, r);
            hits.push((r, j));
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(start: i64, end: i64, all_day: bool) -> Event {
        Event { start, end, all_day, ..Event::default() }
    }

    #[test]
    fn a_event_is_on_the_days_it_covers() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let at = |h: i64| midnight(d) + h * 3600;
        assert_eq!(on_day(&ev(at(9), at(10), false), d), Some(Some((540, 600))));
        assert_eq!(on_day(&ev(at(9), at(10), false), d + Days::days(1)), None);
        // over midnight: on both days, cut at the day
        let late = ev(at(23), at(25), false);
        assert_eq!(on_day(&late, d), Some(Some((1380, 1440))));
        assert_eq!(on_day(&late, d + Days::days(1)), Some(Some((0, 60))));
        // all day in utc, the end is the day after
        let utc = |d: NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
        let off = ev(utc(d), utc(d + Days::days(2)), true);
        assert_eq!(on_day(&off, d), Some(None));
        assert_eq!(on_day(&off, d + Days::days(1)), Some(None));
        assert_eq!(on_day(&off, d + Days::days(2)), None);
    }
}
