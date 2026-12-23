// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A event as header lines in the editor, and the text back to a event.

use super::*;

/// The time as the editor shows it: "2026-12-08 10:00", or only the date all day.
pub(super) fn when(ts: i64, all_day: bool) -> String {
    if all_day {
        // all day is midnight utc on the server
        chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
    } else {
        local(ts).format("%Y-%m-%d %H:%M").to_string()
    }
}

/// under this line the text of the event (the first part of it for a change)
pub(super) const TEXT_LINE: &str = "";

/// the reminder of a event that is there: the server does not give it in the list, so it
/// stays like it is till you type minutes or no
pub(super) const KEEP: &str = "keep";

pub(super) const SHOW_AS: [(&str, ShowAs); 5] = [
    ("busy", ShowAs::Busy),
    ("free", ShowAs::Free),
    ("tentative", ShowAs::Tentative),
    ("away", ShowAs::Oof),
    ("elsewhere", ShowAs::WorkingElsewhere),
];

pub(super) fn show_name(s: ShowAs) -> &'static str {
    SHOW_AS.iter().find(|(_, v)| *v == s).map_or("", |(n, _)| n)
}

/// Nothing filled in is unknown: the server keeps what it has.
pub(super) fn show_of(v: &str) -> anyhow::Result<ShowAs> {
    let v = v.trim().to_lowercase();
    if v.is_empty() {
        return Ok(ShowAs::Unknown);
    }
    SHOW_AS
        .iter()
        .find(|(n, _)| *n == v)
        .map(|(_, s)| *s)
        .ok_or_else(|| anyhow::anyhow!("show as busy, free, tentative, away or elsewhere, not {v:?}"))
}

pub(super) fn repeat_of(v: &str) -> anyhow::Result<Repeat> {
    Ok(match v.trim().to_lowercase().as_str() {
        "" | "no" | "never" => Repeat::Never,
        "daily" => Repeat::Daily,
        "workdays" => Repeat::Workdays,
        "weekly" => Repeat::Weekly,
        "monthly" => Repeat::Monthly,
        "yearly" => Repeat::Yearly,
        other => anyhow::bail!("repeat no, daily, workdays, weekly, monthly or yearly, not {other:?}"),
    })
}

/// The series of the Repeat and Until lines, None when it does not repeat.
pub(super) fn series_of(repeat: &str, until: &str, start: i64, end: i64, all_day: bool) -> anyhow::Result<Option<Recurrence>> {
    let repeat = repeat_of(repeat)?;
    let until = match until.trim() {
        "" => None,
        u => Some(
            NaiveDate::parse_from_str(u, "%Y-%m-%d")
                .map_err(|_| anyhow::anyhow!("until a date like 2026-12-31, not {u:?}"))?,
        ),
    };
    if repeat == Repeat::Never {
        if until.is_some() {
            anyhow::bail!("there is a until date but no repeat");
        }
        return Ok(None);
    }
    // all day is utc midnight, the date itself counts
    let at = |ts: i64| {
        if all_day { chrono::DateTime::from_timestamp(ts, 0).unwrap_or_default().naive_utc() } else { local(ts) }
    };
    let (local_start, local_end) = (at(start), at(end));
    if until.is_some_and(|u| u < local_start.date()) {
        anyhow::bail!("the until date is before the first one");
    }
    let time_zone = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
    Ok(Some(Recurrence { repeat, until, local_start, local_end, time_zone }))
}

pub(super) fn new_event_text(start: i64) -> String {
    format!(
        "Subject: \nStart: {}\nEnd: {}\nAll day: no\nLocation: \nAttendees: \nOnline meeting: no\nReminder: 15\nShow as: busy\nCategories: \nRepeat: no\nUntil: \n{TEXT_LINE}\n",
        when(start, false),
        when(start + 3600, false)
    )
}

