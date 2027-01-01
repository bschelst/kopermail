// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The scheduling assistant in the event form, like Outlook: per person a row with
//! the half hours of the picked day, busy or free (getSchedule of graph, only work
//! accounts). A click on a half hour moves the meeting there, "First free time" finds
//! the first spot where everyone can.

use lang::tr;
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone as _, Timelike as _, Utc};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use serde_json::{Value, json};

use crate::state::Shell;
use crate::theme::Palette;

/// the grid runs from 7:00 to 19:00 in half hours
const FIRST_HOUR: u32 = 7;
const SLOT_MIN: u32 = 30;
pub(super) const SLOTS: usize = 24;
/// at most this many people asked at once (getSchedule takes more, the grid not)
const MAX_PEOPLE: usize = 20;
const NAME_W: f32 = 74.;
const CELL_W: f32 = 10.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Free,
    Tentative,
    Busy,
    Away,
    /// working elsewhere: still there for a meeting
    Elsewhere,
    /// no answer for this one (an outside address, or the server did not say)
    Unknown,
}

impl Slot {
    fn of(c: char) -> Self {
        match c {
            '0' => Self::Free,
            '1' => Self::Tentative,
            '2' => Self::Busy,
            '3' => Self::Away,
            '4' => Self::Elsewhere,
            _ => Self::Unknown,
        }
    }

    /// Can the person come then. Unknown counts as yes, else one outside address
    /// would block the whole day.
    fn can(self) -> bool {
        matches!(self, Self::Free | Self::Elsewhere | Self::Unknown)
    }
}

/// What the grid shows: for which day, per address its half hours.
#[derive(Debug, Clone, Default)]
pub(crate) struct Avail {
    pub day: Option<NaiveDate>,
    pub rows: Vec<(String, Vec<Slot>)>,
    pub loading: bool,
    pub error: Option<String>,
    /// the people of the rows, when it is not the same list anymore the grid is old
    pub asked: Vec<String>,
    /// which ask this is, a late answer of an older ask is thrown away
    pub ticket: i64,
}

/// The answer of getSchedule in the order of `asked`, every row SLOTS long. Who is
/// not in the answer (or has an error there) gets a row of Unknown.
pub(super) fn parse_views(v: &Value, asked: &[String]) -> Vec<(String, Vec<Slot>)> {
    let found: Vec<(String, String)> = v
        .get("value")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(|s| {
                    let id = s.get("scheduleId")?.as_str()?.to_ascii_lowercase();
                    let view = s.get("availabilityView")?.as_str()?.to_owned();
                    Some((id, view))
                })
                .collect()
        })
        .unwrap_or_default();
    asked
        .iter()
        .map(|a| {
            let view = found
                .iter()
                .find(|(id, _)| id.eq_ignore_ascii_case(a))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let mut cells: Vec<Slot> = view.chars().take(SLOTS).map(Slot::of).collect();
            cells.resize(SLOTS, Slot::Unknown);
            (a.clone(), cells)
        })
        .collect()
}

/// The first half hour from `from` on where everybody can for `need` half hours.
pub(super) fn first_free(rows: &[(String, Vec<Slot>)], from: usize, need: usize) -> Option<usize> {
    let need = need.max(1);
    (from..=SLOTS.saturating_sub(need)).find(|&i| {
        rows.iter()
            .all(|(_, cells)| cells.get(i..i + need).is_some_and(|c| c.iter().all(|b| b.can())))
    })
}

pub(super) fn slot_time(i: usize) -> Option<NaiveTime> {
    let min = FIRST_HOUR * 60 + SLOT_MIN * u32::try_from(i).ok()?;
    NaiveTime::from_hms_opt(min / 60, min % 60, 0)
}

/// The half hour a time falls in, None outside the grid.
pub(super) fn slot_of(t: NaiveTime) -> Option<usize> {
    let min = (t.hour() * 60 + t.minute()).checked_sub(FIRST_HOUR * 60)?;
    let i = usize::try_from(min / SLOT_MIN).ok()?;
    (i < SLOTS).then_some(i)
}

/// 7:00 and 19:00 of the day on this computer, in utc.
fn day_range(day: NaiveDate) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let at = |h: u32| {
        Local
            .from_local_datetime(&day.and_hms_opt(h, 0, 0)?)
            .earliest()
            .map(|t| t.with_timezone(&Utc))
    };
    let span = u32::try_from(SLOTS).ok()? * SLOT_MIN / 60;
    Some((at(FIRST_HOUR)?, at(FIRST_HOUR + span)?))
}

