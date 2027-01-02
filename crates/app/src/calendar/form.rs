// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! New event: the fields outlook asks first. Title, day, from and to, people, place
//! and a teams meeting or not.

use lang::tr;
use chrono::{
    Datelike as _, Duration as Days, Local, NaiveDate, NaiveTime, TimeZone, Timelike as _, Weekday,
};
use gpui::{AppContext as _, Context, Entity, Subscription, Task, Window};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use mail::calendar::NewEvent;
use mail::recurrence::{Recurrence, Repeat};
use settings::{TimeFormat, WeekStart};

use crate::state::Shell;

pub type TimeSelect = Entity<SelectState<Vec<String>>>;

pub struct EventForm {
    pub subject: Entity<InputState>,
    pub day: Entity<DatePickerState>,
    /// the last day, the same as `day` for most
    pub last: Entity<DatePickerState>,
    /// days from `day` to `last`, kept when the day is changed
    pub(super) span: i64,
    /// optional people and rooms of the event being changed, see NewEvent::kinds
    pub(super) kinds: Vec<(String, mail::calendar::AttendeeKind)>,
    pub from: TimeSelect,
    pub to: TimeSelect,
    pub people: Entity<InputState>,
    pub place: Entity<InputState>,
    pub teams: bool,
    /// the description, rich text; goes in the body of the event
    pub description: Entity<crate::editor::RichEditor>,
    /// the text the description started with, to know if it was changed (on edit)
    pub(super) desc_start: String,
    pub(super) desc_state: super::description::DescState,
    pub(super) desc_scroll: super::desc_scroll::DescScroll,
    pub all_day: bool,
    pub error: Option<String>,
    pub busy: bool,
    /// the event being changed; None makes a new one
    pub editing: Option<String>,
    /// calendar id of the event being changed, so an acct: one saves trough its own account
    pub editing_cal: String,
    /// minutes from start to end, kept when the start is changed (like outlook)
    pub(super) length: i64,
    /// the grid of the scheduling assistant, None until asked
    pub(super) avail: Option<super::schedule::Avail>,
    /// a series (only for a new event)
    pub repeat: Repeat,
    /// the last day of the series, empty: no end
    pub until: Entity<DatePickerState>,
    /// the people as tokens, the People input only holds what is typed after them
    pub(super) attendees: Vec<String>,
    /// addresses that fit what is typed in People
    pub(super) suggestions: Vec<String>,
    /// the lit row of the suggestions, up / down move it
    pub(super) sugg_sel: usize,
    /// the address book lookup that waits for the typing to stop
    pub(super) lookup: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

fn input(
    window: &mut Window,
    cx: &mut Context<Shell>,
    hint: &str,
    value: &str,
) -> Entity<InputState> {
    let (hint, value) = (hint.to_owned(), value.to_owned());
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(hint)
            .default_value(value)
    })
}

/// "09:30" or "9:30 AM", the way the settings want the time.
pub fn time_label(t: NaiveTime, fmt: TimeFormat) -> String {
    match fmt {
        TimeFormat::H24 => t.format("%H:%M").to_string(),
        TimeFormat::H12 => t.format("%-I:%M %p").to_string(),
    }
}

/// The half hours of a day, with the odd times of an event (like 09:15) in between.
pub fn time_options(fmt: TimeFormat, extra: &[NaiveTime]) -> Vec<String> {
    let mut times: Vec<NaiveTime> = (0..super::drag::SLOTS)
        .map(super::drag::slot_time)
        .chain(extra.iter().copied())
        .collect();
    times.sort();
    times.dedup();
    times.into_iter().map(|t| time_label(t, fmt)).collect()
}

