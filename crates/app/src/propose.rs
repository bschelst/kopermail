// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! "Propose new time" on a invite, like outlook: tentative or decline with a other day
//! and time for the organizer. And on the organizer side "Accept proposal" on the answer
//! mail, that moves the meeting to the proposed time.

use lang::{tr, trc};
use chrono::{Duration as Days, Local, NaiveDate, NaiveTime, Timelike as _, Weekday};
use gpui::prelude::FluentBuilder as _;
use gpui::{AppContext as _, Context, Div, Entity, ParentElement as _, Styled as _, Subscription, Window, div};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use mail::calendar::{Event, Proposal, Response, ShowAs};
use settings::WeekStart;

use crate::calendar::form::{TimeSelect, parse_time, picked_time, time_label, time_select, zone_unix};
use crate::state::Shell;
use crate::theme::Palette;

/// The open "Propose new time" of one invite mail.
pub(crate) struct ProposeForm {
    /// the invite mail it belongs to, a other mail opened hides it
    pub mail: String,
    pub event_id: String,
    pub calendar_id: String,
    pub day: Entity<DatePickerState>,
    pub from: TimeSelect,
    pub to: TimeSelect,
    pub comment: Entity<InputState>,
    /// tentative or decline, what goes with the new time
    pub answer: Response,
    pub error: Option<String>,
    pub busy: bool,
    /// minutes from start to end, kept when the start is changed (like outlook)
    length: i64,
    _subs: Vec<Subscription>,
}

/// Local day and time of a unix time, None when out of range.
fn local_parts(ts: i64) -> Option<(NaiveDate, NaiveTime)> {
    let t = chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&Local);
    let time = NaiveTime::from_hms_opt(t.hour(), t.minute(), 0)?;
    Some((t.date_naive(), time))
}

/// Start and end out of the picked day and times. A end before the start is the next
/// day, like the event form does it.
fn slot_of(day: NaiveDate, from: NaiveTime, to: NaiveTime) -> Result<(i64, i64), String> {
    slot_in(&Local, day, from, to)
}

fn slot_in<Z: chrono::TimeZone>(zone: &Z, day: NaiveDate, from: NaiveTime, to: NaiveTime) -> Result<(i64, i64), String> {
    if from == to {
        return Err(tr!("The end must be after the start").into());
    }
    let start = zone_unix(zone, day, from).ok_or(tr!("That start time does not exist that day"))?;
    let end_day = if to <= from { day + Days::days(1) } else { day };
    let end = zone_unix(zone, end_day, to).ok_or(tr!("That end time does not exist that day"))?;
    // a end in the hour that is skipped or comes twice can land before the start
    if end <= start {
        return Err(tr!("The end must be after the start").into());
    }
    Ok((start, end))
}

/// A proposal for a time that is over has no sense, the organizer can not move there.
fn still_coming(slot: (i64, i64), now: i64) -> Result<(i64, i64), String> {
    if slot.1 <= now {
        return Err(tr!("That time is over already, pick a time in the future").into());
    }
    Ok(slot)
}

/// The first event of the user in the slot, so the form can warn. Only windows that
/// hold the whole slot count, a time that is not loaded says nothing. The invite self,
/// free, cancelled and declined events are no clash.
fn clash<'a>(
    windows: impl IntoIterator<Item = (i64, i64, &'a [Event])>,
    own_id: &str,
    start: i64,
    end: i64,
) -> Option<&'a Event> {
    windows
        .into_iter()
        .filter(|(from, to, _)| *from <= start && end <= *to)
        .flat_map(|(_, _, list)| list.iter())
        .filter(|e| e.id != own_id && !e.is_cancelled)
        .filter(|e| e.response != Response::Declined && e.show_as != ShowAs::Free)
        .find(|e| e.start < end && start < e.end)
}

fn clash_text(e: &Event) -> String {
    // a long subject would push the form wide
    let what: String = e.subject.trim().chars().take(80).collect();
    if what.is_empty() {
        tr!("You have another meeting then").into()
    } else {
        tr!("You have {what} then", what = what)
    }
}