async fn fetch(h: session::SessionHandle, addrs: Vec<String>, start: DateTime<Utc>, end: DateTime<Utc>) -> anyhow::Result<Value> {
    let fmt = |t: DateTime<Utc>| t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let body = json!({
        "schedules": addrs,
        "startTime": {"dateTime": fmt(start), "timeZone": "UTC"},
        "endTime": {"dateTime": fmt(end), "timeZone": "UTC"},
        "availabilityViewInterval": SLOT_MIN,
    });
    let req = session::FetchRequest {
        method: session::Method::Post,
        path: format!("{}v1.0/me/calendar/getSchedule", session::GRAPH),
        body: Some(body),
        prefer: None,
        binary: false,
        chunk: None,
        text_body: false,
        image: None,
        piece: None,
    };
    Ok(h.request(req).await?.unwrap_or(Value::Null))
}

/// Made up for the demo: busy in the morning for one, lunch for all.
fn demo_rows(addrs: &[String]) -> Vec<(String, Vec<Slot>)> {
    addrs
        .iter()
        .enumerate()
        .map(|(n, a)| {
            let cells = (0..SLOTS)
                .map(|i| match i {
                    10 | 11 => Slot::Busy,
                    3..=5 if n == 1 => Slot::Busy,
                    14 if n == 0 => Slot::Tentative,
                    _ => Slot::Free,
                })
                .collect();
            (a.clone(), cells)
        })
        .collect()
}

impl Shell {
    fn sched_day(&self, cx: &gpui::App) -> Option<NaiveDate> {
        match self.cal.form.as_ref()?.day.read(cx).date() {
            Date::Single(Some(d)) => Some(d),
            _ => None,
        }
    }

    /// The people to ask: yourself first, then the attendees, bare and lower case.
    fn sched_people(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let me = self.account.as_ref().map(|a| a.1.to_ascii_lowercase());
        let all = me.into_iter().chain(self.cal.form.iter().flat_map(|f| {
            f.attendees
                .iter()
                .filter_map(|a| mail::bare_address(a).map(str::to_ascii_lowercase))
                .collect::<Vec<_>>()
        }));
        for a in all.filter(|a| a.contains('@')) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out.truncate(MAX_PEOPLE);
        out
    }

    /// The grid when it is still good: same day and same people as now in the form.
    fn sched_avail(&self, cx: &gpui::App) -> Option<&Avail> {
        let day = self.sched_day(cx);
        let people = self.sched_people();
        self.cal.form.as_ref()?.avail.as_ref().filter(|a| a.day == day && a.asked == people)
    }

    /// Only a work account has the free / busy of colleagues.
    fn sched_possible(&self) -> bool {
        self.demo || matches!(self.kind_of(&self.active_id), settings::AccountKind::Microsoft)
    }

    pub(super) fn sched_load(&mut self, cx: &mut Context<Self>) {
        let (Some(day), people) = (self.sched_day(cx), self.sched_people()) else {
            return;
        };
        let Some((start, end)) = day_range(day) else {
            return;
        };
        let Some(f) = self.cal.form.as_mut() else {
            return;
        };
        if self.demo {
            let rows = demo_rows(&people);
            f.avail = Some(Avail { day: Some(day), rows, asked: people, ..Avail::default() });
            cx.notify();
            return;
        }
        let ticket = chrono::Utc::now().timestamp_micros();
        let asked = people.clone();
        f.avail = Some(Avail { day: Some(day), loading: true, asked: asked.clone(), ticket, ..Avail::default() });
        cx.notify();
        self.server(
            tr!("Asking the calendars"),
            move |h| async move { Ok(fetch(h, people, start, end).await.map_err(|e| format!("{e:#}"))) },
            move |shell, answer: Result<Value, String>, cx| {
                // the form was closed, or an other ask came after this one
                let Some(f) = shell.cal.form.as_mut().filter(|f| f.avail.as_ref().is_some_and(|a| a.ticket == ticket)) else {
                    return;
                };
                f.avail = Some(match answer {
                    Ok(v) => Avail { day: Some(day), rows: parse_views(&v, &asked), asked, ticket, ..Avail::default() },
                    Err(e) => {
                        tracing::info!("getSchedule: {e}");
                        Avail {
                            day: Some(day),
                            error: Some(tr!("The calendars of these people can not be read now").into()),
                            asked,
                            ticket,
                            ..Avail::default()
                        }
                    }
                });
                cx.notify();
            },
            cx,
        );
    }