pub(super) fn event_text(e: &Event) -> String {
    // the end of a all day event is the day after, the editor shows the last day
    let end = if e.all_day { e.end - DAY } else { e.end };
    let people: Vec<String> = e.attendees.iter().map(|a| a.address.clone()).collect();
    format!(
        "Subject: {}\nStart: {}\nEnd: {}\nAll day: {}\nLocation: {}\nAttendees: {}\nOnline meeting: {}\nReminder: {KEEP}\nShow as: {}\nCategories: {}\n{TEXT_LINE}\n{}\n",
        text::one_line(&e.subject),
        when(e.start, e.all_day),
        when(end, e.all_day),
        if e.all_day { "yes" } else { "no" },
        text::one_line(&e.location),
        people.join(", "),
        if e.online_meeting_url.is_some() { "yes" } else { "no" },
        show_name(e.show_as),
        e.categories.join(", "),
        e.preview
    )
}

pub(super) fn yes(v: &str) -> anyhow::Result<bool> {
    match v.trim().to_lowercase().as_str() {
        "yes" | "y" | "ja" | "true" => Ok(true),
        "no" | "n" | "nee" | "false" | "" => Ok(false),
        other => anyhow::bail!("yes or no, not {other:?}"),
    }
}

pub(super) fn time_of(v: &str, all_day: bool, end: bool) -> anyhow::Result<i64> {
    let v = v.trim();
    if all_day {
        let d = NaiveDate::parse_from_str(v, "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("a date like 2026-12-08, not {v:?}"))?;
        // the last day is shown, the server wants the midnight after it
        let d = if end { d + Days::days(1) } else { d };
        return Ok(d.and_hms_opt(0, 0, 0).map_or(0, |t| t.and_utc().timestamp()));
    }
    let t = NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M")
        .map_err(|_| anyhow::anyhow!("a time like 2026-12-08 10:00, not {v:?}"))?;
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
        .ok_or_else(|| anyhow::anyhow!("{v} does not exist here (clock change)"))
}

/// The text of the editor to a event. `before` is how it started: the text part goes
/// only along when it changed (else the server keeps its own, with its layout).
pub(super) fn parse_event(text: &str, before: &str) -> anyhow::Result<NewEvent> {
    let mut fields = std::collections::HashMap::new();
    let mut lines = text.lines();
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').ok_or_else(|| anyhow::anyhow!("no colon in {line:?}"))?;
        fields.insert(k.trim().to_lowercase(), v.trim().to_owned());
    }
    let body: Vec<&str> = lines.collect();
    let body = body.join("\n").trim().to_owned();
    let before_body = before.split_once("\n\n").map_or("", |(_, b)| b).trim();
    let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
    let all_day = yes(get("all day"))?;
    let attendees: Vec<String> = mail::split_addresses(get("attendees"));
    for a in &attendees {
        if mail::bare_address(a).is_none() {
            anyhow::bail!("not a mail address: {a}");
        }
    }
    let keep_reminder = get("reminder").eq_ignore_ascii_case(KEEP);
    let reminder = match get("reminder").trim() {
        "" | "no" | "none" => None,
        _ if keep_reminder => None,
        m => Some(m.parse::<u32>().map_err(|_| anyhow::anyhow!("reminder in minutes, not {m:?}"))?),
    };
    let start = time_of(get("start"), all_day, false)?;
    let end = time_of(get("end"), all_day, true)?;
    let show_as = show_of(get("show as"))?;
    Ok(NewEvent {
        subject: get("subject").to_owned(),
        start,
        end,
        all_day,
        location: get("location").to_owned(),
        body_html: html_of(&body),
        keep_body: body == before_body,
        attendees,
        online_meeting: yes(get("online meeting"))?,
        reminder_minutes: reminder,
        keep_reminder,
        show_as,
        categories: get("categories").split(',').map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned).collect(),
        recurrence: series_of(get("repeat"), get("until"), start, end, all_day)?,
        ..NewEvent::default()
    })
}

/// Plain text as html: escaped, a new line stays a new line.
pub(super) fn html_of(t: &str) -> String {
    let esc = t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    esc.lines().collect::<Vec<_>>().join("<br>")
}