/// One plain sentence for the form, the server text is in the status log already.
fn short_why(full: &str) -> &'static str {
    if full.contains("does not take new times") {
        tr!("The organizer does not take new times for this meeting")
    } else {
        tr!("The proposal did not go out. Try again, the status log has the details")
    }
}

impl Shell {
    /// The form belongs to one open mail: a other mail or account closes it, unless it
    /// is still sending (the answer finds it back by mail id).
    pub(crate) fn propose_forget(&mut self, keep_mail: Option<&str>) {
        if self.propose.as_ref().is_some_and(|f| !f.busy && Some(f.mail.as_str()) != keep_mail) {
            self.propose = None;
        }
    }

    /// Open the form for the invite of `mail`, on the time of the meeting now.
    pub(crate) fn propose_open(&mut self, mail: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.propose.as_ref().is_some_and(|f| f.busy) {
            // else the organizer can get two proposals
            self.notice = Some(tr!("A proposal is still being sent, wait a moment").into());
            cx.notify();
            return;
        }
        let Some(e) = self.invites.get(mail).and_then(|x| x.event.clone()) else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let parts = (local_parts(e.start), local_parts(e.end));
        let (true, Some((day, from)), Some((_, to))) = (e.can_propose(now), parts.0, parts.1) else {
            self.notice = Some(tr!("A new time can not be proposed for this meeting").into());
            cx.notify();
            return;
        };
        let r = &self.settings.regional;
        let (fmt, style) = (r.time_format, r.date_style);
        let first = match r.week_start {
            WeekStart::Monday => Weekday::Mon,
            WeekStart::Sunday => Weekday::Sun,
        };
        let day_pick = cx.new(|cx| {
            let mut s = DatePickerState::new(window, cx)
                .date_format(crate::calendar::form::picker_pattern(style))
                .first_day_of_week(first);
            s.set_date(day, window, cx);
            s
        });
        let extra = [from, to];
        let from_sel = time_select(window, cx, fmt, from, &extra);
        let to_sel = time_select(window, cx, fmt, to, &extra);
        let subs = vec![
            // a new start moves the end along, the length stays
            cx.subscribe_in(&from_sel, window, move |this, _, ev, window, cx| {
                let SelectEvent::Confirm(Some(v)) = ev else {
                    return;
                };
                let (Some(t), Some(f)) = (parse_time(v), this.propose.as_ref()) else {
                    return;
                };
                let end = time_label(t + Days::minutes(f.length), fmt);
                f.to.clone().update(cx, |s, cx| s.set_selected_value(&end, window, cx));
                // the warning about a other meeting then is made again
                cx.notify();
            }),
            cx.subscribe_in(&to_sel, window, |this, _, ev, _, cx| {
                if !matches!(ev, SelectEvent::Confirm(Some(_))) {
                    return;
                }
                let Some(f) = this.propose.as_mut() else {
                    return;
                };
                if let (Some(a), Some(b)) = (picked_time(&f.from, cx), picked_time(&f.to, cx)) {
                    f.length = (b - a).num_minutes().rem_euclid(24 * 60).max(1);
                }
                cx.notify();
            }),
            cx.subscribe_in(&day_pick, window, |_, _, _: &DatePickerEvent, _, cx| cx.notify()),
        ];
        let length = ((e.end - e.start) / 60).clamp(1, 24 * 60 - 1);
        let comment = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Add a message (optional)")));
        self.propose = Some(ProposeForm {
            mail: mail.to_owned(),
            event_id: e.id.clone(),
            calendar_id: e.calendar_id.clone(),
            day: day_pick,
            from: from_sel,
            to: to_sel,
            comment,
            // outlook offers tentative first
            answer: Response::TentativelyAccepted,
            error: None,
            busy: false,
            length,
            _subs: subs,
        });
        cx.notify();
    }