    /// The meeting to half hour `i` of the day, the length stays.
    fn sched_pick(&mut self, i: usize, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let fmt = self.settings.regional.time_format;
        let (Some(f), Some(t)) = (self.cal.form.as_ref(), slot_time(i)) else {
            return;
        };
        let start = super::form::time_label(t, fmt);
        let end = super::form::time_label(t + chrono::Duration::minutes(f.length), fmt);
        f.from.clone().update(cx, |s, cx| s.set_selected_value(&start, window, cx));
        f.to.clone().update(cx, |s, cx| s.set_selected_value(&end, window, cx));
        cx.notify();
    }

    fn sched_first_free(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(f) = self.cal.form.as_ref() else {
            return;
        };
        let Some(a) = self.sched_avail(cx) else {
            return;
        };
        let need = usize::try_from((f.length.max(1) + i64::from(SLOT_MIN) - 1) / i64::from(SLOT_MIN)).unwrap_or(1);
        // today: not in the past, and after the last half hour there is nothing left
        let now = Local::now();
        let from = if a.day == Some(now.date_naive()) {
            match slot_of(now.time()) {
                Some(i) => Some(i + 1),
                None if now.hour() < FIRST_HOUR => Some(0),
                None => None,
            }
        } else {
            Some(0)
        };
        match from.and_then(|from| first_free(&a.rows, from, need)) {
            Some(i) => self.sched_pick(i, window, cx),
            None => {
                if let Some(f) = self.cal.form.as_mut() {
                    f.error = Some(tr!("No time that day where everybody can, try an other day").into());
                }
                cx.notify();
            }
        }
    }

    /// The block under People: a button to ask, then the grid.
    pub(super) fn sched_view(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.cal.form.as_ref()?;
        if f.all_day || f.attendees.is_empty() || !self.sched_possible() {
            return None;
        }
        let avail = self.sched_avail(cx);
        let has_rows = avail.is_some_and(|a| !a.rows.is_empty());
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().text_xs().text_color(p.muted).child(tr!("Availability")))
            .child(
                Button::new("sched-load")
                    .label(if avail.is_some() { tr!("Refresh") } else { tr!("Show availability") })
                    .xsmall()
                    .outline()
                    .tooltip(tr!("When the people are busy that day, from their calendars"))
                    .on_click(cx.listener(|this, _, _, cx| this.sched_load(cx))),
            )
            .when_some_first_free(has_rows, cx);
        let mut out = v_flex().gap_1().child(head);
        let Some(a) = avail else {
            return Some(out);
        };
        if a.loading {
            return Some(out.child(div().text_xs().text_color(p.muted).child(tr!("Asking the calendars..."))));
        }
        if let Some(e) = &a.error {
            return Some(out.child(div().text_xs().text_color(p.muted).child(SharedString::from(e.clone()))));
        }
        let picked = super::form::picked_time(&f.from, cx).and_then(slot_of);
        let need = usize::try_from((f.length.max(1) + i64::from(SLOT_MIN) - 1) / i64::from(SLOT_MIN)).unwrap_or(1);
        let in_meeting = move |i: usize| picked.is_some_and(|s| i >= s && i < s + need);
        out = out.child(hour_axis(p));
        let me = self.account.as_ref().map(|a| a.1.to_ascii_lowercase());
        for (n, (who, cells)) in a.rows.iter().enumerate() {
            let name = if me.as_deref() == Some(who.as_str()) {
                tr!("You").to_owned()
            } else {
                who.split('@').next().unwrap_or(who).to_owned()
            };
            let mut row = h_flex().child(
                div()
                    .w(px(NAME_W))
                    .flex_none()
                    .truncate()
                    .text_xs()
                    .child(SharedString::from(name)),
            );
            for (i, b) in cells.iter().enumerate() {
                row = row.child(
                    div()
                        .id(("sched-cell", n * SLOTS + i))
                        .w(px(CELL_W))
                        .h(px(14.))
                        .flex_none()
                        .bg(cell_color(*b, p))
                        .border_t_1()
                        .border_b_1()
                        .border_color(if in_meeting(i) { p.text } else { p.border })
                        .when(i % 2 == 0, |d| d.border_l_1())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.sched_pick(i, window, cx))),
                );
            }
            out = out.child(row.id(("sched-row", n)).tooltip_text(who.clone()));
        }
        Some(out.child(legend(p)))
    }
}

