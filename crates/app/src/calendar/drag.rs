// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The time grid under and over the events: half hour slots you click (once selects,
//! twice makes a new event there), and dragging an event to an other time or day.
//!
//! A drag starts with a press on an event. From then a layer of slots lies over the
//! columns, so the mouse is followed also over other events. Let go without moving and
//! it is a plain click: the event opens.

use lang::tr;
use chrono::{Duration as Days, Local, NaiveDate, NaiveTime, TimeZone as _};
use gpui::{
    Context, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use mail::calendar::Event;

use super::local_midnight;
use super::view::hour_h;
use crate::state::Shell;
use crate::theme::Palette;

/// half hours in a day
pub const SLOTS: u8 = 48;

fn slot_h() -> f32 {
    hour_h() / 2.
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    pub id: String,
    pub calendar_id: String,
    /// unix, like the event had it
    pub start: i64,
    pub end: i64,
    /// the slot the mouse went down on, the move is counted from there
    pub grab: Option<(NaiveDate, u8)>,
    /// the slot under the mouse now
    pub target: Option<(NaiveDate, u8)>,
    /// it can not move, why. Let go somewhere else and you get to hear this
    pub locked: Option<&'static str>,
    /// one of a series, asked first: this one or all
    pub series: bool,
}

/// Only what is yours to change can be moved: not cancelled, not all day, and a meeting
/// only when you organise it. An event of an other account moves trough that account.
/// Why an event stays where it is, None when it can move.
pub fn lock_reason(e: &Event) -> Option<&'static str> {
    if e.is_cancelled {
        Some(tr!("A cancelled event can not be moved"))
    } else if e.all_day {
        Some(tr!("An all day event moves in the form (Edit)"))
    } else if !e.is_organizer && !e.attendees.is_empty() {
        Some(tr!("Only the organizer can move this meeting"))
    } else {
        None
    }
}

/// The time of a slot.
pub fn slot_time(slot: u8) -> NaiveTime {
    let m = u32::from(slot.min(SLOTS - 1)) * 30;
    NaiveTime::from_hms_opt(m / 60, m % 60, 0).unwrap_or_default()
}

/// The clock time where a slot ends, 00:00 after the last one of the day.
pub fn slot_end_time(slot: u8) -> NaiveTime {
    let m = (u32::from(slot.min(SLOTS - 1)) + 1) * 30 % 1440;
    NaiveTime::from_hms_opt(m / 60, m % 60, 0).unwrap_or_default()
}

/// Half hours in a row on one day: dragged over, or a click and a shift+click.
/// `anchor` is where it started, `head` where it reaches now, on either side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotRange {
    pub day: NaiveDate,
    pub anchor: u8,
    pub head: u8,
}

impl SlotRange {
    pub fn one(day: NaiveDate, slot: u8) -> Self {
        let slot = slot.min(SLOTS - 1);
        Self {
            day,
            anchor: slot,
            head: slot,
        }
    }

    pub fn first(self) -> u8 {
        self.anchor.min(self.head)
    }

    pub fn last(self) -> u8 {
        self.anchor.max(self.head)
    }

    pub fn contains(self, day: NaiveDate, slot: u8) -> bool {
        day == self.day && (self.first()..=self.last()).contains(&slot)
    }

    /// Stretch to `slot`, the anchor stays. On an other day it starts over there.
    pub fn reach(self, day: NaiveDate, slot: u8) -> Self {
        if day == self.day {
            Self {
                head: slot.min(SLOTS - 1),
                ..self
            }
        } else {
            Self::one(day, slot)
        }
    }

    /// Start and end on the clock. The end of the last slot of the day is 00:00, the
    /// form reads an end before the start as the next day.
    pub fn times(self) -> (NaiveTime, NaiveTime) {
        (slot_time(self.first()), slot_end_time(self.last()))
    }
}