    fn propose_send(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.propose.as_mut().filter(|f| !f.busy) else {
            return;
        };
        let picked = match (f.day.read(cx).date(), picked_time(&f.from, cx), picked_time(&f.to, cx)) {
            (Date::Single(Some(day)), Some(from), Some(to)) => slot_of(day, from, to),
            (Date::Single(Some(_)), _, _) => Err(tr!("Pick a start and an end time").into()),
            _ => Err(tr!("Pick a day").into()),
        };
        let now = chrono::Utc::now().timestamp();
        let (start, end) = match picked.and_then(|s| still_coming(s, now)) {
            Ok(s) => s,
            Err(e) => {
                f.error = Some(e);
                cx.notify();
                return;
            }
        };
        let comment = f.comment.read(cx).value().to_string();
        let (id, cal, answer, mail) = (f.event_id.clone(), f.calendar_id.clone(), f.answer, f.mail.clone());
        let when = crate::invite::span_text(start, end, false);
        let done = match answer {
            Response::Declined => tr!("Declined, new time proposed to the organizer: {when}", when = when),
            _ => tr!("Tentative, new time proposed to the organizer: {when}", when = when),
        };
        if self.demo {
            self.propose = None;
            self.propose_answered(&mail, answer);
            self.notice = Some(tr!("{what} (demo, nothing sent)", what = done));
            cx.notify();
            return;
        }
        let Some(handle) = self.event_handle(&cal) else {
            self.no_event_session(&cal, tr!("Propose new time"));
            cx.notify();
            return;
        };
        if let Some(f) = self.propose.as_mut() {
            f.busy = true;
            f.error = None;
        }
        let (m2, id2) = (mail.clone(), id.clone());
        self.server_via_or(
            handle,
            tr!("Propose new time"),
            move |h| async move {
                mail::calendar::propose_new_time(&h, &id, answer, start, end, &comment).await
            },
            move |shell, _, cx| {
                // only the form that was sent closes, not one opened later
                if shell.propose.as_ref().is_some_and(|f| f.mail == mail) {
                    shell.propose = None;
                }
                shell.propose_answered(&mail, answer);
                shell.notice = Some(done);
                shell.load_calendar(true, cx);
            },
            move |shell, why| {
                if let Some(f) = shell.propose.as_mut().filter(|f| f.mail == m2 && f.event_id == id2) {
                    f.busy = false;
                    f.error = Some(short_why(&why).into());
                }
            },
            cx,
        );
        cx.notify();
    }

    /// The invite card shows the answer that went with the proposal.
    fn propose_answered(&mut self, mail: &str, answer: Response) {
        if let Some(e) = self.invites.get_mut(mail).and_then(|x| x.event.as_mut()) {
            e.response = answer;
        }
    }

    /// The warning for the picked time, from the events that are loaded already. Made
    /// at every paint, so a other day or time gives the new answer right away.
    fn propose_clash(&self, f: &ProposeForm, cx: &gpui::App) -> Option<String> {
        let Date::Single(Some(day)) = f.day.read(cx).date() else {
            return None;
        };
        let (start, end) = slot_of(day, picked_time(&f.from, cx)?, picked_time(&f.to, cx)?).ok()?;
        let shown = self.cal.loaded.into_iter().flat_map(|(a, b)| {
            [(a, b, self.cal.all.as_slice()), (a, b, self.cal.dav.as_slice())]
        });
        let cached = self
            .cal
            .cache
            .iter()
            .flat_map(|(_, c)| c.ranges.iter())
            .map(|(a, b, list)| (*a, *b, list.as_slice()));
        clash(shown.chain(cached), &f.event_id, start, end).map(clash_text)
    }