/// "9:30", "09:30", "930" or "9:30 AM".
pub fn parse_time(s: &str) -> Option<NaiveTime> {
    let s = s.trim();
    NaiveTime::parse_from_str(s, "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(s, "%H%M"))
        .or_else(|_| NaiveTime::parse_from_str(&s.to_ascii_uppercase(), "%I:%M %p"))
        .ok()
}

pub(crate) fn local_unix(day: NaiveDate, t: NaiveTime) -> Option<i64> {
    zone_unix(&Local, day, t)
}

/// Like local_unix in a given zone, so the summer time switch can be tested. A time in
/// the gap is None, a time that comes twice is the first one.
pub(crate) fn zone_unix<Z: TimeZone>(zone: &Z, day: NaiveDate, t: NaiveTime) -> Option<i64> {
    zone.from_local_datetime(&day.and_time(t))
        .earliest()
        .map(|d| d.timestamp())
}

pub(crate) fn time_select(
    window: &mut Window,
    cx: &mut Context<Shell>,
    fmt: TimeFormat,
    value: NaiveTime,
    extra: &[NaiveTime],
) -> TimeSelect {
    let options = time_options(fmt, extra);
    let label = time_label(value, fmt);
    cx.new(|cx| {
        let mut s = SelectState::new(options, None, window, cx).searchable(true);
        s.set_selected_value(&label, window, cx);
        s
    })
}

pub(crate) fn picked_time(sel: &TimeSelect, cx: &gpui::App) -> Option<NaiveTime> {
    sel.read(cx).selected_value().and_then(|v| parse_time(v))
}

/// The date in a date picker. It only knows the english month names, so in an other language
/// it are numbers.
pub(crate) fn picker_pattern(style: settings::DateStyle) -> &'static str {
    match (style, lang::current()) {
        (settings::DateStyle::Names, "de" | "pl" | "ru" | "uk" | "cs" | "tr" | "da" | "nb") => "%d.%m.%Y",
        (settings::DateStyle::Names, "zh-CN" | "ja") => "%Y/%m/%d",
        (settings::DateStyle::Names, "sv") => "%Y-%m-%d",
        (settings::DateStyle::Names, l) if l != "en" => "%d/%m/%Y",
        _ => style.pattern(),
    }
}

/// What the form shows for a repeat, with the day of the start in it like outlook does.
fn repeat_label(r: Repeat, start: NaiveDate) -> String {
    let named = |pattern: &'static str| start.format_localized(lang::date(pattern), lang::locale()).to_string();
    match r {
        Repeat::Never => tr!("Does not repeat").into(),
        Repeat::Daily => tr!("Every day").into(),
        Repeat::Workdays => tr!("Every workday").into(),
        Repeat::Weekly => tr!("Every week on {day}", day = named("%A")),
        Repeat::Monthly => tr!("Every month on day {n}", n = start.day()),
        Repeat::Yearly => tr!("Every year on {day}", day = named("%-d %B")),
    }
}

impl Shell {
    /// Open the form, for the next half hour of `day` (today: from now on).
    pub fn new_event(
        &mut self,
        day: Option<NaiveDate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // the half hours selected in the grid, when there are
        if let (None, Some(r)) = (day, self.cal_selected_range()) {
            self.new_event_range(r, window, cx);
            return;
        }
        self.new_event_at(day, None, window, cx);
    }

    /// The form for exactly the selected half hours.
    pub(super) fn new_event_range(
        &mut self,
        r: super::drag::SlotRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = r.times();
        self.open_event_form(r.day, start, end, window, cx);
    }