/// The selection while the mouse is held from `from` and now is on `at`. Stays on the
/// day it began, None for an other day.
pub fn drag_range(from: (NaiveDate, u8), at: (NaiveDate, u8)) -> Option<SlotRange> {
    (from.0 == at.0).then(|| SlotRange::one(from.0, from.1).reach(at.0, at.1))
}

/// The mouse went down on an empty slot and is still held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotPress {
    pub at: (NaiveDate, u8),
    /// it left the slot it began on, from then it is a drag selection
    pub moved: bool,
}

fn slot_minutes((day, slot): (NaiveDate, u8)) -> i64 {
    day.signed_duration_since(NaiveDate::MIN).num_days() * 1440 + i64::from(slot) * 30
}

impl Drag {
    /// Where the event goes, None while the mouse did not leave the slot it was grabbed on.
    pub fn moved(&self) -> Option<(i64, i64)> {
        let (grab, target) = (self.grab?, self.target?);
        let delta = slot_minutes(target) - slot_minutes(grab);
        if delta == 0 {
            return None;
        }
        // count in local time, so a move over a dst change keeps the hour on the clock
        let local = chrono::DateTime::from_timestamp(self.start, 0)?
            .with_timezone(&Local)
            .naive_local();
        let start = Local
            .from_local_datetime(&(local + Days::minutes(delta)))
            .earliest()?
            .timestamp();
        Some((start, start + (self.end - self.start)))
    }
}

impl Shell {
    /// A press on an event. The slot under it comes right after (same mouse down) and
    /// sets the grab, so the move counts from where the mouse really went down.
    pub(super) fn cal_drag_start(&mut self, e: &Event, cx: &mut Context<Self>) {
        self.cal.drag = Some(Drag {
            id: e.id.clone(),
            calendar_id: e.calendar_id.clone(),
            start: e.start,
            end: e.end,
            grab: None,
            target: None,
            locked: lock_reason(e),
            series: e.in_series(),
        });
        cx.notify();
    }

    /// Esc while dragging: put it back.
    pub(crate) fn cal_drag_cancel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cal.drag.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn cal_drag_over(&mut self, at: (NaiveDate, u8), pressed: bool, cx: &mut Context<Self>) {
        let Some(d) = self.cal.drag.as_mut() else {
            return;
        };
        // the button came up somewhere we did not see: forget the drag
        if !pressed {
            self.cal.drag = None;
            cx.notify();
            return;
        }
        if d.grab.is_none() {
            d.grab = Some(at);
        }
        if d.target != Some(at) {
            d.target = Some(at);
            cx.notify();
        }
    }

    fn cal_drag_drop(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.cal.drag.take() else {
            return;
        };
        cx.notify();
        let Some((start, end)) = d.moved() else {
            // no move: a click, open it
            self.cal.form = None;
            self.cal.open = Some(d.id);
            return;
        };
        // dragged but it can not move: say why, else it looks like nothing happend
        if let Some(why) = d.locked {
            self.notice = Some(why.to_owned());
            return;
        }
        if d.series {
            self.cal_ask_move_series(d, start, end, cx);
            return;
        }
        self.cal_move_now(d, start, end, cx);
    }

    /// One of a series moved: only this one, or all of them by the same time.
    fn cal_ask_move_series(&mut self, d: Drag, start: i64, end: i64, cx: &mut Context<Self>) {
        let master = self
            .cal
            .all
            .iter()
            .find(|e| e.id == d.id)
            .and_then(|e| e.target_id(mail::calendar::Scope::Series))
            .map(str::to_owned);
        // on the clock: 9:00 stays 9:00 when summer time starts or ends in between
        let delta = dav::ical_write::wall_between(d.start, start, &Local);
        // caldav: only the whole series for now, one of it needs an override on the server
        if crate::caldav::is_dav(&d.calendar_id) {
            self.ask(
                tr!("Move the series?"),
                tr!("This event repeats. Here the whole series moves, all events by the same time."),
                tr!("Move all events"),
                false,
                move |s, cx| s.dav_move_series(d.id.clone(), delta, cx),
                cx,
            );
            return;
        }
        self.ask_choice(
            tr!("Move: this event or the series?"),
            tr!("This event repeats. Move only this one, or all events in the series?"),
            tr!("This event"),
            tr!("All events in the series"),
            false,
            move |s, series, cx| match (series, master.clone()) {
                (true, Some(m)) => s.cal_move_series(&d, m, delta, cx),
                _ => s.cal_move_now(d.clone(), start, end, cx),
            },
            cx,
        );
    }