/// "First free time" next to the ask button, once there is a grid.
trait FirstFree {
    fn when_some_first_free(self, show: bool, cx: &mut Context<Shell>) -> Self;
}

impl FirstFree for gpui::Div {
    fn when_some_first_free(self, show: bool, cx: &mut Context<Shell>) -> Self {
        if !show {
            return self;
        }
        self.child(
            Button::new("sched-first")
                .label(tr!("First free time"))
                .xsmall()
                .primary()
                .tooltip(tr!("The first half hour of that day where everybody can"))
                .on_click(cx.listener(|this, _, window, cx| this.sched_first_free(window, cx))),
        )
    }
}

trait TooltipText {
    fn tooltip_text(self, t: String) -> Self;
}

impl TooltipText for gpui::Stateful<Div> {
    fn tooltip_text(self, t: String) -> Self {
        let t = SharedString::from(t);
        self.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(t.clone()).build(window, cx))
    }
}

fn cell_color(b: Slot, p: &Palette) -> gpui::Hsla {
    match b {
        Slot::Free => p.bg,
        Slot::Tentative => p.accent.opacity(0.4),
        Slot::Busy => p.accent,
        Slot::Away => gpui::hsla(0.78, 0.45, 0.55, 1.0),
        Slot::Elsewhere => p.success.opacity(0.5),
        Slot::Unknown => p.raised,
    }
}

/// 7, 9, 11 ... over the cells.
fn hour_axis(p: &Palette) -> Div {
    let mut row = h_flex().child(div().w(px(NAME_W)).flex_none());
    for i in (0..SLOTS).step_by(4) {
        let label = slot_time(i).map(|t| t.format("%-H").to_string()).unwrap_or_default();
        row = row.child(
            div()
                .w(px(CELL_W * 4.))
                .flex_none()
                .text_xs()
                .text_color(p.muted)
                .child(SharedString::from(label)),
        );
    }
    row
}

fn legend(p: &Palette) -> Div {
    let item = |c: gpui::Hsla, t: &'static str| {
        h_flex()
            .gap_1()
            .items_center()
            .child(div().size(px(8.)).bg(c).border_1().border_color(p.border))
            .child(div().text_xs().text_color(p.muted).child(t))
    };
    h_flex()
        .gap_3()
        .pt_1()
        .flex_wrap()
        .child(item(cell_color(Slot::Busy, p), tr!("Busy")))
        .child(item(cell_color(Slot::Tentative, p), tr!("Tentative")))
        .child(item(cell_color(Slot::Away, p), tr!("Away")))
        .child(item(cell_color(Slot::Unknown, p), tr!("No info")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_follows_the_asked_order() {
        let v = json!({"value": [
            {"scheduleId": "Bob@x.com", "availabilityView": "0022"},
            {"scheduleId": "ana@x.com", "availabilityView": "1000"},
        ]});
        let asked = ["ana@x.com".to_owned(), "bob@x.com".to_owned(), "out@y.com".to_owned()];
        let rows = parse_views(&v, &asked);
        assert_eq!(rows[0].1[0], Slot::Tentative);
        assert_eq!(rows[1].1[2], Slot::Busy);
        assert!(rows[2].1.iter().all(|b| *b == Slot::Unknown));
        assert!(rows.iter().all(|(_, c)| c.len() == SLOTS));
    }

    #[test]
    fn first_free_skips_busy_and_tentative() {
        let mut a = vec![Slot::Free; SLOTS];
        a[0] = Slot::Busy;
        let mut b = vec![Slot::Unknown; SLOTS];
        b[1] = Slot::Tentative;
        let rows = vec![("a".to_owned(), a), ("b".to_owned(), b)];
        assert_eq!(first_free(&rows, 0, 2), Some(2));
        assert_eq!(first_free(&rows, 5, 1), Some(5));
        // longer than the day: none
        assert_eq!(first_free(&rows, 0, SLOTS + 1), None);
    }

    #[test]
    fn slots_and_times() {
        assert_eq!(slot_time(0), NaiveTime::from_hms_opt(7, 0, 0));
        assert_eq!(slot_time(3), NaiveTime::from_hms_opt(8, 30, 0));
        assert_eq!(slot_of(NaiveTime::from_hms_opt(8, 45, 0).unwrap()), Some(3));
        assert_eq!(slot_of(NaiveTime::from_hms_opt(6, 0, 0).unwrap()), None);
        assert_eq!(slot_of(NaiveTime::from_hms_opt(19, 0, 0).unwrap()), None);
    }
}
