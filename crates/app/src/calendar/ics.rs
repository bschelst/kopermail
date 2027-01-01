// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! An event as an .ics file (RFC 5545), for "Save as .ics".

use lang::tr;
use chrono::DateTime;
use dav::text::escape as esc;
use gpui::Context;
use mail::calendar::Event;

use crate::state::Shell;

/// Lines longer than 75 octets go on the next line after a space, on a char boundary.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut len = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if len + n > 75 {
            out.push_str("\r\n ");
            len = 1;
        }
        out.push(c);
        len += n;
    }
    out.push_str("\r\n");
    out
}

fn utc(unix: i64) -> String {
    DateTime::from_timestamp(unix, 0)
        .map(|t| t.format("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_default()
}

fn day(unix: i64) -> String {
    DateTime::from_timestamp(unix, 0)
        .map(|t| t.format("%Y%m%d").to_string())
        .unwrap_or_default()
}

pub fn to_ics(e: &Event, now: i64) -> String {
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        format!("PRODID:-//{}//EN", ::settings::DISPLAY_NAME),
        "BEGIN:VEVENT".to_owned(),
        // the server id is long, a hash keeps the uid short and stable
        format!("UID:{:x}@kopermail", fxhash(&e.id)),
        format!("DTSTAMP:{}", utc(now)),
    ];
    if e.all_day {
        lines.push(format!("DTSTART;VALUE=DATE:{}", day(e.start)));
        lines.push(format!("DTEND;VALUE=DATE:{}", day(e.end)));
    } else {
        lines.push(format!("DTSTART:{}", utc(e.start)));
        lines.push(format!("DTEND:{}", utc(e.end)));
    }
    lines.push(format!("SUMMARY:{}", esc(&e.subject)));
    if !e.location.is_empty() {
        lines.push(format!("LOCATION:{}", esc(&e.location)));
    }
    if !e.preview.is_empty() {
        lines.push(format!("DESCRIPTION:{}", esc(&e.preview)));
    }
    if let Some(url) = &e.online_meeting_url {
        lines.push(format!("URL:{}", esc(url)));
    }
    if e.is_cancelled {
        lines.push("STATUS:CANCELLED".to_owned());
    }
    lines.push("END:VEVENT".to_owned());
    lines.push("END:VCALENDAR".to_owned());
    lines.iter().map(|l| fold(l)).collect()
}

fn fxhash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

impl Shell {
    pub fn save_ics(&mut self, e: &Event, cx: &mut Context<Self>) {
        let text = to_ics(e, chrono::Utc::now().timestamp());
        let name = mail::attachments::safe_file_name(&format!("{}.ics", e.subject));
        let dir = self.download_dir();
        // disk work not on the ui thread. The name comes from the invite, so it never
        // goes over a file that is there already
        let job = cx
            .background_executor()
            .spawn(async move { mail::attachments::save_to(&dir, &name, text.as_bytes()) });
        cx.spawn(async move |this, cx| {
            let written = job.await;
            let _ = this.update(cx, |s, cx| {
                s.notice = Some(match written {
                    Ok(path) => tr!("Saved {path}", path = path.display()),
                    Err(err) => tr!("Saving the .ics failed: {err}", err = format!("{:#}", err)),
                });
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ics_escapes_and_folds() {
        let e = Event {
            id: "AAMk".into(),
            subject: "Plan; a, b\\c".into(),
            start: 1_800_000_000,
            end: 1_800_003_600,
            preview: "x".repeat(200),
            ..Event::default()
        };
        let ics = to_ics(&e, 1_800_000_000);
        assert!(ics.contains("SUMMARY:Plan\\; a\\, b\\\\c\r\n"));
        assert!(ics.lines().all(|l| l.len() <= 76));
        assert!(ics.starts_with("BEGIN:VCALENDAR\r\n"));
    }
}