    /// All of an outlook series moves by `delta` seconds, trough the master.
    fn cal_move_series(&mut self, d: &Drag, master: String, delta: i64, cx: &mut Context<Self>) {
        // the demo has no server: show the whole series on its new place
        if self.demo {
            for e in self.cal.events.iter_mut().chain(self.cal.all.iter_mut()) {
                if e.id == master || e.series_master_id == master || e.id == d.id {
                    let length = e.end - e.start;
                    e.start = dav::ical_write::add_wall(e.start, delta, &Local);
                    e.end = e.start + length;
                }
            }
            self.notice = Some(tr!("Moved the series (demo, only on this screen)").into());
            cx.notify();
            return;
        }
        self.cal_server(
            &d.calendar_id,
            tr!("Moving the series"),
            move |h| async move { {
                mail::calendar::move_series(&h, &master, |t| dav::ical_write::add_wall(t, delta, &Local)).await
            } },
            |shell, _, cx| {
                shell.notice = Some(tr!("Moved the series").into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }

    /// Move one event to its new place, on its own server.
    fn cal_move_now(&mut self, d: Drag, start: i64, end: i64, cx: &mut Context<Self>) {
        // a caldav event: written to its server, the copy follows after the sync
        if crate::caldav::is_dav(&d.calendar_id) {
            self.dav_move_event(d.id, start, end, cx);
            return;
        }
        if self.demo {
            self.notice = Some(tr!("Moved (demo, only on this screen)").into());
        }
        // show it on the new place right away, the server follows
        for e in self.cal.events.iter_mut().chain(self.cal.all.iter_mut()) {
            if e.id == d.id {
                e.start = start;
                e.end = end;
            }
        }
        let id = d.id;
        self.cal_server(
            &d.calendar_id,
            tr!("Moving the event"),
            move |h| async move { mail::calendar::move_event(&h, &id, start, end).await },
            |shell, _, cx| {
                shell.notice = Some(tr!("Event moved").into());
                shell.load_calendar(true, cx);
            },
            cx,
        );
    }

    /// Press on an empty slot: select it, or with shift stretch the selection to it.
    /// A press inside the selection keeps it, so a double click can open it.
    fn cal_slot_down(&mut self, at: (NaiveDate, u8), shift: bool, cx: &mut Context<Self>) {
        // an event was grabbed (its press came first): this slot is where it was held,
        // the selection stays as it is
        if let Some(d) = self.cal.drag.as_mut() {
            if d.grab.is_none() {
                d.grab = Some(at);
                d.target = Some(at);
            }
            return;
        }
        let press = Some(SlotPress { at, moved: false });
        let (next, press) = match self.cal.slot {
            Some(r) if shift => (r.reach(at.0, at.1), None),
            Some(r) if r.contains(at.0, at.1) => (r, press),
            _ => (SlotRange::one(at.0, at.1), press),
        };
        self.cal.slot = Some(next);
        self.cal.slot_press = press;
        cx.notify();
    }

    fn cal_slot_move(&mut self, at: (NaiveDate, u8), pressed: bool, cx: &mut Context<Self>) {
        let Some(press) = self.cal.slot_press else {
            return;
        };
        // the button came up somewhere we did not see
        if !pressed {
            self.cal.slot_press = None;
            return;
        }
        if at == press.at && !press.moved {
            return;
        }
        let Some(next) = drag_range(press.at, at) else {
            return;
        };
        self.cal.slot_press = Some(SlotPress { moved: true, ..press });
        if self.cal.slot != Some(next) {
            self.cal.slot = Some(next);
            cx.notify();
        }
    }

    /// The selection when it is on a shown day, for the new event buttons.
    pub(super) fn cal_selected_range(&self) -> Option<SlotRange> {
        let r = self.cal.slot?;
        let (first, last) = self.cal.days();
        (first..=last).contains(&r.day).then_some(r)
    }

    /// Under the events: the half hours. Press selects, drag or shift+click makes it
    /// longer, a double click makes a new event for the selection.
    pub(super) fn cal_slots(
        &self,
        day: NaiveDate,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let (hover, selected) = (p.raised, p.selected);
        (0..SLOTS)
            .map(|slot| {
                let on = self.cal.slot.is_some_and(|r| r.contains(day, slot));
                let at = (day, slot);
                div()
                    .id(SharedString::from(format!("slot-{day}-{slot}")))
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(f32::from(slot) * slot_h()))
                    .h(px(slot_h()))
                    .when(on, |d| d.bg(selected))
                    .hover(move |s| if on { s } else { s.bg(hover) })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.cal_slot_down(at, ev.modifiers.shift, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                        let pressed = ev.pressed_button == Some(MouseButton::Left);
                        this.cal_slot_move(at, pressed, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.cal.slot_press = None),
                    )
                    // right click: the slot selected (a slot in the selection keeps the
                    // selection) and a menu for a new event or meeting on exactly that time
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                            if this.cal.drag.is_some() {
                                return;
                            }
                            if !this.cal.slot.is_some_and(|r| r.contains(day, slot)) {
                                this.cal.slot = Some(SlotRange::one(day, slot));
                            }
                            this.cal.slot_press = None;
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        if ev.click_count() < 2 {
                            return;
                        }
                        let range = this
                            .cal
                            .slot
                            .filter(|r| r.contains(day, slot))
                            .unwrap_or(SlotRange::one(day, slot));
                        this.cal.slot = Some(range);
                        this.new_event_range(range, window, cx);
                    }))
                    .context_menu({
                        let this = cx.entity().downgrade();
                        let teams = self.teams_allowed("");
                        move |menu, _, _| {
                            let (t1, t2) = (this.clone(), this.clone());
                            menu.item(PopupMenuItem::new(tr!("New event")).icon(IconName::CalendarPlus).on_click(
                                move |_, window, cx| {
                                    let _ = t1.update(cx, |s, cx| s.new_event(None, window, cx));
                                },
                            ))
                            .item(
                                PopupMenuItem::new(tr!("New Teams meeting"))
                                    .icon(IconName::Video)
                                    .disabled(!teams)
                                    .on_click(move |_, window, cx| {
                                        let _ =
                                            t2.update(cx, |s, cx| s.new_teams_meeting(window, cx));
                                    }),
                            )
                        }
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// Over the events while one is dragged: where it lands, and the slots that follow the
    /// mouse. None when nothing is dragged, or in a split column of an other calendar.
    pub(super) fn cal_drag_layer(
        &self,
        day: NaiveDate,
        only: Option<&str>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let d = self.cal.drag.as_ref()?;
        if only.is_some_and(|c| c != d.calendar_id) {
            return None;
        }
        let mut layer = div().absolute().top_0().left_0().size_full();
        // a locked one gets no place to land, the notice comes on letting go
        if let Some((start, end)) = d.moved().filter(|_| d.locked.is_none()) {
            let midnight = local_midnight(day);
            if start >= midnight && start < midnight + 24 * 3600 {
                let top = (start - midnight) as f32 / 3600. * hour_h();
                let h = ((end - start) as f32 / 3600. * hour_h()).min(hour_h() * 24. - top);
                layer = layer.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(top))
                        .h(px(h.max(14.)))
                        .border_2()
                        .border_color(p.accent)
                        .bg(p.selected),
                );
            }
        }
        let cursor = if d.locked.is_some() {
            gpui::CursorStyle::OperationNotAllowed
        } else {
            gpui::CursorStyle::ClosedHand
        };
        for slot in 0..SLOTS {
            let at = (day, slot);
            layer = layer.child(
                div()
                    .id(SharedString::from(format!("drop-{day}-{slot}")))
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(f32::from(slot) * slot_h()))
                    .h(px(slot_h()))
                    .cursor(cursor)
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                        let pressed = ev.pressed_button == Some(MouseButton::Left);
                        this.cal_drag_over(at, pressed, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.cal_drag_drop(cx)),
                    ),
            );
        }
        Some(layer.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(grab: u8, target: (u32, u8)) -> Drag {
        let day = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap_or_default();
        let start = Local
            .from_local_datetime(&day.and_time(slot_time(grab)))
            .earliest()
            .map(|t| t.timestamp())
            .unwrap_or_default();
        Drag {
            id: "x".into(),
            calendar_id: String::new(),
            start,
            end: start + 3600,
            grab: Some((day, grab)),
            target: Some((day + Days::days(i64::from(target.0)), target.1)),
            locked: None,
            series: false,
        }
    }

    #[test]
    fn a_drag_moves_by_the_slots_and_keeps_the_length() {
        assert_eq!(drag(20, (0, 20)).moved(), None, "not moved is a click");
        let d = drag(20, (0, 22));
        let (s, e) = d.moved().unwrap_or_default();
        assert_eq!(s - d.start, 3600, "two slots later is an hour later");
        assert_eq!(e - s, 3600, "the length stays");
        let d = drag(20, (1, 18));
        let (s, _) = d.moved().unwrap_or_default();
        assert_eq!(s - d.start, 23 * 3600, "next day, an hour earlier");
    }

    fn hm(t: NaiveTime) -> String {
        t.format("%H:%M").to_string()
    }

    #[test]
    fn a_range_goes_from_the_first_to_the_end_of_the_last_slot() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap_or_default();
        let r = SlotRange::one(day, 18);
        assert_eq!((r.first(), r.last()), (18, 18));
        let (s, e) = r.times();
        assert_eq!((hm(s), hm(e)), ("09:00".into(), "09:30".into()), "one slot is half an hour");
        // dragged up from 11:00 to 09:30: the anchor stays, the order does not matter
        let r = SlotRange::one(day, 22).reach(day, 19);
        assert_eq!((r.first(), r.last()), (19, 22));
        let (s, e) = r.times();
        assert_eq!((hm(s), hm(e)), ("09:30".into(), "11:30".into()));
        assert!(r.contains(day, 19) && r.contains(day, 22) && !r.contains(day, 23));
        assert!(!r.contains(day + Days::days(1), 20), "an other day is not in it");
        // shift+click on an other day starts over there
        let next = r.reach(day + Days::days(1), 30);
        assert_eq!(next, SlotRange::one(day + Days::days(1), 30));
        // till the end of the day ends at midnight
        let (s, e) = SlotRange::one(day, 46).reach(day, 200).times();
        assert_eq!((hm(s), hm(e)), ("23:00".into(), "00:00".into()));
        assert_eq!(hm(slot_end_time(0)), "00:30");
    }

    #[test]
    fn a_drag_selection_stays_on_its_day() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap_or_default();
        let r = drag_range((day, 20), (day, 25)).unwrap_or(SlotRange::one(day, 0));
        assert_eq!((r.first(), r.last()), (20, 25));
        assert_eq!(drag_range((day, 20), (day, 20)), Some(SlotRange::one(day, 20)));
        assert_eq!(drag_range((day, 20), (day + Days::days(1), 25)), None);
    }

    #[test]
    fn slots_and_times_go_both_ways() {
        assert_eq!(slot_time(0), NaiveTime::MIN);
        assert_eq!(slot_time(19).format("%H:%M").to_string(), "09:30");
        assert_eq!(
            slot_time(200),
            slot_time(47),
            "out of range is the last slot"
        );
    }
}