    /// The form under the invite buttons, None when it is not open for this mail.
    pub(crate) fn propose_panel(&self, mail: &str, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.propose.as_ref().filter(|f| f.mail == mail)?;
        // a warning only, sending stays possible
        let busy_then = self.propose_clash(f, cx);
        let label = |t: &'static str| div().text_xs().text_color(p.muted).child(t);
        let choice = |key: &'static str, text: &'static str, answer: Response| {
            Button::new(key)
                .label(text)
                .small()
                .when(f.answer == answer, |b| b.primary())
                .when(f.answer != answer, |b| b.outline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = this.propose.as_mut() {
                        f.answer = answer;
                    }
                    cx.notify();
                }))
        };
        Some(
            v_flex()
                .w_full()
                .gap_2()
                .mt_2()
                .p_3()
                .border_1()
                .border_color(p.border)
                .rounded_md()
                .child(div().text_sm().child(tr!("Propose a new time to the organizer")))
                .child(
                    h_flex()
                        .gap_2()
                        .child(choice("prop-maybe", tr!("Tentative"), Response::TentativelyAccepted))
                        .child(choice("prop-no", tr!("Decline"), Response::Declined)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(v_flex().flex_1().child(label(tr!("Day"))).child(DatePicker::new(&f.day).small()))
                        .child(v_flex().flex_1().child(label(trc!("time|From"))).child(Select::new(&f.from).small()))
                        .child(v_flex().flex_1().child(label(trc!("time|To"))).child(Select::new(&f.to).small())),
                )
                .child(Input::new(&f.comment).small())
                .when_some(busy_then, |d, w| d.child(div().text_sm().text_color(p.warning).child(w)))
                .when_some(f.error.clone(), |d, e| {
                    d.child(div().text_sm().text_color(p.danger).child(e))
                })
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("prop-send")
                                .primary()
                                .icon(IconName::Send)
                                .label(if f.busy { tr!("Sending...") } else { tr!("Send proposal") })
                                .small()
                                .disabled(f.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.propose_send(cx))),
                        )
                        .child(
                            Button::new("prop-cancel")
                                .outline()
                                .label(tr!("Cancel"))
                                .small()
                                // it is on its way, closing now would allow a second send
                                .disabled(f.busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.propose = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }

    /// Organizer side: the time a attendee proposed, with "Accept proposal" that moves
    /// the meeting there (the server sends the update to everybody).
    pub(crate) fn proposal_row(&self, mail: &str, e: &Event, pr: Proposal, p: &Palette, cx: &mut Context<Self>) -> Div {
        let when = crate::invite::span_text(pr.start, pr.end, false);
        let (id, cal, m) = (e.id.clone(), e.calendar_id.clone(), mail.to_owned());
        let already = e.start == pr.start && e.end == pr.end;
        let moving = self.proposal_moving.as_deref() == Some(mail);
        // the proposal is for one meeting, on the series it would move all of them
        let series = e.kind == mail::calendar::EventKind::SeriesMaster;
        h_flex()
            .w_full()
            .gap_2()
            .flex_wrap()
            .pt_2()
            .child(div().text_sm().text_color(p.muted).child(tr!("Proposed new time: {when}", when = when)))
            .child(
                Button::new("prop-accept")
                    .outline()
                    .icon(IconName::Check)
                    .label(if moving {
                        tr!("Moving...")
                    } else if already {
                        tr!("Meeting moved")
                    } else {
                        tr!("Accept proposal")
                    })
                    .small()
                    .disabled(already || moving || series || id.is_empty())
                    .tooltip(if series {
                        tr!("This is a whole series, move the one meeting in the calendar")
                    } else {
                        tr!("Move the meeting to this time, everybody gets the update")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.proposal_accept(&m, id.clone(), &cal, pr, cx)
                    })),
            )
    }

    fn proposal_accept(&mut self, mail: &str, id: String, cal: &str, pr: Proposal, cx: &mut Context<Self>) {
        let when = crate::invite::span_text(pr.start, pr.end, false);
        let m = mail.to_owned();
        let moved = move |shell: &mut Shell| {
            if let Some(e) = shell.invites.get_mut(&m).and_then(|x| x.event.as_mut()) {
                e.start = pr.start;
                e.end = pr.end;
            }
        };
        if self.proposal_moving.is_some() {
            return;
        }
        if self.demo {
            moved(self);
            self.notice = Some(tr!("Meeting moved to {when} (demo, nothing sent)", when = when));
            cx.notify();
            return;
        }
        let Some(handle) = self.event_handle(cal) else {
            self.no_event_session(cal, tr!("Accept proposal"));
            cx.notify();
            return;
        };
        self.proposal_moving = Some(mail.to_owned());
        self.server_via_or(
            handle,
            tr!("Accept proposal"),
            move |h| async move { mail::calendar::move_event(&h, &id, pr.start, pr.end).await },
            move |shell, _, cx| {
                shell.proposal_moving = None;
                moved(shell);
                shell.notice = Some(tr!("Meeting moved to {when}, the update goes to everybody", when = when));
                shell.load_calendar(true, cx);
            },
            |shell, _| shell.proposal_moving = None,
            cx,
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_end_before_the_start_is_the_next_day() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let (s, e) = slot_of(day, t(11, 0), t(11, 30)).unwrap();
        assert_eq!(e - s, 1800);
        let (s, e) = slot_of(day, t(23, 0), t(1, 0)).unwrap();
        assert_eq!(e - s, 2 * 3600);
        assert!(slot_of(day, t(9, 0), t(9, 0)).is_err());
        let (s, _) = slot_of(day, t(9, 0), t(10, 0)).unwrap();
        assert_eq!(local_parts(s).unwrap(), (day, t(9, 0)));
        assert!(local_parts(i64::MAX).is_none());
        assert!(short_why("x: the organizer does not take new times for this meeting").contains("organizer"));
        assert!(short_why("gave http 503: {}").contains("did not go out"));
    }

    #[test]
    fn summer_time_gap_and_double_hour() {
        // fixed zone, Local can not be set in a test
        let z = chrono_tz::Europe::Brussels;
        let t = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        // 29 march 2026: 02:00 jumps to 03:00
        let spring = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        assert!(slot_in(&z, spring, t(2, 30), t(3, 30)).is_err());
        assert!(slot_in(&z, spring, t(1, 30), t(2, 30)).is_err());
        let (s, e) = slot_in(&z, spring, t(1, 30), t(3, 30)).unwrap();
        assert_eq!(e - s, 3600);
        // the night before, over midnight: still the old offset, two hours
        let eve = NaiveDate::from_ymd_opt(2026, 3, 28).unwrap();
        let (s, e) = slot_in(&z, eve, t(23, 0), t(1, 0)).unwrap();
        assert_eq!(e - s, 2 * 3600);
        // 25 october 2026: 02:00-03:00 comes twice, the first one is taken
        let autumn = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        let (s, e) = slot_in(&z, autumn, t(2, 30), t(3, 30)).unwrap();
        assert_eq!(e - s, 2 * 3600);
        let (s, e) = slot_in(&z, autumn, t(1, 30), t(2, 30)).unwrap();
        assert_eq!(e - s, 3600);
    }

    #[test]
    fn a_time_that_is_over_is_refused() {
        assert!(still_coming((100, 200), 200).is_err());
        assert!(still_coming((100, 200), 300).is_err());
        // started already but not over, like outlook that is still fine
        assert_eq!(still_coming((100, 200), 150), Ok((100, 200)));
    }

    #[test]
    fn a_other_meeting_in_the_slot_is_found() {
        let ev = |id: &str, subject: &str, start: i64, end: i64| Event {
            id: id.into(),
            subject: subject.into(),
            start,
            end,
            ..Event::default()
        };
        let list = vec![
            ev("own", "The invite", 1000, 2000),
            Event { show_as: ShowAs::Free, ..ev("f", "Lunch", 1000, 2000) },
            Event { is_cancelled: true, ..ev("c", "Gone", 1000, 2000) },
            Event { response: Response::Declined, ..ev("d", "Nope", 1000, 2000) },
            ev("before", "Early", 0, 1000),
            ev("sync", "Weekly sync", 1900, 2500),
        ];
        let w = |a, b| vec![(a, b, list.as_slice())];
        let hit = clash(w(0, 5000), "own", 1000, 2000).map(|e| e.id.as_str());
        assert_eq!(hit, Some("sync"));
        assert_eq!(clash_text(&list[5]), "You have Weekly sync then");
        // touching ends are no clash
        assert!(clash(w(0, 5000), "own", 2500, 3000).is_none());
        // the slot is not loaded: nothing is said
        assert!(clash(w(0, 1500), "own", 1000, 2000).is_none());
        assert!(clash(Vec::new(), "own", 1000, 2000).is_none());
        assert_eq!(clash_text(&ev("x", "  ", 0, 1)), "You have another meeting then");
    }
}