    /// "New Teams meeting": the form with Teams on already.
    pub fn new_teams_meeting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_event(None, window, cx);
        let ok = self.teams_allowed("");
        if let Some(f) = self.cal.form.as_mut() {
            f.teams = ok;
        }
        cx.notify();
    }

    /// Open the form for `day` at `at`, half an hour long. Without a time: the next half
    /// hour today, 09:00 an other day.
    pub fn new_event_at(
        &mut self,
        day: Option<NaiveDate>,
        at: Option<NaiveTime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Local::now();
        let day = day.unwrap_or_else(|| now.date_naive());
        let start = at.unwrap_or_else(|| {
            if day == now.date_naive() {
                let m = now.hour() * 60 + now.minute();
                let next = (m / 30 + 1) * 30;
                NaiveTime::from_hms_opt((next / 60).min(23), next % 60, 0).unwrap_or_default()
            } else {
                NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default()
            }
        });
        self.open_event_form(day, start, start + Days::minutes(30), window, cx);
    }

    fn open_event_form(
        &mut self,
        day: NaiveDate,
        start: NaiveTime,
        end: NaiveTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.dav.is_empty() && self.needs_account(tr!("New event"), cx) {
            return;
        }
        let r = &self.settings.regional;
        let (fmt, style) = (r.time_format, r.date_style);
        let first = match r.week_start {
            WeekStart::Monday => Weekday::Mon,
            WeekStart::Sunday => Weekday::Sun,
        };
        let subject = input(window, cx, tr!("Add a title"), "");
        subject.update(cx, |s, cx| s.focus(window, cx));
        let day_pick = cx.new(|cx| {
            let mut s = DatePickerState::new(window, cx)
                .date_format(picker_pattern(style))
                .first_day_of_week(first);
            s.set_date(day, window, cx);
            s
        });
        let last_pick = cx.new(|cx| {
            let mut s = DatePickerState::new(window, cx)
                .date_format(picker_pattern(style))
                .first_day_of_week(first);
            s.set_date(day, window, cx);
            s
        });
        let extra = [start, end];
        let from = time_select(window, cx, fmt, start, &extra);
        let to = time_select(window, cx, fmt, end, &extra);
        let people = input(window, cx, tr!("Invite people"), "");
        let mut subs = vec![
            cx.subscribe_in(
                &people,
                window,
                |this, st, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = st.read(cx).value().to_string();
                        // a ; or a pasted list: the finished part turns into tokens
                        let text = this.cal_people_take(&text, window, cx);
                        this.cal_people_suggest(&text, window, cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.cal_people_enter(window, cx);
                    }
                    InputEvent::Blur => {
                        this.cal_people_clear();
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            // a new start moves the end along, the length stays
            cx.subscribe_in(&from, window, move |this, _, ev, window, cx| {
                let SelectEvent::Confirm(Some(v)) = ev else {
                    return;
                };
                let (Some(t), Some(f)) = (parse_time(v), this.cal.form.as_ref()) else {
                    return;
                };
                let end = time_label(t + Days::minutes(f.length), fmt);
                f.to.clone()
                    .update(cx, |s, cx| s.set_selected_value(&end, window, cx));
            }),
            // an other day moves the last day along
            cx.subscribe_in(&day_pick, window, |this, _, _: &DatePickerEvent, window, cx| {
                let Some(f) = this.cal.form.as_ref() else {
                    return;
                };
                if let Date::Single(Some(d)) = f.day.read(cx).date() {
                    let to = d + Days::days(f.span);
                    f.last.clone().update(cx, |s, cx| s.set_date(to, window, cx));
                }
            }),
            cx.subscribe_in(&last_pick, window, |this, _, _: &DatePickerEvent, _, cx| {
                let Some(f) = this.cal.form.as_mut() else {
                    return;
                };
                if let (Date::Single(Some(a)), Date::Single(Some(b))) =
                    (f.day.read(cx).date(), f.last.read(cx).date())
                {
                    f.span = (b - a).num_days().max(0);
                }
            }),
            cx.subscribe_in(&to, window, |this, _, ev, _, cx| {
                if let SelectEvent::Confirm(Some(_)) = ev {
                    this.cal_form_length(cx);
                }
            }),
        ];
        let description =
            cx.new(|cx| crate::editor::RichEditor::new(cx).placeholder(tr!("Add a description")));
        // redraw the formatting bar while typing
        subs.push(cx.observe(&description, |_, _, cx| cx.notify()));
        let length = (end - start).num_minutes().rem_euclid(24 * 60).max(30);
        let until = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .date_format(picker_pattern(style))
                .first_day_of_week(first)
        });
        self.cal.form = Some(EventForm {
            subject,
            day: day_pick,
            last: last_pick,
            span: 0,
            kinds: Vec::new(),
            from,
            to,
            people,
            place: input(window, cx, tr!("Add a location"), ""),
            teams: false,
            description,
            desc_start: String::new(),
            desc_state: super::description::DescState::Whole,
            desc_scroll: Default::default(),
            all_day: false,
            error: None,
            busy: false,
            editing: None,
            editing_cal: String::new(),
            length,
            avail: None,
            repeat: Repeat::Never,
            until,
            attendees: Vec::new(),
            suggestions: Vec::new(),
            sugg_sel: 0,
            lookup: None,
            _subs: subs,
        });
        self.cal.open = None;
        cx.notify();
    }

    /// "Repeat" with its choices, and "Until" when it repeats. Only for a new event: a
    /// series is changed in outlook itself for now.
    pub(super) fn cal_repeat_row(
        &self,
        p: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{IntoElement as _, ParentElement as _, Styled as _};
        use gpui_kit::component::button::Button;
        use gpui_kit::component::date_picker::DatePicker;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        use gpui_kit::component::{Sizable as _, h_flex, v_flex};
        let f = self.cal.form.as_ref().filter(|f| f.editing.is_none())?;
        let first = match f.day.read(cx).date() {
            Date::Single(Some(d)) => d,
            _ => Local::now().date_naive(),
        };
        let this = cx.entity().downgrade();
        let pick = Button::new("ev-repeat")
            .label(repeat_label(f.repeat, first))
            .small()
            .outline()
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                for r in Repeat::ALL {
                    let t = this.clone();
                    menu = menu.item(PopupMenuItem::new(repeat_label(r, first)).on_click(
                        move |_, _, cx| {
                            let _ = t.update(cx, |s, cx| {
                                if let Some(f) = s.cal.form.as_mut() {
                                    f.repeat = r;
                                }
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let label = |t: &'static str| gpui::div().text_xs().text_color(p.muted).child(t);
        let mut row = v_flex().gap_1().child(label(tr!("Repeat"))).child(pick);
        if f.repeat != Repeat::Never {
            row = row.child(
                h_flex().gap_2().items_center().child(label(tr!("Until"))).child(
                    gpui::div().flex_1().child(
                        DatePicker::new(&f.until)
                            .placeholder(tr!("No end"))
                            .cleanable(true)
                            .small(),
                    ),
                ),
            );
        }
        Some(row.into_any_element())
    }

    /// The end was picked: keep its distance to the start for the next start change.
    fn cal_form_length(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.cal.form.as_mut() else {
            return;
        };
        if let (Some(a), Some(b)) = (picked_time(&f.from, cx), picked_time(&f.to, cx)) {
            f.length = (b - a).num_minutes().rem_euclid(24 * 60);
        }
    }

    /// The form again with the fields of an event, for "Duplicate event".
    pub fn duplicate_event(
        &mut self,
        e: &mail::calendar::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fill_event_form(e, window, cx) {
            self.load_description(e, true, cx);
        }
    }

    /// The form with all fields of `e` but the description. False when it did not open.
    fn fill_event_form(
        &mut self,
        e: &mail::calendar::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let local =
            |unix: i64| chrono::DateTime::from_timestamp(unix, 0).map(|t| t.with_timezone(&Local));
        let (Some(start), Some(end)) = (local(e.start), local(e.end)) else {
            return false;
        };
        let (day, last) = form_days(e, start.naive_local(), end.naive_local());
        if e.all_day {
            // its times say nothing, 9:00 for when All day goes off
            let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default();
            self.open_event_form(day, nine, nine + Days::minutes(30), window, cx);
        } else {
            self.open_event_form(day, start.time(), end.time(), window, cx);
        }
        let people: Vec<String> = e
            .attendees
            .iter()
            .filter(|a| !a.address.is_empty())
            .map(|a| a.address.clone())
            .collect();
        if let Some(f) = self.cal.form.as_mut() {
            f.all_day = e.all_day;
            f.span = (last - day).num_days();
            f.last.clone().update(cx, |s, cx| s.set_date(last, window, cx));
            f.kinds = mail::calendar::kinds_of(&e.attendees);
            f.teams = e.online_meeting_url.is_some();
            f.attendees = people;
            let (subject, place) = (f.subject.clone(), f.place.clone());
            subject.update(cx, |s, cx| s.set_value(e.subject.clone(), window, cx));
            place.update(cx, |s, cx| s.set_value(e.location.clone(), window, cx));
        }
        cx.notify();
        true
    }

    fn form_event(&self, cx: &gpui::App) -> Result<NewEvent, String> {
        let f = self.cal.form.as_ref().ok_or("no form")?;
        let read = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let subject = read(&f.subject).trim().to_owned();
        if subject.is_empty() {
            return Err(tr!("Give the event a title").into());
        }
        let Date::Single(Some(day)) = f.day.read(cx).date() else {
            return Err(tr!("Pick a day").into());
        };
        let last = match f.last.read(cx).date() {
            Date::Single(Some(d)) => d,
            _ => day,
        };
        if last < day {
            return Err(tr!("The last day is before the first day").into());
        }
        let (start, end) = if f.all_day {
            // all day: midnight utc of the day and of the one after the last, outlook
            // wants it so
            let utc = |d: NaiveDate| d.and_time(NaiveTime::MIN).and_utc().timestamp();
            (utc(day), utc(last + Days::days(1)))
        } else {
            let from = picked_time(&f.from, cx).ok_or(tr!("Pick a start time"))?;
            let to = picked_time(&f.to, cx).ok_or(tr!("Pick an end time"))?;
            let s = local_unix(day, from).ok_or(tr!("That start time does not exist that day"))?;
            // an end before the start goes to the next day, like a night shift
            let end_day = if last == day && to <= from { day + Days::days(1) } else { last };
            let e = local_unix(end_day, to).ok_or(tr!("That end time does not exist that day"))?;
            (s, e)
        };
        let recurrence = (f.editing.is_none() && f.repeat != Repeat::Never).then(|| {
            let local = |unix: i64| {
                chrono::DateTime::from_timestamp(unix, 0)
                    .map(|t| t.with_timezone(&Local).naive_local())
                    .unwrap_or_default()
            };
            let until = match f.until.read(cx).date() {
                Date::Single(Some(d)) => Some(d),
                _ => None,
            };
            // all day: the picked day itself, its utc midnight would be the day before
            // west of greenwich
            let (local_start, local_end) = if f.all_day {
                let first = day.and_hms_opt(0, 0, 0).unwrap_or_default();
                (first, first + (last - day) + Days::days(1))
            } else {
                (local(start), local(end))
            };
            Recurrence {
                repeat: f.repeat,
                until,
                local_start,
                local_end,
                // the zone of this pc; utc when it can not be found (the server then
                // still gets a valid series, only summer time moves it an hour)
                time_zone: iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
            }
        });
        let attendees = mail::split_addresses(&super::people::people_text(
            &f.attendees,
            &read(&f.people),
        ));
        if let Some(bad) = attendees.iter().find(|a| mail::bare_address(a).is_none()) {
            return Err(tr!("\"{address}\" is no mail address", address = bad));
        }
        let desc = f.description.read(cx);
        let desc_text = desc.text().trim().to_owned();
        let body_html = if desc_text.is_empty() {
            String::new()
        } else {
            desc.html()
        };
        // a changed event with the text as it was: the body (and its teams block) stays
        let keep_body = f.desc_state.keeps(f.editing.is_some(), desc_text == f.desc_start);
        if f.editing.is_none() && f.desc_state == super::description::DescState::Loading {
            return Err(tr!("The description is still loading, one moment").into());
        }
        Ok(NewEvent {
            subject,
            body_html,
            keep_body,
            start,
            end,
            all_day: f.all_day,
            location: read(&f.place).trim().to_owned(),
            attendees,
            kinds: f.kinds.clone(),
            online_meeting: f.teams && self.teams_allowed(&f.editing_cal),
            reminder_minutes: Some(15),
            // the form does not show these, a change may not wipe them
            keep_reminder: f.editing.is_some(),
            keep_labels: f.editing.is_some(),
            show_as: f
                .editing
                .as_ref()
                .and_then(|id| self.cal.all.iter().find(|e| &e.id == id))
                .map(|e| e.show_as)
                .unwrap_or_default(),
            recurrence,
            ..NewEvent::default()
        })
    }

    /// Esc closes the form, Enter saves, but only from the title or the place: the
    /// description takes Enter as a new line and People picks a suggestion with it.
    pub(super) fn cal_form_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = self.cal.form.as_ref() else {
            return;
        };
        let one_line = [&f.subject, &f.place]
            .iter()
            .any(|i| gpui::Focusable::focus_handle(i.read(cx), cx).is_focused(window));
        let k = &ev.keystroke;
        match crate::modal::answer_for(&k.key, &k.modifiers, one_line && !f.busy) {
            Some(crate::modal::Answer::Cancel) => {
                cx.stop_propagation();
                self.cal.form = None;
                cx.notify();
            }
            Some(crate::modal::Answer::Default) => {
                cx.stop_propagation();
                self.save_event(cx);
            }
            None => {}
        }
    }

    pub fn save_event(&mut self, cx: &mut Context<Self>) {
        let event = match self.form_event(cx) {
            Ok(e) => e,
            Err(msg) => {
                if let Some(f) = self.cal.form.as_mut() {
                    f.error = Some(msg);
                }
                cx.notify();
                return;
            }
        };
        let editing = self.cal.form.as_ref().and_then(|f| f.editing.clone());
        let cal_id = self
            .cal
            .form
            .as_ref()
            .map(|f| f.editing_cal.clone())
            .unwrap_or_default();
        // a caldav calendar: the event it was in, or the one picked under "Save in"
        let dav_cal = if crate::caldav::is_dav(&cal_id) {
            Some(cal_id.clone())
        } else if editing.is_none() {
            self.dav_new_target()
        } else {
            None
        };
        if let Some(target) = dav_cal {
            self.dav_save_event(event, editing, target, cx);
            return;
        }
        // no session for that account: say so and leave the form like it was
        if !self.demo && self.event_handle(&cal_id).is_none() {
            self.no_event_session(&cal_id, tr!("Saving the event"));
            cx.notify();
            return;
        }
        if self.demo {
            self.save_demo_event(&event, editing, cal_id, cx);
            return;
        }
        // checked above, but a sign out can come in between
        let Some(handle) = self.event_handle(&cal_id) else {
            self.no_event_session(&cal_id, tr!("Saving the event"));
            cx.notify();
            return;
        };
        if let Some(f) = self.cal.form.as_mut() {
            f.busy = true;
            f.error = None;
        }
        let invites = !event.attendees.is_empty();
        let changed = editing.is_some();
        let task = self.rt.spawn(async move {
            match editing {
                // the changed meeting goes to its people again
                Some(id) => mail::calendar::update_event(&handle, &id, &event).await,
                None => mail::calendar::create_event(&handle, &event)
                    .await
                    .map(|_| ()),
            }
        });
        // its own spawn and not cal_server: a failed save must end the "Saving..." of
        // the form, else it stayed busy for ever
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |shell, cx| {
                let failed = match outcome {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(tr!("Saving the event failed: {e}", e = format!("{:#}", e))),
                    Err(e) => Some(tr!("Saving the event crashed: {e}", e = e)),
                };
                match failed {
                    None => {
                        shell.cal.form = None;
                        shell.notice = Some(saved_notice(changed, invites).into());
                        shell.load_calendar(true, cx);
                    }
                    Some(msg) => {
                        if let Some(f) = shell.cal.form.as_mut() {
                            f.busy = false;
                            f.error = Some(msg.chars().take(300).collect());
                        }
                        shell.notice = Some(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The demo has no server: the event is kept in memory, so the week shows it.
    fn save_demo_event(
        &mut self,
        event: &mail::calendar::NewEvent,
        editing: Option<String>,
        cal_id: String,
        cx: &mut Context<Self>,
    ) {
        let changed = editing.is_some();
        let id = editing.unwrap_or_else(|| format!("demo-ev-{}", self.cal.all.len() + 100));
        let saved = crate::demo::event_from_form(event, id.clone(), cal_id);
        let mut all: Vec<_> = self
            .cal
            .all
            .iter()
            .filter(|e| e.id != id)
            .cloned()
            .collect();
        all.push(saved);
        all.sort_by_key(|e| e.start);
        self.cal.all = all;
        self.cal.apply_filter();
        self.cal.form = None;
        self.notice = Some(if changed {
            tr!("Changed (demo, only on this screen)").into()
        } else {
            tr!("Saved (demo, only on this screen)").into()
        });
        cx.notify();
    }
}

/// What the status bar says after a save.
fn saved_notice(changed: bool, invites: bool) -> &'static str {
    match (changed, invites) {
        (true, true) => tr!("Changed, the people get the update"),
        (true, false) => tr!("Changed"),
        (false, true) => tr!("Saved, the invites are sent"),
        (false, false) => tr!("Saved in your calendar"),
    }
}

/// The first and last day the form shows. An event of less than a day over midnight keeps
/// one day, the end time before the start says the rest (a night shift).
fn form_days(
    e: &mail::calendar::Event,
    start: chrono::NaiveDateTime,
    end: chrono::NaiveDateTime,
) -> (NaiveDate, NaiveDate) {
    if e.all_day {
        super::days::all_day_dates(e)
    } else if end - start < Days::days(1) {
        (start.date(), start.date())
    } else {
        (start.date(), end.date())
    }
}

impl Shell {
    /// Reply with meeting: a new event with the subject of the open mail and its people
    /// (sender, To and Cc, without me) as invitees, like outlook.
    pub fn reply_with_meeting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.selected().cloned() else {
            return;
        };
        let me = self
            .account
            .as_ref()
            .map(|(_, a)| a.to_ascii_lowercase())
            .unwrap_or_default();
        let mut people: Vec<String> = Vec::new();
        let mut add = |raw: &str| {
            if let Some(a) = mail::bare_address(raw) {
                let a = a.to_ascii_lowercase();
                if a != me && !people.contains(&a) {
                    people.push(a);
                }
            }
        };
        add(&m.from_address);
        if let Some(b) = self.body.as_ref().filter(|b| b.id == m.id) {
            b.to.iter().chain(b.cc.iter()).for_each(|r| add(r));
        }
        let subject = m.subject.clone();
        self.open_calendar(cx);
        self.new_event(None, window, cx);
        if let Some(f) = self.cal.form.as_mut() {
            f.attendees = people;
            let s = f.subject.clone();
            s.update(cx, |st, cx| st.set_value(subject, window, cx));
        }
        cx.notify();
    }
}

impl Shell {
    /// The form with an own event in it; Save changes that event.
    pub fn edit_event(
        &mut self,
        e: &mail::calendar::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.fill_event_form(e, window, cx) {
            return;
        }
        if let Some(f) = self.cal.form.as_mut() {
            f.editing = Some(e.id.clone());
            f.editing_cal = e.calendar_id.clone();
        }
        self.load_description(e, false, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_say_the_day() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap_or_default();
        assert_eq!(repeat_label(Repeat::Weekly, d), "Every week on Wednesday");
        assert_eq!(repeat_label(Repeat::Monthly, d), "Every month on day 2");
        assert_eq!(repeat_label(Repeat::Yearly, d), "Every year on 2 December");
    }

    #[test]
    fn the_form_keeps_the_days_of_an_event() {
        let at = |d, h| NaiveDate::from_ymd_opt(2026, 7, d).unwrap().and_hms_opt(h, 0, 0).unwrap();
        let day = |d| at(d, 0).date();
        let e = mail::calendar::Event::default();
        assert_eq!(form_days(&e, at(1, 9), at(1, 10)), (day(1), day(1)));
        assert_eq!(form_days(&e, at(1, 22), at(2, 6)), (day(1), day(1)));
        assert_eq!(form_days(&e, at(1, 9), at(3, 17)), (day(1), day(3)));
        let all = mail::calendar::Event {
            all_day: true,
            start: at(1, 0).and_utc().timestamp(),
            end: at(4, 0).and_utc().timestamp(),
            ..e
        };
        assert_eq!(form_days(&all, at(1, 2), at(4, 2)), (day(1), day(3)));
    }

    #[test]
    fn times_read_and_show_both_ways() {
        assert_eq!(parse_time("9:30"), NaiveTime::from_hms_opt(9, 30, 0));
        assert_eq!(parse_time("0930"), NaiveTime::from_hms_opt(9, 30, 0));
        assert_eq!(parse_time("9:30 pm"), NaiveTime::from_hms_opt(21, 30, 0));
        assert_eq!(parse_time("25:00"), None);
        let t = NaiveTime::from_hms_opt(21, 30, 0).unwrap_or_default();
        assert_eq!(parse_time(&time_label(t, TimeFormat::H12)), Some(t));
        assert_eq!(parse_time(&time_label(t, TimeFormat::H24)), Some(t));
    }

    #[test]
    fn the_times_are_the_half_hours_and_the_odd_ones() {
        let odd = NaiveTime::from_hms_opt(9, 15, 0).unwrap_or_default();
        let list = time_options(TimeFormat::H24, &[odd, odd]);
        assert_eq!(list.len(), 49);
        assert_eq!(list[19], "09:15");
        assert_eq!(list[20], "09:30");
    }
}
